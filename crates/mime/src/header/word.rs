//! Encoded words (RFC 2047): text that is not ASCII in a header.

use crate::charset::decode_text;
use crate::transfer::TransferEncoding;

/// The longest name of a charset with its language.
const MAX_LABEL: usize = 64;

/// The text of an unstructured field, or of a phrase, with its encoded words read.
///
/// More is taken for an encoded word than the RFC allows, since programs write more: one beside other
/// text, one with spaces in it, and a character cut in two by the end of a word.
pub(crate) fn decode_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // The bytes of the words that follow each other in one charset.
    let mut open: Option<(&str, Vec<u8>)> = None;
    let close = |open: &mut Option<(&str, Vec<u8>)>, out: &mut String| {
        if let Some((label, bytes)) = open.take() {
            out.push_str(&decode_text(&bytes, Some(label), false).text);
        }
    };
    // After this no word can end. Looking for it once keeps the time in proportion.
    let last_end = text.rfind("?=").unwrap_or_default();
    let mut rest = text;
    while let Some(start) = rest.find("=?") {
        let (before, from) = rest.split_at(start);
        let Some(word) = Word::at_start(from) else {
            if text.len() - from.len() > last_end {
                break;
            }
            close(&mut open, &mut out);
            out.push_str(before);
            out.push_str("=?");
            rest = &from[2..];
            continue;
        };
        // White space between two words is only there to keep them apart.
        if open.is_none() || !before.chars().all(char::is_whitespace) {
            close(&mut open, &mut out);
            out.push_str(before);
        }
        if !word.is_base64 && !word.text.is_ascii() {
            // Letters that were not encoded: they are read already, in whatever charset the header is.
            close(&mut open, &mut out);
            for piece in word.text.split_inclusive(|c: char| !c.is_ascii()) {
                let end = piece.rfind(|c: char| !c.is_ascii()).unwrap_or(piece.len());
                let (encoded, letter) = piece.split_at(end);
                let bytes = Word {
                    text: encoded,
                    ..word
                }
                .bytes();
                out.push_str(&decode_text(&bytes, Some(word.label), false).text);
                out.push_str(letter);
            }
            rest = &from[word.length..];
            continue;
        }
        let mut bytes = word.bytes();
        match &mut open {
            Some((label, all)) if label.eq_ignore_ascii_case(word.label) => all.append(&mut bytes),
            _ => {
                close(&mut open, &mut out);
                open = Some((word.label, bytes));
            }
        }
        rest = &from[word.length..];
    }
    close(&mut open, &mut out);
    out.push_str(rest);
    out
}

/// An encoded word: `=?label?b?text?=`.
pub(crate) struct Word<'a> {
    label: &'a str,
    is_base64: bool,
    text: &'a str,
    /// The whole of it, in bytes.
    pub(crate) length: usize,
}

impl<'a> Word<'a> {
    /// The word `text` begins with.
    pub(crate) fn at_start(text: &'a str) -> Option<Self> {
        let inner = text.strip_prefix("=?")?;
        let label_end = inner
            .bytes()
            .take(MAX_LABEL)
            .position(|byte| byte == b'?')?;
        let label = &inner[..label_end];
        let rest = &inner[label_end + 1..];
        let is_base64 = match rest.as_bytes() {
            [b'b' | b'B', b'?', ..] => true,
            [b'q' | b'Q', b'?', ..] => false,
            _ => return None,
        };
        let is_label = !label.is_empty() && label.bytes().all(|byte| byte.is_ascii_graphic());
        if !is_label {
            return None;
        }
        let encoded = &rest[2..];
        let end = encoded.find("?=")?;
        Some(Self {
            label,
            is_base64,
            text: &encoded[..end],
            length: 2 + label_end + 1 + 2 + end + 2,
        })
    }

    fn bytes(&self) -> Vec<u8> {
        if self.is_base64 {
            return TransferEncoding::Base64.decode(self.text.as_bytes());
        }
        let mut bytes = Vec::with_capacity(self.text.len());
        let mut rest = self.text.as_bytes();
        while let Some((byte, after)) = rest.split_first() {
            rest = after;
            match (byte, after) {
                (b'_', _) => bytes.push(b' '),
                (b'=', [high, low, after @ ..])
                    if high.is_ascii_hexdigit() && low.is_ascii_hexdigit() =>
                {
                    let digits = [*high, *low];
                    let value = std::str::from_utf8(&digits)
                        .ok()
                        .and_then(|digits| u8::from_str_radix(digits, 16).ok());
                    bytes.extend(value);
                    rest = after;
                }
                _ => bytes.push(*byte),
            }
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn encoded_words_are_read() {
        for (text, expected) in [
            ("plain text", "plain text"),
            ("=?utf-8?B?WsO8cmljaA==?=", "Zürich"),
            ("=?ISO-8859-1?Q?Z=FCrich_=3F?= now", "Zürich ? now"),
            ("a =?utf-8?q?b?= c", "a b c"),
            // The space between words is dropped, that before other text is not.
            ("=?utf-8?q?a?= =?utf-8?q?b?=\t c", "ab\t c"),
            ("=?utf-8?q?a?=  =?iso-8859-1?q?=E9?=", "aé"),
            ("=?utf-8*en?q?a?=", "a"),
            // A character cut in two.
            ("=?utf-8?q?=C3?= =?UTF-8?q?=A9?=", "é"),
            ("=?utf-8?b?w6?= =?utf-8?b?qQ==?=", "é"),
            ("=?iso-2022-jp?B?GyRCRnxLXBsoQg==?=", "日本"),
            ("=?gb2312?B?xOO6ww==?=", "你好"),
            // Written against the rules, and read by everybody.
            ("x=?utf-8?q?a b?=y", "xa by"),
            ("=?utf-8?q?a=zz=?=", "a=zz="),
            ("=?utf-8?q?=41?=", "A"),
            ("=?iso-8859-1?Q?die_Frösche_=FC!?= x", "die Frösche ü! x"),
            // None.
            ("=?utf-8?x?a?=", "=?utf-8?x?a?="),
            ("=?utf-8?q?a", "=?utf-8?q?a"),
            ("=??q?a?=", "=??q?a?="),
            ("=?é?q?a?=", "=?é?q?a?="),
            ("1 =? 2 =?utf-8?q?a?=", "1 =? 2 a"),
            ("=?", "=?"),
            ("=?x-unknown?q?=C3=A9?=", "é"),
        ] {
            assert_eq!(decode_words(text), expected, "{text}");
        }
    }

    proptest! {
        #[test]
        fn anything_is_read(text in "(=\\?|\\?=|utf-8|[?qbé =]){0,30}") {
            prop_assert!(decode_words(&text).len() <= 3 * text.len());
        }
    }
}
