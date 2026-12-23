//! The sealed message on its way: checked and dot-stuffed, and otherwise not touched.
//!
//! A line break that is not CRLF is how a second message is smuggled past a server that is lenient
//! about it, so bytes that hold one are refused, not repaired: what was sealed is what is sent or
//! nothing is.

use std::io::{self, Read};

/// The longest line without its CRLF (RFC 5321, 4.5.3.1.6). A dot doubled on the way is not counted.
const MAX_LINE: usize = 998;
/// How much of a message is read, and sent on its way, at once. Small enough for a slow line to take it
/// in the time that a block has.
pub(crate) const BLOCK: usize = 16 * 1024;

/// What is wrong with the bytes of a message. None of these can come from a message my-mail wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BadMessage {
    /// There are no bytes.
    #[error("the message is empty")]
    Empty,
    /// A CR without LF, or a LF without CR.
    #[error("the message has a broken line end")]
    BareLineBreak,
    /// The last line has no end.
    #[error("the message does not end with a line end")]
    NoFinalLineBreak,
    /// A line of more than 998 bytes.
    #[error("the message has a line that is too long")]
    LongLine,
    /// A NUL byte.
    #[error("the message has a NUL byte")]
    Nul,
    /// It is longer or shorter than when it was sealed.
    #[error("the message has another length than when it was sealed")]
    OtherLength,
    /// It has bytes outside ASCII that were not there when it was sealed.
    #[error("the message has bytes outside ASCII that were not announced")]
    Unannounced8Bit,
}

/// What the server has to be told about a message before it comes. Found out once, when the message
/// is sealed, and kept with it; while it is sent every byte is held against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageFacts {
    /// Its length in bytes, as sealed.
    pub len: u64,
    /// Whether it has bytes outside ASCII.
    pub is_8bit: bool,
    /// Whether its header has bytes outside ASCII: addresses in their international form.
    pub is_international: bool,
}

impl MessageFacts {
    /// Reads a message to its end and checks it. Blocks; for `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// What reading said, or a [`BadMessage`] inside an [`io::ErrorKind::InvalidData`].
    pub fn read(mut message: impl Read) -> io::Result<Self> {
        let bad = |problem: BadMessage| io::Error::new(io::ErrorKind::InvalidData, problem);
        let mut scan = Scan::default();
        let mut block = vec![0; BLOCK];
        loop {
            let read = match message.read(&mut block) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            for byte in &block[..read] {
                scan.byte(*byte).map_err(bad)?;
            }
        }
        scan.finish().map_err(bad)
    }
}

/// Looks at a message byte by byte.
#[derive(Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is one independent fact about what was read"
)]
struct Scan {
    len: u64,
    /// The bytes of the current line so far.
    line: usize,
    after_cr: bool,
    in_body: bool,
    is_8bit: bool,
    is_international: bool,
}

impl Scan {
    fn byte(&mut self, byte: u8) -> Result<(), BadMessage> {
        self.len += 1;
        match byte {
            b'\n' if self.after_cr => {
                self.in_body |= self.line == 0;
                self.line = 0;
                self.after_cr = false;
            }
            b'\n' => return Err(BadMessage::BareLineBreak),
            _ if self.after_cr => return Err(BadMessage::BareLineBreak),
            b'\r' => self.after_cr = true,
            0 => return Err(BadMessage::Nul),
            byte => {
                if !byte.is_ascii() {
                    self.is_8bit = true;
                    self.is_international |= !self.in_body;
                }
                self.line += 1;
                if self.line > MAX_LINE {
                    return Err(BadMessage::LongLine);
                }
            }
        }
        Ok(())
    }

    fn finish(&self) -> Result<MessageFacts, BadMessage> {
        if self.len == 0 {
            Err(BadMessage::Empty)
        } else if self.after_cr {
            Err(BadMessage::BareLineBreak)
        } else if self.line > 0 {
            Err(BadMessage::NoFinalLineBreak)
        } else {
            Ok(MessageFacts {
                len: self.len,
                is_8bit: self.is_8bit,
                is_international: self.is_international,
            })
        }
    }
}

/// Turns a message into what goes over the wire, block by block, all but the CRLF at its very end.
/// That one is the first half of [`Outflow::END`], and only the two together end a message: as long
/// as `END` has not left, no server can take what it got for a whole one.
pub(crate) struct Outflow {
    announced: MessageFacts,
    scan: Scan,
    /// A CRLF was read and not handed on yet.
    holds_line_end: bool,
}

impl Outflow {
    /// The end of the last line, and the line that ends the message.
    pub(crate) const END: &[u8] = b"\r\n.\r\n";

    pub(crate) fn new(announced: MessageFacts) -> Self {
        Self {
            announced,
            scan: Scan::default(),
            holds_line_end: false,
        }
    }

    /// Adds to `out` what `block` becomes. When it fails, `out` may hold a part of it.
    pub(crate) fn feed(&mut self, block: &[u8], out: &mut Vec<u8>) -> Result<(), BadMessage> {
        if self.scan.len.saturating_add(block.len() as u64) > self.announced.len {
            return Err(BadMessage::OtherLength);
        }
        for &byte in block {
            let starts_line = self.scan.line == 0 && !self.scan.after_cr;
            self.scan.byte(byte)?;
            if self.holds_line_end {
                out.extend_from_slice(b"\r\n");
                self.holds_line_end = false;
            }
            match byte {
                // Handed on with its LF.
                b'\r' => {}
                b'\n' => self.holds_line_end = true,
                b'.' if starts_line => out.extend_from_slice(b".."),
                byte => out.push(byte),
            }
        }
        if (self.scan.is_8bit && !self.announced.is_8bit)
            || (self.scan.is_international && !self.announced.is_international)
        {
            return Err(BadMessage::Unannounced8Bit);
        }
        Ok(())
    }

    /// To be asked at the end of the message, before [`Outflow::END`] is sent.
    pub(crate) fn finish(&self) -> Result<(), BadMessage> {
        if self.scan.len != self.announced.len {
            return Err(BadMessage::OtherLength);
        }
        self.scan.finish().map(drop)
    }
}

/// What a server makes of what it received up to the end of a message: the dots taken off again.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn unstuff(wire: &[u8]) -> Option<Vec<u8>> {
    let lines = wire.strip_suffix(b".\r\n")?;
    let mut message = Vec::new();
    for line in lines.split_inclusive(|b| *b == b'\n') {
        if line == b".\r\n" {
            return None;
        }
        message.extend_from_slice(line.strip_prefix(b".").unwrap_or(line));
    }
    Some(message)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn facts(message: &[u8]) -> Result<MessageFacts, BadMessage> {
        MessageFacts::read(message).map_err(|error| {
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            *error.get_ref().unwrap().downcast_ref().unwrap()
        })
    }

    fn wire(message: &[u8], announced: MessageFacts, step: usize) -> Result<Vec<u8>, BadMessage> {
        let mut flow = Outflow::new(announced);
        let mut out = Vec::new();
        for block in message.chunks(step) {
            flow.feed(block, &mut out)?;
        }
        flow.finish()?;
        out.extend_from_slice(Outflow::END);
        Ok(out)
    }

    const ANY: MessageFacts = MessageFacts {
        len: u64::MAX,
        is_8bit: true,
        is_international: true,
    };

    #[test]
    fn dots_at_the_start_of_a_line_are_doubled() {
        for (message, expected) in [
            (&b".\r\n"[..], &b"..\r\n.\r\n"[..]),
            (b"a.b\r\n.c\r\n..\r\n", b"a.b\r\n..c\r\n...\r\n.\r\n"),
            (b"\r\n", b"\r\n.\r\n"),
            (b"\r\n\r\n.\r\n\r\n", b"\r\n\r\n..\r\n\r\n.\r\n"),
        ] {
            let sent = wire(message, facts(message).unwrap(), 1).unwrap();
            assert_eq!(sent, expected, "{message:?}");
            assert_eq!(unstuff(&sent).unwrap(), message);
        }
    }

    #[test]
    fn facts_are_found() {
        let of = |text: &str| {
            let facts = facts(text.as_bytes()).unwrap();
            assert_eq!(facts.len, text.len() as u64);
            (facts.is_8bit, facts.is_international)
        };
        assert_eq!(of("Subject: a\r\n\r\nb\r\n"), (false, false));
        assert_eq!(of("Subject: a\r\n\r\nü\r\n"), (true, false));
        assert_eq!(of("To: ü\r\n\r\nb\r\n"), (true, true));
    }

    #[test]
    fn a_message_that_is_not_whole_or_not_clean_is_refused() {
        for (message, problem) in [
            (&b""[..], BadMessage::Empty),
            (b"a", BadMessage::NoFinalLineBreak),
            (b"a\r", BadMessage::BareLineBreak),
            (b"a\n", BadMessage::BareLineBreak),
            (b"a\r\n.\n", BadMessage::BareLineBreak),
            (b"a\r.\r\n", BadMessage::BareLineBreak),
            (b"a\r\r\n", BadMessage::BareLineBreak),
            (b"a\0b\r\n", BadMessage::Nul),
        ] {
            assert_eq!(facts(message), Err(problem), "{message:?}");
            let announced = MessageFacts {
                len: message.len() as u64,
                ..ANY
            };
            assert_eq!(wire(message, announced, 1), Err(problem), "{message:?}");
        }
        let line = |len: usize| [&vec![b'.'; len][..], b"\r\n"].concat();
        assert!(facts(&line(MAX_LINE)).is_ok());
        assert_eq!(facts(&line(MAX_LINE + 1)), Err(BadMessage::LongLine));
    }

    #[test]
    fn a_message_that_changed_since_it_was_sealed_is_refused() {
        let sealed = facts(b"a: b\r\n\r\nc\r\n").unwrap();
        for (message, problem) in [
            ("a: b\r\n\r\ncd\r\n", BadMessage::OtherLength),
            ("a: b\r\n\r\n\r\n", BadMessage::OtherLength),
            ("a: \u{e9}\r\n\r\n\r\n", BadMessage::Unannounced8Bit),
        ] {
            assert_eq!(
                wire(message.as_bytes(), sealed, 3),
                Err(problem),
                "{message:?}"
            );
        }
        // Announced in the body, found in the header.
        let sealed = facts("a: b\r\n\r\n\u{e9}\r\n".as_bytes()).unwrap();
        assert_eq!(
            wire("a: \u{e9}\r\n\r\nb\r\n".as_bytes(), sealed, 64),
            Err(BadMessage::Unannounced8Bit)
        );
    }

    proptest! {
        #[test]
        fn what_arrives_is_what_was_sealed(
            lines in proptest::collection::vec("[.a é]{0,5}\r\n", 1..20),
            step in 1_usize..40,
        ) {
            let message = lines.concat();
            let announced = facts(message.as_bytes()).unwrap();
            let sent = wire(message.as_bytes(), announced, step).unwrap();
            prop_assert_eq!(&sent, &wire(message.as_bytes(), announced, usize::MAX).unwrap());
            // Exactly one end, and it is the end.
            let line_start = [b"\r\n", &sent[..]].concat();
            let ends = line_start.windows(5).filter(|w| *w == Outflow::END).count();
            prop_assert_eq!(ends, 1);
            prop_assert_eq!(unstuff(&sent).unwrap(), message.as_bytes());
        }

        #[test]
        fn both_readers_judge_alike(message in "[.a\r\n\0é]{0,12}", step in 1_usize..13) {
            let message = message.as_bytes();
            let announced = MessageFacts { len: message.len() as u64, ..ANY };
            prop_assert_eq!(wire(message, announced, step).err(), facts(message).err());
        }
    }
}
