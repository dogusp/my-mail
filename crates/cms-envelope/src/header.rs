//! What goes to the two processes, and how they write it as CMS for their library.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Refused;
use crate::algorithm::{Agreement, Cipher, EC_KEY, KeyLength, Padding, name};
use crate::der::{
    self, BITS, OCTETS, OID, Reader, SEQUENCE, SET, context, is_strict, plain_context,
};
use crate::envelope::{AUTHENTICATED, DATA, ENVELOPED};

/// The longest key encrypted with RSA: one of 8192 bits.
const RSA_KEY: usize = 1024;
/// The longest wrapped key.
const WRAPPED: usize = 40;
/// The longest point: two numbers of 521 bits and one byte.
const POINT: usize = 133;
/// The longest value both sides mix into a key.
const SHARED: usize = 256;
/// The longest list of attributes that is sealed with the content.
const ATTRIBUTES: usize = 4096;
/// The name of the one entry in what is written here. It names nobody.
const ONCE: &[u8] = b"once";

/// The one entry of a message that the private key is used for, and what is needed to use it. Nothing else of the
/// message is in it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyHeader {
    /// How long the key in it is. A key of another length is not this message's.
    pub length: KeyLength,
    /// How it is encrypted.
    pub way: Way,
}

/// How a message's key is encrypted for one reader.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Way {
    /// With his RSA key.
    Rsa {
        /// How it was made as long as the RSA key.
        padding: Padding,
        /// The encrypted key.
        key: Vec<u8>,
    },
    /// With a key that comes from his key on a curve and one made for this message.
    Curve {
        /// How.
        agreement: Agreement,
        /// The public key made for this message, a point on the curve of his key.
        point: Vec<u8>,
        /// Something both sides mix in.
        shared: Option<Vec<u8>>,
        /// The wrapped key.
        key: Vec<u8>,
    },
}

impl fmt::Debug for KeyHeader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let way = match &self.way {
            Way::Rsa { .. } => "Rsa",
            Way::Curve { .. } => "Curve",
        };
        formatter
            .debug_struct("KeyHeader")
            .field("length", &self.length)
            .field("way", &way)
            .finish_non_exhaustive()
    }
}

impl KeyHeader {
    /// Whether everything has a size it can have.
    pub(crate) fn check(&self) -> Result<(), Refused> {
        let fits = match &self.way {
            // Shorter than 1024 bits is nobody's key any more.
            Way::Rsa { key, .. } => (128..=RSA_KEY).contains(&key.len()),
            Way::Curve {
                point, shared, key, ..
            } => {
                key.len() == self.length.bytes() + 8
                    && (33..=POINT).contains(&point.len())
                    && matches!(point.first(), Some(2..=4))
                    && shared.as_ref().is_none_or(|value| value.len() <= SHARED)
            }
        };
        if fits { Ok(()) } else { Err(Refused::TooLarge) }
    }

    /// The same as a CMS message with this one entry and an empty content.
    ///
    /// # Errors
    /// [`Refused::TooLarge`] for sizes that [`Envelope`](crate::Envelope) never gives.
    pub fn to_der(&self) -> Result<Vec<u8>, Refused> {
        self.check()?;
        let entry = match &self.way {
            Way::Rsa { .. } => self.way.write(2, &der::write(plain_context(0), &[ONCE])),
            Way::Curve { .. } => {
                let name = der::write(context(0), &[&der::write(OCTETS, &[ONCE])]);
                self.way.write(3, &name)
            }
        };
        let cipher = self.length.any_cipher();
        let content = der::write(
            SEQUENCE,
            &[
                &name(DATA),
                &cipher.write(&vec![0; cipher.start_length()], 0),
                &der::write(plain_context(0), &[]),
            ],
        );
        Ok(message(ENVELOPED, 2, &entry, &[&content]))
    }
}

impl Way {
    /// The entry of a message, for whoever has this name in it.
    pub(crate) fn write(&self, version: u8, reader: &[u8]) -> Vec<u8> {
        match self {
            Self::Rsa { padding, key } => der::write(
                SEQUENCE,
                &[
                    &der::number(version),
                    reader,
                    &padding.write(),
                    &der::write(OCTETS, &[key]),
                ],
            ),
            Self::Curve {
                agreement,
                point,
                shared,
                key,
            } => {
                let algorithm = der::write(SEQUENCE, &[&name(EC_KEY)]);
                let point = der::write(BITS, &[&[0], point]);
                let from = der::write(context(1), &[&algorithm, &point]);
                let shared = shared.as_ref().map_or_else(Vec::new, |value| {
                    der::write(context(1), &[&der::write(OCTETS, &[value])])
                });
                let entry = der::write(SEQUENCE, &[reader, &der::write(OCTETS, &[key])]);
                der::write(
                    context(1),
                    &[
                        &der::number(version),
                        &der::write(context(0), &[&from]),
                        &shared,
                        &agreement.write(),
                        &der::write(SEQUENCE, &[&entry]),
                    ],
                )
            }
        }
    }
}

/// What the process that opens the content needs besides the content and the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentHeader {
    /// How it is encrypted.
    pub cipher: Cipher,
    /// What is random at the beginning.
    pub start: Vec<u8>,
    /// What shows that nothing was altered, if the cipher has such a thing.
    pub seal: Option<Seal>,
}

/// The seal of a message in GCM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seal {
    /// The seal itself.
    pub bytes: Vec<u8>,
    /// What is sealed besides the content and stands outside of it: attributes, one after the other, as DER.
    pub attributes: Option<Vec<u8>>,
}

impl ContentHeader {
    pub(crate) fn check(&self) -> Result<(), Refused> {
        if self.start.len() != self.cipher.start_length()
            || self.seal.is_some() != self.cipher.is_authenticated()
        {
            return Err(Refused::Unsupported);
        }
        let Some(seal) = &self.seal else {
            return Ok(());
        };
        if !(12..=16).contains(&seal.bytes.len()) {
            return Err(Refused::Unsupported);
        }
        if let Some(attributes) = &seal.attributes {
            if attributes.len() > ATTRIBUTES {
                return Err(Refused::TooLarge);
            }
            // The library writes them again to compute with them; only what is written strictly comes out the same.
            if attributes.is_empty() || !is_strict(&der::write(context(1), &[attributes]), 9) {
                return Err(Refused::Damaged);
            }
        }
        Ok(())
    }

    /// The same as a CMS message without its content, whose one entry is the message's key wrapped with AES and a
    /// key of 32 bytes.
    ///
    /// # Errors
    /// Any [`Refused`] for values that [`Envelope`](crate::Envelope) never gives.
    pub fn to_der(&self, wrapped: &[u8]) -> Result<Vec<u8>, Refused> {
        self.check()?;
        if wrapped.len() != self.cipher.key_length().bytes() + 8 {
            return Err(Refused::TooLarge);
        }
        let entry = der::write(
            context(2),
            &[
                &der::number(4),
                &der::write(SEQUENCE, &[&der::write(OCTETS, &[ONCE])]),
                &KeyLength::Bytes32.wrap(),
                &der::write(OCTETS, &[wrapped]),
            ],
        );
        let length = self.seal.as_ref().map_or(0, |seal| seal.bytes.len());
        let content = der::write(
            SEQUENCE,
            &[&name(DATA), &self.cipher.write(&self.start, length)],
        );
        let Some(seal) = &self.seal else {
            return Ok(message(ENVELOPED, 2, &entry, &[&content]));
        };
        let attributes = seal
            .attributes
            .as_ref()
            .map_or_else(Vec::new, |list| der::write(context(1), &[list]));
        let bytes = der::write(OCTETS, &[&seal.bytes]);
        Ok(message(
            AUTHENTICATED,
            0,
            &entry,
            &[&content, &attributes, &bytes],
        ))
    }
}

/// A CMS message with these entries.
pub(crate) fn message(kind: &[u8], version: u8, entry: &[u8], rest: &[&[u8]]) -> Vec<u8> {
    let version = der::number(version);
    let entries = der::write(SET, &[entry]);
    let parts: Vec<&[u8]> = [&version[..], &entries]
        .into_iter()
        .chain(rest.iter().copied())
        .collect();
    let inner = der::write(SEQUENCE, &parts);
    der::write(SEQUENCE, &[&name(kind), &der::write(context(0), &[&inner])])
}

/// The wrapped key in a message that the library has just written with an entry for a shared key. Our own writing,
/// read back because the library has no other way to give it.
#[must_use]
pub fn wrapped_key(message: &[u8]) -> Option<&[u8]> {
    let mut outer = Reader::new(message).expect(SEQUENCE).ok()?.inside();
    outer.expect(OID).ok()?;
    let inner = outer
        .expect(context(0))
        .ok()?
        .inside()
        .expect(SEQUENCE)
        .ok()?;
    let mut inner = inner.inside();
    inner.expect(der::INTEGER).ok()?;
    let mut entries = inner.expect(SET).ok()?.inside();
    while let Some(entry) = entries.next().ok()? {
        if !entry.is(context(2)) {
            continue;
        }
        let mut parts = entry.inside();
        let mut last = None;
        while let Some(part) = parts.next().ok()? {
            last = Some(part);
        }
        return last
            .filter(|key| key.is(OCTETS) && key.body.len() <= WRAPPED)
            .map(|key| key.body);
    }
    None
}
