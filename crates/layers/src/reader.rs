//! Takes the layers off, one after the other.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use my_mail_cms_envelope::{self as cms, ContentHeader, Envelope, KeyHeader, Owner};
use my_mail_mime::{Mime, PartPath, ReadError, Scheme, decode_text};
use my_mail_seal::pgp::{self, Fingerprint, Message, Pick, PublicKeys, Signatures, Subkey};
use my_mail_seal::protocol::Why;
use my_mail_seal::{Error, LAYERS, OpenedPgp, Signers, SmimeChecked};
use my_mail_trust::Judge;

use crate::shell::{Around, Shell, shell};
use crate::{
    Closed, Encryption, Inline, Layers, Own, OwnKeys, OwnPgpKey, Place, Signed, Source, Unchecked,
    Unlock, Unlocked,
};

/// Everything there is for opening one message.
pub struct Reader<'a, U> {
    /// Judges certificates. It has the helper and the time.
    pub judge: Judge<'a>,
    /// What is known of our own keys.
    pub own: &'a OwnKeys,
    /// Where the private ones are.
    pub unlock: &'a U,
    /// The keys of OpenPGP that are kept for the address the message is from, and our own.
    pub signers: &'a PublicKeys,
    /// Certificates from earlier messages: the sender's, and those that may stand above it.
    pub certificates: &'a [Vec<u8>],
    /// When the message arrived, in seconds since 1970, **as our own server says**, not the message.
    pub arrived: i64,
    /// The key the person chose after [`Closed::WhichKey`], now or [before](Layers::chosen). It counts only where a message
    /// does not say whom it is for.
    pub chosen: Option<Fingerprint>,
}

/// One layer, read as far as it can be without a key and without the helper.
enum Layer {
    /// A signature beside what it signs.
    Beside {
        scheme: Scheme,
        signature: Vec<u8>,
        inside: Result<Mime, ReadError>,
    },
    /// An S/MIME message with the signed content in it.
    Signed(Vec<u8>),
    /// One that is encrypted.
    Smime(Encryption, Result<Box<Sealed>, Closed>),
    /// One of OpenPGP.
    Pgp(Result<Message, pgp::Refused>),
    /// An S/MIME message that cannot be read as either.
    Unreadable(Closed),
}

impl Layer {
    fn is_signed(&self) -> bool {
        matches!(self, Self::Beside { .. } | Self::Signed(_))
    }
}

/// An encrypted S/MIME message taken apart: its one entry for us, for which of our keys, and the content.
struct Sealed {
    key: usize,
    entry: KeyHeader,
    header: ContentHeader,
    content: Vec<u8>,
}

impl<U: Unlock> Reader<'_, U> {
    /// Takes the layers off that lie around a whole message. `None` if there are none: then it is shown like any other,
    /// by the rules of [where it was](Source::rules), with a frame for each
    /// [protected part](my_mail_mime::Block::Protected) in it ([`part`](Self::part)), and it has no mark.
    ///
    /// It asks nobody but the helper and [`Unlock`].
    pub async fn message(&self, source: &Source) -> Option<Layers> {
        let whole = self.open(source, Around::Message, Place::Whole).await;
        if whole.is_some() {
            return whole;
        }
        self.open(source, Around::List, Place::List).await
    }

    /// Takes the layers off this part of a message that is not protected as a whole. What is in it gets a frame of its own.
    /// `None` if the part is not protected.
    pub async fn part(&self, source: &Source, path: &PartPath) -> Option<Layers> {
        let around = Around::Part(path.clone());
        self.open(source, around, Place::Part).await
    }

    /// Opens a message that stands in the text of another ([`inline_messages`](crate::inline_messages)). **Only when the
    /// person asked for this one.** It is as encrypted as any: nothing in it leads anywhere by itself.
    ///
    /// # Errors
    /// Why it was not opened.
    pub async fn inline(&self, message: &str) -> Result<Inline, Closed> {
        let message = message.trim().as_bytes().to_vec();
        let read = apart(move || Message::read(&message)).await?;
        let (opened, chosen) = self.open_pgp(&read.map_err(outside_of_pgp)?).await?;
        Ok(Inline {
            text: decode_text(&opened.content, None, false).text,
            is_old: opened.cipher.is_old(),
            chosen,
        })
    }

    async fn open(&self, source: &Source, around: Around, place: Place) -> Option<Layers> {
        let is_right = |layer: &Layer| place != Place::List || layer.is_signed();
        let mut next = self.layer(source, around).await.ok()?.filter(is_right);
        next.as_ref()?;
        let mut layers = Layers {
            place,
            outside: source.clone(),
            encryption: None,
            signatures: Vec::new(),
            unchecked: None,
            certificates: Vec::new(),
            chosen: None,
            arrived: self.arrived,
            inside: Err(Closed::TooDeep),
        };
        let mut current = source.clone();
        while let Some(layer) = next {
            if current.depth >= LAYERS {
                return Some(layers);
            }
            let taken = match self.take_off(layer, &current, &mut layers).await {
                Ok(mime) => {
                    current = current.inside(mime, layers.encryption);
                    self.layer(&current, Around::Inside).await
                }
                Err(closed) => Err(closed),
            };
            next = match taken {
                // Beside a footer only something signed counts, all the way in. Nothing was opened yet.
                Ok(Some(layer)) if !is_right(&layer) => return None,
                Ok(next) => next,
                Err(closed) => {
                    tracing::debug!(%closed, "a protected message is not shown");
                    layers.inside = Err(closed);
                    return Some(layers);
                }
            };
        }
        layers.inside = Ok(current);
        Some(layers)
    }

    /// The layer around this, if there is one.
    async fn layer(&self, source: &Source, around: Around) -> Result<Option<Layer>, Closed> {
        let mime = Arc::clone(&source.mime);
        let own: Vec<_> = self
            .own
            .smime
            .iter()
            .map(|der| Owner::of_certificate(der).ok())
            .collect();
        apart(move || {
            Some(match shell(&mime, &around)? {
                Shell::Signed {
                    scheme,
                    signature,
                    inside,
                } => Layer::Beside {
                    scheme,
                    signature,
                    inside,
                },
                Shell::Pgp(message) => Layer::Pgp(Message::read(&message)),
                Shell::Smime(message) => smime(message, &own),
            })
        })
        .await
    }

    /// Takes one layer off, and notes what it was.
    async fn take_off(
        &self,
        layer: Layer,
        around: &Source,
        layers: &mut Layers,
    ) -> Result<Mime, Closed> {
        let content = match layer {
            Layer::Beside {
                scheme,
                signature,
                inside,
            } => {
                let inside = inside.map_err(not_read)?;
                let checked = match scheme {
                    Scheme::Smime => self
                        .check_smime(&signature, Some(inside.bytes()), layers)
                        .await
                        .map(|_| ()),
                    Scheme::OpenPgp => self.check_pgp(&signature, inside.bytes(), layers).await,
                };
                // The text can be read all the same.
                if let Err(why) = checked {
                    layers.unchecked = Some(why);
                }
                return Ok(inside);
            }
            Layer::Signed(message) => {
                let checked = self.check_smime(&message, None, layers).await;
                checked
                    .map_err(|why| match why {
                        Unchecked::Damaged => Closed::Damaged,
                        Unchecked::TooLarge => Closed::TooLarge,
                        Unchecked::Unavailable => Closed::Unavailable,
                    })?
                    .ok_or(Closed::Damaged)?
            }
            Layer::Smime(encryption, sealed) => {
                layers.encrypted(encryption);
                self.open_smime(*sealed?).await?
            }
            Layer::Pgp(message) => {
                layers.encrypted(Encryption {
                    scheme: Scheme::OpenPgp,
                    // One without is not opened.
                    is_sealed: true,
                    is_old: false,
                });
                let (opened, chosen) = self.open_pgp(&message.map_err(outside_of_pgp)?).await?;
                layers.chosen = layers.chosen.or(chosen);
                if let Some(encryption) = &mut layers.encryption {
                    encryption.is_old |= opened.cipher.is_old();
                }
                let signatures = opened.signatures.into_iter();
                layers.signatures.extend(signatures.map(Signed::Pgp));
                opened.content
            }
            Layer::Unreadable(why) => return Err(why),
        };
        let around = Arc::clone(&around.mime);
        apart(move || around.read_inside(content))
            .await?
            .map_err(not_read)
    }

    /// Checks a signature, and gives what was signed if it was inside.
    async fn check_smime(
        &self,
        signature: &[u8],
        content: Option<&[u8]>,
        layers: &mut Layers,
    ) -> Result<Option<Vec<u8>>, Unchecked> {
        let known = self.certificates.to_vec();
        let checked = self
            .judge
            .seals
            .check_smime(signature, content, known)
            .await;
        let SmimeChecked {
            signatures,
            certificates,
            content,
            ..
        } = checked.map_err(|why| unchecked(&why))?;
        // Those in the message first: they are what the signer sent for this.
        let others: Arc<[Vec<u8>]> = [&certificates, self.certificates].concat().into();
        for signature in signatures {
            match self.judge.signer(&signature, &others, self.arrived).await {
                Ok(certified) => layers.signatures.push(Signed::Smime {
                    signature,
                    certified: Box::new(certified),
                }),
                Err(why) => layers.unchecked = Some(unchecked(&why)),
            }
        }
        layers.certificates.extend(certificates);
        Ok(content)
    }

    async fn check_pgp(
        &self,
        signature: &[u8],
        content: &[u8],
        layers: &mut Layers,
    ) -> Result<(), Unchecked> {
        let read = match Signatures::read(signature) {
            Ok(read) => read,
            Err(pgp::Refused::Unsupported) => {
                layers.signatures.push(Signed::Unknown);
                return Ok(());
            }
            Err(pgp::Refused::TooLarge) => return Err(Unchecked::TooLarge),
            Err(_) => return Err(Unchecked::Damaged),
        };
        let signers = self.signers();
        let checked = self
            .judge
            .seals
            .check_pgp(&read, content, &signers, self.now())
            .await;
        let checked = checked.map_err(|why| unchecked(&why))?;
        layers
            .signatures
            .extend(checked.into_iter().map(Signed::Pgp));
        if read.unknown() > 0 {
            layers.signatures.push(Signed::Unknown);
        }
        Ok(())
    }

    async fn open_smime(&self, sealed: Sealed) -> Result<Vec<u8>, Closed> {
        let own = Own::Smime(self.own.smime[sealed.key].clone());
        let locked = self.unlock(&own).await?;
        let Sealed {
            entry,
            header,
            content,
            ..
        } = sealed;
        let opened = self
            .judge
            .seals
            .open_smime_content(header, &content, entry, locked);
        opened.await.map_err(|why| closed(&why, own))
    }

    /// Opens it, and says which key did if the person had to choose.
    async fn open_pgp(
        &self,
        message: &Message,
    ) -> Result<(OpenedPgp, Option<Fingerprint>), Closed> {
        let all = self.own.pgp.iter();
        let (names, parts): (Vec<Fingerprint>, Vec<Subkey>) = all
            .flat_map(|key| key.parts.iter().map(|part| (key.name, *part)))
            .unzip();
        let (name, part, header, chosen) = match message.pick(&parts).map_err(outside_of_pgp)? {
            Pick::Ours { key, header } => (names[key], parts[key].name, header, None),
            Pick::Others => return Err(self.not_here(message)),
            Pick::Hidden(may) => {
                let mut keys: Vec<_> = may.into_iter().map(|part| names[part]).collect();
                keys.dedup();
                let chosen = self.chosen.filter(|chosen| keys.contains(chosen));
                let Some(chosen) = chosen else {
                    // With one key and several entries there is nothing a person could choose.
                    return Err(if keys.len() > 1 {
                        Closed::WhichKey(keys)
                    } else {
                        Closed::Unsupported
                    });
                };
                let its = names.iter().zip(&parts);
                let its = its.filter(|(name, _)| **name == chosen);
                let its: Vec<_> = its.map(|(_, part)| *part).collect();
                match message.pick(&its).map_err(outside_of_pgp)? {
                    Pick::Ours { key, header } => (chosen, its[key].name, header, Some(chosen)),
                    Pick::Others | Pick::Hidden(_) => return Err(Closed::Unsupported),
                }
            }
        };
        let own = Own::Pgp(name);
        let locked = self.unlock(&own).await?;
        let signers = self.signers();
        let opened = self
            .judge
            .seals
            .open_pgp(message, header, locked, part, &signers, self.now());
        let opened = opened.await.map_err(|why| closed(&why, own))?;
        Ok((opened, chosen))
    }

    async fn unlock(&self, own: &Own) -> Result<my_mail_seal::protocol::Locked, Closed> {
        match self.unlock.unlock(own).await {
            Unlocked::Key(key) => Ok(key),
            Unlocked::Ask => Err(Closed::Locked(own.clone())),
            Unlocked::Unavailable => Err(Closed::KeyUnavailable(own.clone())),
        }
    }

    /// Why none of the parts that are here opens a message.
    fn not_here(&self, message: &Message) -> Closed {
        let missing = |key: &&OwnPgpKey| key.missing.iter().any(|part| message.names(part));
        let Some(key) = self.own.pgp.iter().find(missing) else {
            return Closed::NotForUs;
        };
        let mut its = key.missing.iter().filter(|part| message.names(part));
        // ElGamal, old and older: its secret may have been in the file it came from, and is of no use here.
        if its.all(|part| matches!(part.algorithm, 16 | 20)) {
            Closed::Unsupported
        } else {
            Closed::PartElsewhere(key.name)
        }
    }

    fn signers(&self) -> Signers {
        Signers {
            keys: self.signers.clone(),
            readers: self.own.pgp.iter().map(|key| key.name).collect(),
        }
    }

    fn now(&self) -> SystemTime {
        let since = u64::try_from(self.judge.now).unwrap_or_default();
        UNIX_EPOCH + Duration::from_secs(since)
    }
}

/// Reads a CMS message, and finds the one entry for one of our certificates. An own certificate that cannot be read has
/// no owner here.
fn smime(message: Vec<u8>, own: &[Option<Owner>]) -> Layer {
    let envelope = match Envelope::read(&message) {
        Ok(envelope) => envelope,
        Err(cms::Refused::NotEncrypted) => {
            return match cms::Signed::read(&message) {
                Ok(_) => Layer::Signed(message),
                Err(why) => Layer::Unreadable(outside_of_cms(why)),
            };
        }
        Err(why) => return Layer::Unreadable(outside_of_cms(why)),
    };
    let header = envelope.content_header().clone();
    let encryption = Encryption {
        scheme: Scheme::Smime,
        is_sealed: header.cipher.is_authenticated(),
        is_old: header.cipher == cms::Cipher::TripleDesCbc,
    };
    let mut entry = Err(Closed::NotForUs);
    for (key, owner) in own.iter().enumerate() {
        let Some(owner) = owner else { continue };
        entry = match envelope.for_owner(owner) {
            Ok(None) => continue,
            Ok(Some(entry)) => Ok((key, entry)),
            Err(why) => Err(outside_of_cms(why)),
        };
        // It is ours, whether it can be read or not: no other one is tried.
        break;
    }
    let sealed = entry.map(|(key, entry)| {
        Box::new(Sealed {
            key,
            entry,
            header,
            content: envelope.content().joined(),
        })
    });
    Layer::Smime(encryption, sealed)
}

/// Runs what goes through a whole message on a thread that may block.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, Closed> {
    tokio::task::spawn_blocking(work).await.map_err(|why| {
        tracing::error!(%why, "reading a protected message failed");
        Closed::Damaged
    })
}

fn not_read(why: ReadError) -> Closed {
    match why {
        ReadError::TooLarge => Closed::TooLarge,
        ReadError::TooDeep => Closed::TooDeep,
        _ => Closed::Damaged,
    }
}

fn outside_of_cms(why: cms::Refused) -> Closed {
    match why {
        cms::Refused::TooLarge => Closed::TooLarge,
        // Also compressed ones, which protect nothing.
        cms::Refused::Unsupported | cms::Refused::NotSigned | cms::Refused::NotMail => {
            Closed::Unsupported
        }
        _ => Closed::Damaged,
    }
}

fn outside_of_pgp(why: pgp::Refused) -> Closed {
    match why {
        pgp::Refused::TooLarge => Closed::TooLarge,
        pgp::Refused::NoIntegrity => Closed::NoIntegrity,
        pgp::Refused::Passphrase => Closed::SharedPassphrase,
        pgp::Refused::OnlyGnuPg => Closed::OnlyGnuPg,
        pgp::Refused::Unsupported => Closed::Unsupported,
        _ => Closed::Damaged,
    }
}

fn closed(why: &Error, own: Own) -> Closed {
    match why {
        Error::Unavailable(_) => Closed::Unavailable,
        Error::TooLarge => Closed::TooLarge,
        Error::Cannot(Why::Key) => Closed::WrongPassphrase(own),
        _ => Closed::Damaged,
    }
}

fn unchecked(why: &Error) -> Unchecked {
    match why {
        Error::Unavailable(_) => Unchecked::Unavailable,
        Error::TooLarge | Error::Cannot(Why::TooLarge) => Unchecked::TooLarge,
        _ => Unchecked::Damaged,
    }
}
