//! That what goes out as encrypted has the form of it. **The last look before a message leaves:** whatever went wrong before, text
//! that everybody can read is refused here, and so is anything else that is only called encrypted.
//!
//! Whether it was encrypted well, and for whom, can't be seen without the key; that is up to who made it. What is asked for is
//! what `my-mail-seal` writes and nothing wider: no comments in the armour, no packets beside those that are needed.

use std::io::{self, Read};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::{WriteError, output};

const BEGIN: &[u8] = b"-----BEGIN PGP MESSAGE-----";
const END: &[u8] = b"-----END PGP MESSAGE-----";
/// The longest line of the armour (RFC 9580, section 6.2).
const LINE: usize = 76;

/// A key for one reader, encrypted for them.
const FOR_A_KEY: u8 = 1;
/// The message under that key, safe against changes.
const PROTECTED: u8 = 18;

/// It isn't what it should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refused;

/// Where in the armour a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Begin,
    Blank,
    Text,
    /// After a line that ends the text: the check sum or the last line comes.
    Last,
    /// After the check sum.
    End,
    After,
}

/// A message of `OpenPGP` with its armour, looked at while it goes by.
pub(super) struct PgpMessage {
    place: Place,
    line: Vec<u8>,
    packets: Packets,
}

impl PgpMessage {
    pub(super) const fn new() -> Self {
        Self {
            place: Place::Begin,
            line: Vec::new(),
            packets: Packets::new(),
        }
    }

    /// Takes the next bytes of it.
    pub(super) fn take(&mut self, bytes: &[u8]) -> Result<(), WriteError> {
        let refused = |_| WriteError::NotEncrypted;
        for &byte in bytes {
            if byte == b'\n' {
                self.end_line().map_err(refused)?;
            } else if self.line.len() > LINE {
                return Err(WriteError::NotEncrypted);
            } else {
                self.line.push(byte);
            }
        }
        Ok(())
    }

    /// It is all there.
    pub(super) fn end(mut self) -> Result<(), WriteError> {
        let has_ended = self.end_line().is_ok() && self.place == Place::After;
        has_ended.then_some(()).ok_or(WriteError::NotEncrypted)
    }

    fn end_line(&mut self) -> Result<(), Refused> {
        let line = std::mem::take(&mut self.line);
        let line = line.strip_suffix(b"\r").unwrap_or(&line);
        self.place = match self.place {
            Place::Begin if line == BEGIN => Place::Blank,
            Place::Blank if line.is_empty() => Place::Text,
            Place::Text | Place::Last | Place::End if line == END => {
                self.packets.end()?;
                Place::After
            }
            Place::Text | Place::Last if line.len() == 5 && line[0] == b'=' => {
                STANDARD.decode(&line[1..]).map_err(|_| Refused)?;
                Place::End
            }
            Place::Text if !line.is_empty() => {
                self.packets
                    .take(&STANDARD.decode(line).map_err(|_| Refused)?)?;
                if line.ends_with(b"=") {
                    Place::Last
                } else {
                    Place::Text
                }
            }
            Place::After if line.is_empty() => Place::After,
            _ => return Err(Refused),
        };
        Ok(())
    }
}

/// What the next byte of a packet is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Tag,
    Length,
    /// Further bytes of the length: how many, what they come to so far, and what is added at the end.
    MoreLength {
        left: u8,
        length: u64,
        more: u64,
    },
    /// The body, or a piece of it if another follows.
    Body {
        left: u64,
        is_piece: bool,
    },
}

/// The packets in it (RFC 9580, section 4.2): the keys for its readers, then the message, then nothing.
struct Packets {
    next: Next,
    tag: u8,
    /// Whether the first byte of the body, the version, is still to come.
    is_new: bool,
    keys: usize,
    has_message: bool,
}

impl Packets {
    const fn new() -> Self {
        Self {
            next: Next::Tag,
            tag: 0,
            is_new: false,
            keys: 0,
            has_message: false,
        }
    }

    fn take(&mut self, mut bytes: &[u8]) -> Result<(), Refused> {
        while let Some((&byte, rest)) = bytes.split_first() {
            self.next = match self.next {
                Next::Tag => self.begin(byte)?,
                Next::Length => self.length(byte)?,
                Next::MoreLength { left, length, more } => {
                    let length = length << 8 | u64::from(byte);
                    if left > 1 {
                        Next::MoreLength {
                            left: left - 1,
                            length,
                            more,
                        }
                    } else {
                        self.body(length + more, false)?
                    }
                }
                Next::Body { left, is_piece } => {
                    if self.is_new {
                        self.version(byte)?;
                    }
                    let here = left.min(bytes.len() as u64);
                    // No more than there are.
                    let count = usize::try_from(here).map_err(|_| Refused)?;
                    bytes = &bytes[count..];
                    self.next = if left > here {
                        Next::Body {
                            left: left - here,
                            is_piece,
                        }
                    } else if is_piece {
                        Next::Length
                    } else {
                        Next::Tag
                    };
                    continue;
                }
            };
            bytes = rest;
        }
        Ok(())
    }

    fn begin(&mut self, byte: u8) -> Result<Next, Refused> {
        self.tag = byte & 0x3f;
        match (byte >> 6, self.tag) {
            (0b11, FOR_A_KEY) if !self.has_message => self.keys += 1,
            (0b11, PROTECTED) if !self.has_message && self.keys > 0 => self.has_message = true,
            _ => return Err(Refused),
        }
        self.is_new = true;
        Ok(Next::Length)
    }

    fn length(&self, byte: u8) -> Result<Next, Refused> {
        match byte {
            0..192 => self.body(u64::from(byte), false),
            192..224 => Ok(Next::MoreLength {
                left: 1,
                length: u64::from(byte - 192),
                more: 192,
            }),
            224..255 if self.tag == PROTECTED => self.body(1 << (byte & 0x1f), true),
            224..255 => Err(Refused),
            255 => Ok(Next::MoreLength {
                left: 4,
                length: 0,
                more: 0,
            }),
        }
    }

    fn body(&self, length: u64, is_piece: bool) -> Result<Next, Refused> {
        // An empty one has not even its version.
        if length == 0 && self.is_new {
            return Err(Refused);
        }
        Ok(match length {
            0 => Next::Tag,
            left => Next::Body { left, is_piece },
        })
    }

    fn version(&mut self, version: u8) -> Result<(), Refused> {
        self.is_new = false;
        let is_known = match self.tag {
            FOR_A_KEY => matches!(version, 3 | 6),
            _ => matches!(version, 1 | 2),
        };
        is_known.then_some(()).ok_or(Refused)
    }

    fn end(&self) -> Result<(), Refused> {
        let is_whole = self.has_message && self.next == Next::Tag;
        is_whole.then_some(()).ok_or(Refused)
    }
}

/// `EnvelopedData` and `AuthEnvelopedData` (RFC 5652, section 6; RFC 5083).
pub(super) const ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 3];
pub(super) const AUTH_ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 23];
/// More than everything takes that is looked at.
const HEAD: usize = 64;

/// The next structure of DER in `head` with this tag: where its content begins and where that ends, from the start of the file.
fn structure(head: &[u8], at: &mut usize, tag: u8) -> Option<u64> {
    let (&found, &first) = (head.get(*at)?, head.get(*at + 1)?);
    *at += 2;
    let mut length = u64::from(first);
    if first & 0x80 != 0 {
        let count = usize::from(first & 0x7f);
        // None is "until it ends", which DER hasn't.
        if !(1..=8).contains(&count) {
            return None;
        }
        let digits = head.get(*at..*at + count)?;
        length = digits
            .iter()
            .fold(0, |length, digit| length << 8 | u64::from(*digit));
        *at += count;
    }
    (found == tag).then_some(())?;
    u64::try_from(*at).ok()?.checked_add(length)
}

/// Whether a file of this size that begins so is a CMS message of that kind, with readers.
fn is_enveloped(head: &[u8], size: u64, is_authenticated: bool) -> Option<()> {
    let all = |end: u64| (end == size).then_some(());
    let mut at = 0;
    all(structure(head, &mut at, 0x30)?)?;
    let end = usize::try_from(structure(head, &mut at, 0x06)?).ok()?;
    let kind = if is_authenticated {
        AUTH_ENVELOPED
    } else {
        ENVELOPED
    };
    (head.get(at..end)? == kind).then_some(())?;
    at = end;
    all(structure(head, &mut at, 0xa0)?)?;
    all(structure(head, &mut at, 0x30)?)?;
    at = usize::try_from(structure(head, &mut at, 0x02)?).ok()?;
    let begins = at as u64;
    // The readers. Certificates of the sender, which may stand before them, my-mail doesn't write there.
    let end = structure(head, &mut at, 0x31)?;
    (end > at as u64 && end > begins && end < size).then_some(())
}

/// Reads all of a CMS message and refuses what isn't one.
pub(super) fn check_smime(source: &mut dyn Read, is_authenticated: bool) -> Result<(), WriteError> {
    let mut head = Vec::new();
    source
        .take(HEAD as u64)
        .read_to_end(&mut head)
        .map_err(output)?;
    let rest = io::copy(source, &mut io::sink()).map_err(output)?;
    is_enveloped(&head, head.len() as u64 + rest, is_authenticated).ok_or(WriteError::NotEncrypted)
}

#[cfg(test)]
pub(super) mod tests {
    use proptest::prelude::*;

    use super::*;

    fn packet(tag: u8, body: &[u8]) -> Vec<u8> {
        let length = u32::try_from(body.len()).unwrap().to_be_bytes();
        [&[0xc0 | tag, 255][..], &length, body].concat()
    }

    fn armoured(packets: &[u8]) -> String {
        let text = STANDARD.encode(packets);
        let lines: Vec<_> = text.as_bytes().chunks(64).collect();
        let lines: Vec<_> = lines
            .iter()
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!(
            "-----BEGIN PGP MESSAGE-----\n\n{}\n-----END PGP MESSAGE-----\n",
            lines.join("\n")
        )
    }

    fn is_message(text: &[u8], step: usize) -> bool {
        let mut message = PgpMessage::new();
        text.chunks(step)
            .try_for_each(|bytes| message.take(bytes))
            .and_then(|()| message.end())
            .is_ok()
    }

    fn key() -> Vec<u8> {
        packet(FOR_A_KEY, &[3; 80])
    }

    fn body(size: usize) -> Vec<u8> {
        packet(PROTECTED, &vec![1; size])
    }

    #[test]
    fn a_message_for_keys_goes_out() {
        let good = [key(), key(), body(500)].concat();
        let text = armoured(&good);
        for step in [1, 7, 4096] {
            assert!(is_message(text.as_bytes(), step));
            assert!(is_message(text.replace('\n', "\r\n").as_bytes(), step));
        }
        // With a check sum, and without the last line break.
        let sum = text.replace("\n-----END", "\n=njUN\n-----END");
        assert!(is_message(sum.as_bytes(), 4096));
        assert!(is_message(text.trim_end().as_bytes(), 4096));
    }

    /// Every way to write a length means the same.
    #[test]
    fn lengths_are_read_in_every_form() {
        let with = |length: &[u8], size: usize| {
            let rest = vec![1; size];
            armoured(&[&key()[..], &[0xc0 | PROTECTED], length, &rest].concat())
        };
        assert!(is_message(with(&[100], 100).as_bytes(), 4096));
        assert!(is_message(with(&[192, 0], 192).as_bytes(), 4096));
        assert!(is_message(with(&[193, 2], 256 + 2 + 192).as_bytes(), 4096));
        assert!(is_message(with(&[255, 0, 0, 1, 0], 256).as_bytes(), 4096));
        for (length, size) in [
            (&[100][..], 99),
            (&[100], 101),
            (&[192, 0], 191),
            (&[255, 0, 0, 1, 0], 255),
            (&[0], 0),
            (&[], 0),
        ] {
            let text = with(length, size);
            assert!(!is_message(text.as_bytes(), 4096), "{length:?}, {size}");
        }
        // In pieces, of which the last is none, and one of an empty end.
        let pieces = |last: &[u8]| {
            let first = [&[0xc0 | PROTECTED, 224 + 9][..], &[2; 512]].concat();
            armoured(&[&key()[..], &first, last].concat())
        };
        assert!(is_message(pieces(&[3, 1, 2, 3]).as_bytes(), 5));
        assert!(is_message(pieces(&[0]).as_bytes(), 5));
        assert!(!is_message(pieces(&[]).as_bytes(), 5));
        // Only the message itself comes in pieces.
        let key = [&[0xc0 | FOR_A_KEY, 224 + 9][..], &[3; 512], &[0]].concat();
        let text = armoured(&[key, body(500)].concat());
        assert!(!is_message(text.as_bytes(), 4096));
    }

    #[test]
    fn what_everybody_can_read_does_not() {
        let good = armoured(&[key(), body(500)].concat());
        let literal = packet(11, b"b\0\0\0\0\0the secret text");
        let mut old = packet(PROTECTED, &[9; 100]);
        old[0] = 0x80 | 9 << 2;
        for packets in [
            Vec::new(),
            literal.clone(),
            packet(8, &literal),
            // For nobody, without its message, and with something beside it.
            body(500),
            key(),
            [body(500), key()].concat(),
            [key(), literal.clone()].concat(),
            [key(), body(500), literal.clone()].concat(),
            [literal, key(), body(500)].concat(),
            [key(), body(500), body(500)].concat(),
            // For a passphrase; without protection against changes; of versions nobody has.
            [packet(3, &[4; 30]), body(500)].concat(),
            [key(), packet(9, &[1; 500])].concat(),
            [key(), old].concat(),
            [packet(FOR_A_KEY, &[9; 80]), body(500)].concat(),
            [key(), packet(PROTECTED, &[7; 100])].concat(),
        ] {
            assert!(
                !is_message(armoured(&packets).as_bytes(), 4096),
                "{packets:?}"
            );
        }
        for text in [
            String::new(),
            "Content-Type: text/plain\r\n\r\nthe secret text\r\n".to_owned(),
            good.replace("MESSAGE", "PUBLIC KEY BLOCK"),
            // Something to read before, in, or after it.
            format!("the secret text\n{good}"),
            format!("{good}the secret text\n"),
            good.replace("-----\n\n", "-----\nComment: the secret text\n\n"),
            good.replace("\n-----END", "\nthe secret text\n-----END"),
            good.replace("\n-----END", "\n=no!!\n-----END"),
            good.replace("\n-----END", "\n=njUN\nabcd\n-----END"),
            good.replace("\n-----END", "\n\n-----END"),
            good.replace("\n-----END PGP MESSAGE-----", ""),
            format!("{good}{good}"),
            good.replace("-----\n\n", &format!("-----\n\n{}\n", "wsFM".repeat(20))),
        ] {
            assert!(!is_message(text.as_bytes(), 4096), "{text}");
        }
    }

    fn der(tag: u8, inside: &[u8]) -> Vec<u8> {
        let length = u32::try_from(inside.len()).unwrap().to_be_bytes();
        [&[tag, 0x84][..], &length, inside].concat()
    }

    pub(in crate::write) fn enveloped(kind: &[u8], readers: &[u8], after: &[u8]) -> Vec<u8> {
        let data = [&[2, 1, 0][..], &der(0x31, readers), after].concat();
        let data = der(0xa0, &der(0x30, &data));
        der(0x30, &[&der(6, kind)[..], &data].concat())
    }

    fn is_smime(mut bytes: &[u8], is_authenticated: bool) -> bool {
        check_smime(&mut bytes, is_authenticated).is_ok()
    }

    #[test]
    fn a_cms_message_goes_out_as_what_it_is() {
        let long = [7; 300];
        let good = enveloped(AUTH_ENVELOPED, &long, &long);
        assert!(is_smime(&good, true) && !is_smime(&good, false));
        let older = enveloped(ENVELOPED, b"r", b"c");
        assert!(is_smime(&older, false) && !is_smime(&older, true));

        // Signed only, which everybody can read; for nobody; and with nothing in it.
        let signed = [&ENVELOPED[..8], &[2]].concat();
        assert!(!is_smime(&enveloped(&signed, &long, &long), false));
        assert!(!is_smime(&enveloped(AUTH_ENVELOPED, b"", &long), true));
        assert!(!is_smime(&enveloped(AUTH_ENVELOPED, &long, b""), true));
        // Cut off, with something after it, or something else.
        for cut in 0..good.len() {
            assert!(!is_smime(&good[..cut], true), "{cut}");
        }
        assert!(!is_smime(&[&good[..], b"the secret text"].concat(), true));
        assert!(!is_smime(
            b"Content-Type: text/plain\r\n\r\nthe secret text",
            true
        ));
        assert!(!is_smime(b"0\x80the secret text", true));
    }

    proptest! {
        /// Whatever it is given, and in whatever pieces, it says the same and doesn't end.
        #[test]
        fn pieces_do_not_matter(
            packets in prop::collection::vec((0..64_u8, prop::collection::vec(0..8_u8, 0..40)), 0..5),
            at in any::<prop::sample::Index>(),
            byte in any::<u8>(),
            step in 1..100_usize,
        ) {
            let packets: Vec<_> = packets.iter().map(|(tag, body)| packet(*tag, body)).collect();
            let mut text = armoured(&packets.concat()).into_bytes();
            let at = at.index(text.len());
            text[at] = byte;
            prop_assert_eq!(is_message(&text, step), is_message(&text, text.len()));
            is_smime(&text, true);
        }

        #[test]
        fn text_is_never_taken_for_a_message(text in "\\PC{0,200}") {
            prop_assert!(!is_message(text.as_bytes(), 4096));
            prop_assert!(!is_smime(text.as_bytes(), true) && !is_smime(text.as_bytes(), false));
        }
    }
}
