//! The algorithms my-mail reads, and their names in ASN.1. What is not here is refused.

use serde::{Deserialize, Serialize};

use crate::Refused;
use crate::der::{self, Element, INTEGER, NULL, OCTETS, OID, Reader, SEQUENCE, context};

const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
pub(crate) const OAEP: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x07];
const MGF1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x08];
const LABEL: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x09];
pub(crate) const EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];

const fn aes(last: u8) -> [u8; 9] {
    [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, last]
}

const HASHES: [(Hash, &[u8]); 4] = [
    (Hash::Sha1, &[0x2b, 0x0e, 0x03, 0x02, 0x1a]),
    (
        Hash::Sha256,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
    ),
    (
        Hash::Sha384,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
    ),
    (
        Hash::Sha512,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
    ),
];

/// Ephemeral-static Diffie-Hellman on a curve, with and without the cofactor; on the curves mail uses they are the
/// same (RFC 5753).
const AGREEMENTS: [(Hash, bool, &[u8]); 8] = [
    (
        Hash::Sha1,
        false,
        &[0x2b, 0x81, 0x05, 0x10, 0x86, 0x48, 0x3f, 0x00, 0x02],
    ),
    (
        Hash::Sha1,
        true,
        &[0x2b, 0x81, 0x05, 0x10, 0x86, 0x48, 0x3f, 0x00, 0x03],
    ),
    (Hash::Sha256, false, &[0x2b, 0x81, 0x04, 0x01, 0x0b, 0x01]),
    (Hash::Sha384, false, &[0x2b, 0x81, 0x04, 0x01, 0x0b, 0x02]),
    (Hash::Sha512, false, &[0x2b, 0x81, 0x04, 0x01, 0x0b, 0x03]),
    (Hash::Sha256, true, &[0x2b, 0x81, 0x04, 0x01, 0x0e, 0x01]),
    (Hash::Sha384, true, &[0x2b, 0x81, 0x04, 0x01, 0x0e, 0x02]),
    (Hash::Sha512, true, &[0x2b, 0x81, 0x04, 0x01, 0x0e, 0x03]),
];

const CIPHERS: [(Cipher, &[u8]); 7] = [
    (Cipher::Aes128Cbc, &aes(2)),
    (Cipher::Aes192Cbc, &aes(22)),
    (Cipher::Aes256Cbc, &aes(42)),
    (Cipher::Aes128Gcm, &aes(6)),
    (Cipher::Aes192Gcm, &aes(26)),
    (Cipher::Aes256Gcm, &aes(46)),
    (
        Cipher::TripleDesCbc,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07],
    ),
];

const WRAPS: [(KeyLength, &[u8]); 3] = [
    (KeyLength::Bytes16, &aes(5)),
    (KeyLength::Bytes24, &aes(25)),
    (KeyLength::Bytes32, &aes(45)),
];

/// A hash function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Hash {
    /// Only inside OAEP and the derivation of a key, where its weakness does not matter and Outlook uses it.
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

/// How the content is encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Cipher {
    Aes128Cbc,
    Aes192Cbc,
    Aes256Cbc,
    Aes128Gcm,
    Aes192Gcm,
    Aes256Gcm,
    /// Old, and read only.
    TripleDesCbc,
}

impl Cipher {
    /// The length of the message's key.
    #[must_use]
    pub fn key_length(self) -> KeyLength {
        match self {
            Self::Aes128Cbc | Self::Aes128Gcm => KeyLength::Bytes16,
            Self::Aes192Cbc | Self::Aes192Gcm | Self::TripleDesCbc => KeyLength::Bytes24,
            Self::Aes256Cbc | Self::Aes256Gcm => KeyLength::Bytes32,
        }
    }

    /// Whether an altered message is noticed. With CBC it is not.
    #[must_use]
    pub fn is_authenticated(self) -> bool {
        matches!(self, Self::Aes128Gcm | Self::Aes192Gcm | Self::Aes256Gcm)
    }

    /// The cipher of this name.
    pub(crate) fn named(name: &[u8]) -> Option<Self> {
        find(&CIPHERS, name).ok()
    }

    /// The length of what is random at the beginning.
    pub(crate) fn start_length(self) -> usize {
        match self {
            Self::TripleDesCbc => 8,
            cipher if cipher.is_authenticated() => 12,
            _ => 16,
        }
    }

    /// The cipher, its start, and with GCM the length of the seal.
    pub(crate) fn read(algorithm: Element<'_>) -> Result<(Self, Vec<u8>, usize), Refused> {
        let mut inside = algorithm.inside();
        let name = inside.expect(OID)?;
        let cipher = find(&CIPHERS, name.body)?;
        let mut seal = 0;
        let start = if cipher.is_authenticated() {
            let values = inside.expect(SEQUENCE)?;
            let mut values = values.inside();
            let start = values.expect(OCTETS)?;
            // 12 is meant where nothing stands (RFC 5084). Less than that nobody writes, and it is weaker.
            seal = match values.maybe(INTEGER)?.map(|length| length.body) {
                None => 12,
                Some([length @ 12..=16]) => usize::from(*length),
                Some(_) => return Err(Refused::Unsupported),
            };
            values.end()?;
            start
        } else {
            inside.expect(OCTETS)?
        };
        inside.end()?;
        // Another length was CVE-2025-15467.
        if start.body.len() != cipher.start_length() {
            return Err(Refused::Unsupported);
        }
        Ok((cipher, start.body.to_vec(), seal))
    }

    pub(crate) fn write(self, start: &[u8], seal: usize) -> Vec<u8> {
        let start = der::write(OCTETS, &[start]);
        let values = if self.is_authenticated() {
            // At most 16.
            let length = der::number(seal.to_le_bytes()[0]);
            der::write(SEQUENCE, &[&start, &length])
        } else {
            start
        };
        der::write(SEQUENCE, &[&name(name_of(&CIPHERS, self)), &values])
    }
}

/// The length of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum KeyLength {
    Bytes16,
    Bytes24,
    Bytes32,
}

impl KeyLength {
    /// In bytes.
    #[must_use]
    pub fn bytes(self) -> usize {
        match self {
            Self::Bytes16 => 16,
            Self::Bytes24 => 24,
            Self::Bytes32 => 32,
        }
    }

    /// AES key wrap with a key of this length.
    pub(crate) fn wrap(self) -> Vec<u8> {
        der::write(SEQUENCE, &[&name(name_of(&WRAPS, self))])
    }

    pub(crate) fn read_wrap(algorithm: Element<'_>) -> Result<Self, Refused> {
        let mut inside = algorithm.inside();
        let length = find(&WRAPS, inside.expect(OID)?.body)?;
        nothing(inside)?;
        Ok(length)
    }

    /// A cipher that takes a key of this length. Which one does not matter where only a key is unwrapped.
    pub(crate) fn any_cipher(self) -> Cipher {
        match self {
            Self::Bytes16 => Cipher::Aes128Cbc,
            Self::Bytes24 => Cipher::Aes192Cbc,
            Self::Bytes32 => Cipher::Aes256Cbc,
        }
    }
}

/// How the message's key is encrypted with RSA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Padding {
    /// PKCS #1 version 1.5, what nearly every program writes.
    Pkcs1,
    /// OAEP, with the hash of the label (which is always empty) and the one of the mask.
    #[allow(missing_docs)]
    Oaep { hash: Hash, mask: Hash },
}

impl Padding {
    pub(crate) fn read(algorithm: Element<'_>) -> Result<Self, Refused> {
        let mut inside = algorithm.inside();
        let name = inside.expect(OID)?;
        if name.body == RSA {
            nothing(inside)?;
            return Ok(Self::Pkcs1);
        }
        if name.body != OAEP {
            return Err(Refused::Unsupported);
        }
        let (mut hash, mut mask) = (Hash::Sha1, Hash::Sha1);
        if let Some(values) = inside.maybe(SEQUENCE)? {
            let mut values = values.inside();
            if let Some(value) = values.maybe(context(0))? {
                hash = Hash::read(only(value)?)?;
            }
            if let Some(value) = values.maybe(context(1))? {
                let mut value = only(value)?.inside();
                if value.expect(OID)?.body != MGF1 {
                    return Err(Refused::Unsupported);
                }
                mask = Hash::read(value.expect(SEQUENCE)?)?;
                value.end()?;
            }
            if let Some(value) = values.maybe(context(2))? {
                let mut value = only(value)?.inside();
                let empty = value.expect(OID)?.body == LABEL && value.expect(OCTETS)?.body == b"";
                if !empty {
                    return Err(Refused::Unsupported);
                }
                value.end()?;
            }
            values.end()?;
        } else {
            nothing(inside)?;
            return Ok(Self::Oaep { hash, mask });
        }
        inside.end()?;
        Ok(Self::Oaep { hash, mask })
    }

    pub(crate) fn write(self) -> Vec<u8> {
        match self {
            Self::Pkcs1 => der::write(SEQUENCE, &[&name(RSA), &der::write(NULL, &[])]),
            Self::Oaep { hash, mask } => {
                let mask = der::write(SEQUENCE, &[&name(MGF1), &mask.write()]);
                let values = der::write(
                    SEQUENCE,
                    &[
                        &der::write(context(0), &[&hash.write()]),
                        &der::write(context(1), &[&mask]),
                    ],
                );
                der::write(SEQUENCE, &[&name(OAEP), &values])
            }
        }
    }
}

impl Hash {
    fn read(algorithm: Element<'_>) -> Result<Self, Refused> {
        let mut inside = algorithm.inside();
        let hash = find(&HASHES, inside.expect(OID)?.body)?;
        nothing(inside)?;
        Ok(hash)
    }

    fn write(self) -> Vec<u8> {
        der::write(
            SEQUENCE,
            &[&name(name_of(&HASHES, self)), &der::write(NULL, &[])],
        )
    }
}

/// How two keys on a curve become the one that the message's key is wrapped with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Agreement {
    /// The hash of the derivation.
    pub hash: Hash,
    /// The name with "cofactor" in it. The result is the same on the curves mail uses.
    pub cofactor: bool,
    /// The length of the key in between.
    pub wrap: KeyLength,
}

impl Agreement {
    pub(crate) fn read(algorithm: Element<'_>) -> Result<Self, Refused> {
        let mut inside = algorithm.inside();
        let name = inside.expect(OID)?.body;
        let (hash, cofactor, _) = AGREEMENTS
            .into_iter()
            .find(|(.., one)| *one == name)
            .ok_or(Refused::Unsupported)?;
        let wrap = KeyLength::read_wrap(inside.expect(SEQUENCE)?)?;
        inside.end()?;
        Ok(Self {
            hash,
            cofactor,
            wrap,
        })
    }

    pub(crate) fn write(self) -> Vec<u8> {
        let known = AGREEMENTS
            .into_iter()
            .find(|(hash, cofactor, _)| (*hash, *cofactor) == (self.hash, self.cofactor));
        // Every pair is in the list; a test goes through them.
        let own = known.map_or(&[][..], |(.., one)| one);
        der::write(SEQUENCE, &[&name(own), &self.wrap.wrap()])
    }
}

/// The one value in another.
pub(crate) fn only(element: Element<'_>) -> Result<Element<'_>, Refused> {
    let mut inside = element.inside();
    let one = inside.expect(SEQUENCE)?;
    inside.end()?;
    Ok(one)
}

/// That no values follow. An empty one may.
fn nothing(mut rest: Reader<'_>) -> Result<(), Refused> {
    if rest.maybe(NULL)?.is_some_and(|null| !null.body.is_empty()) || !rest.is_empty() {
        return Err(Refused::Unsupported);
    }
    Ok(())
}

pub(crate) fn name(bytes: &[u8]) -> Vec<u8> {
    der::write(OID, &[bytes])
}

fn find<T: Copy>(list: &[(T, &[u8])], name: &[u8]) -> Result<T, Refused> {
    list.iter()
        .find(|(_, one)| *one == name)
        .map(|(value, _)| *value)
        .ok_or(Refused::Unsupported)
}

fn name_of<T: Copy + PartialEq>(list: &[(T, &'static [u8])], value: T) -> &'static [u8] {
    // Every value is in its list; a test goes through them.
    list.iter()
        .find(|(one, _)| *one == value)
        .map_or(&[], |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(bytes: &[u8]) -> Element<'_> {
        Reader::new(bytes).next().unwrap().unwrap()
    }

    const ALL: [Hash; 4] = [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512];

    #[test]
    fn every_cipher_comes_back_as_it_was() {
        for (cipher, _) in CIPHERS {
            let start = vec![3; cipher.start_length()];
            for seal in if cipher.is_authenticated() {
                12..=16
            } else {
                0..=0
            } {
                let written = cipher.write(&start, seal);
                let read = Cipher::read(element(&written)).unwrap();
                assert_eq!(read, (cipher, start.clone(), seal));
            }
        }
    }

    #[test]
    fn a_cipher_with_strange_values_is_refused() {
        for length in [0, 11, 13, 16, 100] {
            let written = Cipher::Aes256Gcm.write(&vec![0; length], 16);
            assert_eq!(Cipher::read(element(&written)), Err(Refused::Unsupported));
        }
        let short = Cipher::Aes256Cbc.write(&[0; 8], 0);
        assert_eq!(Cipher::read(element(&short)), Err(Refused::Unsupported));
        for seal in [0, 4, 11, 17, 200] {
            let written = Cipher::Aes128Gcm.write(&[0; 12], seal);
            assert_eq!(Cipher::read(element(&written)), Err(Refused::Unsupported));
        }
        // RC2, which old Outlooks could write.
        let rc2 = name(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x02]);
        let rc2 = der::write(SEQUENCE, &[&rc2, &der::write(OCTETS, &[&[0; 8]])]);
        assert_eq!(Cipher::read(element(&rc2)), Err(Refused::Unsupported));
    }

    #[test]
    fn a_seal_without_a_length_has_twelve_bytes() {
        let values = der::write(SEQUENCE, &[&der::write(OCTETS, &[&[1; 12]])]);
        let written = der::write(SEQUENCE, &[&name(&aes(46)), &values]);
        let read = Cipher::read(element(&written)).unwrap();
        assert_eq!(read, (Cipher::Aes256Gcm, vec![1; 12], 12));
    }

    #[test]
    fn every_way_to_encrypt_a_key_comes_back_as_it_was() {
        let mut all = vec![Padding::Pkcs1];
        for hash in ALL {
            all.extend(ALL.map(|mask| Padding::Oaep { hash, mask }));
        }
        for padding in all {
            assert_eq!(Padding::read(element(&padding.write())), Ok(padding));
        }
        for hash in ALL {
            for cofactor in [false, true] {
                for (wrap, _) in WRAPS {
                    let agreement = Agreement {
                        hash,
                        cofactor,
                        wrap,
                    };
                    assert_eq!(Agreement::read(element(&agreement.write())), Ok(agreement));
                }
            }
        }
    }

    #[test]
    fn oaep_without_values_means_sha1_and_a_label_is_refused() {
        let sha1 = Padding::Oaep {
            hash: Hash::Sha1,
            mask: Hash::Sha1,
        };
        let empty = der::write(SEQUENCE, &[]);
        for values in [&empty[..], b"", &[5, 0]] {
            let written = der::write(SEQUENCE, &[&name(OAEP), values]);
            assert_eq!(Padding::read(element(&written)), Ok(sha1));
        }
        for (label, expected) in [(&b""[..], Ok(sha1)), (b"x", Err(Refused::Unsupported))] {
            let label = der::write(SEQUENCE, &[&name(LABEL), &der::write(OCTETS, &[label])]);
            let values = der::write(SEQUENCE, &[&der::write(context(2), &[&label])]);
            let written = der::write(SEQUENCE, &[&name(OAEP), &values]);
            assert_eq!(Padding::read(element(&written)), expected);
        }
    }

    #[test]
    fn a_key_encrypted_in_another_way_is_refused() {
        // An RSA signature's name, and values where none belong.
        let sha256_rsa = name(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b]);
        let more = der::write(SEQUENCE, &[&name(RSA), &der::number(1)]);
        for wrong in [der::write(SEQUENCE, &[&sha256_rsa]), more] {
            assert_eq!(Padding::read(element(&wrong)), Err(Refused::Unsupported));
        }
        let wrap = KeyLength::Bytes16.wrap();
        let unknown = der::write(SEQUENCE, &[&name(EC_KEY), &wrap]);
        assert_eq!(
            Agreement::read(element(&unknown)),
            Err(Refused::Unsupported)
        );
    }
}
