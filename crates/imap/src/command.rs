//! Commands, built from types.
//!
//! No text ever becomes part of a command by itself: a value is written as a quoted string or as a
//! literal, and one with a line break or a NUL in it is refused, so nothing in a folder's name or a
//! search can start a second command. `Debug` shows a command's name only.

use std::collections::VecDeque;
use std::fmt;

use secrecy::zeroize::Zeroizing;

use crate::mutf7::MailboxName;
use crate::uids::UidSet;

/// The longest string written in quotation marks; longer ones are literals.
const MAX_QUOTED: usize = 1000;
/// The largest literal sent without waiting for the server (RFC 7888, `LITERAL-`).
const MAX_WITHOUT_WAITING: usize = 4096;
/// The longest value of a command.
const MAX_VALUE: usize = 64 * 1024;

/// A value that cannot be sent: it has a line break or a NUL in it, or is too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a value with a line break in it, or one that is too long")]
pub struct InvalidValue;

#[derive(Clone)]
enum Chunk {
    Text(Zeroizing<Vec<u8>>),
    Literal(Zeroizing<Vec<u8>>),
    Upload(u64),
}

/// What a command calls for, and so how much is accepted as its answer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Expects {
    /// The most untagged answers.
    pub(crate) answers: usize,
    /// The largest literal.
    pub(crate) literal: usize,
}

/// A command on its way to the server.
#[derive(Clone)]
pub(crate) struct Command {
    name: &'static str,
    chunks: Vec<Chunk>,
    /// Whether the client answers the server's questions itself (signing in, `IDLE`).
    pub(crate) interactive: bool,
    pub(crate) expects: Expects,
    utf8: bool,
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Command({})", self.name)
    }
}

impl Command {
    /// A command by its name, such as `UID FETCH`. `utf8` says how the session writes names.
    pub(crate) fn new(name: &'static str, utf8: bool) -> Self {
        Self {
            name,
            chunks: vec![Chunk::Text(Zeroizing::new(name.as_bytes().to_vec()))],
            interactive: false,
            expects: Expects {
                answers: 1_000,
                literal: 0,
            },
            utf8,
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn interactive(mut self) -> Self {
        self.interactive = true;
        self
    }

    pub(crate) fn expecting(mut self, answers: usize, literal: usize) -> Self {
        self.expects = Expects { answers, literal };
        self
    }

    fn text(&mut self) -> &mut Vec<u8> {
        if !matches!(self.chunks.last(), Some(Chunk::Text(_))) {
            self.chunks.push(Chunk::Text(Zeroizing::default()));
        }
        match self.chunks.last_mut() {
            Some(Chunk::Text(text)) => text,
            // A text was pushed just above if there was none.
            _ => unreachable!("the last chunk is a text"),
        }
    }

    /// Words of the protocol, written as they are: only constants and numbers of ours.
    pub(crate) fn raw(mut self, words: impl AsRef<str>) -> Self {
        self.text().extend_from_slice(words.as_ref().as_bytes());
        self
    }

    /// A space and a word of the protocol.
    pub(crate) fn word(self, word: impl AsRef<str>) -> Self {
        self.raw(" ").raw(word)
    }

    pub(crate) fn uids(self, uids: &UidSet) -> Self {
        self.word(uids.to_string())
    }

    /// A space and a folder's name.
    pub(crate) fn folder(self, name: &MailboxName) -> Result<Self, InvalidValue> {
        let wire = name.to_wire(self.utf8);
        self.string(&wire)
    }

    /// A folder's name without the space, also where it names a label of Gmail's.
    pub(crate) fn bare_folder(self, name: &MailboxName) -> Result<Self, InvalidValue> {
        let wire = name.to_wire(self.utf8);
        self.bare_string(&wire)
    }

    /// A space and a string of any content but line breaks and NUL.
    pub(crate) fn string(self, value: &[u8]) -> Result<Self, InvalidValue> {
        self.raw(" ").bare_string(value)
    }

    /// The same without the space.
    pub(crate) fn bare_string(mut self, value: &[u8]) -> Result<Self, InvalidValue> {
        if value.len() > MAX_VALUE || value.iter().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
            return Err(InvalidValue);
        }
        let plain = value.iter().all(|b| matches!(b, b' '..=b'~'))
            || (self.utf8
                && std::str::from_utf8(value)
                    .is_ok_and(|text| !text.chars().any(char::is_control)));
        if plain && value.len() <= MAX_QUOTED {
            let text = self.text();
            // Enough for the worst: growing would leave a copy of a password behind that nobody wipes.
            text.reserve(2 * value.len() + 2);
            text.push(b'"');
            for byte in value {
                if matches!(byte, b'"' | b'\\') {
                    text.push(b'\\');
                }
                text.push(*byte);
            }
            text.push(b'"');
        } else {
            self.chunks
                .push(Chunk::Literal(Zeroizing::new(value.to_vec())));
        }
        Ok(self)
    }

    /// A space and a literal of `size` bytes that the connection copies from somewhere else.
    pub(crate) fn upload(self, size: u64) -> Self {
        let mut command = self.raw(" ");
        command.chunks.push(Chunk::Upload(size));
        command
    }

    /// What has to be sent, step by step.
    pub(crate) fn into_steps(self, tag: &str, literal_minus: bool) -> VecDeque<Step> {
        let mut steps = VecDeque::new();
        // All the room at once, for the same reason.
        let room = self.chunks.iter().fold(tag.len() + 4, |room, chunk| {
            room + match chunk {
                Chunk::Text(bytes) | Chunk::Literal(bytes) => bytes.len() + 24,
                Chunk::Upload(_) => 24,
            }
        });
        let empty = || Zeroizing::new(Vec::with_capacity(room));
        let mut text = empty();
        text.extend_from_slice(tag.as_bytes());
        text.push(b' ');
        for chunk in self.chunks {
            match chunk {
                Chunk::Text(more) => text.extend_from_slice(&more),
                Chunk::Literal(bytes) if literal_minus && bytes.len() <= MAX_WITHOUT_WAITING => {
                    text.extend_from_slice(format!("{{{}+}}\r\n", bytes.len()).as_bytes());
                    text.extend_from_slice(&bytes);
                }
                Chunk::Literal(bytes) => {
                    text.extend_from_slice(format!("{{{}}}\r\n", bytes.len()).as_bytes());
                    steps.push_back(Step::Send(std::mem::replace(&mut text, empty())));
                    steps.push_back(Step::Wait);
                    text.extend_from_slice(&bytes);
                }
                Chunk::Upload(size) => {
                    text.extend_from_slice(format!("{{{size}}}\r\n").as_bytes());
                    steps.push_back(Step::Send(std::mem::replace(&mut text, empty())));
                    steps.push_back(Step::Wait);
                    steps.push_back(Step::Upload(size));
                }
            }
        }
        // The line break that completes the command. After an upload it goes alone, so that
        // everything before it can fail without the command having been given.
        text.extend_from_slice(b"\r\n");
        steps.push_back(Step::Send(text));
        steps
    }
}

/// A step of sending a command.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Send these bytes.
    Send(Zeroizing<Vec<u8>>),
    /// Wait until the server says "go on".
    Wait,
    /// Copy so many bytes from the source.
    Upload(u64),
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::lexer::{Cursor, Frame, Framer};
    use crate::uids::Uid;

    fn send(text: &[u8]) -> Step {
        Step::Send(Zeroizing::new(text.to_vec()))
    }

    #[test]
    fn values_are_quoted_or_literals() {
        let command = Command::new("X", false)
            .string(b"a \"b\" \\")
            .unwrap()
            .string("ü".as_bytes())
            .unwrap()
            .uids(&UidSet::from(Uid::new(7).unwrap()));
        assert_eq!(format!("{command:?}"), "Command(X)");
        assert_eq!(
            command.into_steps("A1", false),
            [
                send(b"A1 X \"a \\\"b\\\" \\\\\" {2}\r\n"),
                Step::Wait,
                send("ü 7\r\n".as_bytes()),
            ]
        );
        let quick = Command::new("X", false).string("ü".as_bytes()).unwrap();
        assert_eq!(
            quick.into_steps("A2", true),
            [send("A2 X {2+}\r\nü\r\n".as_bytes())]
        );
        let utf8 = Command::new("X", true).string("ü".as_bytes()).unwrap();
        assert_eq!(
            utf8.into_steps("A3", true),
            [send("A3 X \"ü\"\r\n".as_bytes())]
        );
    }

    #[test]
    fn a_password_is_never_in_memory_that_is_not_wiped() {
        // Whatever holds it wipes itself, and never moved to more room, leaving a copy behind.
        fn wiped(_: &Zeroizing<Vec<u8>>) {}
        for password in ["pass\"\\\"\\word", "pässwörd", &"x".repeat(1500)] {
            for minus in [false, true] {
                let command = Command::new("LOGIN", false)
                    .string(b"ann")
                    .unwrap()
                    .string(password.as_bytes())
                    .unwrap();
                let mut room = 8;
                for chunk in &command.chunks {
                    match chunk {
                        Chunk::Text(bytes) | Chunk::Literal(bytes) => {
                            wiped(bytes);
                            room += bytes.len() + 24;
                        }
                        Chunk::Upload(_) => {}
                    }
                }
                for step in command.into_steps("A1", minus) {
                    if let Step::Send(bytes) = step {
                        assert!(bytes.capacity() <= room, "it grew");
                    }
                }
            }
        }
    }

    #[test]
    fn large_literals_wait_even_when_small_ones_do_not() {
        let steps = Command::new("X", false)
            .string(&[b'a'; MAX_WITHOUT_WAITING + 1])
            .unwrap()
            .into_steps("A1", true);
        assert_eq!(steps[0], send(b"A1 X {4097}\r\n"));
        assert_eq!(steps[1], Step::Wait);
    }

    #[test]
    fn the_end_of_an_upload_goes_alone() {
        let steps = Command::new("APPEND", false)
            .folder(&MailboxName::inbox())
            .unwrap()
            .upload(5)
            .into_steps("A1", true);
        assert_eq!(
            steps,
            [
                send(b"A1 APPEND \"INBOX\" {5}\r\n"),
                Step::Wait,
                Step::Upload(5),
                send(b"\r\n")
            ]
        );
    }

    #[test]
    fn no_value_starts_a_second_command() {
        for value in [
            &b"a\r\nA2 LOGOUT"[..],
            b"a\n",
            b"a\0",
            &vec![b'a'; MAX_VALUE + 1],
        ] {
            assert_eq!(
                Command::new("X", false).string(value).unwrap_err(),
                InvalidValue
            );
        }
    }

    proptest! {
        #[test]
        fn what_is_written_is_read_the_same(
            value in proptest::collection::vec(any::<u8>(), 0..1500), utf8: bool, minus: bool,
        ) {
            match Command::new("X", utf8).string(&value) {
                Err(InvalidValue) => {
                    prop_assert!(value.iter().any(|b| matches!(b, 0 | b'\r' | b'\n')));
                }
                Ok(command) => {
                    let mut wire = b"* ".to_vec();
                    for step in command.into_steps("A1", minus) {
                        if let Step::Send(bytes) = step { wire.extend_from_slice(&bytes); }
                    }
                    // A server's literal has no `+`.
                    let wire = match wire.windows(4).position(|w| w == b"+}\r\n") {
                        Some(at) if wire[4..at].contains(&b'{') && !wire[..at].contains(&b'"') => {
                            [&wire[..at], &wire[at + 1..]].concat()
                        }
                        _ => wire,
                    };
                    let mut framer = Framer::default();
                    let (used, frame) = framer.take(&wire).unwrap();
                    prop_assert_eq!(used, wire.len());
                    let Some(Frame::Answer(pieces)) = frame else { panic!("{frame:?}") };
                    let mut cursor = Cursor::new(&pieces);
                    for _ in 0..3 { cursor.atom().unwrap(); cursor.spaces(); }
                    let read = cursor.string().unwrap().into_owned();
                    prop_assert_eq!(read, value);
                    prop_assert!(cursor.is_at_end());
                }
            }
        }
    }
}
