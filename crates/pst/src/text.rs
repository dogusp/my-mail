//! Texts of the file: UTF-16, or bytes in a code page that is told by a number.

use my_mail_mime::decode_text;

use crate::ltp::Value;

/// The name of a code page; `None` when it has none that is known.
fn label(page: u32) -> Option<String> {
    Some(match page {
        874 | 1250..=1258 => format!("windows-{page}"),
        437 | 850 | 932 | 936 | 949 | 950 => format!("cp{page}"),
        866 => "ibm866".to_owned(),
        10000 => "macintosh".to_owned(),
        10007 => "x-mac-cyrillic".to_owned(),
        1200 => "utf-16le".to_owned(),
        1201 => "utf-16be".to_owned(),
        20127 => "us-ascii".to_owned(),
        20866 => "koi8-r".to_owned(),
        21866 => "koi8-u".to_owned(),
        28591..=28605 => format!("iso-8859-{}", page - 28590),
        38598 => "iso-8859-8-i".to_owned(),
        50220..=50222 => "iso-2022-jp".to_owned(),
        50225 => "iso-2022-kr".to_owned(),
        51932 => "euc-jp".to_owned(),
        51936 => "gbk".to_owned(),
        51949 => "euc-kr".to_owned(),
        52936 => "hz-gb-2312".to_owned(),
        54936 => "gb18030".to_owned(),
        65000 => "utf-7".to_owned(),
        65001 => "utf-8".to_owned(),
        _ => return None,
    })
}

/// Bytes in a code page as text. Without one, or with one nobody knows, it is guessed.
pub(crate) fn decode(bytes: &[u8], page: Option<u32>) -> String {
    decode_text(bytes, page.and_then(label).as_deref(), false).text
}

/// HTML in a code page as text. Without one, what it says of itself counts.
pub(crate) fn decode_html(bytes: &[u8], page: Option<u32>) -> String {
    decode_text(bytes, page.and_then(label).as_deref(), true).text
}

/// Text in UTF-16.
fn decode_wide(bytes: &[u8]) -> String {
    let units = bytes.as_chunks::<2>().0.iter();
    char::decode_utf16(units.map(|unit| u16::from_le_bytes(*unit)))
        .map(|found| found.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

impl Value {
    /// The value as text, when it is one: up to the zero that some writers put at its end.
    pub(crate) fn text(self, page: Option<u32>) -> Option<String> {
        let mut text = match self {
            Self::Text16(bytes) => decode_wide(&bytes),
            // Text in bytes is never UTF-16, whatever the message says; those are UTF-8.
            Self::Text8(bytes) => decode(
                &bytes,
                page.map(|page| {
                    if page == 1200 || page == 1201 {
                        65001
                    } else {
                        page
                    }
                }),
            ),
            _ => return None,
        };
        let length = text.trim_end_matches('\0').len();
        text.truncate(length);
        Some(text)
    }

    /// The value as several texts; one alone is one of them.
    pub(crate) fn texts(self, page: Option<u32>) -> Vec<String> {
        let all = match self {
            Self::ManyTexts(all) => all,
            one => vec![one],
        };
        let all = all.into_iter().filter_map(|text| text.text(page));
        all.filter(|text| !text.trim().is_empty()).collect()
    }

    /// The value as a number.
    pub(crate) const fn number(&self) -> Option<i64> {
        match self {
            Self::Number(number) => Some(*number),
            _ => None,
        }
    }

    /// The value as bytes.
    pub(crate) fn bytes(self) -> Option<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }
}

/// A subject without the two characters that say how long its `Re:` is ([MS-PST] 2.5.3.1.1.1).
pub(crate) fn subject(text: &str) -> &str {
    let mut characters = text.chars();
    if characters.next() == Some('\u{1}') {
        characters.next();
        characters.as_str()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_pages_have_names_that_are_known() {
        for (page, bytes, text) in [
            (1254, &b"\xfe"[..], "ş"),
            (932, b"\x93\xfa", "日"),
            (936, b"\xc4\xe3", "你"),
            (949, b"\xb0\xa1", "가"),
            (950, b"\xa7\x41", "你"),
            (437, b"\x8e", "Ä"),
            (866, b"\x80", "А"),
            (10000, b"\x8e", "é"),
            (10007, b"\x80", "А"),
            (1201, b"\0a", "a"),
            (20866, b"\xe1", "А"),
            (21866, b"\xe1", "А"),
            (28592, b"\xb1", "ą"),
            (38598, b"\xe0", "א"),
            (50220, b"\x1b$BF|\x1b(B", "日"),
            (50225, b"\x1b$)C\x0e0!\x0f", "가"),
            (51932, b"\xc6\xfc", "日"),
            (51936, b"\xc4\xe3", "你"),
            (51949, b"\xb0\xa1", "가"),
            (52936, b"~{Dc~}", "你"),
            (54936, b"\xc4\xe3", "你"),
            (65000, b"+AOk-", "é"),
            (65001, b"\xc3\xa9", "é"),
        ] {
            assert_eq!(decode(bytes, Some(page)), text, "{page}");
        }
        // Guessed: what is UTF-8, and what is not.
        for page in [None, Some(20127), Some(99999)] {
            assert_eq!(decode("é".as_bytes(), page), "é");
            assert_eq!(decode(b"\xe9", page), "é");
        }
        assert_eq!(
            decode_html(b"<meta charset=windows-1254>\xfe", None),
            "<meta charset=windows-1254>ş"
        );
    }

    #[test]
    fn values_as_text() {
        let wide = Value::Text16(b"a\0\xfc\0\0\xd8\0\0".to_vec());
        assert_eq!(wide.text(None).as_deref(), Some("aü\u{fffd}"));
        assert_eq!(
            Value::Text8(b"\xfe\0".to_vec()).text(Some(1254)).as_deref(),
            Some("ş")
        );
        assert_eq!(
            Value::Text8("ş".into()).text(Some(1200)).as_deref(),
            Some("ş")
        );
        let some = [b"a".to_vec(), b" ".to_vec(), b"b\0".to_vec()];
        let some = Value::ManyTexts(some.into_iter().map(Value::Text8).collect());
        assert_eq!(some.texts(None), ["a", "b"]);
        assert_eq!(Value::Text8(b"a".to_vec()).texts(None), ["a"]);
        assert_eq!(Value::Number(1).texts(None), [""; 0]);
        assert_eq!(Value::Number(1).text(None), None);
        assert_eq!(Value::Number(1).number(), Some(1));
        assert_eq!(Value::Yes(true).number(), None);
        assert_eq!(Value::Bytes(vec![1]).bytes(), Some(vec![1]));
        assert_eq!(Value::Yes(true).bytes(), None);
    }

    #[test]
    fn the_mark_in_a_subject_is_no_part_of_it() {
        assert_eq!(subject("\u{1}\u{5}Re: Offer"), "Re: Offer");
        assert_eq!(subject("\u{1}\u{1}Offer"), "Offer");
        assert_eq!(subject("Offer"), "Offer");
        assert_eq!(subject("\u{1}"), "");
    }
}
