//! Signatures that stand beside what they sign.

use super::Refused;
use super::armour::{self, Kind};
use super::packets::{self, Packets, SIGNATURE};

/// The longest text with signatures.
const TEXT: usize = 4 * 1024 * 1024;
/// The longest signature: far more than any with everything that can be said beside it.
const LONG: usize = 64 * 1024;
/// The most signatures.
const SIGNATURES: usize = 32;

/// The signatures of one message, as packets that were written anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signatures {
    packets: Vec<u8>,
    unknown: usize,
}

impl Signatures {
    /// Reads them, written as text or not. Only signatures of content are taken: one that confirms a key or takes it
    /// back is refused, whatever it may be used for here.
    ///
    /// # Errors
    /// Any [`Refused`]; [`Refused::Unsupported`] if there is none of a version that my-mail knows.
    pub fn read(text: &[u8]) -> Result<Self, Refused> {
        if text.len() > TEXT {
            return Err(Refused::TooLarge);
        }
        let bytes = armour::bytes(text, Kind::Signature, false)?;
        let mut found = Self {
            packets: Vec::new(),
            unknown: 0,
        };
        let mut count = 0;
        let mut read = Packets::new(&bytes);
        while let Some(packet) = read.next()? {
            if packet.may_be_skipped() {
                continue;
            }
            if packet.tag != SIGNATURE {
                return Err(if count == 0 {
                    Refused::SomethingElse
                } else {
                    Refused::Damaged
                });
            }
            count += 1;
            if count > SIGNATURES || packet.body.len() > LONG {
                return Err(Refused::TooLarge);
            }
            match packet.body[..] {
                // Of content as it is, and of text whose line ends do not count.
                [4 | 6, 0 | 1, ..] => {
                    packets::write(&mut found.packets, SIGNATURE, &[&packet.body])?;
                }
                [4 | 6, ..] => return Err(Refused::Damaged),
                _ => found.unknown += 1,
            }
        }
        match (count, found.packets.is_empty()) {
            (0, _) => Err(Refused::Damaged),
            (_, true) => Err(Refused::Unsupported),
            _ => Ok(found),
        }
    }

    /// All of them that my-mail knows, one packet after the other.
    #[must_use]
    pub fn packets(&self) -> &[u8] {
        &self.packets
    }

    /// How many were left out because they are of another version.
    #[must_use]
    pub fn unknown(&self) -> usize {
        self.unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bodies: &[&[u8]]) -> Result<Signatures, Refused> {
        let mut out = Vec::new();
        for body in bodies {
            packets::write(&mut out, SIGNATURE, &[body]).unwrap();
        }
        Signatures::read(&out)
    }

    #[test]
    fn signatures_of_content_are_taken() {
        let found = read(&[&[4, 0, 1], &[3, 9], &[6, 1, 1], &[5], &[]]).unwrap();
        assert_eq!(found.unknown(), 3);
        assert_eq!(
            found.packets(),
            read(&[&[4, 0, 1], &[6, 1, 1]]).unwrap().packets()
        );
    }

    #[test]
    fn nothing_else_is() {
        // A confirmation of a name, a key taken back, and a signature without a kind.
        for bad in [&[4, 0x13][..], &[6, 0x20], &[4]] {
            assert_eq!(read(&[&[4, 0], bad]), Err(Refused::Damaged));
        }
        assert_eq!(read(&[]), Err(Refused::Damaged));
        assert_eq!(read(&[&[3, 0]]), Err(Refused::Unsupported));
        assert_eq!(Signatures::read(&[0xcd, 0]), Err(Refused::SomethingElse));
        let mixed = [0xc2, 2, 4, 0, 0xcd, 0];
        assert_eq!(Signatures::read(&mixed), Err(Refused::Damaged));
        assert!(read(&[&[4, 0][..]; SIGNATURES]).is_ok());
        assert_eq!(read(&[&[4, 0][..]; SIGNATURES + 1]), Err(Refused::TooLarge));
        let mut long = vec![0; LONG + 1];
        long[0] = 4;
        assert_eq!(read(&[&long]), Err(Refused::TooLarge));
        assert!(read(&[&long[..LONG]]).is_ok());
        assert_eq!(Signatures::read(&vec![0; TEXT + 1]), Err(Refused::TooLarge));
    }
}
