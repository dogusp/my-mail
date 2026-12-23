//! Text in the charset it was written in.
//!
//! The label is a claim: it can be missing, unknown or wrong. What other mail programs do is done
//! here, so that a message reads the same as there.

use std::borrow::Cow;
use std::fmt;

use encoding_rs::{
    BIG5, EUC_KR, Encoding, GBK, ISO_2022_JP, REPLACEMENT, SHIFT_JIS, UTF_8, WINDOWS_874,
    WINDOWS_1252, X_USER_DEFINED,
};

use crate::transfer::TransferEncoding;

/// How far into HTML a `<meta charset>` is looked for, as browsers do.
const META_WITHIN: usize = 1024;

/// Text of a part.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct DecodedText {
    /// The text.
    pub text: String,
    /// Whether some of it could not be read and U+FFFD stands in its place, or the charset is not
    /// known and was guessed.
    pub is_damaged: bool,
}

impl fmt::Debug for DecodedText {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DecodedText")
            .field("bytes", &self.text.len())
            .field("is_damaged", &self.is_damaged)
            .finish()
    }
}

/// The upper half of code page 437, the first one of the PC.
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
/// The upper half of code page 850, the one of western Europe.
const CP850: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨·¹³²■\u{a0}";

/// A charset mail is written in.
#[derive(Clone, Copy)]
enum Charset {
    /// One of the WHATWG standard.
    Web(&'static Encoding),
    /// UTF-7 (RFC 2152), which Exchange once wrote.
    Utf7,
    /// Korean in seven bits (RFC 1557): what is between SO and SI is EUC-KR without its high bits.
    Iso2022Kr,
    /// Chinese in seven bits (RFC 1843): what is between `~{` and `~}` is GB 2312.
    Hz,
    /// A code page of DOS, by its upper half.
    CodePage(&'static str),
}

impl Charset {
    fn of_label(label: &str) -> Option<Self> {
        let label = label.trim().to_ascii_lowercase();
        // RFC 2231 allows a language after it.
        let label = label.split('*').next().unwrap_or_default();
        Some(match label {
            "utf-7" | "utf7" | "unicode-1-1-utf-7" | "x-unicode-2-0-utf-7" => Self::Utf7,
            "iso-2022-kr" | "csiso2022kr" => Self::Iso2022Kr,
            "hz-gb-2312" | "hz" => Self::Hz,
            "cp437" | "ibm437" | "437" | "cspc8codepage437" => Self::CodePage(CP437),
            "cp850" | "ibm850" | "850" | "cp-850" | "cspc850multilingual" => Self::CodePage(CP850),
            "cp932" | "windows-932" => Self::Web(SHIFT_JIS),
            "cp936" | "ms936" | "windows-936" => Self::Web(GBK),
            "cp949" | "ms949" | "ks_c_5601" | "ksc5601" => Self::Web(EUC_KR),
            "cp950" | "ms950" | "windows-950" => Self::Web(BIG5),
            "cp874" => Self::Web(WINDOWS_874),
            "iso-2022-jp-1" | "iso-2022-jp-2" | "iso-2022-jp-ms" | "cp50220" | "cp50221" => {
                Self::Web(ISO_2022_JP)
            }
            _ => Encoding::for_label(label.as_bytes())
                // Those two are for browsers: one reads nothing, the other private characters.
                .filter(|web| *web != REPLACEMENT && *web != X_USER_DEFINED)
                .map(Self::Web)?,
        })
    }

    /// The text, and whether some of it could not be read. A byte order mark counts more than the
    /// label, and is no text.
    fn decode(self, bytes: &[u8]) -> (Cow<'_, str>, bool) {
        match self {
            Self::Web(web) => {
                let (text, _, is_malformed) = web.decode(bytes);
                (text, is_malformed)
            }
            Self::Utf7 => {
                let (text, is_malformed) = from_utf7(bytes);
                (Cow::Owned(text), is_malformed)
            }
            Self::Iso2022Kr => own(EUC_KR, &from_iso_2022_kr(bytes)),
            Self::Hz => own(GBK, &from_hz(bytes)),
            Self::CodePage(upper) => {
                let upper = upper.chars().collect::<Vec<_>>();
                let read = |byte: &u8| {
                    let upper = byte
                        .checked_sub(0x80)
                        .and_then(|at| upper.get(usize::from(at)));
                    upper.copied().unwrap_or(char::from(*byte))
                };
                (Cow::Owned(bytes.iter().map(read).collect()), false)
            }
        }
    }
}

fn own(web: &'static Encoding, bytes: &[u8]) -> (Cow<'static, str>, bool) {
    let (text, is_malformed) = web.decode_without_bom_handling(bytes);
    (Cow::Owned(text.into_owned()), is_malformed)
}

/// Base64 of UTF-16 between `+` and `-`, everything else as it is.
fn from_utf7(bytes: &[u8]) -> (String, bool) {
    let mut out = String::with_capacity(bytes.len());
    let mut is_malformed = false;
    let mut rest = bytes;
    while let Some((byte, after)) = rest.split_first() {
        rest = after;
        if *byte != b'+' {
            is_malformed |= !byte.is_ascii();
            out.push(char::from(*byte));
            continue;
        }
        let length = rest
            .iter()
            .position(|byte| !byte.is_ascii_alphanumeric() && !matches!(byte, b'+' | b'/'))
            .unwrap_or(rest.len());
        let shifted = &rest[..length];
        rest = &rest[length..];
        if let Some(after) = rest.strip_prefix(b"-") {
            rest = after;
            if shifted.is_empty() {
                out.push('+');
            }
        }
        let units = TransferEncoding::Base64.decode(shifted);
        let units = units
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_be_bytes(*unit));
        for character in char::decode_utf16(units) {
            is_malformed |= character.is_err();
            out.push(character.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
    }
    (out, is_malformed)
}

fn from_iso_2022_kr(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut is_shifted = false;
    let mut rest = bytes;
    while let Some((byte, after)) = rest.split_first() {
        // The announcement at the start.
        if let Some(after) = rest.strip_prefix(b"\x1b$)C") {
            rest = after;
            continue;
        }
        rest = after;
        match byte {
            0x0e => is_shifted = true,
            0x0f => is_shifted = false,
            b'\n' => {
                is_shifted = false;
                out.push(b'\n');
            }
            0x21..=0x7e if is_shifted => out.push(byte | 0x80),
            _ => out.push(*byte),
        }
    }
    out
}

fn from_hz(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut is_shifted = false;
    let mut rest = bytes;
    while let Some((byte, after)) = rest.split_first() {
        if *byte == b'~'
            && let Some((next, after)) = after.split_first()
            && matches!(next, b'~' | b'{' | b'}' | b'\n')
        {
            match next {
                b'~' => out.push(b'~'),
                b'{' => is_shifted = true,
                b'}' => is_shifted = false,
                // The line goes on.
                _ => {}
            }
            rest = after;
            continue;
        }
        rest = after;
        // A line ends in ASCII whatever it was in.
        is_shifted &= *byte != b'\n';
        out.push(if is_shifted && matches!(byte, 0x21..=0x7e) {
            byte | 0x80
        } else {
            *byte
        });
    }
    out
}

/// Reads `bytes`, whose transfer encoding is undone, in the charset `label` names.
///
/// Without a label, with an unknown one or with `us-ascii` for text that is not ASCII, it is UTF-8 when
/// it can be; otherwise what the HTML says of itself (`is_html`), Japanese when it has that charset's
/// escape sequences, or Windows-1252, which is what programs that name no charset write.
#[must_use]
pub fn decode_text(bytes: &[u8], label: Option<&str>, is_html: bool) -> DecodedText {
    let label = label.map(str::trim).filter(|label| !label.is_empty());
    let named = label.and_then(Charset::of_label);
    let is_ascii = label.is_some_and(|label| {
        ["us-ascii", "ascii", "ansi_x3.4-1968"]
            .iter()
            .any(|ascii| label.eq_ignore_ascii_case(ascii))
    });
    let (charset, is_guess) = match named {
        Some(charset) if !is_ascii => (charset, false),
        _ => {
            let is_guess = label.is_some() && named.is_none() && !bytes.is_ascii();
            (guess(bytes, is_html), is_guess)
        }
    };
    let (text, is_malformed) = charset.decode(bytes);
    DecodedText {
        text: text.into_owned(),
        is_damaged: is_malformed || is_guess,
    }
}

fn guess(bytes: &[u8], is_html: bool) -> Charset {
    if bytes.is_ascii() {
        // ISO-2022-JP looks like ASCII; ESC $ begins its double-byte characters.
        let is_japanese = bytes
            .windows(3)
            .any(|window| matches!(window, b"\x1b$B" | b"\x1b$@"));
        return Charset::Web(if is_japanese { ISO_2022_JP } else { UTF_8 });
    }
    if std::str::from_utf8(bytes).is_ok() {
        return Charset::Web(UTF_8);
    }
    let declared = if is_html { declared_in(bytes) } else { None };
    declared.unwrap_or(Charset::Web(WINDOWS_1252))
}

/// The charset HTML names in its head. It is known not to be UTF-8, and not UTF-16 since the name was
/// read as ASCII.
fn declared_in(html: &[u8]) -> Option<Charset> {
    let head = html[..html.len().min(META_WITHIN)].to_ascii_lowercase();
    let at = head.windows(8).position(|window| window == b"charset=")? + 8;
    let label = head[at..]
        .iter()
        .skip_while(|byte| matches!(byte, b'"' | b'\'' | b' '))
        .take_while(|byte| !matches!(byte, b'"' | b'\'' | b' ' | b';' | b'>' | b'/'))
        .map(|byte| char::from(*byte))
        .collect::<String>();
    Charset::of_label(&label).filter(|charset| match charset {
        Charset::Web(web) => *web != UTF_8 && web.is_ascii_compatible(),
        _ => true,
    })
}

/// A header's bytes as text. Headers have encoded words for everything but ASCII, and since RFC 6532
/// UTF-8; older programs wrote the charset of their computer, which may be that of the text (`label`).
pub(crate) fn header_text<'a>(raw: &'a [u8], label: Option<&str>) -> Cow<'a, str> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return Cow::Borrowed(text);
    }
    let charset = label
        .and_then(Charset::of_label)
        .filter(|charset| match charset {
            Charset::Web(web) => *web != UTF_8 && web.is_ascii_compatible(),
            _ => false,
        })
        .unwrap_or(Charset::Web(WINDOWS_1252));
    charset.decode(raw).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8], label: Option<&str>) -> String {
        decode_text(bytes, label, false).text
    }

    #[test]
    fn text_is_read_in_its_charset() {
        for (label, bytes, expected) in [
            ("utf-8", "Zürich".as_bytes(), "Zürich"),
            ("UTF-8", b"\xef\xbb\xbfa", "a"),
            ("iso-8859-1", b"Z\xfcrich \x80", "Zürich €"),
            ("ISO-8859-9", b"\xdeen\xfd", "Şenı"),
            ("iso-8859-2", b"\xa3\xf3d\xbc", "Łódź"),
            ("windows-1251", b"\xcf\xf0\xe8\xe2\xe5\xf2", "Привет"),
            ("koi8-r", b"\xf0\xd2\xc9\xd7\xc5\xd4", "Привет"),
            ("windows-1253", b"\xc3\xe5\xe9\xdc", "Γειά"),
            ("windows-1255", b"\xf9\xec\xe5\xed", "שלום"),
            ("windows-1256", b"\xe3\xd1\xcd\xc8\xc7", "مرحبا"),
            ("tis-620", b"\xca\xc7\xd1\xca\xb4\xd5", "สวัสดี"),
            ("shift_jis", b"\x93\xfa\x96\x7b", "日本"),
            ("euc-jp", b"\xc6\xfc\xcb\xdc", "日本"),
            ("iso-2022-jp", b"\x1b$BF|K\\\x1b(B", "日本"),
            ("gb2312", b"\xc4\xe3\xba\xc3", "你好"),
            ("gb18030", b"\xc4\xe3\xba\xc3", "你好"),
            ("big5", b"\xa7\x41\xa6\x6e", "你好"),
            ("euc-kr", b"\xb0\xa1", "가"),
            ("ks_c_5601-1987", b"\xb0\xa1", "가"),
            ("utf-7", b"Z+APw-rich +- +2D3eAA-", "Zürich + 😀"),
            ("iso-2022-kr", b"\x1b$)C\x0e0!\x0fa\n", "가a\n"),
            ("hz-gb-2312", b"a~~~{Dc:C~}b~\nc", "a~你好bc"),
            ("ibm850", b"\x84\xe1a", "äßa"),
            ("cp437", b"\x9b\xff", "¢\u{a0}"),
            ("cp932", b"\x93\xfa", "日"),
            ("utf-16le", b"a\0\xfc\0", "aü"),
            ("utf-16", b"\xfe\xff\0a\0\xfc", "aü"),
            ("cp1252", b"\x93a\x94", "“a”"),
        ] {
            let decoded = decode_text(bytes, Some(label), false);
            assert_eq!(decoded.text, expected, "{label}");
            assert!(!decoded.is_damaged, "{label}");
        }
    }

    #[test]
    fn a_missing_or_false_label_is_made_up_for() {
        assert_eq!(text("é".as_bytes(), None), "é");
        assert_eq!(text(b"\xe9", None), "é");
        assert_eq!(text("é".as_bytes(), Some("us-ascii")), "é");
        assert_eq!(text(b"\xe9", Some(" US-ASCII ")), "é");
        assert_eq!(text(b"\x1b$BF|K\\\x1b(B", None), "日本");
        assert_eq!(text(b"plain", Some("")), "plain");
        let unknown = decode_text("é".as_bytes(), Some("x-unknown"), false);
        assert_eq!(unknown.text, "é");
        assert!(unknown.is_damaged);
        assert!(!decode_text(b"plain", Some("x-unknown"), false).is_damaged);
    }

    #[test]
    fn what_cannot_be_read_is_marked() {
        let decoded = decode_text(b"a\xffb", Some("utf-8"), false);
        assert_eq!(decoded.text, "a\u{fffd}b");
        assert!(decoded.is_damaged);
        assert!(!format!("{decoded:?}").contains('\u{fffd}'));
        assert!(decode_text(b"\xff", Some("utf-7"), false).is_damaged);
        assert!(decode_text(b"+2D0-", Some("utf-7"), false).is_damaged);
    }

    #[test]
    fn html_can_say_what_it_is() {
        let html = b"<META http-equiv=x content=\"text/html; charset=windows-1251\"><p>\xcf";
        assert!(decode_text(html, None, true).text.ends_with('П'));
        assert!(decode_text(html, None, false).text.ends_with('Ï'));
        // The header counts before it.
        assert!(
            decode_text(html, Some("iso-8859-1"), true)
                .text
                .ends_with('Ï')
        );
        for html in [
            &b"<meta charset='koi8-r'>\xf0"[..],
            b"<meta charset=koi8-r/>\xf0",
        ] {
            assert!(decode_text(html, None, true).text.ends_with('П'));
        }
        // It cannot be: it is not valid UTF-8.
        assert!(
            decode_text(b"<meta charset=utf-8>\xe9", None, true)
                .text
                .ends_with('é')
        );
    }

    #[test]
    fn a_header_in_the_charset_of_a_computer_is_read() {
        assert_eq!(header_text("é".as_bytes(), None), "é");
        assert_eq!(header_text(b"\xe9", Some("utf-8")), "é");
        assert_eq!(header_text(b"\xcf", Some("windows-1251")), "П");
        assert_eq!(header_text(b"\xe9", Some("utf-7")), "é");
    }

    #[test]
    fn the_code_pages_are_whole() {
        assert_eq!(CP437.chars().count(), 128);
        assert_eq!(CP850.chars().count(), 128);
    }
}
