//! What somebody can read, as he says in his signed mail (RFC 8551, 2.5.2).

use serde::{Deserialize, Serialize};

use crate::algorithm::{Cipher, OAEP};
use crate::der::{OID, Reader, SEQUENCE};

/// The most that is read of such a list.
const MOST: usize = 100;

/// What the program of a sender can decrypt. Only as true as the signature it stood under.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Capabilities {
    /// The ciphers my-mail knows too, the one he likes best first.
    pub ciphers: Vec<Cipher>,
    /// Whether he can read a key encrypted with OAEP.
    pub oaep: bool,
}

impl Capabilities {
    /// Reads the attribute's value. What my-mail does not know is left out, and what cannot be read says nothing.
    #[must_use]
    pub fn read(list: &[u8]) -> Self {
        let mut found = Self::default();
        let Ok(list) = Reader::new(list).expect(SEQUENCE) else {
            return found;
        };
        let mut list = list.inside();
        for _ in 0..MOST {
            let Ok(Some(one)) = list.next() else { break };
            let Ok(name) = one.inside().expect(OID) else {
                break;
            };
            if name.body == OAEP {
                found.oaep = true;
            }
            if let Some(cipher) =
                Cipher::named(name.body).filter(|new| !found.ciphers.contains(new))
            {
                found.ciphers.push(cipher);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::algorithm::name;
    use crate::der::write;

    #[test]
    fn what_is_known_is_found_in_its_order() {
        let one = |bytes: &[u8]| write(SEQUENCE, &[&name(bytes)]);
        let aes = |last| one(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, last]);
        let list = [aes(46), one(&[1, 2, 3]), aes(2), aes(46), one(OAEP)].concat();
        let read = Capabilities::read(&write(SEQUENCE, &[&list]));
        assert_eq!(read.ciphers, [Cipher::Aes256Gcm, Cipher::Aes128Cbc]);
        assert!(read.oaep);
    }

    #[test]
    fn what_cannot_be_read_says_nothing() {
        for list in [
            &[][..],
            &[0x30],
            &[4, 0],
            &[0x30, 2, 5, 0],
            &[0x30, 2, 0x30, 0],
        ] {
            assert_eq!(Capabilities::read(list), Capabilities::default());
        }
    }
}
