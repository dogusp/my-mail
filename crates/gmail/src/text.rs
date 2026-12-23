//! Text and times as Google sends them: cleaned before anything else sees them. The rules are those
//! of crates/graph.

use my_mail_model::{Day, Timestamp, is_bidi_control, is_default_ignorable};

/// Text for one line of the interface: control characters (line breaks and tabs too) and runs of
/// white space become one space, bidirectional controls are removed, the ends are trimmed, and at
/// most `max_chars` characters are kept.
#[must_use]
pub fn one_line(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut pending_space = false;
    for character in text.chars() {
        if is_bidi_control(character) {
            continue;
        }
        if character.is_control() || character.is_whitespace() {
            pending_space = count > 0;
            continue;
        }
        if count + usize::from(pending_space) >= max_chars {
            break;
        }
        if pending_space {
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        out.push(character);
        count += 1;
    }
    out
}

/// A name or an address of the signed-in person: as [`one_line`], and without any invisible
/// character.
pub(crate) fn display_value(text: &str, max_chars: usize) -> Option<String> {
    let visible: String = text
        .chars()
        .filter(|character| !is_default_ignorable(*character))
        .collect();
    Some(one_line(&visible, max_chars)).filter(|text| !text.is_empty())
}

/// An identifier Google gives: opaque, but never empty, never longer than `max_bytes`, and only
/// visible ASCII, so it is safe in an address and in a log line. Anything else is not an
/// identifier.
#[must_use]
pub fn identifier(text: &str, max_bytes: usize) -> Option<String> {
    (!text.is_empty()
        && text.len() <= max_bytes
        && text.bytes().all(|byte| byte.is_ascii_graphic()))
    .then(|| text.to_owned())
}

/// The start of `text` as a moment (`2026-12-23T09:58:00Z`, with or without a fraction of a second,
/// which is dropped). Only UTC, which is what Google writes.
pub(crate) fn utc_moment(text: &str) -> Option<Timestamp> {
    let bytes = text.as_bytes();
    let number = |start: usize, len: usize| -> Option<i64> {
        let digits = bytes.get(start..start + len)?;
        digits.iter().all(u8::is_ascii_digit).then(|| {
            digits
                .iter()
                .fold(0, |value, digit| value * 10 + i64::from(digit - b'0'))
        })
    };
    for (at, mark) in [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')] {
        if bytes.get(at) != Some(&mark) {
            return None;
        }
    }
    let after = bytes.get(19..)?;
    let fraction = match after.first() {
        Some(b'.') => 1 + after[1..].iter().take_while(|b| b.is_ascii_digit()).count(),
        _ => 0,
    };
    if after.get(fraction) != Some(&b'Z') {
        return None;
    }
    let day = Day::new(
        u16::try_from(number(0, 4)?).ok()?,
        u8::try_from(number(5, 2)?).ok()?,
        u8::try_from(number(8, 2)?).ok()?,
    )?;
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    (hour < 24 && minute < 60 && second < 61).then(|| {
        let seconds = i64::from(day.epoch_days()) * 86_400 + hour * 3600 + minute * 60 + second;
        Timestamp::from_unix_millis(seconds * 1000)
    })
}

/// Text in which Gmail escaped the characters that mean something in HTML, as text again. The
/// snippet of a message comes this way (seen by many developers, on no page of Google's: the live
/// run has to confirm it). Only the entities an escaper writes are known here; anything else stays
/// as it is.
///
/// What comes out is text, never HTML: `&lt;b&gt;` is shown as `<b>`.
pub(crate) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&#39;", '\''),
            ("&#x27;", '\''),
        ]
        .into_iter()
        .find(|(entity, _)| rest.starts_with(entity));
        if let Some((entity, character)) = known {
            out.push(character);
            rest = &rest[entity.len()..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn one_line_is_one_clean_line() {
        assert_eq!(one_line("  a\r\n\tb \u{202e}c  ", 10), "a b c");
        assert_eq!(one_line("abc def", 4), "abc");
        assert_eq!(one_line("abc def", 5), "abc d");
        assert_eq!(one_line("\n\n", 5), "");
        assert_eq!(one_line("abc", 0), "");
        assert_eq!(display_value("\u{200b}\u{feff}", 5), None);
        assert_eq!(display_value("A\u{200b}da", 5).as_deref(), Some("Ada"));
    }

    #[test]
    fn identifiers_are_visible_ascii() {
        assert_eq!(identifier("Label_1", 10).as_deref(), Some("Label_1"));
        for bad in ["", "a b", "a\n", "é", "12345678901"] {
            assert_eq!(identifier(bad, 10), None, "{bad:?}");
        }
    }

    #[test]
    fn moments_are_utc() {
        for (text, millis) in [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2001-09-09T01:46:50.423Z)", Some(1_000_000_010_000)),
            ("2024-02-29T23:59:59Z", Some(1_709_251_199_000)),
            ("2023-02-29T00:00:00Z", None),
            ("2024-02-29T24:00:00Z", None),
            ("2024-02-29T00:60:00Z", None),
            ("2024-02-29T00:00:00+01:00", None),
            ("2024-02-29T00:00:00.Z", Some(1_709_164_800_000)),
            ("2024-02-29 00:00:00Z", None),
            ("2024-0x-29T00:00:00Z", None),
            ("2024-02-29", None),
            ("", None),
        ] {
            assert_eq!(
                utc_moment(text).map(Timestamp::unix_millis),
                millis,
                "{text}"
            );
        }
    }

    #[test]
    fn a_snippet_is_text_again() {
        assert_eq!(
            unescape("Tom &amp; Ada&#39;s &lt;b&gt; &quot;x&quot; &nbsp; & &amp;lt;"),
            "Tom & Ada's <b> \"x\" &nbsp; & &lt;"
        );
    }

    proptest! {
        #[test]
        fn escaping_is_undone(text in "\\PC{0,60}") {
            let escaped = text
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&#39;");
            prop_assert_eq!(unescape(&escaped), text);
        }

        #[test]
        fn any_text_is_cut_and_clean(text in any::<String>(), most in 0usize..40) {
            let line = one_line(&text, most);
            prop_assert!(line.chars().count() <= most);
            prop_assert!(!line.chars().any(|c| c.is_control() || is_bidi_control(c)));
            let _ = utc_moment(&text);
        }
    }
}
