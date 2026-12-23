//! OpenPGP written as text (RFC 9580, section 6).

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

use super::Refused;

/// What stands in the first line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Message,
    Signature,
    PublicKey,
    SecretKey,
}

impl Kind {
    fn words(self) -> &'static str {
        match self {
            Self::Message => "MESSAGE",
            Self::Signature => "SIGNATURE",
            Self::PublicKey => "PUBLIC KEY BLOCK",
            Self::SecretKey => "PRIVATE KEY BLOCK",
        }
    }
}

/// The most lines before the text itself, `Comment:` and the like.
const HEADERS: usize = 100;

/// Some programs leave bits at the end that count for nothing, or the filling.
const TEXT: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// The bytes, whether they were written as text or not. Only blank lines may stand around the text: anything else
/// there would be shown by nobody, or taken for a part of it. `many` allows several blocks one after the other, as
/// key files have them.
///
/// The check sum of the text is not looked at, as the standard says: it is no protection.
pub(super) fn bytes(input: &[u8], kind: Kind, many: bool) -> Result<Vec<u8>, Refused> {
    // No packet begins with a byte below 0x80, and no text with one above.
    if input.first().is_some_and(|first| first & 0x80 != 0) {
        return Ok(input.to_vec());
    }
    let begin = format!("-----BEGIN PGP {}-----", kind.words());
    let end = format!("-----END PGP {}-----", kind.words());
    let mut lines = input
        .split(|&byte| byte == b'\n')
        .map(<[u8]>::trim_ascii_end);
    let mut out = Vec::new();
    let mut blocks = 0;
    while let Some(line) = lines.by_ref().find(|line| !line.is_empty()) {
        if line != begin.as_bytes() {
            let other = line.starts_with(b"-----BEGIN PGP ") && blocks == 0;
            return Err(if other {
                Refused::SomethingElse
            } else {
                Refused::Damaged
            });
        }
        if blocks > 0 && !many {
            return Err(Refused::Damaged);
        }
        blocks += 1;
        let mut headers = 0;
        loop {
            let line = lines.next().ok_or(Refused::Damaged)?;
            if line.is_empty() {
                break;
            }
            headers += 1;
            if headers > HEADERS || !line.contains(&b':') {
                return Err(Refused::Damaged);
            }
        }
        let mut text = Vec::new();
        loop {
            let line = lines.next().ok_or(Refused::Damaged)?;
            if line == end.as_bytes() {
                break;
            }
            // The check sum: a line of its own that begins with "=".
            if line.first() != Some(&b'=') || line.len() != 5 {
                text.extend_from_slice(line);
            }
        }
        TEXT.decode_vec(&text, &mut out)
            .map_err(|_| Refused::Damaged)?;
    }
    if blocks == 0 {
        return Err(Refused::Damaged);
    }
    Ok(out)
}

/// The bytes as text. Without a check sum, which the standard no longer wants.
pub(super) fn write(bytes: &[u8], kind: Kind) -> Vec<u8> {
    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
    let words = kind.words();
    let mut out = Vec::with_capacity(text.len() + text.len() / 64 + 100);
    out.extend_from_slice(format!("-----BEGIN PGP {words}-----\n\n").as_bytes());
    for line in text.as_bytes().chunks(64) {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    out.extend_from_slice(format!("-----END PGP {words}-----\n").as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Vec<u8>, Refused> {
        bytes(text.as_bytes(), Kind::Message, false)
    }

    #[test]
    fn text_is_read_however_its_lines_end() {
        let text = "\r\n-----BEGIN PGP MESSAGE-----\r\nComment: a\r\nVersion: b\r\n\r\naGVs\r\nbG8=\r\n=AbCd\r\n-----END PGP MESSAGE-----\r\n\r\n";
        assert_eq!(read(text).unwrap(), b"hello");
        assert_eq!(read(&text.replace('\r', "")).unwrap(), b"hello");
        // Without the check sum, and without the filling.
        let text = "-----BEGIN PGP MESSAGE-----\n\naGVsbG8\n-----END PGP MESSAGE-----";
        assert_eq!(read(text).unwrap(), b"hello");
        assert_eq!(bytes(&[0xc1, 2], Kind::Message, false).unwrap(), [0xc1, 2]);
    }

    #[test]
    fn what_is_written_is_read_again() {
        for length in [0, 1, 47, 48, 49, 1000] {
            let bytes = vec![0xc1; length];
            let text = write(&bytes, Kind::Message);
            assert!(
                text.split(|byte| *byte == b'\n')
                    .all(|line| line.len() <= 64)
            );
            assert_eq!(super::bytes(&text, Kind::Message, false).unwrap(), bytes);
        }
    }

    #[test]
    fn what_stands_around_it_is_refused() {
        let good = "-----BEGIN PGP MESSAGE-----\n\naGVs\n-----END PGP MESSAGE-----\n";
        assert_eq!(read(good).unwrap(), b"hel");
        for bad in [
            String::new(),
            "\n\n".to_owned(),
            format!("text\n{good}"),
            format!("{good}text"),
            format!("{good}{good}"),
            good.replace("aGVs", "aG!s"),
            good.replace("\n\n", "\n"),
            good.replace("\n\n", "\nno header\n\n"),
            good.replace("\n\n", &format!("\n{}\n", "a: b\n".repeat(101))),
            good.replace("-----END PGP MESSAGE-----\n", ""),
            good.replace("END PGP MESSAGE", "END PGP SIGNATURE"),
            "-----BEGIN PGP MESSAGE-----\na: b".to_owned(),
        ] {
            assert_eq!(read(&bad), Err(Refused::Damaged), "{bad}");
        }
        let other = good.replace("MESSAGE", "SIGNATURE");
        assert_eq!(read(&other), Err(Refused::SomethingElse));
    }

    #[test]
    fn a_key_file_may_have_several_blocks() {
        let one =
            "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\naGVs\n-----END PGP PUBLIC KEY BLOCK-----\n";
        let read = bytes(one.repeat(2).as_bytes(), Kind::PublicKey, true);
        assert_eq!(read.unwrap(), b"helhel");
    }
}
