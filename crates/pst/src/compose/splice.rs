//! Putting files into a message while it is written.
//!
//! The writer of messages takes files that are in memory or on a disk; these are in neither, and too large for the
//! first. So it gets a short stand-in for each, which it writes as one line that nothing else in the message can be,
//! and that line is replaced by the file here.

use std::io::{self, Read, Seek, Write};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest as _, Sha256};

use super::Composer;
use super::files::Part;
use crate::error::Fault;

/// The bytes that make one full line of base64, and that line's length.
const LINE_BYTES: usize = 57;
const LINE: usize = 76;
/// How many of those bytes are the same in all stand-ins of a message.
const MARK: usize = 48;
/// How many characters those make.
const MARK_LINE: usize = MARK / 3 * 4;
/// How many lines are written at once.
const LINES_AT_ONCE: usize = 512;

/// What the stand-ins of a message begin with. It is made from the content of the message, which cannot hold its
/// own checksum.
#[derive(Debug, Clone)]
pub(super) struct Mark {
    bytes: [u8; MARK],
    line: String,
}

impl Mark {
    pub(super) fn new(seed: &[u8; 32]) -> Self {
        let mut bytes = [0; MARK];
        for (index, part) in bytes.chunks_mut(32).enumerate() {
            let mut hash = Sha256::new();
            hash.update(b"stand-in");
            hash.update(seed);
            hash.update(index.to_le_bytes());
            part.copy_from_slice(&hash.finalize()[..part.len()]);
        }
        Self {
            bytes,
            line: STANDARD.encode(bytes),
        }
    }

    /// The bytes that stand for the file with this number, and become one line of base64.
    pub(super) fn stand_in(&self, index: usize) -> Vec<u8> {
        let mut bytes = self.bytes.to_vec();
        bytes.extend(format!("{index:09}").bytes().take(LINE_BYTES - MARK));
        bytes
    }

    /// That line.
    pub(super) fn line(&self, index: usize) -> String {
        STANDARD.encode(self.stand_in(index))
    }

    /// The number in the rest of such a line.
    fn index(rest: &[u8]) -> Option<usize> {
        let digits = STANDARD.decode(rest).ok()?;
        std::str::from_utf8(&digits).ok()?.parse().ok()
    }
}

/// Writes what goes through, and a file for each of its stand-ins.
pub(super) struct Splice<'a, 'b, R> {
    out: &'a mut dyn Write,
    composer: &'a mut Composer<'b, R>,
    parts: &'a [Part],
    mark: &'a Mark,
    depth: usize,
    is_line_start: bool,
    /// The start of a line that may be a stand-in.
    held: Vec<u8>,
    /// What kept a file from being written.
    fault: Option<Fault>,
}

impl<'a, 'b, R: Read + Seek> Splice<'a, 'b, R> {
    pub(super) fn new(
        out: &'a mut dyn Write,
        composer: &'a mut Composer<'b, R>,
        parts: &'a [Part],
        mark: &'a Mark,
        depth: usize,
    ) -> Self {
        Self {
            out,
            composer,
            parts,
            mark,
            depth,
            is_line_start: true,
            held: Vec::new(),
            fault: None,
        }
    }

    /// Writes what is still held, and says what went wrong with a file.
    pub(super) fn finish(mut self) -> Option<Fault> {
        if self.fault.is_none()
            && let Err(error) = self.out.write_all(&self.held)
        {
            self.fault = Some(Fault::Output(error));
        }
        self.fault
    }

    /// How many bytes from the start of `line` are the stand-ins' line, up to its length.
    fn is_start(&self, line: &[u8]) -> bool {
        let length = line.len().min(MARK_LINE);
        self.mark.line.as_bytes().starts_with(&line[..length])
    }

    fn replace(&mut self, line: &[u8]) -> io::Result<()> {
        let part = Mark::index(&line[MARK_LINE..]).and_then(|index| self.parts.get(index));
        let Some(part) = part else {
            return self.out.write_all(line);
        };
        self.composer
            .write_part(part, self.depth, self.out)
            .map_err(|fault| {
                self.fault = Some(fault);
                io::Error::other("a file could not be written")
            })
    }

    fn take(&mut self, bytes: &[u8]) -> io::Result<()> {
        // What was held is the start of a line and short, and this happens once for each line that is cut.
        let joined;
        let bytes = if self.held.is_empty() {
            bytes
        } else {
            self.held.extend_from_slice(bytes);
            joined = std::mem::take(&mut self.held);
            joined.as_slice()
        };
        let mut written = 0;
        let mut at = 0;
        loop {
            if self.is_line_start && self.is_start(&bytes[at..]) {
                self.out.write_all(&bytes[written..at])?;
                let Some(line) = bytes.get(at..at + LINE) else {
                    self.held = bytes[at..].to_vec();
                    return Ok(());
                };
                self.replace(line)?;
                at += LINE;
                written = at;
            }
            self.is_line_start = false;
            let Some(end) = bytes[at..].iter().position(|byte| *byte == b'\n') else {
                break;
            };
            at += end + 1;
            self.is_line_start = true;
            if at == bytes.len() {
                break;
            }
        }
        self.out.write_all(&bytes[written..])
    }
}

impl<R: Read + Seek> Write for Splice<'_, '_, R> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.is_empty() {
            self.take(bytes)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Writes base64 in lines, without an end after the last one, as the writer of messages does.
pub(super) struct Base64<'a> {
    out: &'a mut dyn Write,
    held: Vec<u8>,
    lines: String,
    is_first: bool,
}

impl<'a> Base64<'a> {
    pub(super) fn new(out: &'a mut dyn Write) -> Self {
        Self {
            out,
            held: Vec::with_capacity(LINE_BYTES * LINES_AT_ONCE),
            lines: String::new(),
            is_first: true,
        }
    }

    fn encode(&mut self) -> io::Result<()> {
        self.lines.clear();
        for line in self.held.chunks(LINE_BYTES) {
            if !std::mem::take(&mut self.is_first) {
                self.lines.push_str("\r\n");
            }
            STANDARD.encode_string(line, &mut self.lines);
        }
        self.held.clear();
        self.out.write_all(self.lines.as_bytes())
    }

    /// Writes the last lines.
    pub(super) fn finish(mut self) -> io::Result<()> {
        self.encode()
    }
}

impl Write for Base64<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let room = LINE_BYTES * LINES_AT_ONCE - self.held.len();
        let taken = &bytes[..bytes.len().min(room)];
        self.held.extend_from_slice(taken);
        if taken.len() == room {
            self.encode()?;
        }
        Ok(taken.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_in_lines() {
        for length in [
            0,
            1,
            57,
            58,
            LINE_BYTES * LINES_AT_ONCE,
            LINE_BYTES * LINES_AT_ONCE + 1,
        ] {
            let bytes = (0..length)
                .map(|at| at.to_le_bytes()[0])
                .collect::<Vec<_>>();
            for step in [1, 100, usize::MAX] {
                let mut out = Vec::new();
                let mut lines = Base64::new(&mut out);
                for chunk in bytes.chunks(step) {
                    lines.write_all(chunk).unwrap();
                }
                lines.finish().unwrap();
                let text = String::from_utf8(out).unwrap();
                assert!(text.split("\r\n").all(|line| line.len() <= LINE));
                assert!(!text.ends_with("\r\n"));
                assert_eq!(STANDARD.decode(text.replace("\r\n", "")).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn a_stand_in_is_one_line() {
        let mark = Mark::new(&[7; 32]);
        for index in [0, 1, 9_999] {
            assert_eq!(mark.stand_in(index).len(), LINE_BYTES);
            let line = mark.line(index);
            assert_eq!(line.len(), LINE);
            assert!(line.starts_with(&mark.line));
            assert_eq!(Mark::index(&line.as_bytes()[MARK_LINE..]), Some(index));
        }
        assert_ne!(Mark::new(&[8; 32]).line, mark.line);
        assert_eq!(Mark::index(b"AAAAAAAAAAAA"), None);
    }

    /// A file with a message whose properties nobody needs here.
    fn composer_of(
        ndb: &mut crate::ndb::Ndb<std::io::Cursor<Vec<u8>>>,
    ) -> Composer<'_, std::io::Cursor<Vec<u8>>> {
        Composer {
            ndb,
            options: crate::Options::default(),
            losses: Vec::new(),
            parts: 0,
            messages: 0,
            salt: [0; 32],
            content_type: crate::compose::Named::NotLookedUp,
            read_html: 0,
            absent: Sha256::new(),
            content: None,
        }
    }

    fn part(bytes: &[u8]) -> Part {
        Part {
            name: my_mail_model::SafeFileName::new("a"),
            media_type: my_mail_mime::MediaType::octet_stream(),
            full_type: None,
            content_id: None,
            is_in_text: false,
            source: crate::compose::files::Source::Bytes(bytes.to_vec()),
        }
    }

    #[test]
    fn stand_ins_are_found_however_they_are_written() {
        let layout = crate::maker::Layout::Unicode;
        let file = crate::maker::File::new(layout, crate::maker::Coding::None).make();
        let mut pst =
            crate::Pst::open(std::io::Cursor::new(file.bytes), crate::Options::default()).unwrap();
        let mark = Mark::new(&[1; 32]);
        let parts = [part(b"first"), part(b"second")];
        let (start, one, two) = (&mark.line[..30], mark.line(0), mark.line(1));
        // One in the middle of a line is none, nor is a start alone, nor one of a file that is not there.
        let three = mark.line(2);
        let text =
            format!("{one}\r\n--a\r\n{two}\r\n\nx{one}\n{start}\r\n{three}\r\n{one}{two}\n{start}");
        let (first, second) = (STANDARD.encode("first"), STANDARD.encode("second"));
        let expected = format!(
            "{first}\r\n--a\r\n{second}\r\n\nx{one}\n{start}\r\n{three}\r\n{first}{two}\n{start}"
        );
        for step in 1..=text.len() {
            let (mut out, mut composer) = (Vec::new(), composer_of(&mut pst.ndb));
            let mut splice = Splice::new(&mut out, &mut composer, &parts, &mark, 0);
            for bytes in text.as_bytes().chunks(step) {
                assert_eq!(splice.write(bytes).unwrap(), bytes.len());
            }
            assert_eq!(splice.write(&[]).unwrap(), 0);
            splice.flush().unwrap();
            assert!(splice.finish().is_none());
            assert_eq!(String::from_utf8(out).unwrap(), expected, "{step}");
        }
        // What is held at the end can fail too.
        let (mut full, mut composer) = (&mut [0_u8; 4][..], composer_of(&mut pst.ndb));
        let mut splice = Splice::new(&mut full, &mut composer, &parts, &mark, 0);
        splice.write_all(start.as_bytes()).unwrap();
        assert!(matches!(splice.finish(), Some(Fault::Output(_))));
    }
}
