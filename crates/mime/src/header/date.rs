//! Dates (RFC 5322, 3.3), and what programs write in their place.

use my_mail_model::Timestamp;

const DAY: i64 = 24 * 60 * 60;
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
/// The zones with a name in RFC 5322. Every other name stands for no zone anybody knows.
const ZONES: [(&str, i64); 8] = [
    ("edt", -4),
    ("est", -5),
    ("cdt", -5),
    ("cst", -6),
    ("mdt", -6),
    ("mst", -7),
    ("pdt", -7),
    ("pst", -8),
];
/// How many words of a date are looked at: a date has six, and a comment can follow.
const MAX_WORDS: usize = 16;

/// Reads a date: `Mon, 14 Dec 2026 09:58:00 +0300`, with or without the day of the week and the
/// seconds, with a year of two digits, in the order of C's `asctime`, or as ISO 8601.
pub(crate) fn parse_date(text: &str) -> Option<Timestamp> {
    let (mut day, mut month, mut year) = (None, None, None);
    let mut time = None;
    let mut zone = None;
    let mut half = 0;
    let is_break = |c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')');
    let words = text.split(is_break).filter(|word| !word.is_empty());
    for word in words.take(MAX_WORDS) {
        let lower = word.to_ascii_lowercase();
        if time.is_none()
            && let Some((date, rest)) = iso_date(&lower)
        {
            (year, month, day) = (Some(date.0), Some(date.1), Some(date.2));
            if !rest.is_empty() {
                (time, zone) = time_and_zone(rest);
            }
        } else if time.is_none() && word.contains(':') {
            let after;
            (time, after) = time_and_zone(&lower);
            zone = zone.or(after);
        } else if time.is_some() && zone.is_none() && word.starts_with(['+', '-']) {
            zone = offset(word);
        } else if let Some(known) = month_of(&lower).filter(|_| month.is_none()) {
            month = Some(known);
        } else if word.bytes().all(|byte| byte.is_ascii_digit()) {
            let number = word.parse::<i64>().ok()?;
            if day.is_none() && word.len() <= 2 {
                day = Some(number);
            } else if year.is_none() {
                year = Some(full_year(number, word.len()));
            }
        } else if let Some((own_day, own_month, own_year)) = dashed(&lower) {
            (day, month, year) = (Some(own_day), Some(own_month), Some(own_year));
        } else if time.is_some() && lower == "pm" {
            half = 12;
        } else if time.is_some() && lower == "am" {
            half = -12;
        } else if time.is_some() && zone.is_none() {
            zone = ZONES
                .iter()
                .find(|(name, _)| *name == lower)
                .map(|(_, hours)| hours * 3600);
        }
    }
    let (day, month, year) = (day?, month?, year?);
    let (mut hour, minute, second) = time.unwrap_or_default();
    // 12:30 am is half past midnight.
    if half == 12 && hour < 12 {
        hour += 12;
    } else if half == -12 && hour == 12 {
        hour = 0;
    }
    let is_possible = (1900..=9999).contains(&year)
        && (1..=days_in(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    if !is_possible {
        return None;
    }
    let seconds = days_from_civil(year, month, day) * DAY
        + hour * 3600
        + minute * 60
        // A leap second.
        + second.min(59)
        - zone.unwrap_or_default();
    Some(Timestamp::from_unix_millis(seconds * 1000))
}

/// Seconds from UTC of `+0300`, `+03:00` or `+03`.
fn offset(text: &str) -> Option<i64> {
    let sign = if text.starts_with('-') { -1 } else { 1 };
    let digits = text.get(1..)?.replace(':', "");
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (hours, minutes) = match digits.len() {
        1 | 2 => (digits.parse::<i64>().ok()?, 0),
        3 | 4 => {
            let (hours, minutes) = digits.split_at(digits.len() - 2);
            (hours.parse().ok()?, minutes.parse::<i64>().ok()?)
        }
        _ => return None,
    };
    (hours < 24 && minutes < 60).then_some(sign * (hours * 3600 + minutes * 60))
}

type Time = (i64, i64, i64);

/// `09:58`, `09:58:00`, `09:58:00.123`, `09:58:00+03:00`, `09:58:00z`.
fn time_and_zone(text: &str) -> (Option<Time>, Option<i64>) {
    let end = text
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, ':' | '.'))
        .unwrap_or(text.len());
    let (time, zone) = text.split_at(end);
    let mut numbers = time.split(':').map(|number| {
        let whole = number.split('.').next().unwrap_or_default();
        whole.parse::<i64>().ok()
    });
    let time = match (
        numbers.next(),
        numbers.next(),
        numbers.next(),
        numbers.next(),
    ) {
        (Some(Some(hour)), Some(Some(minute)), None, None) => Some((hour, minute, 0)),
        (Some(Some(hour)), Some(Some(minute)), Some(Some(second)), None) => {
            Some((hour, minute, second))
        }
        _ => None,
    };
    let zone = if zone.starts_with(['+', '-']) {
        offset(zone)
    } else {
        (zone == "z").then_some(0)
    };
    (time, zone)
}

/// The date `2026-12-14` at the start of a word, and what follows it (after a `T`).
fn iso_date(text: &str) -> Option<((i64, i64, i64), &str)> {
    let (date, rest) = text.split_at_checked(10)?;
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if (year.len(), month.len(), day.len()) != (4, 2, 2) {
        return None;
    }
    let rest = if rest.is_empty() {
        rest
    } else {
        rest.strip_prefix('t')?
    };
    let month = month
        .parse::<i64>()
        .ok()
        .filter(|month| (1..=12).contains(month))?;
    Some(((year.parse().ok()?, month, day.parse().ok()?), rest))
}

/// `14-dec-2026`, as IMAP and some programs write it.
fn dashed(text: &str) -> Option<(i64, i64, i64)> {
    let mut parts = text.split('-');
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    let number = |text: &str| text.parse::<i64>().ok();
    Some((
        number(day)?,
        month_of(month)?,
        full_year(number(year)?, year.len()),
    ))
}

/// The month a word begins as: `Dec`, `December`, `Sept`.
fn month_of(lower: &str) -> Option<i64> {
    let start = lower.get(..3)?;
    let is_word = lower
        .bytes()
        .all(|byte| byte.is_ascii_alphabetic() || byte == b'.');
    let index = MONTHS.iter().position(|month| *month == start)?;
    is_word.then(|| i64::try_from(index + 1).ok()).flatten()
}

/// The year of one with fewer digits (RFC 5322, 4.3).
const fn full_year(year: i64, digits: usize) -> i64 {
    match digits {
        1 | 2 if year < 50 => year + 2000,
        1..=3 => year + 1900,
        _ => year,
    }
}

const fn days_in(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The day since 1 January 1970, in the Gregorian calendar (Howard Hinnant's `days_from_civil`).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    // Years begin in March here, so that the leap day is the last one.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// The year, month and day of a day since 1 January 1970 (Howard Hinnant's `civil_from_days`).
pub(crate) const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn dates_are_read_as_programs_write_them() {
        // 14 December 2026, 06:58:00 UTC.
        let expected = Some(Timestamp::from_unix_millis(1_797_231_480_000));
        for text in [
            "Mon, 14 Dec 2026 09:58:00 +0300",
            " 14 Dec 2026 06:58 GMT\r\n",
            "Mon, 14 Dec 2026 01:58:00 EST",
            "Mon, 14 Dec 2026 09:58:00 +0300 (GMT+03:00)",
            "Mon,14 December 2026 9:58:00 AM +0300",
            "Mon, 14 Dec 26 06:58:00",
            "Mon Dec 14 06:58:00 2026",
            "Mon Dec 14 06:58:00 UTC 2026",
            "14-Dec-2026 09:58:00 +0300",
            "2026-12-14 09:58:00 +0300",
            "2026-12-14T09:58:00.000+03:00",
            "2026-12-14T06:58:00Z",
            "Sun, 13 Dec 2026 21:28:00 -0930",
            "Mon, 14 Dec 2026 06:58:00 XYZ",
        ] {
            assert_eq!(parse_date(text), expected, "{text}");
        }
        let at = |text| parse_date(text).unwrap().unix_millis() / 1000;
        assert_eq!(at("1 Jan 1970 00:00:00 +0000"), 0);
        assert_eq!(at("31 Dec 98 23:59:60 +0000"), 915_148_799);
        assert_eq!(at("1 Jan 1970 12:30 am"), 1800);
        assert_eq!(at("1 Jan 1970 12:30 pm"), 45_000);
        assert_eq!(at("29 Feb 2000"), 951_782_400);
    }

    #[test]
    fn what_is_no_date_is_none() {
        for text in [
            "",
            "yesterday",
            "31 Feb 2026 10:00:00 +0000",
            "29 Feb 1900 10:00:00 +0000",
            "14 Dec 2026 24:00:00 +0000",
            "14 Dec 2026 10:61:00 +0000",
            "0 Dec 2026 10:00",
            "14 Dec 99999 10:00",
            "14 Dec 1066 10:00",
            "2026-13-01 10:00",
            "99999999999999999999 Dec 2026",
        ] {
            assert_eq!(parse_date(text), None, "{text}");
        }
    }

    proptest! {
        #[test]
        fn anything_is_read(text in "([0-9:+-]|Dec|T| ){0,30}") {
            let _ = parse_date(&text);
        }

        #[test]
        fn days_and_dates_are_each_other(days in -25_000_i64..2_900_000) {
            let (year, month, day) = civil_from_days(days);
            prop_assert!((1..=days_in(year, month)).contains(&day));
            prop_assert_eq!(days_from_civil(year, month, day), days);
        }
    }
}
