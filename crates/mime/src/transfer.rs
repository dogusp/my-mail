//! Transfer encodings, undone piece by piece, so that a large file is never in memory twice.
//!
//! Broken encodings are read as other mail programs read them: what is not base64 is skipped, what is
//! no quoted-printable escape stays as it is.

use std::io::{self, Write};

/// How much is collected before it is written.
const BUFFER: usize = 32 * 1024;
/// White space at the end of a quoted-printable line that is held back, because it is dropped there
/// (RFC 2045, 6.7, rule 3). A longer run is no line's padding.
const MAX_PADDING: usize = 1024;
/// The longest line of uuencoded data: a length, 60 characters and what some programs add. The rest
/// of a longer one is no data.
const MAX_UU_LINE: usize = 128;
/// Marks a byte that is not in the base64 alphabet.
const SKIP: u8 = 0xff;

const SEXTETS: [u8; 256] = {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut table = [SKIP; 256];
    let mut value = 0;
    while value < 64 {
        // `value` is below 64, so the cast keeps it.
        #[allow(clippy::cast_possible_truncation)]
        {
            table[alphabet[value] as usize] = value as u8;
        }
        value += 1;
    }
    table
};

/// How the body of a part is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TransferEncoding {
    /// Not at all: `7bit`, `8bit`, `binary`, nothing, or a name nobody knows.
    #[default]
    Identity,
    /// `quoted-printable`.
    QuotedPrintable,
    /// `base64`.
    Base64,
    /// `x-uuencode`, from before MIME.
    Uuencode,
}

impl TransferEncoding {
    /// The encoding a `Content-Transfer-Encoding` header, or IMAP's `BODYSTRUCTURE`, names.
    #[must_use]
    pub fn of_label(label: &str) -> Self {
        // Some programs write more than the name.
        let name = label
            .split(['(', ';'])
            .find(|part| !part.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .trim_matches('"')
            .to_ascii_lowercase();
        match name.as_str() {
            "quoted-printable" => Self::QuotedPrintable,
            "base64" => Self::Base64,
            "x-uuencode" | "x-uue" | "uuencode" => Self::Uuencode,
            _ => Self::Identity,
        }
    }

    /// `bytes` without the encoding.
    #[must_use]
    pub fn decode(self, bytes: &[u8]) -> Vec<u8> {
        let mut decoder = TransferDecoder::new(self, Vec::new());
        // Writing into a `Vec` cannot fail.
        let _ = decoder.write_all(bytes);
        decoder.finish().unwrap_or_default()
    }
}

/// Takes encoded bytes in pieces of any size and writes them decoded. [`finish`](Self::finish) writes the
/// last of them.
pub struct TransferDecoder<W: Write> {
    out: W,
    buffer: Vec<u8>,
    state: State,
}

enum State {
    Identity,
    Quoted(Quoted),
    Base64(Sextets),
    Uu(Uu),
}

impl<W: Write> TransferDecoder<W> {
    /// Undoes `encoding` and writes to `out`.
    pub fn new(encoding: TransferEncoding, out: W) -> Self {
        Self {
            out,
            buffer: Vec::new(),
            state: match encoding {
                TransferEncoding::Identity => State::Identity,
                TransferEncoding::QuotedPrintable => State::Quoted(Quoted::default()),
                TransferEncoding::Base64 => State::Base64(Sextets::default()),
                TransferEncoding::Uuencode => State::Uu(Uu::default()),
            },
        }
    }

    /// Writes what is left and gives back what was written to.
    ///
    /// # Errors
    /// When writing fails.
    pub fn finish(mut self) -> io::Result<W> {
        match &mut self.state {
            State::Identity => {}
            State::Quoted(quoted) => quoted.finish(&mut self.buffer),
            State::Base64(sextets) => sextets.end_group(&mut self.buffer),
            State::Uu(uu) => uu.line_end(&mut self.buffer),
        }
        self.out.write_all(&self.buffer)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for TransferDecoder<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        if matches!(self.state, State::Identity) {
            return self.out.write_all(bytes);
        }
        for piece in bytes.chunks(BUFFER) {
            match &mut self.state {
                State::Identity => {}
                State::Quoted(quoted) => quoted.push(piece, &mut self.buffer),
                State::Base64(sextets) => sextets.push(piece, &mut self.buffer),
                State::Uu(uu) => uu.push(piece, &mut self.buffer),
            }
            if self.buffer.len() >= BUFFER {
                self.out.write_all(&self.buffer)?;
                self.buffer.clear();
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.write_all(&self.buffer)?;
        self.buffer.clear();
        self.out.flush()
    }
}

/// Base64: the characters of a group that is not complete.
#[derive(Default)]
struct Sextets {
    bits: u32,
    count: u8,
}

impl Sextets {
    fn push(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        let mut rest = bytes;
        while !rest.is_empty() {
            if self.count == 0 {
                // Whole groups, which is nearly everything.
                while let Some(([a, b, c, d], after)) = rest.split_first_chunk::<4>() {
                    let [a, b, c, d] = [a, b, c, d].map(|byte| SEXTETS[usize::from(*byte)]);
                    if (a | b | c | d) & 0xc0 != 0 {
                        break;
                    }
                    out.extend_from_slice(&[a << 2 | b >> 4, b << 4 | c >> 2, c << 6 | d]);
                    rest = after;
                }
            }
            let Some((byte, after)) = rest.split_first() else {
                break;
            };
            rest = after;
            if *byte == b'=' {
                // The end of the data; some programs put several after each other.
                self.end_group(out);
                continue;
            }
            let sextet = SEXTETS[usize::from(*byte)];
            if sextet == SKIP {
                continue;
            }
            self.bits = self.bits << 6 | u32::from(sextet);
            self.count += 1;
            if self.count == 4 {
                out.extend_from_slice(&self.bits.to_be_bytes()[1..]);
                (self.bits, self.count) = (0, 0);
            }
        }
    }

    /// What an incomplete group holds.
    fn end_group(&mut self, out: &mut Vec<u8>) {
        match self.count {
            2 => out.extend_from_slice(&(self.bits << 12).to_be_bytes()[1..2]),
            3 => out.extend_from_slice(&(self.bits << 6).to_be_bytes()[1..3]),
            // One character is not even a byte.
            _ => {}
        }
        (self.bits, self.count) = (0, 0);
    }
}

/// Quoted-printable: where in an escape or a line end it is.
#[derive(Default)]
struct Quoted {
    at: QuotedAt,
    /// White space that is dropped if the line ends here.
    padding: Vec<u8>,
}

#[derive(Default, Clone, Copy)]
enum QuotedAt {
    #[default]
    Text,
    /// After a CR.
    Cr,
    /// After `=`.
    Equals,
    /// After `=` and a hexadecimal digit.
    Digit(u8),
    /// After `=` and white space, which is a soft line break if the line ends here.
    SoftPadding,
    /// The same, after a CR.
    SoftCr,
}

impl Quoted {
    fn push(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        let mut rest = bytes;
        while !rest.is_empty() {
            if matches!(self.at, QuotedAt::Text) {
                // Ordinary characters, which is nearly everything.
                let plain = rest
                    .iter()
                    .position(|byte| matches!(byte, b'=' | b'\r' | b'\n' | b' ' | b'\t'))
                    .unwrap_or(rest.len());
                if plain > 0 {
                    out.append(&mut self.padding);
                    out.extend_from_slice(&rest[..plain]);
                    rest = &rest[plain..];
                }
            }
            let Some((byte, after)) = rest.split_first() else {
                break;
            };
            rest = after;
            self.byte(*byte, out);
        }
    }

    fn byte(&mut self, byte: u8, out: &mut Vec<u8>) {
        // Twice at most for one byte: what is no escape is written, and the byte is text again.
        loop {
            match (self.at, byte) {
                (QuotedAt::Text, b' ' | b'\t') => {
                    if self.padding.len() >= MAX_PADDING {
                        out.append(&mut self.padding);
                    }
                    self.padding.push(byte);
                }
                (QuotedAt::Text, b'\r') => self.at = QuotedAt::Cr,
                (QuotedAt::Text, b'\n') => {
                    self.padding.clear();
                    out.push(b'\n');
                }
                (QuotedAt::Text, b'=') => {
                    out.append(&mut self.padding);
                    self.at = QuotedAt::Equals;
                }
                (QuotedAt::Text, _) => {
                    out.append(&mut self.padding);
                    out.push(byte);
                }
                (QuotedAt::Cr, b'\n') => {
                    self.padding.clear();
                    out.extend_from_slice(b"\r\n");
                    self.at = QuotedAt::Text;
                }
                (QuotedAt::Equals | QuotedAt::SoftPadding, b'\r') => {
                    self.at = QuotedAt::SoftCr;
                }
                (QuotedAt::Equals | QuotedAt::SoftPadding | QuotedAt::SoftCr, b'\n') => {
                    self.padding.clear();
                    self.at = QuotedAt::Text;
                }
                (QuotedAt::Equals | QuotedAt::SoftPadding, b' ' | b'\t')
                    if self.padding.len() < MAX_PADDING =>
                {
                    self.padding.push(byte);
                    self.at = QuotedAt::SoftPadding;
                }
                (QuotedAt::Equals, _) if byte.is_ascii_hexdigit() => {
                    self.at = QuotedAt::Digit(byte);
                }
                (QuotedAt::Digit(first), _) if byte.is_ascii_hexdigit() => {
                    out.push(nibble(first) << 4 | nibble(byte));
                    self.at = QuotedAt::Text;
                }
                _ => {
                    self.no_escape(out);
                    continue;
                }
            }
            return;
        }
    }

    /// Writes what began like an escape or a line end and is none.
    fn no_escape(&mut self, out: &mut Vec<u8>) {
        match self.at {
            QuotedAt::Text => {}
            QuotedAt::Cr => {
                out.append(&mut self.padding);
                out.push(b'\r');
            }
            QuotedAt::Equals => out.push(b'='),
            QuotedAt::Digit(first) => out.extend_from_slice(&[b'=', first]),
            QuotedAt::SoftPadding => {
                out.push(b'=');
                out.append(&mut self.padding);
            }
            QuotedAt::SoftCr => {
                out.push(b'=');
                out.append(&mut self.padding);
                out.push(b'\r');
            }
        }
        self.at = QuotedAt::Text;
    }

    fn finish(&mut self, out: &mut Vec<u8>) {
        match self.at {
            // The end of the text is the end of a line.
            QuotedAt::Text | QuotedAt::Equals | QuotedAt::SoftPadding | QuotedAt::SoftCr => {}
            QuotedAt::Cr => out.push(b'\r'),
            QuotedAt::Digit(first) => out.extend_from_slice(&[b'=', first]),
        }
        self.padding.clear();
        self.at = QuotedAt::Text;
    }
}

/// The value of a hexadecimal digit.
const fn nibble(digit: u8) -> u8 {
    match digit {
        b'0'..=b'9' => digit - b'0',
        b'a'..=b'f' => digit - b'a' + 10,
        b'A'..=b'F' => digit - b'A' + 10,
        _ => 0,
    }
}

/// How many bytes of a uuencoded file may be told by the lengths of its lines alone. They stand for zeros
/// whose spaces some program took away; without a limit a short text would be a huge file.
const MAX_UU_ZEROS: usize = 1024 * 1024;

/// Uuencode: the line it is in, whether the data began, and how many zeros were added.
#[derive(Default)]
struct Uu {
    line: Vec<u8>,
    is_data: bool,
    zeros: usize,
}

impl Uu {
    fn push(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let room = MAX_UU_LINE - self.line.len();
            let text = piece.strip_suffix(b"\n").unwrap_or(piece);
            self.line.extend_from_slice(&text[..text.len().min(room)]);
            if piece.ends_with(b"\n") {
                self.line_end(out);
            }
        }
    }

    fn line_end(&mut self, out: &mut Vec<u8>) {
        let line = self.line.trim_ascii_end();
        if !self.is_data {
            self.is_data = line.starts_with(b"begin ");
        } else if line == b"end" {
            self.is_data = false;
        } else if let Some((length, data)) = line.split_first() {
            let value = |byte: Option<&u8>| byte.map_or(0, |byte| byte.wrapping_sub(b' ') & 0x3f);
            let length = usize::from(value(Some(length)));
            let written = (data.len() * 3).div_ceil(4);
            let added = length.saturating_sub(written);
            let length = if self.zeros + added > MAX_UU_ZEROS {
                length.min(written)
            } else {
                self.zeros += added;
                length
            };
            let start = out.len();
            // Spaces at the end of a line, which stand for zero, may be gone.
            for group in 0..length.div_ceil(3) {
                let [a, b, c, d] = [0, 1, 2, 3].map(|at| value(data.get(group * 4 + at)));
                out.extend_from_slice(&[a << 2 | b >> 4, b << 4 | c >> 2, c << 6 | d]);
            }
            out.truncate(start + length);
        }
        self.line.clear();
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use proptest::prelude::*;

    use super::*;

    const ALL: [TransferEncoding; 4] = [
        TransferEncoding::Identity,
        TransferEncoding::QuotedPrintable,
        TransferEncoding::Base64,
        TransferEncoding::Uuencode,
    ];

    fn quoted(text: &str) -> String {
        String::from_utf8(TransferEncoding::QuotedPrintable.decode(text.as_bytes())).unwrap()
    }

    fn base64(text: &str) -> Vec<u8> {
        TransferEncoding::Base64.decode(text.as_bytes())
    }

    #[test]
    fn labels_are_read_generously() {
        for (label, encoding) in [
            ("7bit", TransferEncoding::Identity),
            ("", TransferEncoding::Identity),
            ("x-unknown", TransferEncoding::Identity),
            ("BASE64", TransferEncoding::Base64),
            (" \"base64\"; x", TransferEncoding::Base64),
            (
                "Quoted-Printable (rfc2045)",
                TransferEncoding::QuotedPrintable,
            ),
            ("x-uue", TransferEncoding::Uuencode),
        ] {
            assert_eq!(TransferEncoding::of_label(label), encoding, "{label}");
        }
    }

    #[test]
    fn a_length_alone_makes_no_huge_file() {
        let zeros = |lines: usize| {
            let text = format!("begin 644 a\n{}", "M\n".repeat(lines));
            TransferEncoding::Uuencode.decode(text.as_bytes())
        };
        // Zeros whose spaces were taken away.
        assert_eq!(zeros(100), [0; 4500]);
        let large = zeros(500_000).len();
        assert!(large <= MAX_UU_ZEROS && large > MAX_UU_ZEROS - 45);
        // What is there is read after that too.
        let text = format!("begin 644 a\n{}#0V%T\n", "M\n".repeat(100_000));
        assert!(
            TransferEncoding::Uuencode
                .decode(text.as_bytes())
                .ends_with(b"Cat")
        );
    }

    #[test]
    fn quoted_printable_is_undone() {
        for (text, expected) in [
            ("a=20b=C3=A9=c3=a9", "a béé"),
            ("a=\r\nb=\nc", "abc"),
            ("a= \t\r\nb", "ab"),
            ("a  \r\nb\t\n", "a\r\nb\n"),
            ("a =20\r\n", "a  \r\n"),
            ("a =\r\n b", "a  b"),
            ("end =", "end "),
            ("end  ", "end"),
            // No escapes.
            ("1=2", "1=2"),
            ("a=zz=4", "a=zz=4"),
            ("a= b", "a= b"),
            ("a==20", "a= "),
            ("a\rb \rc", "a\rb \rc"),
            ("a=\rb", "a=\rb"),
            ("a\r", "a\r"),
            ("=", ""),
            ("= \r", ""),
        ] {
            assert_eq!(quoted(text), expected, "{text:?}");
        }
        // A run of spaces longer than a line's padding is text.
        let long = " ".repeat(5000);
        assert_eq!(quoted(&format!("{long}x")), format!("{long}x"));
        assert!(quoted(&format!("={long}\r\n")).len() > 3000);
    }

    #[test]
    fn base64_is_undone() {
        for (text, expected) in [
            ("aGVsbG8=", &b"hello"[..]),
            ("aGVs\r\nbG8=\r\n", b"hello"),
            ("aG Vs!bG8", b"hello"),
            ("aGVsbG8", b"hello"),
            ("aA==", b"h"),
            // One after the other.
            ("aA==aGU=aGVs", b"hhehel"),
            ("aGVsb", b"hel"),
            ("====", b""),
            ("", b""),
        ] {
            assert_eq!(base64(text), expected, "{text:?}");
        }
    }

    #[test]
    fn uuencode_is_undone() {
        let decode = |text: &str| TransferEncoding::Uuencode.decode(text.as_bytes());
        assert_eq!(
            decode("words\nbegin 644 cat.txt\r\n#0V%T\r\n`\r\nend\r\nmore\n"),
            b"Cat"
        );
        assert_eq!(decode("begin 644 x\n#0V%T"), b"Cat");
        // A line without the spaces at its end.
        assert_eq!(decode("begin 644 x\n#\n"), [0, 0, 0]);
        assert_eq!(decode("no data at all").len(), 0);
        assert!(decode(&format!("begin 1 x\n{}", "~".repeat(100_000))).len() < 100);
    }

    #[test]
    fn a_failure_to_write_is_told() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut decoder = TransferDecoder::new(TransferEncoding::Base64, Full);
        assert!(decoder.write_all(&vec![b'A'; 100_000]).is_err());
        let mut decoder = TransferDecoder::new(TransferEncoding::Base64, Full);
        decoder.write_all(b"AAAA").unwrap();
        assert!(decoder.flush().is_err());
        assert!(decoder.finish().is_err());
    }

    proptest! {
        #[test]
        fn the_size_of_the_pieces_makes_no_difference(
            text in prop_oneof!["[a=\r\n 4A]{0,40}", "begin 1 x\n[ -`\r\n]{0,60}"],
            size in 1_usize..9,
        ) {
            for encoding in ALL {
                let mut decoder = TransferDecoder::new(encoding, Vec::new());
                for piece in text.as_bytes().chunks(size) {
                    decoder.write_all(piece).unwrap();
                }
                prop_assert_eq!(decoder.finish().unwrap(), encoding.decode(text.as_bytes()));
            }
        }

        #[test]
        fn base64_comes_back(bytes in prop::collection::vec(any::<u8>(), 0..200), width in 1_usize..80) {
            let encoded = STANDARD.encode(&bytes);
            let lines = encoded.as_bytes().chunks(width).collect::<Vec<_>>().join(&b"\r\n"[..]);
            prop_assert_eq!(TransferEncoding::Base64.decode(&lines), bytes);
        }
    }
}
