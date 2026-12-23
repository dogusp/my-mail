//! The transfer encodings of what is written, and which one a text gets.

use std::io::{self, Read, Write};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// The longest line of a message, without its line end (RFC 5322, 2.1.1).
pub(super) const MAX_LINE: usize = 998;
/// The longest line of an encoded text (RFC 2045, 6.7 and 6.8).
const MAX_ENCODED_LINE: usize = 76;
/// The bytes in one line of base64.
const LINE_BYTES: usize = MAX_ENCODED_LINE / 4 * 3;
/// How much of a file is read at once: whole lines.
const LINES_AT_ONCE: usize = 512;

/// How a text is written. All of them are ASCII in short lines, so that no server changes a byte of what
/// may be signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextEncoding {
    SevenBit,
    QuotedPrintable,
    Base64,
}

impl TextEncoding {
    /// The one for `text`, whose lines end in CRLF: as it is when nothing can go wrong with it,
    /// otherwise the shorter of the two others.
    pub(super) fn of(text: &str) -> Self {
        let is_safe = text.split("\r\n").all(|line| {
            line.len() <= MAX_LINE
                && line.bytes().all(|byte| matches!(byte, b' '..=b'~' | b'\t'))
                // Some server on the way takes the first away, and some mailbox changes the second.
                && !line.ends_with([' ', '\t'])
                && !line.starts_with("From ")
        });
        if is_safe {
            return Self::SevenBit;
        }
        let escaped = text.bytes().filter(|byte| needs_escape(*byte)).count();
        // Quoted-printable takes three for one, base64 four for three.
        if escaped * 2 <= text.len() / 3 {
            Self::QuotedPrintable
        } else {
            Self::Base64
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::SevenBit => "7bit",
            Self::QuotedPrintable => "quoted-printable",
            Self::Base64 => "base64",
        }
    }

    pub(super) fn write(self, text: &str, out: &mut dyn Write) -> io::Result<()> {
        match self {
            Self::SevenBit => out.write_all(text.as_bytes()),
            Self::QuotedPrintable => out.write_all(quoted_printable(text).as_bytes()),
            Self::Base64 => write_base64(&mut text.as_bytes(), out),
        }
    }
}

const fn needs_escape(byte: u8) -> bool {
    !matches!(byte, b' '..=b'<' | b'>'..=b'~' | b'\t' | b'\r' | b'\n')
}

/// Quoted-printable of a text whose lines end in CRLF. A character is never cut by the end of a line,
/// which RFC 2045 allows and some programs show as two question marks.
fn quoted_printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (index, line) in text.split("\r\n").enumerate() {
        if index > 0 {
            out.push_str("\r\n");
        }
        let mut width = 0;
        let mut characters = line.char_indices().peekable();
        let mut buffer = [0; 4];
        while let Some((at, character)) = characters.next() {
            let bytes = character.encode_utf8(&mut buffer).as_bytes();
            let is_last = characters.peek().is_none();
            let is_escaped = bytes.iter().any(|byte| needs_escape(*byte))
                || matches!(character, '\r' | '\n')
                || is_last && matches!(character, ' ' | '\t')
                // A line of one dot ends a message in SMTP, and "From " begins one in an mbox.
                || width == 0 && (character == '.' || line[at..].starts_with("From "));
            let length = if is_escaped { 3 * bytes.len() } else { 1 };
            // The last character of the line needs no room for the soft break.
            let room = MAX_ENCODED_LINE - usize::from(!is_last);
            if width + length > room {
                out.push_str("=\r\n");
                width = 0;
            }
            if is_escaped {
                for byte in bytes {
                    out.push('=');
                    out.push(hex(byte >> 4));
                    out.push(hex(byte & 0xf));
                }
            } else {
                out.push(character);
            }
            width += length;
        }
    }
    out
}

/// A hexadecimal digit in upper case.
pub(super) fn hex(nibble: u8) -> char {
    char::from_digit(u32::from(nibble), 16)
        .unwrap_or('0')
        .to_ascii_uppercase()
}

/// Writes what `source` holds as base64 in lines of 76 characters, the last without a line end.
pub(super) fn write_base64(source: &mut dyn Read, out: &mut dyn Write) -> io::Result<()> {
    let mut buffer = vec![0; LINE_BYTES * LINES_AT_ONCE];
    let mut lines = String::new();
    let mut is_first = true;
    loop {
        let length = read_full(source, &mut buffer)?;
        lines.clear();
        for line in buffer[..length].chunks(LINE_BYTES) {
            if !std::mem::take(&mut is_first) {
                lines.push_str("\r\n");
            }
            STANDARD.encode_string(line, &mut lines);
        }
        out.write_all(lines.as_bytes())?;
        if length < buffer.len() {
            return Ok(());
        }
    }
}

/// Fills `buffer` as far as `source` goes.
pub(super) fn read_full(source: &mut dyn Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut length = 0;
    while length < buffer.len() {
        match source.read(&mut buffer[length..]) {
            Ok(0) => break,
            Ok(read) => length += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(length)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::transfer::TransferEncoding;

    #[test]
    fn a_text_gets_the_encoding_that_suits_it() {
        for (text, encoding) in [
            ("Hello\r\n", TextEncoding::SevenBit),
            ("", TextEncoding::SevenBit),
            (
                "Grüße aus Zürich und noch mehr davon",
                TextEncoding::QuotedPrintable,
            ),
            ("Bye\r\n-- \r\nMara", TextEncoding::QuotedPrintable),
            (
                "From here it goes on, and on",
                TextEncoding::QuotedPrintable,
            ),
            (
                "a\0b and some more text here",
                TextEncoding::QuotedPrintable,
            ),
            ("Привет", TextEncoding::Base64),
            ("日本語", TextEncoding::Base64),
            (&"a".repeat(998), TextEncoding::SevenBit),
            (&"a".repeat(999), TextEncoding::QuotedPrintable),
        ] {
            assert_eq!(TextEncoding::of(text), encoding, "{text}");
        }
    }

    #[test]
    fn quoted_printable_is_written() {
        assert_eq!(
            quoted_printable("a=b é \r\nFrom x\r\n.\r\n\tz\t"),
            "a=3Db =C3=A9=20\r\n=46rom x\r\n=2E\r\n\tz=09"
        );
        let long = quoted_printable(&"é".repeat(40));
        assert!(long.split("\r\n").all(|line| line.len() <= 76));
        assert!(long.starts_with(&("=C3=A9".repeat(12) + "=\r\n")));
        assert_eq!(quoted_printable(&"a".repeat(76)), "a".repeat(76));
    }

    #[test]
    fn a_file_is_written_in_lines() {
        for length in [0, 1, 56, 57, 58, 57 * 512, 57 * 512 + 1] {
            let bytes = vec![7; length];
            let mut out = Vec::new();
            write_base64(&mut bytes.as_slice(), &mut out).unwrap();
            assert!(!out.ends_with(b"\n"));
            assert!(
                out.split(|byte| *byte == b'\n')
                    .all(|line| line.len() <= 77)
            );
            assert_eq!(TransferEncoding::Base64.decode(&out), bytes);
        }
    }

    proptest! {
        #[test]
        fn a_text_comes_back(text in "([a .=\té\0-]|From |\r\n|日本){0,60}") {
            for encoding in [TextEncoding::QuotedPrintable, TextEncoding::Base64] {
                let mut out = Vec::new();
                encoding.write(&text, &mut out).unwrap();
                prop_assert!(out.is_ascii());
                let written = String::from_utf8(out.clone()).unwrap();
                prop_assert!(written.split("\r\n").all(|line| line.len() <= 76 && line != "."));
                prop_assert!(!written.replace("\r\n", "").contains(['\r', '\n']));
                let read = TransferEncoding::of_label(encoding.name()).decode(&out);
                prop_assert_eq!(String::from_utf8(read).unwrap(), text.clone());
            }
        }
    }
}
