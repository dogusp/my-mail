//! Text and times as Microsoft Graph sends them: cleaned before anything else sees them.
//!
//! Every string in a message comes from a stranger. What reaches the interface is cut to a
//! length and loses the characters that change how text reads without showing themselves:
//! control characters become spaces (a list row is one line), and Unicode's bidirectional
//! controls are removed, so a subject or a name cannot reorder itself into something else
//! (`moc.elpmaxe` read as `example.com`). Other invisible characters are kept: the zero-width
//! joiner builds emoji and the zero-width non-joiner is part of Persian spelling.

use my_mail_model::{Timestamp, is_bidi_control, is_default_ignorable};

/// Text for one line of the interface: control characters (line breaks and tabs too) become one
/// space, bidirectional controls are removed, runs of white space collapse, the ends are
/// trimmed, and at most `max_chars` characters are kept.
pub(crate) fn one_line(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars * 4));
    let mut count = 0;
    let mut pending_space = false;
    for character in text.chars() {
        if is_bidi_control(character) {
            continue;
        }
        if character.is_control() || character.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if count + 1 >= max_chars {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            break;
        }
        out.push(character);
        count += 1;
    }
    out
}

/// An address as Microsoft sent it, trimmed; `None` when it is empty, longer than `max_bytes`, or
/// holds a control character or an invisible one, which can make it look like another address.
pub(crate) fn address(text: &str, max_bytes: usize) -> Option<&str> {
    let address = text.trim();
    let usable = !address.is_empty()
        && address.len() <= max_bytes
        && !address
            .chars()
            .any(|c| c.is_control() || is_default_ignorable(c) || is_bidi_control(c));
    usable.then_some(address)
}

/// An identifier Microsoft Graph gives (a folder, message or conversation id): opaque, but never
/// empty, never longer than `max_bytes`, and only visible ASCII, so it is safe in a URL path and
/// in a log line. Anything else is not an identifier.
pub(crate) fn identifier(text: &str, max_bytes: usize) -> Option<String> {
    (!text.is_empty()
        && text.len() <= max_bytes
        && text.bytes().all(|byte| byte.is_ascii_graphic()))
    .then(|| text.to_owned())
}

/// Parses Graph's `DateTimeOffset`: ISO 8601 / RFC 3339 as `2026-12-15T09:58:00Z`, optionally
/// with a fraction of a second (cut to milliseconds) and an offset of `Z` or `±hh:mm`. Microsoft
/// documents these values as always UTC; an offset is honoured all the same.
pub(crate) fn parse_timestamp(text: &str) -> Option<Timestamp> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes.len() > 40 {
        return None;
    }
    let year = digits(bytes, 0, 4)?;
    let month = digits(bytes, 5, 2)?;
    let day = digits(bytes, 8, 2)?;
    let hour = digits(bytes, 11, 2)?;
    let minute = digits(bytes, 14, 2)?;
    let second = digits(bytes, 17, 2)?;
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut position = 19;
    let mut millis = 0_i64;
    if bytes.get(position) == Some(&b'.') {
        position += 1;
        let start = position;
        while bytes.get(position).is_some_and(u8::is_ascii_digit) {
            if position - start < 3 {
                millis = millis * 10 + i64::from(bytes[position] - b'0');
            }
            position += 1;
        }
        let read = position - start;
        if read == 0 {
            return None;
        }
        for _ in read..3 {
            millis *= 10;
        }
    }
    let offset_minutes = match bytes.get(position..)? {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let hours = two_digits(*h1, *h2)?;
            let minutes = two_digits(*m1, *m2)?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let offset = hours * 60 + minutes;
            if *sign == b'-' { -offset } else { offset }
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_minutes * 60;
    Some(Timestamp::from_unix_millis(seconds * 1000 + millis))
}

/// Formats a timestamp as Graph's filters take it: `2026-12-15T09:58:00Z`, whole seconds (cut
/// towards the past), UTC. Years outside 0 to 9999 are clamped to those ends.
pub(crate) fn format_timestamp(time: Timestamp) -> String {
    let seconds = time.unix_millis().div_euclid(1000);
    let min = days_from_civil(0, 1, 1) * 86_400;
    let max = days_from_civil(9999, 12, 31) * 86_400 + 86_399;
    let seconds = seconds.clamp(min, max);
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

fn two_digits(high: u8, low: u8) -> Option<i64> {
    (high.is_ascii_digit() && low.is_ascii_digit())
        .then(|| i64::from(high - b'0') * 10 + i64::from(low - b'0'))
}

fn digits(bytes: &[u8], start: usize, count: usize) -> Option<i64> {
    let slice = bytes.get(start..start + count)?;
    slice.iter().try_fold(0_i64, |value, byte| {
        byte.is_ascii_digit()
            .then(|| value * 10 + i64::from(byte - b'0'))
    })
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date in the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date of a number of days since 1970-01-01 (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn millis(text: &str) -> Option<i64> {
        parse_timestamp(text).map(Timestamp::unix_millis)
    }

    #[test]
    fn graph_dates_are_read() {
        assert_eq!(millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(millis("2014-01-01T00:00:00Z"), Some(1_388_534_400_000));
        assert_eq!(millis("2026-12-15T09:58:00Z"), Some(1_797_328_680_000));
        assert_eq!(millis("2026-12-15t09:58:00z"), Some(1_797_328_680_000));
        // Fractions are cut to milliseconds, never rounded up.
        assert_eq!(millis("2026-12-15T09:58:00.1Z"), Some(1_797_328_680_100));
        assert_eq!(millis("2026-12-15T09:58:00.12Z"), Some(1_797_328_680_120));
        assert_eq!(
            millis("2026-12-15T09:58:00.1239999Z"),
            Some(1_797_328_680_123)
        );
        // Offsets: the same moment.
        assert_eq!(millis("2026-12-15T10:58:00+01:00"), Some(1_797_328_680_000));
        assert_eq!(millis("2026-12-15T04:28:00-05:30"), Some(1_797_328_680_000));
        assert_eq!(millis("2026-12-15T09:58:00+00:00"), Some(1_797_328_680_000));
        // Before the epoch, and leap days.
        assert_eq!(millis("1969-12-31T23:59:59Z"), Some(-1000));
        assert_eq!(millis("1969-12-31T23:59:59.5Z"), Some(-500));
        assert!(millis("2024-02-29T00:00:00Z").is_some());
        assert!(millis("2000-02-29T00:00:00Z").is_some());
        assert_eq!(millis("0001-01-01T00:00:00Z"), Some(-62_135_596_800_000));
    }

    #[test]
    fn anything_else_is_not_a_date() {
        for bad in [
            "",
            "2026-12-15",
            "2026-12-15T09:58:00",
            "2026-12-15 09:58:00Z",
            "2026-12-15T09:58Z",
            "2026-13-15T09:58:00Z",
            "2026-00-15T09:58:00Z",
            "2026-12-00T09:58:00Z",
            "2026-12-32T09:58:00Z",
            "2025-02-29T00:00:00Z",
            "1900-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-12-15T24:00:00Z",
            "2026-12-15T09:60:00Z",
            "2026-12-15T09:58:60Z",
            "2026-12-15T09:58:00.Z",
            "2026-12-15T09:58:00+0100",
            "2026-12-15T09:58:00+24:00",
            "2026-12-15T09:58:00+01:60",
            "2026-12-15T09:58:00ZZ",
            "+2026-12-15T09:58:00Z",
            "2026-12-15T09:58:00.00000000000000000000001Z",
            "２０２６-12-15T09:58:00Z",
            "2026-12-15T09:58:00 Z",
            "-026-12-15T09:58:00Z",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn dates_are_formatted_for_filters() {
        assert_eq!(
            format_timestamp(Timestamp::from_unix_millis(0)),
            "1970-01-01T00:00:00Z"
        );
        assert_eq!(
            format_timestamp(Timestamp::from_unix_millis(1_797_328_680_999)),
            "2026-12-15T09:58:00Z"
        );
        assert_eq!(
            format_timestamp(Timestamp::from_unix_millis(-1)),
            "1969-12-31T23:59:59Z"
        );
        assert_eq!(
            format_timestamp(Timestamp::from_unix_millis(i64::MAX)),
            "9999-12-31T23:59:59Z"
        );
        assert_eq!(
            format_timestamp(Timestamp::from_unix_millis(i64::MIN)),
            "0000-01-01T00:00:00Z"
        );
    }

    #[test]
    fn one_line_text_is_clean_and_short() {
        assert_eq!(one_line("  Hello\r\n\tworld  ", 100), "Hello world");
        assert_eq!(one_line("a\u{0}b\u{7f}c", 100), "a b c");
        // Bidirectional controls go; the joiners of emoji and Persian stay.
        assert_eq!(one_line("abc\u{202E}gpj.exe", 100), "abcgpj.exe");
        assert_eq!(one_line("\u{2066}x\u{2069}", 100), "x");
        assert_eq!(
            one_line("\u{1F468}\u{200D}\u{1F469}", 100),
            "\u{1F468}\u{200D}\u{1F469}"
        );
        assert_eq!(one_line("می\u{200C}خواهم", 100), "می\u{200C}خواهم");
        assert_eq!(one_line("abcdef", 3), "abc");
        assert_eq!(one_line("ab cdef", 3), "ab");
        assert_eq!(one_line("ab  cd", 4), "ab c");
        assert_eq!(one_line("", 3), "");
        assert_eq!(one_line("\n\n", 3), "");
        assert_eq!(one_line("abc", 0), "");
        assert_eq!(one_line("ééé", 2), "éé");
        // Unicode white space (no-break, ideographic) is white space too.
        assert_eq!(one_line("a\u{00A0}\u{3000}b", 10), "a b");
    }

    #[test]
    fn identifiers_are_visible_ascii() {
        assert_eq!(identifier("AAMkAD=-_x", 100).as_deref(), Some("AAMkAD=-_x"));
        for bad in ["", "a b", "a\nb", "é", "a\u{0}"] {
            assert_eq!(identifier(bad, 100), None, "{bad:?}");
        }
        assert_eq!(identifier("abcd", 3), None);
        assert_eq!(identifier("abc", 3).as_deref(), Some("abc"));
    }

    proptest! {
        #[test]
        fn formatting_and_parsing_agree(seconds in -62_167_219_200_i64..253_402_300_800_i64) {
            let time = Timestamp::from_unix_millis(seconds * 1000);
            let text = format_timestamp(time);
            prop_assert_eq!(parse_timestamp(&text), Some(time));
        }

        #[test]
        fn parsing_any_text_never_panics(text in "\\PC{0,48}") {
            let _ = parse_timestamp(&text);
        }

        #[test]
        fn one_line_keeps_its_promises(text in "\\PC{0,64}|[\\s\\x00-\\x1f\u{202a}-\u{202e}a-z]{0,64}", max in 0_usize..40) {
            let line = one_line(&text, max);
            prop_assert!(line.chars().count() <= max);
            prop_assert!(!line.chars().any(|c| c.is_control() || is_bidi_control(c)));
            prop_assert_eq!(line.trim(), line.as_str());
            prop_assert!(!line.contains("  "));
        }

        #[test]
        fn days_and_dates_agree(days in -800_000_i64..3_000_000) {
            let (year, month, day) = civil_from_days(days);
            prop_assert!((1..=12).contains(&month));
            prop_assert!(day >= 1 && day <= days_in_month(year, month));
            prop_assert_eq!(days_from_civil(year, month, day), days);
        }
    }
}
