//! Reading an encrypted message.

use std::fmt;

use crate::Refused;
use crate::algorithm::{Agreement, Cipher, EC_KEY, Padding, name};
use crate::der::{
    self, BITS, CONSTRUCTED, Element, INTEGER, OCTETS, OID, Reader, SEQUENCE, SET, context,
    plain_context,
};
use crate::header::{ContentHeader, KeyHeader, Seal, Way, message};
use crate::owner::Owner;

pub(crate) const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x01];
pub(crate) const ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x03];
pub(crate) const AUTHENTICATED: &[u8] = &[
    0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x01, 0x17,
];

/// The most readers of one message.
const READERS: usize = 1000;
/// The most pieces of a content. Programs write a thousand bytes and more into each, so the largest message has a fifth of this.
/// Without a limit, millions of empty ones would keep the reader busy for nothing.
const PIECES: usize = 1_000_000;

/// An encrypted message that was read and not opened.
pub struct Envelope<'a> {
    entries: Element<'a>,
    header: ContentHeader,
    content: Pieces<'a>,
}

impl fmt::Debug for Envelope<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Envelope")
            .field("cipher", &self.header.cipher)
            .finish_non_exhaustive()
    }
}

impl<'a> Envelope<'a> {
    /// Reads a message as it stands in the mail after base64 is taken off (BER or DER).
    ///
    /// It goes over the message several times and does nothing else: for a large one that is work for a thread that
    /// may block.
    ///
    /// # Errors
    /// Any [`Refused`].
    pub fn read(message: &'a [u8]) -> Result<Self, Refused> {
        let mut reader = Reader::new(message);
        let mut outer = reader.expect(SEQUENCE)?.inside();
        // Some programs end a message with a line break; what follows is not looked at.
        let kind = outer.expect(OID)?.body;
        let authenticated = match kind {
            ENVELOPED => false,
            AUTHENTICATED => true,
            _ => return Err(Refused::NotEncrypted),
        };
        let mut inner = outer.expect(context(0))?.inside();
        outer.end()?;
        let mut fields = inner.expect(SEQUENCE)?.inside();
        inner.end()?;

        fields.expect(INTEGER)?;
        // Certificates of the sender, which nobody writes and nothing here needs.
        fields.maybe(context(0))?;
        let entries = fields.expect(SET)?;
        let mut count = 0;
        let mut list = entries.inside();
        while list.next()?.is_some() {
            count += 1;
            if count > READERS {
                return Err(Refused::TooLarge);
            }
        }

        let mut encrypted = fields.expect(SEQUENCE)?.inside();
        if encrypted.expect(OID)?.body != DATA {
            return Err(Refused::Unsupported);
        }
        let (cipher, start, length) = Cipher::read(encrypted.expect(SEQUENCE)?)?;
        let content = match encrypted.next()? {
            Some(content) => Pieces::of(content, plain_context(0))?,
            // It is somewhere else, and in mail there is nowhere else.
            None => return Err(Refused::Damaged),
        };
        encrypted.end()?;

        let seal = if authenticated {
            let attributes = fields.maybe(context(1))?.map(|list| list.body.to_vec());
            let bytes = fields.expect(OCTETS)?.body.to_vec();
            if bytes.len() != length {
                return Err(Refused::Damaged);
            }
            fields.maybe(context(2))?;
            Some(Seal { bytes, attributes })
        } else {
            fields.maybe(context(1))?;
            None
        };
        fields.end()?;
        let header = ContentHeader {
            cipher,
            start,
            seal,
        };
        header.check()?;
        Ok(Self {
            entries,
            header,
            content,
        })
    }

    /// The one entry for this certificate, or `None` if the message is not for it. Of several the first: the
    /// private key is used once for each message.
    ///
    /// # Errors
    /// Any [`Refused`], if there is one and it is not as mail has it.
    pub fn for_owner(&self, owner: &Owner) -> Result<Option<KeyHeader>, Refused> {
        let mut list = self.entries.inside();
        while let Some(entry) = list.next()? {
            let way = match entry.tag {
                SEQUENCE => rsa(entry, owner)?,
                tag if tag == context(1) => curve(entry, owner)?,
                // A password, a shared key, or something newer than this crate.
                _ => None,
            };
            if let Some(way) = way {
                let header = KeyHeader {
                    length: self.header.cipher.key_length(),
                    way,
                };
                header.check()?;
                return Ok(Some(header));
            }
        }
        Ok(None)
    }

    /// The message written anew, for exactly these readers. This is for one that **another program made for us**: only
    /// what was read here gets into it, so nothing can stand beside what is encrypted.
    ///
    /// # Errors
    /// [`Refused::OtherReaders`] if it is for somebody else too, or not for one of them; [`Refused::Unsupported`] for
    /// another cipher or a content of another length than `length` bytes would get, and for anything a sender could add
    /// and we did not ask for; any other [`Refused`] for what cannot be read.
    pub fn for_readers(
        &self,
        readers: &[Owner],
        cipher: Cipher,
        length: usize,
    ) -> Result<Vec<u8>, Refused> {
        let mut entries: Vec<Option<Vec<u8>>> = vec![None; readers.len()];
        let mut has_curve = false;
        let mut list = self.entries.inside();
        while let Some(entry) = list.next()? {
            let mut found = None;
            for (at, owner) in readers.iter().enumerate() {
                let way = match entry.tag {
                    SEQUENCE => rsa(entry, owner)?,
                    tag if tag == context(1) => curve(entry, owner)?,
                    _ => None,
                };
                if let Some(way) = way {
                    found = Some((at, way));
                    // One who is named twice has two entries.
                    if entries[at].is_none() {
                        break;
                    }
                }
            }
            let (at, way) = found.ok_or(Refused::OtherReaders)?;
            has_curve |= matches!(way, Way::Curve { .. });
            if matches!(
                way,
                Way::Curve {
                    shared: Some(_),
                    ..
                }
            ) {
                return Err(Refused::Unsupported);
            }
            let header = KeyHeader {
                length: self.header.cipher.key_length(),
                way,
            };
            header.check()?;
            let version = if entry.tag == SEQUENCE { 0 } else { 3 };
            entries[at] = Some(header.way.write(version, &readers[at].name()));
        }
        let entries: Option<Vec<_>> = entries.into_iter().collect();
        let mut entries = entries.ok_or(Refused::OtherReaders)?;
        // In a set, DER has an order.
        entries.sort_unstable();
        entries.dedup();

        let content = self.content().joined();
        let seal = self.header.seal.as_ref();
        let expected = if cipher.is_authenticated() {
            length
        } else {
            // It is filled up to whole blocks, with one byte at least.
            let block = cipher.start_length();
            (length / block + 1) * block
        };
        if self.header.cipher != cipher
            || content.len() != expected
            || seal.is_some_and(|seal| seal.attributes.is_some() || seal.bytes.len() != 16)
        {
            return Err(Refused::Unsupported);
        }
        let content = der::write(
            SEQUENCE,
            &[
                &name(DATA),
                &cipher.write(&self.header.start, seal.map_or(0, |seal| seal.bytes.len())),
                &der::write(plain_context(0), &[&content]),
            ],
        );
        let entries = entries.concat();
        Ok(if let Some(seal) = seal {
            let bytes = der::write(OCTETS, &[&seal.bytes]);
            message(AUTHENTICATED, 0, &entries, &[&content, &bytes])
        } else {
            let version = if has_curve { 2 } else { 0 };
            message(ENVELOPED, version, &entries, &[&content])
        })
    }

    /// What the content is opened with besides its key.
    #[must_use]
    pub fn content_header(&self) -> &ContentHeader {
        &self.header
    }

    /// The encrypted content, piece by piece as the message has it, without a copy.
    #[must_use]
    pub fn content(&self) -> Pieces<'a> {
        self.content.clone()
    }
}

/// Whether this is the certificate's name: its issuer and number, or in this tag the name of its key.
fn names(reader: Element<'_>, tag: u8, owner: &Owner) -> Result<bool, Refused> {
    if reader.is(SEQUENCE) {
        let mut parts = reader.inside();
        let issuer = parts.expect(SEQUENCE)?;
        let serial = parts.expect(INTEGER)?;
        return Ok(issuer.whole == owner.issuer && serial.body == owner.serial);
    }
    if !reader.is(tag) {
        return Err(Refused::Damaged);
    }
    let key_id = if tag == plain_context(0) {
        reader.body
    } else {
        reader.inside().expect(OCTETS)?.body
    };
    Ok(owner.key_id.as_deref() == Some(key_id))
}

fn rsa(entry: Element<'_>, owner: &Owner) -> Result<Option<Way>, Refused> {
    let mut fields = entry.inside();
    fields.expect(INTEGER)?;
    let reader = fields.next()?.ok_or(Refused::Damaged)?;
    if !names(reader, plain_context(0), owner)? {
        return Ok(None);
    }
    let padding = Padding::read(fields.expect(SEQUENCE)?)?;
    let key = fields.expect(OCTETS)?.body.to_vec();
    fields.end()?;
    Ok(Some(Way::Rsa { padding, key }))
}

fn curve(entry: Element<'_>, owner: &Owner) -> Result<Option<Way>, Refused> {
    let mut fields = entry.inside();
    fields.expect(INTEGER)?;
    let from = fields.expect(context(0))?;
    let shared = fields.maybe(context(1))?;
    let agreement = fields.expect(SEQUENCE)?;
    let mut readers = fields.expect(SEQUENCE)?.inside();
    fields.end()?;
    let mut count = 0;
    let key = loop {
        let Some(reader) = readers.next()? else {
            return Ok(None);
        };
        count += 1;
        if count > READERS {
            return Err(Refused::TooLarge);
        }
        let mut parts = reader.inside();
        let name = parts.next()?.ok_or(Refused::Damaged)?;
        if names(name, context(0), owner)? {
            break parts.expect(OCTETS)?.body.to_vec();
        }
    };

    // The key made for this message. A sender's own key, named by its certificate, is not what mail uses.
    let mut from = from.inside();
    let public = from.maybe(context(1))?.ok_or(Refused::Unsupported)?;
    from.end()?;
    let mut public = public.inside();
    let kind = public.expect(SEQUENCE)?.inside().expect(OID)?;
    if kind.body != EC_KEY {
        return Err(Refused::Unsupported);
    }
    let bits = public.expect(BITS)?;
    public.end()?;
    let [0, point @ ..] = bits.body else {
        return Err(Refused::Damaged);
    };
    let shared = shared
        .map(|shared| Ok::<_, Refused>(shared.inside().expect(OCTETS)?.body.to_vec()))
        .transpose()?;
    Ok(Some(Way::Curve {
        agreement: Agreement::read(agreement)?,
        point: point.to_vec(),
        shared,
        key,
    }))
}

/// The pieces of a message's content.
#[derive(Clone)]
pub struct Pieces<'a> {
    rest: Reader<'a>,
    /// The content if it is in one piece.
    whole: Option<&'a [u8]>,
}

impl fmt::Debug for Pieces<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Pieces").finish_non_exhaustive()
    }
}

impl<'a> Pieces<'a> {
    /// Of a value that is in one piece with this tag, and in several with the same as a constructed one.
    pub(crate) fn of(content: Element<'a>, tag: u8) -> Result<Self, Refused> {
        if content.is(tag) {
            return Ok(Self {
                rest: Reader::new(&[]),
                whole: Some(content.body),
            });
        }
        if !content.is(tag | CONSTRUCTED) {
            return Err(Refused::Damaged);
        }
        // Pieces in pieces are allowed by the letter; no program writes them.
        let pieces = content.inside();
        let (mut all, mut count) = (pieces, 0);
        while let Some(piece) = all.next()? {
            if !piece.is(OCTETS) {
                return Err(Refused::Damaged);
            }
            count += 1;
            if count > PIECES {
                return Err(Refused::TooLarge);
            }
        }
        Ok(Self {
            rest: pieces,
            whole: None,
        })
    }

    /// The whole content, copied once. No list of the pieces is made, which could be far larger than they are.
    #[must_use]
    pub fn joined(self) -> Vec<u8> {
        let length = self.clone().map(<[u8]>::len).sum();
        let mut all = Vec::with_capacity(length);
        for piece in self {
            all.extend_from_slice(piece);
        }
        all
    }
}

impl<'a> Iterator for Pieces<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        self.whole
            .take()
            // Every piece was read once before, in `of`.
            .or_else(|| Some(self.rest.next().ok()??.body))
    }
}
