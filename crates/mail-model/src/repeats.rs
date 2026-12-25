//! How an event repeats, in the words of the panel it is chosen in (`docs/DESIGN.md` §3.29): what Microsoft, Google and
//! `CalDAV` servers can all keep.
//!
//! A server can hold more than that. Such a series is shown and kept as it is, and only how it repeats is not edited
//! ([`Repeats::OwnWay`]).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Day;

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs, reason = "the names say it")]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    /// All of them, from Monday.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// The one `day` is.
    #[must_use]
    pub fn of(day: Day) -> Self {
        Self::ALL
            .get(usize::from(day.weekday()))
            .copied()
            .unwrap_or(Self::Monday)
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// Some days of the week.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Weekdays(u8);

impl Weekdays {
    /// Whether `day` is one of them.
    #[must_use]
    pub const fn has(self, day: Weekday) -> bool {
        self.0 & day.bit() != 0
    }

    /// Whether there is none.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Each of them, from Monday.
    pub fn iter(self) -> impl Iterator<Item = Weekday> {
        Weekday::ALL.into_iter().filter(move |day| self.has(*day))
    }
}

impl FromIterator<Weekday> for Weekdays {
    fn from_iter<I: IntoIterator<Item = Weekday>>(days: I) -> Self {
        Self(days.into_iter().fold(0, |all, day| all | day.bit()))
    }
}

impl fmt::Debug for Weekdays {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.iter()).finish()
    }
}

/// Which one of a month's Mondays, Tuesdays, …
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs, reason = "the names say it")]
pub enum WhichWeek {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

/// On which days something repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatOn {
    /// Every so many days.
    Days,
    /// Every so many weeks.
    Weeks {
        /// On these days; at least one.
        days: Weekdays,
        /// The day weeks begin on. Which weeks are meant depends on it when it is not every week.
        starts: Weekday,
    },
    /// Every so many months on this day, 1 to 31. A shorter month has none, or its last day: the server decides
    /// ([`ShortMonths`]).
    MonthDay(u8),
    /// Every so many months on the first, second, … last Monday, Tuesday, …
    MonthWeekday(WhichWeek, Weekday),
    /// Every so many years on this day: the month, 1 to 12, and the day in it.
    YearDay(u8, u8),
    /// Every so many years on the first, … last Monday, … of this month, 1 to 12.
    YearWeekday(u8, WhichWeek, Weekday),
}

/// What a server makes of the 31st in a shorter month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortMonths {
    /// Its last day (Microsoft).
    LastDay,
    /// Nothing (Google and `CalDAV`, RFC 5545).
    None,
}

/// When it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatEnd {
    /// Never.
    Never,
    /// With this day, which can be the last one.
    On(Day),
    /// After so many times, the first one included; at least 1.
    After(u32),
}

/// A rule every provider can keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepeatRule {
    /// Every how many days, weeks, months or years; at least 1.
    pub every: u32,
    /// On which days.
    pub on: RepeatOn,
    /// When it ends.
    pub ends: RepeatEnd,
}

/// What is wrong with a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Hash)]
pub enum RepeatProblem {
    /// Every 0 days, or 0 times.
    #[error("a series that never takes place")]
    Never,
    /// Weekly, without a day of the week.
    #[error("a series without a day")]
    NoDay,
    /// No such month, or no such day in any year.
    #[error("a series on a day no month has")]
    NoSuchDay,
    /// It does not begin on one of its own days. Servers do different things with such a one, so the start is moved before it
    /// is written.
    #[error("a series that does not begin on one of its own days")]
    StartsElsewhere,
    /// It ends before it begins.
    #[error("a series that ends before it begins")]
    EndsBefore,
}

impl RepeatRule {
    /// Whether a series that begins on `first` can repeat like this.
    ///
    /// # Errors
    ///
    /// The first [`RepeatProblem`] there is.
    pub fn check(&self, first: Day) -> Result<(), RepeatProblem> {
        if self.every == 0 || self.ends == RepeatEnd::After(0) {
            return Err(RepeatProblem::Never);
        }
        match self.on {
            RepeatOn::Weeks { days, .. } if days.is_empty() => return Err(RepeatProblem::NoDay),
            RepeatOn::MonthDay(day) if !(1..=31).contains(&day) => {
                return Err(RepeatProblem::NoSuchDay);
            }
            // 2024 had a 29 February.
            RepeatOn::YearDay(month, day) if Day::new(2024, month, day).is_none() => {
                return Err(RepeatProblem::NoSuchDay);
            }
            RepeatOn::YearWeekday(month, ..) if !(1..=12).contains(&month) => {
                return Err(RepeatProblem::NoSuchDay);
            }
            _ => {}
        }
        if !self.has(first) {
            return Err(RepeatProblem::StartsElsewhere);
        }
        if matches!(self.ends, RepeatEnd::On(last) if last < first) {
            return Err(RepeatProblem::EndsBefore);
        }
        Ok(())
    }

    /// Whether `day` is like the days it is on, whatever it counts from.
    fn has(&self, day: Day) -> bool {
        let (_, month, date) = day.date();
        let is_weekday = |which, weekday| Weekday::of(day) == weekday && is_which(day, which);
        match self.on {
            RepeatOn::Days => true,
            RepeatOn::Weeks { days, .. } => days.has(Weekday::of(day)),
            RepeatOn::MonthDay(on) => date == on,
            RepeatOn::MonthWeekday(which, weekday) => is_weekday(which, weekday),
            RepeatOn::YearDay(in_month, on) => (month, date) == (in_month, on),
            RepeatOn::YearWeekday(in_month, which, weekday) => {
                month == in_month && is_weekday(which, weekday)
            }
        }
    }
}

/// Whether `day` is the first, second, … last one like it in its month.
fn is_which(day: Day, which: WhichWeek) -> bool {
    let (_, month, date) = day.date();
    let nth = (date - 1) / 7;
    match which {
        WhichWeek::First => nth == 0,
        WhichWeek::Second => nth == 1,
        WhichWeek::Third => nth == 2,
        WhichWeek::Fourth => nth == 3,
        WhichWeek::Last => day.plus(7).date().1 != month || day.plus(7) == day,
    }
}

/// How a series repeats.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeats {
    /// By a rule that can be edited.
    By(RepeatRule),
    /// In a way my-mail has no form for: iCalendar's lines for it (RFC 5545), without a title or a name. Empty when not even
    /// they are known. It takes place as it says and stays as it is; giving it another rule replaces it.
    OwnWay(Vec<String>),
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn day(year: u16, month: u8, day: u8) -> Day {
        Day::new(year, month, day).unwrap()
    }

    fn by(on: RepeatOn) -> RepeatRule {
        RepeatRule {
            every: 1,
            on,
            ends: RepeatEnd::Never,
        }
    }

    #[test]
    fn days_of_the_week_are_a_set() {
        let days: Weekdays = [Weekday::Friday, Weekday::Monday, Weekday::Friday]
            .into_iter()
            .collect();
        let all: Vec<Weekday> = days.iter().collect();
        assert_eq!(all, [Weekday::Monday, Weekday::Friday]);
        assert_eq!(format!("{days:?}"), "{Monday, Friday}");
        assert!(!days.is_empty() && Weekdays::default().is_empty());
        assert_eq!(Weekday::of(day(2026, 12, 23)), Weekday::Wednesday);
    }

    #[test]
    fn a_series_begins_on_one_of_its_days() {
        // Tuesday, 29 December 2026: the fifth and last one of the month.
        let start = day(2026, 12, 29);
        let weekly = |weekday| RepeatOn::Weeks {
            days: [weekday].into_iter().collect(),
            starts: Weekday::Monday,
        };
        for on in [
            RepeatOn::Days,
            weekly(Weekday::Tuesday),
            RepeatOn::MonthDay(29),
            RepeatOn::MonthWeekday(WhichWeek::Last, Weekday::Tuesday),
            RepeatOn::YearDay(12, 29),
            RepeatOn::YearWeekday(12, WhichWeek::Last, Weekday::Tuesday),
        ] {
            assert_eq!(by(on).check(start), Ok(()), "{on:?}");
        }
        for on in [
            weekly(Weekday::Monday),
            RepeatOn::MonthDay(28),
            RepeatOn::MonthWeekday(WhichWeek::Fourth, Weekday::Tuesday),
            RepeatOn::MonthWeekday(WhichWeek::Last, Weekday::Monday),
            RepeatOn::YearDay(11, 29),
            RepeatOn::YearWeekday(11, WhichWeek::Last, Weekday::Tuesday),
        ] {
            let problem = by(on).check(start);
            assert_eq!(problem, Err(RepeatProblem::StartsElsewhere), "{on:?}");
        }
    }

    #[test]
    fn each_monday_of_a_month_has_its_place() {
        for (date, which) in [
            (7, WhichWeek::First),
            (14, WhichWeek::Second),
            (21, WhichWeek::Third),
            (28, WhichWeek::Fourth),
            (28, WhichWeek::Last),
        ] {
            let on = RepeatOn::MonthWeekday(which, Weekday::Monday);
            assert_eq!(by(on).check(day(2026, 12, date)), Ok(()), "{which:?}");
        }
        // The last day there is has no week after it.
        let last = RepeatOn::MonthWeekday(WhichWeek::Last, Weekday::of(day(9999, 12, 31)));
        assert_eq!(by(last).check(day(9999, 12, 31)), Ok(()));
    }

    #[test]
    fn what_never_takes_place_is_no_series() {
        let start = day(2026, 12, 29);
        let ends = |ends| RepeatRule {
            ends,
            ..by(RepeatOn::Days)
        };
        let no_day = RepeatOn::Weeks {
            days: Weekdays::default(),
            starts: Weekday::Monday,
        };
        let never = RepeatRule {
            every: 0,
            ..by(RepeatOn::Days)
        };
        for (rule, problem) in [
            (never, RepeatProblem::Never),
            (ends(RepeatEnd::After(0)), RepeatProblem::Never),
            (by(no_day), RepeatProblem::NoDay),
            (by(RepeatOn::MonthDay(0)), RepeatProblem::NoSuchDay),
            (by(RepeatOn::MonthDay(32)), RepeatProblem::NoSuchDay),
            (by(RepeatOn::YearDay(2, 30)), RepeatProblem::NoSuchDay),
            (
                by(RepeatOn::YearWeekday(13, WhichWeek::First, Weekday::Monday)),
                RepeatProblem::NoSuchDay,
            ),
            (
                ends(RepeatEnd::On(day(2026, 12, 28))),
                RepeatProblem::EndsBefore,
            ),
        ] {
            assert_eq!(rule.check(start), Err(problem), "{rule:?}");
        }
        assert_eq!(ends(RepeatEnd::On(start)).check(start), Ok(()));
        assert_eq!(ends(RepeatEnd::After(1)).check(start), Ok(()));
        let leap = by(RepeatOn::YearDay(2, 29));
        assert_eq!(leap.check(day(2028, 2, 29)), Ok(()));
    }

    proptest! {
        #[test]
        fn every_day_is_one_of_the_first_four_or_the_last(days in 0_i64..200_000) {
            let day = Day::from_epoch_days(days).unwrap();
            let which = [
                WhichWeek::First, WhichWeek::Second, WhichWeek::Third, WhichWeek::Fourth, WhichWeek::Last,
            ];
            let fitting = which.iter().filter(|which| is_which(day, **which)).count();
            // The fourth one is the last one, too, in many months.
            prop_assert!((1..=2).contains(&fitting));
        }
    }
}
