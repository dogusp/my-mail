//! Unpacking rich text ([MS-OXRTFCP]).

use crate::error::Damage;
use crate::ndb::{crc::crc32, u32_at};

/// What the dictionary holds at first (2.1.2.1).
const START: &[u8; 207] = b"{\\rtf1\\ansi\\mac\\deff0\\deftab720{\\fonttbl;}{\\f0\\fnil \\froman \\fswiss \\fmodern \\fscript \\fdecor MS Sans SerifSymbolArialTimes New RomanCourier{\\colortbl\\red0\\green0\\blue0\r\n\\par \\pard\\plain\\f0\\fs20\\b\\i\\u\\tab\\tx";
const DICTIONARY: usize = 4096;
/// `LZFu` and `MELA`.
const PACKED: u32 = 0x7546_5a4c;
const NOT_PACKED: u32 = 0x414c_454d;

/// Unpacks rich text of at most `most` bytes. What was read before a damaged place comes with the damage.
pub(crate) fn unpack(bytes: &[u8], most: usize) -> (Vec<u8>, Option<Damage>) {
    let field = |index: usize| u32_at(bytes, index * 4);
    let (Some(size), Some(raw), Some(kind), Some(crc)) = (field(0), field(1), field(2), field(3))
    else {
        return (Vec::new(), Some(Damage::Packed));
    };
    let raw = raw as usize;
    // The first size does not count itself.
    let end = (size as usize).saturating_add(4).min(bytes.len());
    let content = bytes.get(16..end).unwrap_or_default();
    match kind {
        NOT_PACKED => {
            let length = raw.min(content.len());
            let damage = (length < raw).then_some(Damage::Packed);
            cut_to(content[..length].to_vec(), most, damage)
        }
        PACKED => {
            let (text, is_whole) = expand(content, most);
            let is_right = is_whole && crc32(content) == crc && text.len() >= raw;
            let damage = (!is_right).then_some(Damage::Packed);
            cut_to(text, most, damage)
        }
        _ => (Vec::new(), Some(Damage::Packed)),
    }
}

fn cut_to(mut text: Vec<u8>, most: usize, damage: Option<Damage>) -> (Vec<u8>, Option<Damage>) {
    let damage = damage.or((text.len() > most).then_some(Damage::Limit));
    text.truncate(most);
    (text, damage)
}

/// Follows the runs. It ends at the mark of the end; without one it is not whole.
fn expand(content: &[u8], most: usize) -> (Vec<u8>, bool) {
    let mut dictionary = [0; DICTIONARY];
    dictionary[..START.len()].copy_from_slice(START);
    let mut at = START.len();
    let mut text = Vec::new();
    let mut bytes = content.iter().copied();
    while let Some(control) = bytes.next() {
        for bit in 0..8 {
            if text.len() > most {
                return (text, false);
            }
            if control >> bit & 1 == 0 {
                let Some(byte) = bytes.next() else {
                    return (text, false);
                };
                text.push(byte);
                dictionary[at] = byte;
                at = (at + 1) % DICTIONARY;
                continue;
            }
            let (Some(high), Some(low)) = (bytes.next(), bytes.next()) else {
                return (text, false);
            };
            let reference = usize::from(u16::from_be_bytes([high, low]));
            let (start, length) = (reference >> 4, (reference & 0xf) + 2);
            if start == at {
                return (text, true);
            }
            for step in 0..length {
                let byte = dictionary[(start + step) % DICTIONARY];
                text.push(byte);
                dictionary[at] = byte;
                at = (at + 1) % DICTIONARY;
            }
        }
    }
    (text, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        let digits = hex
            .bytes()
            .filter(u8::is_ascii_hexdigit)
            .collect::<Vec<_>>();
        let pair = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16);
        digits.chunks(2).map(|two| pair(two).unwrap()).collect()
    }

    /// The first example of the document (3.1.1).
    const HELLO: &str = "2d0000002b0000004c5a4675f1c5c7a703000a00726370673132354232 0af3
        2068656c090020627705b06c647d0a800fa0";

    #[test]
    fn the_examples_of_the_document() {
        let (text, damage) = unpack(&bytes(HELLO), 1000);
        assert_eq!(text, b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n");
        assert_eq!(damage, None);
        // A reference into what it writes itself (3.1.2).
        let crossing = bytes("1a0000001c0000004c5a4675e2d44b51410004205758595a0d6e7d010eb0");
        let (text, damage) = unpack(&crossing, 1000);
        assert_eq!(text, b"{\\rtf1 WXYZWXYZWXYZWXYZWXYZ}");
        assert_eq!(damage, None);
    }

    #[test]
    fn what_is_not_packed_is_taken_as_it_is() {
        let mut plain = bytes("0f000000030000004d454c4100000000");
        plain.extend(b"abc");
        assert_eq!(unpack(&plain, 10), (b"abc".to_vec(), None));
        assert_eq!(unpack(&plain, 2), (b"ab".to_vec(), Some(Damage::Limit)));
        plain.pop();
        assert_eq!(unpack(&plain, 10), (b"ab".to_vec(), Some(Damage::Packed)));
    }

    #[test]
    fn damage_is_told_and_the_start_kept() {
        let whole = bytes(HELLO);
        for end in 0..whole.len() {
            let (text, damage) = unpack(&whole[..end], 1000);
            assert_eq!(damage, Some(Damage::Packed), "{end}");
            assert!(b"{\\rtf1\\ansi\\ansicpg1252\\pard hello world}\r\n".starts_with(&text));
        }
        // Another checksum, another kind, too long.
        let mut wrong = whole.clone();
        wrong[12] ^= 1;
        assert_eq!(unpack(&wrong, 1000).1, Some(Damage::Packed));
        wrong[8] ^= 1;
        assert_eq!(unpack(&wrong, 1000), (Vec::new(), Some(Damage::Packed)));
        let (text, damage) = unpack(&whole, 10);
        assert_eq!(
            (text.as_slice(), damage),
            (&b"{\\rtf1\\ans"[..], Some(Damage::Packed))
        );
    }
}
