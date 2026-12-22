//! The date in the line above a quoted message.
//!
//! It is written for the people who get the answer, whose language and country are not known, so it
//! does not follow the user's own settings as the dates in the interface do: the month is a word,
//! the clock has 24 hours, and nothing can be read two ways.

use my_mail_model::Timestamp;

const DAY: i64 = 24 * 60 * 60;
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The largest distance of a time zone from UTC, in minutes.
const MAX_OFFSET: i32 = 24 * 60 - 1;

/// When a message was sent, on the user's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentAt {
    time: Timestamp,
    offset_minutes: i32,
}

impl SentAt {
    /// The point `time` where clocks are `offset_minutes` ahead of UTC at that time (behind it when
    /// negative). An offset of a day or more, which no place has, is cut.
    #[must_use]
    pub fn new(time: Timestamp, offset_minutes: i32) -> Self {
        Self {
            time,
            offset_minutes: offset_minutes.clamp(-MAX_OFFSET, MAX_OFFSET),
        }
    }

    /// `Mon, 14 Dec 2026` and `09:58`.
    pub(crate) fn date_and_time(self) -> (String, String) {
        let seconds = self
            .time
            .unix_millis()
            .div_euclid(1000)
            .saturating_add(i64::from(self.offset_minutes) * 60);
        let (days, second) = (seconds.div_euclid(DAY), seconds.rem_euclid(DAY));
        let (year, month, day) = civil(days);
        let name = |names: &[&'static str], index: i64| {
            usize::try_from(index)
                .ok()
                .and_then(|index| names.get(index).copied())
                .unwrap_or_default()
        };
        let weekday = name(&WEEKDAYS, days.rem_euclid(7));
        let month = name(&MONTHS, month - 1);
        (
            format!("{weekday}, {day} {month} {year}"),
            format!("{:02}:{:02}", second / 3600, second / 60 % 60),
        )
    }

    /// `+0300`
    pub(crate) fn zone(self) -> String {
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let minutes = self.offset_minutes.abs();
        format!("{sign}{:02}{:02}", minutes / 60, minutes % 60)
    }
}

/// The year, month and day (from 1) of a day since 1 January 1970, in the Gregorian calendar
/// (Howard Hinnant's `civil_from_days`). Years are counted from 1 March of year 0, so the leap day
/// is the last of a year.
fn civil(days: i64) -> (i64, i64, i64) {
    const DAYS_IN_ERA: i64 = 146_097;
    let days = days + 719_468;
    let era = days.div_euclid(DAYS_IN_ERA);
    let day_of_era = days.rem_euclid(DAYS_IN_ERA);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn written(millis: i64, offset: i32) -> String {
        let sent = SentAt::new(Timestamp::from_unix_millis(millis), offset);
        let (date, time) = sent.date_and_time();
        format!("{date} {time} {}", sent.zone())
    }

    #[test]
    fn dates_are_written_on_the_users_clock() {
        for (seconds, offset, expected) in [
            (0, 0, "Thu, 1 Jan 1970 00:00 +0000"),
            (1_797_231_480, 180, "Mon, 14 Dec 2026 09:58 +0300"),
            (1_797_231_480, -570, "Sun, 13 Dec 2026 21:28 -0930"),
            (1_709_164_800, 0, "Thu, 29 Feb 2024 00:00 +0000"),
            (951_782_400, 0, "Tue, 29 Feb 2000 00:00 +0000"),
            (-1, 0, "Wed, 31 Dec 1969 23:59 +0000"),
        ] {
            assert_eq!(written(seconds * 1000, offset), expected);
        }
        assert!(written(0, 100_000).ends_with("+2359"));
    }

    proptest! {
        #[test]
        fn any_time_has_a_date(millis in any::<i64>(), offset in any::<i32>()) {
            prop_assert!(written(millis, offset).contains(", "));
        }

        #[test]
        fn days_follow_each_other(days in -1_000_000_i64..1_000_000) {
            let (year, month, day) = civil(days);
            let next = civil(days + 1);
            prop_assert!((1..=12).contains(&month) && (1..=31).contains(&day));
            prop_assert!(
                next == (year, month, day + 1)
                    || next == (year, month + 1, 1)
                    || (month, day) == (12, 31) && next == (year + 1, 1, 1)
            );
        }
    }
}
