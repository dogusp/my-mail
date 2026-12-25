//! A signed or encrypted message: what it says about itself inside, and what stands outside (RFC 9788).
//!
//! Everything a message says about itself goes inside, where nobody can change it. Outside stands what servers need. For
//! an encrypted message the inside also says what stood outside (`HP-Outer`), so its reader knows what was hidden and an
//! answer does not give it away.
//!
//! **Who is in Bcc** is said to nobody but himself and to the sender's own draft. In a message that is only signed the
//! inside is readable, so it never names him.
//!
//! What this departs from: the RFC would hide the subject of every encrypted message. With S/MIME it stays readable, as
//! programs that do not know the RFC would show `[...]` everywhere, and the user is told so ([`SubjectOutside`]). And the
//! hidden subject is not repeated in the text for programs that cannot show it from the inside.

use std::fmt;
use std::io::Write;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_compose::Recipient;
use my_mail_model::address_key;

use super::field::{self, Word};
use super::{Field, Named, Outgoing, Protected, WriteError, output, write_fields};

/// The number of the boundary around the protected body. The body's own multiparts have the ones before.
const AROUND: usize = 3;
/// That of a signed body inside of an encrypted one.
const AROUND_SIGNED: usize = 4;
/// How much of a draft's note is in one line.
const NOTE_LINE: usize = 60;
/// The subject in place of a hidden one (`hcp_baseline`).
const HIDDEN: &str = "[...]";

/// How a message is protected, and what of it stands outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cover {
    /// Signed only. Everybody can read it, and the outside says the same as the inside.
    Signed {
        /// Names the Bcc recipients outside, for a provider that takes the recipients from the header and removes this one
        /// itself. Inside they are never named.
        with_bcc: bool,
    },
    /// Encrypted.
    Encrypted {
        /// What is said of the subject.
        subject: SubjectOutside,
        /// Whom this one is for.
        readers: Readers,
    },
}

/// What stands outside of an encrypted message as its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubjectOutside {
    /// The subject itself. Every server on the way can read it.
    Readable,
    /// `[...]`.
    Hidden,
}

/// Whom an encrypted message is for, and so who is named in it. One message with people in Bcc becomes several, each with a
/// [`Seed`](super::Seed) of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readers {
    /// Everybody in To and Cc, who are named outside and inside. Nothing in it says that there is a Bcc. Also the one for a
    /// single person in Bcc, where the envelope alone says who gets it.
    ToAndCc,
    /// One person in Bcc, for a provider that takes the recipients from the header: outside **only he** is named, or it would
    /// go to everybody once more. To and Cc stand inside, and nobody else in Bcc anywhere.
    OneOfBcc(Recipient),
    /// The sender himself: a draft. Bcc stands only inside.
    OwnDraft {
        /// The header by which it is found again on the server.
        mark: Option<[u8; 16]>,
        /// What the draft itself can't say to whoever writes on. It stands only inside, as base64.
        note: Option<Vec<u8>>,
    },
}

/// The value of an `Autocrypt` header: the sender's own public key, for whoever wants to answer encrypted.
#[derive(Clone, PartialEq, Eq)]
pub struct Autocrypt {
    address: String,
    words: Vec<Word>,
}

impl fmt::Debug for Autocrypt {
    /// Without the address and the key.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Autocrypt(..)")
    }
}

impl Autocrypt {
    /// More than any header with a key that others still read: they stop at 10 KB.
    const MAX: usize = 16 * 1024;

    /// `value` is folded at its spaces. `None` unless it begins with `addr=`, is printable ASCII, and has a space in every
    /// line's length: nothing in it can end the header.
    #[must_use]
    pub fn new(value: &str) -> Option<Self> {
        let is_line = |word: &&str| {
            word.len() < super::encode::MAX_LINE / 2 && word.bytes().all(|b| b.is_ascii_graphic())
        };
        let words: Vec<_> = value.split(' ').filter(|word| !word.is_empty()).collect();
        let (address, _) = value.strip_prefix("addr=")?.split_once(';')?;
        (value.len() <= Self::MAX && words.iter().all(is_line)).then(|| Self {
            address: address.trim().to_owned(),
            words: words.into_iter().map(Word::plain).collect(),
        })
    }
}

/// What a signed or encrypted message needs besides its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverOptions {
    /// How it is protected.
    pub cover: Cover,
    /// As [`WriteOptions::is_international`](super::WriteOptions::is_international).
    pub is_international: bool,
    /// The sender's own key. It has to be for the address in From.
    pub autocrypt: Option<Autocrypt>,
}

/// A message on its way to be signed or encrypted. Its inside and its outside are made together, so that what the one says
/// of the other is true, and a body that is protected in another way than was asked for is refused.
///
/// In this order: [`write_payload`](Self::write_payload) gives what is signed or encrypted; for S/MIME that is both signed
/// and encrypted, [`write_signed`](Self::write_signed) gives the signed one as what is encrypted; [`write`](Self::write)
/// gives the message.
pub struct Covered<'m> {
    message: &'m Outgoing,
    is_encrypted: bool,
    inside: String,
    outside: String,
}

impl fmt::Debug for Covered<'_> {
    /// Without what it says.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Covered")
            .field("is_encrypted", &self.is_encrypted)
            .finish_non_exhaustive()
    }
}

impl Outgoing {
    /// Makes the inside and the outside of the message for one way of protecting it.
    ///
    /// # Errors
    /// When an address cannot be written, when the one person in Bcc is not in the message's Bcc, or when the key is for
    /// another address.
    pub fn covered(&self, options: &CoverOptions) -> Result<Covered<'_>, WriteError> {
        let everybody = Named {
            to: &self.to,
            cc: &self.cc,
            bcc: None,
        };
        let (mut mark, mut note) = (None, None);
        let mut is_subject_hidden = false;
        let (inside, outside) = match &options.cover {
            Cover::Signed { with_bcc } => {
                let bcc = with_bcc.then_some(&self.bcc[..]);
                (everybody, Named { bcc, ..everybody })
            }
            Cover::Encrypted { subject, readers } => {
                is_subject_hidden = *subject == SubjectOutside::Hidden;
                match readers {
                    Readers::ToAndCc => (everybody, everybody),
                    Readers::OneOfBcc(one) => {
                        let is_it = |other: &Recipient| other.address() == one.address();
                        if !self.bcc.iter().any(is_it) {
                            return Err(WriteError::NotInBcc);
                        }
                        let bcc = Some(std::slice::from_ref(one));
                        let alone = Named {
                            to: &[],
                            cc: &[],
                            bcc,
                        };
                        (Named { bcc, ..everybody }, alone)
                    }
                    Readers::OwnDraft {
                        mark: own,
                        note: its,
                    } => {
                        mark = own.as_ref();
                        note = its.as_deref();
                        let with = |bcc| Named {
                            bcc: Some(bcc),
                            ..everybody
                        };
                        (with(&self.bcc[..]), with(&[]))
                    }
                }
            }
        };
        let autocrypt = self.own_key(options.autocrypt.as_ref())?;
        let fields = |named, subject| {
            let mut all = self.fields(named, subject, options.is_international, mark)?;
            all.extend(autocrypt.clone());
            Ok::<_, WriteError>(all)
        };
        let subject = self.subject.as_str();
        let outside = fields(outside, if is_subject_hidden { HIDDEN } else { subject })?;
        let mut inside = fields(inside, subject)?;
        let is_encrypted = matches!(options.cover, Cover::Encrypted { .. });
        if let Some(note) = note.filter(|_| is_encrypted) {
            let note = STANDARD.encode(note);
            // Folded at its spaces. Whoever reads it leaves them out.
            let lines = note.as_bytes().chunks(NOTE_LINE);
            inside.push(Field {
                name: "X-My-Mail-Note",
                words: lines
                    .map(|line| Word::plain(&String::from_utf8_lossy(line)))
                    .collect(),
            });
        }
        if is_encrypted {
            inside.extend(outside.iter().map(|one| Field {
                name: "HP-Outer",
                words: field::outer(one.name, &one.words),
            }));
        }
        Ok(Covered {
            message: self,
            is_encrypted,
            inside: write_fields(&inside),
            outside: write_fields(&outside),
        })
    }

    /// The header with the sender's own key, if it is his.
    fn own_key(&self, key: Option<&Autocrypt>) -> Result<Option<Field>, WriteError> {
        let Some(key) = key else {
            return Ok(None);
        };
        if address_key(&key.address) != address_key(self.from.address().as_str()) {
            return Err(WriteError::KeyOfAnother);
        }
        Ok(Some(Field {
            name: "Autocrypt",
            words: key.words.clone(),
        }))
    }
}

impl Covered<'_> {
    /// Writes what is signed or encrypted: the message with everything it says about itself.
    ///
    /// # Errors
    /// When a file cannot be read or has changed, or writing fails.
    pub fn write_payload(&self, out: &mut dyn Write) -> Result<(), WriteError> {
        let meant = if self.is_encrypted { "cipher" } else { "clear" };
        out.write_all(self.inside.as_bytes()).map_err(output)?;
        let body = self.message.entity();
        body.meant_as(meant, &self.message.seed).write(out, true)
    }

    /// Writes the payload signed with S/MIME, as what is encrypted next.
    ///
    /// # Errors
    /// [`WriteError::OtherProtection`] when the message is not to be encrypted, or `signed` is anything else; and when
    /// something cannot be read or written.
    pub fn write_signed(&self, signed: &Protected, out: &mut dyn Write) -> Result<(), WriteError> {
        if !self.is_encrypted || !matches!(signed, Protected::SmimeSigned { .. }) {
            return Err(WriteError::OtherProtection);
        }
        signed.write(&self.message.seed.boundary(AROUND_SIGNED), out)
    }

    /// Writes the message around its protected body.
    ///
    /// # Errors
    /// [`WriteError::OtherProtection`] when the body is not protected as the message was to be: **what should be encrypted
    /// is never written signed only**. [`WriteError::NotEncrypted`] when it is only called encrypted: text that everybody can
    /// read, a signed message, or a file that was damaged. Then nothing was written. Also when something cannot be read or
    /// written, and when what should be a signature of `OpenPGP` is not.
    pub fn write(&self, body: &Protected, out: &mut dyn Write) -> Result<(), WriteError> {
        if self.is_encrypted != body.is_encrypted() {
            return Err(WriteError::OtherProtection);
        }
        body.check()?;
        out.write_all(self.outside.as_bytes()).map_err(output)?;
        body.write(&self.message.seed.boundary(AROUND), out)
    }
}
