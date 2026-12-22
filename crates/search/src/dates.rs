//! The dates people type: `2026-12-22`, `22.12.2026`, `22 dec`, `last week`, `7 days ago`, `7d`.
//!
//! Reading a date does not need to know today's: a [`When`] keeps what was said, and
//! [`When::days`] says which days those are on a given [`Calendar`].

use std::fmt;
use std::ops::Range;

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, ToSpan as _, ZonedDateTime};
use my_mail_model::Timestamp;

/// How `5/6/2026` is read. A date only one of them can be (`22/12/2026`) is read as that, and dates
/// with dots are always written day first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DateOrder {
    /// 5 June, as in most of the world.
    #[default]
    DayFirst,
    /// May 6, as in the United States.
    MonthFirst,
}

/// A length of time in calendar terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// A day.
    Day,
    /// A week, from the calendar's first weekday.
    Week,
    /// A calendar month.
    Month,
    /// A calendar year.
    Year,
}

/// A day or a stretch of days, as it was said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum When {
    /// A day.
    Day(Date),
    /// A month of a year, given as its first day.
    Month(Date),
    /// A year.
    Year(i16),
    /// The last time it was this day of this month (1 to 12): today counts.
    DayOfMonth(i8, i8),
    /// The last time it was this month (1 to 12): the current one counts.
    MonthOfYear(i8),
    /// The last time it was this weekday: today counts.
    Weekday(Weekday),
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// The current week, month or year.
    This(Unit),
    /// The one before the current.
    Last(Unit),
    /// The given number of units up to and including today: "last 7 days".
    Past(u16, Unit),
    /// The day so many units ago.
    Ago(u16, Unit),
}

/// What `When` is resolved against: the day it is, where, and where the week begins.
#[derive(Debug, Clone)]
pub struct Calendar {
    today: Date,
    zone: TimeZone,
    week_start: Weekday,
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

const WEEKDAYS: [(&str, Weekday); 7] = [
    ("monday", Weekday::Monday),
    ("tuesday", Weekday::Tuesday),
    ("wednesday", Weekday::Wednesday),
    ("thursday", Weekday::Thursday),
    ("friday", Weekday::Friday),
    ("saturday", Weekday::Saturday),
    ("sunday", Weekday::Sunday),
];

/// The words for dates that are offered when completing, the most useful first.
pub(crate) const PHRASES: [&str; 15] = [
    "today",
    "yesterday",
    "this week",
    "last week",
    "this month",
    "last month",
    "this year",
    "last year",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// The most words a date is said in ("the" is not one of them).
pub(crate) const MAX_WORDS: usize = 3;

impl When {
    /// Reads a date; `None` when it is not one (yet).
    #[must_use]
    pub fn parse(text: &str, order: DateOrder) -> Option<Self> {
        let text = text.trim().to_lowercase();
        let words: Vec<&str> = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|word| !word.is_empty())
            .collect();
        match *words.as_slice() {
            ["today"] => Some(Self::Today),
            ["yesterday"] => Some(Self::Yesterday),
            ["this", word] => unit(word, false).map(Self::This),
            ["last", word] => unit(word, false)
                .map(Self::Last)
                .or_else(|| weekday(word).map(Self::Weekday)),
            ["last" | "past", count, word] => {
                Some(Self::Past(parse_count(count)?, unit(word, true)?))
            }
            [count, word, "ago"] => Some(Self::Ago(parse_count(count)?, unit(word, true)?)),
            [word] => weekday(word)
                .map(Self::Weekday)
                .or_else(|| month(word).map(Self::MonthOfYear))
                .or_else(|| short_ago(word))
                .or_else(|| numeric(word, order)),
            [a, b] => match (month(a), month(b)) {
                (Some(month), None) => {
                    day_of_month(b, month).or_else(|| month_of_year(year(b)?, month))
                }
                (None, Some(month)) => day_of_month(a, month),
                _ => None,
            },
            [a, b, c] => {
                let (day, month) = match (month(a), month(b)) {
                    (Some(month), None) => (b, month),
                    (None, Some(month)) => (a, month),
                    _ => return None,
                };
                Date::new(year(c)?, month, day_number(day)?)
                    .ok()
                    .map(Self::Day)
            }
            _ => None,
        }
    }

    /// The days meant: from the first one up to, and without, the second. `None` for a date the
    /// calendar has no place for.
    #[must_use]
    pub fn days(self, calendar: &Calendar) -> Option<Range<Date>> {
        let today = calendar.today;
        let day = |date: Date| Some(date..add(date, 1.day())?);
        match self {
            Self::Day(date) => day(date),
            Self::Month(first) => period(first, Unit::Month, calendar),
            Self::Year(year) => period(Date::new(year, 1, 1).ok()?, Unit::Year, calendar),
            Self::DayOfMonth(month, number) => {
                // 29 February was up to eight years ago.
                (0..=8).find_map(|back| {
                    let date = Date::new(today.year().checked_sub(back)?, month, number).ok()?;
                    (date <= today).then(|| day(date))?
                })
            }
            Self::MonthOfYear(month) => {
                let year = today.year() - i16::from(month > today.month());
                period(Date::new(year, month, 1).ok()?, Unit::Month, calendar)
            }
            Self::Weekday(weekday) => {
                let back = today.weekday().since(weekday);
                day(add(today, -i64::from(back).days())?)
            }
            Self::Today => day(today),
            Self::Yesterday => day(add(today, -1.day())?),
            Self::This(unit) => period(today, unit, calendar),
            Self::Last(unit) => {
                let this = period(today, unit, calendar)?;
                Some(add(this.start, span(-1, unit))?..this.start)
            }
            Self::Past(count, unit) => {
                Some(add(today, span(-i64::from(count), unit))?..add(today, 1.day())?)
            }
            Self::Ago(count, unit) => day(add(today, span(-i64::from(count), unit))?),
        }
    }

    /// Whether more words after it could make it another date: "may" and "2025".
    fn can_go_on(self) -> bool {
        matches!(self, Self::MonthOfYear(_))
    }
}

impl fmt::Display for When {
    /// In a form that [`When::parse`] reads as the same date in either [`DateOrder`], in quotes where
    /// the words after it could be taken for a part of it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let quote = if self.can_go_on() { "\"" } else { "" };
        match self {
            Self::Day(date) => write!(f, "{date}"),
            Self::Month(first) => write!(f, "{:04}-{:02}", first.year(), first.month()),
            Self::Year(year) => write!(f, "{year:04}"),
            Self::DayOfMonth(month, day) => write!(f, "\"{day} {}\"", month_name(*month)),
            Self::MonthOfYear(month) => write!(f, "{quote}{}{quote}", month_name(*month)),
            Self::Weekday(weekday) => {
                let name = WEEKDAYS.iter().find(|(_, day)| day == weekday);
                f.write_str(name.map_or("", |(name, _)| name))
            }
            Self::Today => f.write_str("today"),
            Self::Yesterday => f.write_str("yesterday"),
            Self::This(unit) => write!(f, "\"this {}\"", unit.name()),
            Self::Last(unit) => write!(f, "\"last {}\"", unit.name()),
            Self::Past(count, unit) => write!(f, "\"last {count} {}s\"", unit.name()),
            Self::Ago(count, unit) => write!(f, "\"{count} {}s ago\"", unit.name()),
        }
    }
}

impl Unit {
    const fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

impl Calendar {
    /// The calendar of this computer now: its clock and its time zone.
    #[must_use]
    pub fn system(week_start: Weekday) -> Self {
        Self::at(&ZonedDateTime::now(), week_start)
    }

    /// The calendar at a point in time, in its zone.
    #[must_use]
    pub fn at(now: &ZonedDateTime, week_start: Weekday) -> Self {
        Self {
            today: now.date(),
            zone: now.time_zone().clone(),
            week_start,
        }
    }

    /// When a day begins here. Not always at midnight: some places change their clocks then.
    #[must_use]
    pub fn start_of(&self, day: Date) -> Option<Timestamp> {
        let start = day
            .to_zoned_datetime(self.zone.clone())
            .ok()?
            .start_of_day()
            .ok()?;
        Some(Timestamp::from_unix_millis(
            start.timestamp().as_millisecond(),
        ))
    }
}

fn add(date: Date, span: Span) -> Option<Date> {
    date.checked_add(span).ok()
}

/// At most 65 535 units, which fit in a span of any of them.
fn span(count: i64, unit: Unit) -> Span {
    let empty = Span::new();
    match unit {
        Unit::Day => empty.try_days(count),
        Unit::Week => empty.try_weeks(count),
        Unit::Month => empty.try_months(count),
        Unit::Year => empty.try_years(count),
    }
    .unwrap_or(empty)
}

/// The unit of the calendar that `date` is in.
fn period(date: Date, unit: Unit, calendar: &Calendar) -> Option<Range<Date>> {
    let first = match unit {
        Unit::Day => date,
        Unit::Week => {
            let into = date.weekday().since(calendar.week_start);
            add(date, -i64::from(into).days())?
        }
        Unit::Month => date.first_of_month(),
        Unit::Year => date.first_of_year(),
    };
    Some(first..add(first, span(1, unit))?)
}

fn unit(word: &str, plural_too: bool) -> Option<Unit> {
    let word = if plural_too {
        word.strip_suffix('s').unwrap_or(word)
    } else {
        word
    };
    match word {
        "day" => Some(Unit::Day),
        "week" => Some(Unit::Week),
        "month" => Some(Unit::Month),
        "year" => Some(Unit::Year),
        _ => None,
    }
}

/// `7d`, `2w`, `3m`, `1y`, as Gmail writes "older than".
fn short_ago(word: &str) -> Option<When> {
    let unit = match word.chars().next_back()? {
        'd' => Unit::Day,
        'w' => Unit::Week,
        'm' => Unit::Month,
        'y' => Unit::Year,
        _ => return None,
    };
    Some(When::Ago(parse_count(&word[..word.len() - 1])?, unit))
}

fn parse_count(word: &str) -> Option<u16> {
    if !word.bytes().all(|byte| byte.is_ascii_digit()) || word.len() > 4 {
        return None;
    }
    word.parse().ok()
}

/// A name of at least three letters, in full or its start: `dec`, `sept`, `december`.
fn named<T: Copy>(word: &str, names: impl Iterator<Item = (&'static str, T)>) -> Option<T> {
    let word = word.strip_suffix('.').unwrap_or(word);
    if word.len() < 3 {
        return None;
    }
    let mut names = names;
    names
        .find(|(name, _)| *name == word || (word.len() <= 5 && name.starts_with(word)))
        .map(|(_, value)| value)
}

fn month(word: &str) -> Option<i8> {
    named(word, MONTHS.into_iter().zip(1..))
}

fn month_name(month: i8) -> &'static str {
    usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or_default()
}

fn weekday(word: &str) -> Option<Weekday> {
    named(word, WEEKDAYS.into_iter())
}

fn day_number(word: &str) -> Option<i8> {
    let digits = word.trim_end_matches(['s', 't', 'n', 'd', 'r', 'h', '.']);
    let day = parse_count(digits)?;
    i8::try_from(day).ok().filter(|day| (1..=31).contains(day))
}

/// Four digits, in the time there has been mail or a computer clock could claim.
fn year(word: &str) -> Option<i16> {
    if word.len() != 4 {
        return None;
    }
    i16::try_from(parse_count(word)?)
        .ok()
        .filter(|year| (1900..=2199).contains(year))
}

fn day_of_month(day: &str, month: i8) -> Option<When> {
    let day = day_number(day)?;
    // A leap year has every day a month can have.
    Date::new(2024, month, day).ok()?;
    Some(When::DayOfMonth(month, day))
}

fn month_of_year(year: i16, month: i8) -> Option<When> {
    Date::new(year, month, 1).ok().map(When::Month)
}

fn numeric(word: &str, order: DateOrder) -> Option<When> {
    let dots = word.contains('.');
    let parts: Vec<&str> = word.split(['-', '/', '.']).collect();
    let small = |part: &str| {
        parse_count(part)
            .filter(|_| part.len() <= 2)
            .and_then(|n| i8::try_from(n).ok())
    };
    match *parts.as_slice() {
        [y] => year(y).map(When::Year),
        [y, m] if y.len() == 4 => month_of_year(year(y)?, small(m)?),
        [m, y] if y.len() == 4 => month_of_year(year(y)?, small(m)?),
        [a, b] => in_order(small(a)?, small(b)?, dots, order, |month, day| {
            Date::new(2024, month, day).ok()?;
            Some(When::DayOfMonth(month, day))
        }),
        [y, m, d] if y.len() == 4 => Date::new(year(y)?, small(m)?, small(d)?)
            .ok()
            .map(When::Day),
        [a, b, y] => {
            let year = match y.len() {
                4 => year(y)?,
                2 => 2000 + i16::from(small(y)?),
                _ => return None,
            };
            in_order(small(a)?, small(b)?, dots, order, |month, day| {
                Date::new(year, month, day).ok().map(When::Day)
            })
        }
        _ => None,
    }
}

/// Reads two numbers as day and month in the given order, or in the other when only that is a date.
fn in_order(
    a: i8,
    b: i8,
    dots: bool,
    order: DateOrder,
    read: impl Fn(i8, i8) -> Option<When>,
) -> Option<When> {
    match order {
        DateOrder::MonthFirst if !dots => read(a, b).or_else(|| read(b, a)),
        _ => read(b, a).or_else(|| read(a, b)),
    }
}

/// Whether more typing could make a date of `text`.
pub(crate) fn could_become_date(text: &str) -> bool {
    let text = text.trim_start().to_lowercase();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return true;
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        let rest = text[digits..].trim_start();
        return rest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"-/.".contains(&byte))
            || ["days ago", "weeks ago", "months ago", "years ago"]
                .iter()
                .any(|phrase| phrase.starts_with(rest))
            || MONTHS.iter().any(|name| name.starts_with(rest));
    }
    let counted = text
        .strip_prefix("last ")
        .or_else(|| text.strip_prefix("past "))
        .and_then(|rest| {
            let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            rest.strip_prefix(' ').or(rest.is_empty().then_some(""))
        });
    counted.is_some_and(|rest| {
        ["days", "weeks", "months", "years"]
            .iter()
            .any(|unit| unit.starts_with(rest))
    }) || PHRASES
        .iter()
        .chain(&MONTHS)
        .chain(&["past"])
        .any(|phrase| phrase.starts_with(&text))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use proptest::prelude::*;

    use super::*;

    /// Tuesday, 22 December 2026, in a zone without a clock change.
    fn calendar() -> Calendar {
        let now = date(2026, 12, 22).at(15, 30, 0, 0).in_tz("Europe/Istanbul");
        Calendar::at(&now.unwrap(), Weekday::Monday)
    }

    fn days(text: &str) -> Option<(String, String)> {
        let range = When::parse(text, DateOrder::DayFirst)?.days(&calendar())?;
        Some((range.start.to_string(), range.end.to_string()))
    }

    #[test]
    fn dates_mean_these_days() {
        for (text, from, until) in [
            ("2026-12-01", "2026-12-01", "2026-12-02"),
            ("2026/2/3", "2026-02-03", "2026-02-04"),
            ("1.12.2026", "2026-12-01", "2026-12-02"),
            ("5/6/2026", "2026-06-05", "2026-06-06"),
            ("12/22/2026", "2026-12-22", "2026-12-23"),
            ("5/6/26", "2026-06-05", "2026-06-06"),
            ("24/12", "2025-12-24", "2025-12-25"),
            ("21.12", "2026-12-21", "2026-12-22"),
            ("29/2", "2024-02-29", "2024-03-01"),
            ("2026-02", "2026-02-01", "2026-03-01"),
            ("12/2025", "2025-12-01", "2026-01-01"),
            ("2025", "2025-01-01", "2026-01-01"),
            ("22 Dec 2025", "2025-12-22", "2025-12-23"),
            ("December 22, 2025", "2025-12-22", "2025-12-23"),
            ("dec 2025", "2025-12-01", "2026-01-01"),
            ("3rd march", "2026-03-03", "2026-03-04"),
            ("dec 24", "2025-12-24", "2025-12-25"),
            ("dec", "2026-12-01", "2027-01-01"),
            ("Sept.", "2026-09-01", "2026-10-01"),
            ("today", "2026-12-22", "2026-12-23"),
            ("Yesterday", "2026-12-21", "2026-12-22"),
            ("tuesday", "2026-12-22", "2026-12-23"),
            ("wed", "2026-12-16", "2026-12-17"),
            ("last friday", "2026-12-18", "2026-12-19"),
            ("this week", "2026-12-21", "2026-12-28"),
            ("last  week", "2026-12-14", "2026-12-21"),
            ("this month", "2026-12-01", "2027-01-01"),
            ("last month", "2026-11-01", "2026-12-01"),
            ("this year", "2026-01-01", "2027-01-01"),
            ("last year", "2025-01-01", "2026-01-01"),
            ("last 7 days", "2026-12-15", "2026-12-23"),
            ("past 2 weeks", "2026-12-08", "2026-12-23"),
            ("7 days ago", "2026-12-15", "2026-12-16"),
            ("1 month ago", "2026-11-22", "2026-11-23"),
            ("7d", "2026-12-15", "2026-12-16"),
            ("1y", "2025-12-22", "2025-12-23"),
        ] {
            let expected = Some((from.to_owned(), until.to_owned()));
            assert_eq!(days(text), expected, "{text}");
        }
    }

    #[test]
    fn what_is_no_date_is_not_read_as_one() {
        for text in [
            "",
            "x",
            "20",
            "202",
            "1899",
            "9999",
            "2026-13",
            "2026-02-30",
            "32/1/2026",
            "30/2",
            "de",
            "last",
            "last 7",
            "days ago",
            "7",
            "may june",
            "31 february",
            "5 may 20",
            "7 weeks 2",
            "99999 days ago",
            "-5",
            "1-2-3-4",
            "٥/٦/٢٠٢٦",
            "mondayish",
        ] {
            assert_eq!(When::parse(text, DateOrder::DayFirst), None, "{text}");
        }
    }

    #[test]
    fn the_order_decides_only_what_is_ambiguous() {
        let read = |text| When::parse(text, DateOrder::MonthFirst);
        assert_eq!(read("5/6/2026"), Some(When::Day(date(2026, 5, 6))));
        assert_eq!(read("22/12/2026"), Some(When::Day(date(2026, 12, 22))));
        assert_eq!(read("5.6.2026"), Some(When::Day(date(2026, 6, 5))));
    }

    #[test]
    fn the_week_begins_where_the_calendar_says() {
        let now = date(2026, 12, 20).at(9, 0, 0, 0).in_tz("UTC").unwrap();
        let sunday = Calendar::at(&now, Weekday::Sunday);
        let monday = Calendar::at(&now, Weekday::Monday);
        let this_week = When::This(Unit::Week);
        assert_eq!(this_week.days(&sunday).unwrap().start, date(2026, 12, 20));
        assert_eq!(this_week.days(&monday).unwrap().start, date(2026, 12, 14));
    }

    #[test]
    fn a_day_begins_when_it_does_there() {
        assert_eq!(
            calendar().start_of(date(2026, 12, 22)),
            Some(Timestamp::from_unix_millis(1_797_886_800_000))
        );
        // Midnight did not exist: the clocks went from 23:59 to 01:00.
        let now = date(2026, 6, 1)
            .at(9, 0, 0, 0)
            .in_tz("Africa/Cairo")
            .unwrap();
        let cairo = Calendar::at(&now, Weekday::Sunday);
        let start = cairo.start_of(date(2026, 4, 24)).unwrap();
        let before = cairo.start_of(date(2026, 4, 23)).unwrap();
        assert_eq!(start.unix_millis() - before.unix_millis(), 24 * 3_600_000);
        let next = cairo.start_of(date(2026, 4, 25)).unwrap();
        assert_eq!(next.unix_millis() - start.unix_millis(), 23 * 3_600_000);
    }

    #[test]
    fn half_typed_dates_are_told_from_other_words() {
        for text in [
            "",
            "l",
            "last",
            "last w",
            "last 7",
            "last 7 d",
            "past 2 we",
            "2",
            "2026-",
            "22/1",
            "7 da",
            "5 ma",
            "tod",
            "dece",
            "sun",
        ] {
            assert!(could_become_date(text), "{text}");
        }
        for text in ["budget", "last budget", "7 dwarfs", "2026 plan", "last 7 x"] {
            assert!(!could_become_date(text), "{text}");
        }
    }

    #[test]
    fn far_away_dates_do_not_overflow() {
        for unit in [Unit::Day, Unit::Week, Unit::Month, Unit::Year] {
            let _ = When::Ago(u16::MAX, unit).days(&calendar());
            let _ = When::Past(u16::MAX, unit).days(&calendar());
        }
    }

    proptest! {
        #[test]
        fn written_dates_read_the_same(text in "[0-9a-z ./-]{0,20}|(last|this|past) ?[0-9]{0,4} ?(day|week|month|year)s?|[0-9]{1,2} (may|june?|dec)( 20[0-9]{2})?") {
            for order in [DateOrder::DayFirst, DateOrder::MonthFirst] {
                if let Some(when) = When::parse(&text, order) {
                    let written = when.to_string();
                    let bare = written.trim_matches('"');
                    prop_assert_eq!(When::parse(bare, DateOrder::DayFirst), Some(when));
                    prop_assert_eq!(When::parse(bare, DateOrder::MonthFirst), Some(when));
                    if let Some(days) = when.days(&calendar()) {
                        prop_assert!(days.start < days.end);
                    }
                }
            }
        }
    }
}
