//! Days on the calendar, without a time or a zone: when a flagged message is due.

use std::fmt;

/// Days from 0000-03-01 to 1970-01-01 in the proleptic Gregorian calendar.
const EPOCH_SHIFT: i64 = 719_468;
/// Days in 400 years.
const ERA: i64 = 146_097;

/// A day of the Gregorian calendar, in the years 1 to 9999. "Due Friday" is the same day wherever the
/// user is, so it is not a [`Timestamp`](crate::Timestamp).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day(i32);

impl Day {
    /// 1970-01-01.
    pub const EPOCH: Self = Self(0);

    /// The day `year`-`month`-`day`, or `None` when there is no such day (or it is outside the years
    /// 1 to 9999).
    #[must_use]
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        // Years that start in March, so the leap day is the last one.
        let (year, month) = (i64::from(year), i64::from(month));
        let shifted = if month <= 2 { year - 1 } else { year };
        let (era, of_era) = (shifted.div_euclid(400), shifted.rem_euclid(400));
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + i64::from(day) - 1;
        let days = era * ERA + of_era * 365 + of_era / 4 - of_era / 100 + of_year - EPOCH_SHIFT;
        let found = Self(i32::try_from(days).ok()?);
        // The 31st of a shorter month, and the day 0, land in another month.
        (found.date() == (u16::try_from(year).ok()?, u8::try_from(month).ok()?, day))
            .then_some(found)
    }

    /// The day `days` after 1970-01-01, or `None` outside the years 1 to 9999.
    #[must_use]
    pub fn from_epoch_days(days: i64) -> Option<Self> {
        let first = Self::new(1, 1, 1)?;
        let last = Self::new(9999, 12, 31)?;
        let day = Self(i32::try_from(days).ok()?);
        (first..=last).contains(&day).then_some(day)
    }

    /// How many days it is after 1970-01-01.
    #[must_use]
    pub const fn epoch_days(self) -> i32 {
        self.0
    }

    /// Its year, month and day of the month.
    #[must_use]
    pub fn date(self) -> (u16, u8, u8) {
        let days = i64::from(self.0) + EPOCH_SHIFT;
        let (era, of_era) = (days.div_euclid(ERA), days.rem_euclid(ERA));
        let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        // A `Day` is made only for the years 1 to 9999, so all three fit.
        (
            u16::try_from(year).unwrap_or(u16::MAX),
            u8::try_from(month).unwrap_or(u8::MAX),
            u8::try_from(day).unwrap_or(u8::MAX),
        )
    }

    /// The day of the week: 0 is Monday, 6 is Sunday.
    #[must_use]
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday.
        u8::try_from((i64::from(self.0) + 3).rem_euclid(7)).unwrap_or(0)
    }

    /// The day `days` later (earlier, when negative); the first or the last day there is when that
    /// is beyond them.
    #[must_use]
    pub fn plus(self, days: i32) -> Self {
        let days = i64::from(self.0) + i64::from(days);
        Self::from_epoch_days(days).unwrap_or_else(|| {
            let end = if days < 0 { (1, 1, 1) } else { (9999, 12, 31) };
            Self::new(end.0, end.1, end.2).unwrap_or(self)
        })
    }
}

impl fmt::Display for Day {
    /// `2026-12-22`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.date();
        write!(formatter, "{year:04}-{month:02}-{day:02}")
    }
}

impl fmt::Debug for Day {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Day({self})")
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn known_days() {
        let day = |year, month, day| Day::new(year, month, day).unwrap();
        assert_eq!(day(1970, 1, 1).epoch_days(), 0);
        assert_eq!(day(1969, 12, 31).epoch_days(), -1);
        assert_eq!(day(2026, 12, 22).epoch_days(), 20_809);
        assert_eq!(day(2026, 12, 22).weekday(), 1, "a Tuesday");
        assert_eq!(day(2026, 12, 27).weekday(), 6, "a Sunday");
        assert_eq!(day(2024, 2, 28).plus(1), day(2024, 2, 29));
        assert_eq!(day(2026, 12, 31).plus(1), day(2027, 1, 1));
        assert_eq!(day(9999, 12, 31).plus(1), day(9999, 12, 31));
        assert_eq!(day(1, 1, 1).plus(-5), day(1, 1, 1));
        assert_eq!(day(2026, 3, 4).to_string(), "2026-03-04");
        assert_eq!(format!("{:?}", day(2026, 3, 4)), "Day(2026-03-04)");
    }

    #[test]
    fn days_that_do_not_exist() {
        for (year, month, day) in [
            (2026, 2, 29),
            (1900, 2, 29),
            (2026, 4, 31),
            (2026, 13, 1),
            (2026, 0, 1),
            (2026, 1, 0),
            (0, 1, 1),
            (10_000, 1, 1),
            (2026, 1, 255),
        ] {
            assert_eq!(Day::new(year, month, day), None, "{year}-{month}-{day}");
        }
        assert_eq!(Day::from_epoch_days(i64::MAX), None);
        assert_eq!(Day::from_epoch_days(-800_000), None);
    }

    proptest! {
        #[test]
        fn a_day_is_its_date(days in -719_162_i64..=2_932_896) {
            let day = Day::from_epoch_days(days).unwrap();
            let (year, month, date) = day.date();
            prop_assert_eq!(Day::new(year, month, date), Some(day));
            prop_assert_eq!(day.plus(1).weekday(), (day.weekday() + 1) % 7);
        }
    }
}
