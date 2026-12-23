//! Line ends: messages travel with CRLF, files on this computer have LF.

use std::io::{self, Write};

/// Writes every line end as CRLF: a LF gets the CR it lacks. A CR on its own is content and stays.
///
/// For a message from a file that goes to a server, and for checking a signature over a message that
/// was kept with the line ends of a Unix file: signatures are made over CRLF (RFC 8551, 3.1.1; RFC
/// 3156, 5).
pub struct CrlfWriter<W> {
    out: W,
    after_cr: bool,
}

impl<W: Write> CrlfWriter<W> {
    /// Writes to `out`.
    pub const fn new(out: W) -> Self {
        Self {
            out,
            after_cr: false,
        }
    }

    /// What was written to.
    pub fn into_inner(self) -> W {
        self.out
    }
}

impl<W: Write> Write for CrlfWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            if let Some(text) = line.strip_suffix(b"\n") {
                let has_cr = text.last().map_or(self.after_cr, |last| *last == b'\r');
                self.out.write_all(text)?;
                self.out.write_all(if has_cr { b"\n" } else { b"\r\n" })?;
                self.after_cr = false;
            } else {
                self.out.write_all(line)?;
                self.after_cr = line.last() == Some(&b'\r');
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// `text` with CRLF at the end of every line; a CR on its own is a line end too. For text of ours.
pub(crate) fn with_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 32);
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                characters.next_if_eq(&'\n');
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            _ => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn converted<'a>(pieces: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
        let mut writer = CrlfWriter::new(Vec::new());
        for piece in pieces {
            assert_eq!(writer.write(piece).unwrap(), piece.len());
        }
        writer.flush().unwrap();
        writer.into_inner()
    }

    #[test]
    fn a_line_end_becomes_crlf_once() {
        assert_eq!(
            converted([&b"a\nb\r\nc\rd\n\n"[..]]),
            b"a\r\nb\r\nc\rd\r\n\r\n"
        );
        // The CR came with the piece before.
        assert_eq!(converted([&b"a\r"[..], b"\nb\r", b"c\n"]), b"a\r\nb\rc\r\n");
        assert_eq!(with_crlf("a\nb\r\nc\rd"), "a\r\nb\r\nc\r\nd");
    }

    proptest! {
        #[test]
        fn pieces_make_no_difference(text in "[a\r\n]{0,24}", at in 0_usize..24) {
            let bytes = text.as_bytes();
            let (start, end) = bytes.split_at(at.min(bytes.len()));
            let whole = converted([bytes]);
            prop_assert_eq!(&converted([start, end]), &whole);
            prop_assert_eq!(converted([&whole[..]]), whole);
        }
    }
}
