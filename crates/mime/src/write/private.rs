//! A message that is attached to another, without what only its sender may see.

use std::io::{self, BufRead, BufReader, Read};

/// The fields that are left out.
const PRIVATE: [&str; 4] = ["bcc", "resent-bcc", "x-my-mail-draft", "x-my-mail-note"];
/// How much of a line is looked at in one piece. The name of a field is at its start.
const PIECE: u64 = 8 * 1024;

/// Reads a message without the private fields of its header. Everything else stays byte for byte.
pub(super) struct WithoutPrivate<R> {
    source: BufReader<R>,
    /// What of the header is ready to be read, and how much of it was.
    ready: Vec<u8>,
    at: usize,
    is_header: bool,
    /// Whether the field that is being read is left out.
    is_private: bool,
    /// Whether the next piece begins a line.
    is_start: bool,
}

impl<R: Read> WithoutPrivate<R> {
    pub(super) fn new(source: R) -> Self {
        Self {
            source: BufReader::new(source),
            ready: Vec::new(),
            at: 0,
            is_header: true,
            is_private: false,
            is_start: true,
        }
    }

    /// Reads the next piece of the header that stays.
    fn header_piece(&mut self) -> io::Result<()> {
        self.at = 0;
        self.ready.clear();
        while self.is_header && self.ready.is_empty() {
            (&mut self.source)
                .take(PIECE)
                .read_until(b'\n', &mut self.ready)?;
            if self.ready.is_empty() {
                self.is_header = false;
                break;
            }
            let is_more = self.ready.starts_with(b" ") || self.ready.starts_with(b"\t");
            if self.is_start && !is_more {
                self.is_private = is_private(&self.ready);
            }
            if self.is_start && matches!(self.ready.as_slice(), b"\n" | b"\r\n") {
                self.is_header = false;
            }
            self.is_start = self.ready.ends_with(b"\n");
            if self.is_private {
                self.ready.clear();
            }
        }
        Ok(())
    }
}

fn is_private(line: &[u8]) -> bool {
    let Some(end) = line.iter().position(|byte| *byte == b':') else {
        return false;
    };
    let name = line[..end].trim_ascii();
    PRIVATE
        .iter()
        .any(|private| name.eq_ignore_ascii_case(private.as_bytes()))
}

/// Whether the header of a message names somebody in a `Bcc` field.
pub(super) fn has_bcc(source: impl Read) -> io::Result<bool> {
    let mut source = BufReader::new(source);
    let mut line = Vec::new();
    let (mut is_bcc, mut is_start) = (false, true);
    loop {
        line.clear();
        (&mut source).take(PIECE).read_until(b'\n', &mut line)?;
        if line.is_empty() || is_start && matches!(line.as_slice(), b"\n" | b"\r\n") {
            return Ok(false);
        }
        let is_more = !is_start || line.starts_with(b" ") || line.starts_with(b"\t");
        let mut value = line.as_slice();
        if !is_more {
            let end = line.iter().position(|byte| *byte == b':');
            let (name, rest) = line.split_at(end.unwrap_or(line.len()));
            let name = name.trim_ascii();
            is_bcc = end.is_some()
                && ["bcc", "resent-bcc"]
                    .iter()
                    .any(|own| name.eq_ignore_ascii_case(own.as_bytes()));
            value = rest.strip_prefix(b":").unwrap_or(rest);
        }
        if is_bcc && !value.trim_ascii().is_empty() {
            return Ok(true);
        }
        is_start = line.ends_with(b"\n");
    }
}

impl<R: Read> Read for WithoutPrivate<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.at == self.ready.len() {
            self.header_piece()?;
        }
        if self.at == self.ready.len() {
            return self.source.read(buffer);
        }
        let count = buffer.len().min(self.ready.len() - self.at);
        buffer[..count].copy_from_slice(&self.ready[self.at..self.at + count]);
        self.at += count;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> String {
        let mut out = String::new();
        WithoutPrivate::new(text.as_bytes())
            .read_to_string(&mut out)
            .unwrap();
        out
    }

    #[test]
    fn private_fields_are_left_out() {
        assert_eq!(
            read(
                "Bcc: a@x,\r\n\tb@x\r\nTo: c\r\n d\r\nBCC : e\r\nX-My-Mail-Draft: 1\r\nX-My-Mail-Note: e30=\r\n e30=\r\nResent-Bcc: f\r\nX: y\r\n\r\nBcc: text\r\n"
            ),
            "To: c\r\n d\r\nX: y\r\n\r\nBcc: text\r\n"
        );
        let long = format!(
            "To: {}\nBcc: {}\nX: y\n\nz",
            "a".repeat(20_000),
            "b:".repeat(20_000)
        );
        assert_eq!(
            read(&long),
            format!("To: {}\nX: y\n\nz", "a".repeat(20_000))
        );
    }

    #[test]
    fn a_bcc_is_found_in_the_header_only() {
        let long = format!("To: {}\nBcc: x\n\n", "a".repeat(20_000));
        for (text, expected) in [
            ("To: a\r\nBcc: b@x\r\n\r\n", true),
            ("BCC :\n b@x\n\n", true),
            ("Resent-Bcc: b", true),
            (long.as_str(), true),
            ("Bcc:\r\n \r\nTo: a\r\n\r\n", false),
            ("To: a\n\nBcc: b", false),
            ("Bccx: b\nTo: bcc: a\nbcc", false),
            ("", false),
        ] {
            assert_eq!(has_bcc(text.as_bytes()).unwrap(), expected, "{text}");
        }
    }

    #[test]
    fn everything_else_stays() {
        for text in [
            "",
            "X: y",
            "\r\nBcc: a",
            "no header\nBccx: a\n\nb",
            "a\r\n b\r\n\r\n\r\n",
        ] {
            assert_eq!(read(text), text);
        }
        assert_eq!(read("Bcc: a"), "");
    }
}
