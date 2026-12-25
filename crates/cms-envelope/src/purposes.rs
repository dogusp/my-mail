//! What a certificate says its key is for (RFC 8550, section 4.4).

use crate::Refused;
use crate::der::{BITS, BOOLEAN, OCTETS, OID, Reader, SEQUENCE};
use crate::owner::extensions;

const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const EXTENDED_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
const ANY: &[u8] = &[0x55, 0x1d, 0x25, 0x00];
const MAIL: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04];

const SIGNS: u8 = 0x80 | 0x40;
const WRAPS_KEYS: u8 = 0x20;
const AGREES_ON_KEYS: u8 = 0x08;
const SIGNS_CERTIFICATES: u8 = 0x04;

/// What the key of a certificate may be used for. Where a certificate says nothing, everything is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Purposes {
    /// The first byte of its key usage.
    bits: u8,
    mail: bool,
    /// Whether it says that it is one of those that make certificates.
    makes_others: bool,
}

impl Purposes {
    /// Whether it is for mail at all, and not only for a web server for example.
    #[must_use]
    pub fn for_mail(self) -> bool {
        self.mail
    }

    /// Whether its key signs content. One that signs only certificates does not.
    #[must_use]
    pub fn signs(self) -> bool {
        self.bits & SIGNS != 0
    }

    /// Whether a message's key may be encrypted for it, if it is an RSA key.
    #[must_use]
    pub fn wraps_keys(self) -> bool {
        self.bits & WRAPS_KEYS != 0
    }

    /// The same if it is a key on a curve.
    #[must_use]
    pub fn agrees_on_keys(self) -> bool {
        self.bits & AGREES_ON_KEYS != 0
    }

    /// Whether its owner may make certificates for others (RFC 5280, sections 4.2.1.3 and 4.2.1.9). **Here saying nothing means no:**
    /// a person's own certificate says nothing, and so do the very old ones that nobody should trust any more.
    #[must_use]
    pub fn vouches_for_others(self) -> bool {
        self.makes_others && self.bits & SIGNS_CERTIFICATES != 0
    }

    /// Reads them from a certificate (DER).
    ///
    /// # Errors
    /// [`Refused::Damaged`] if this is no certificate, or says it in a way nobody can read.
    pub fn of_certificate(certificate: &[u8]) -> Result<Self, Refused> {
        let mut found = Self {
            bits: 0xff,
            mail: true,
            makes_others: false,
        };
        for (name, value) in extensions(certificate)? {
            let mut value = Reader::new(value);
            match name {
                KEY_USAGE => {
                    // How many bits of the last byte do not count, and the bits.
                    let bits = value.expect(BITS)?.body;
                    found.bits &= bits.get(1).copied().unwrap_or(0);
                }
                EXTENDED_USAGE => {
                    let mut uses = value.expect(SEQUENCE)?.inside();
                    let mut mail = false;
                    while let Some(one) = uses.next()? {
                        mail |= one.is(OID) && [ANY, MAIL].contains(&one.body);
                    }
                    found.mail &= mail;
                }
                CONSTRAINTS => {
                    let mut parts = value.expect(SEQUENCE)?.inside();
                    let says = parts.maybe(BOOLEAN)?;
                    found.makes_others = match says.map(|says| says.body) {
                        None | Some([0]) => false,
                        Some([_]) => true,
                        Some(_) => return Err(Refused::Damaged),
                    };
                }
                _ => continue,
            }
            value.end()?;
        }
        Ok(found)
    }
}

/// The value inside of an extension, without the mark that it is critical.
pub(crate) fn value(mut parts: Reader<'_>) -> Result<&[u8], Refused> {
    while let Some(part) = parts.next()? {
        if part.is(OCTETS) {
            parts.end()?;
            return Ok(part.body);
        }
    }
    Err(Refused::Damaged)
}
