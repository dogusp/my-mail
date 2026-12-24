//! How a meeting repeats, as data: the interface puts it into words with the user's date format.
//!
//! `patternedRecurrence` is a pattern and a range
//! (<https://learn.microsoft.com/graph/api/resources/recurrencepattern> and `recurrencerange`,
//! read 2026-12-22, which list what each type needs).

use my_mail_model::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::pages::string;
use crate::text;

/// A day of the calendar, wherever it is: an all-day meeting is on its date in every time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate {
    days: i64,
}

impl CalendarDate {
    /// The day of this year, month (1 to 12) and day of the month; `None` when there is none such.
    #[must_use]
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        Self::parse(&format!("{year:04}-{month:02}-{day:02}"))
    }

    /// The day so many days later, or earlier.
    #[must_use]
    pub fn plus_days(self, days: i64) -> Self {
        Self {
            days: self.days.saturating_add(days),
        }
    }

    /// 1970-01-01, which days are counted from when they are stored.
    pub(crate) const fn epoch() -> Self {
        Self { days: 0 }
    }

    /// How many days it is from `earlier` to this one.
    #[must_use]
    pub fn days_since(self, earlier: Self) -> i64 {
        self.days.saturating_sub(earlier.days)
    }

    /// The date in `yyyy-mm-dd`, alone or with something after it.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let date = text.get(..10)?;
        let midnight = text::parse_timestamp(&format!("{date}T00:00:00Z"))?;
        Some(Self {
            days: midnight.unix_millis().div_euclid(MILLIS_PER_DAY),
        })
    }

    /// Year, month (1 to 12) and day of the month, in the Gregorian calendar.
    #[must_use]
    pub fn year_month_day(self) -> (i64, i64, i64) {
        text::civil_from_days(self.days)
    }

    /// The day of the week.
    #[must_use]
    pub fn weekday(self) -> Weekday {
        // 1970-01-01 was a Thursday.
        let index = usize::try_from((self.days + 4).rem_euclid(7)).unwrap_or(0);
        Weekday::ALL[index]
    }

    /// Midnight of the day in UTC. The day starts at another moment elsewhere: see
    /// [`MeetingTime::span`](crate::MeetingTime::span).
    #[must_use]
    pub fn utc_midnight(self) -> Timestamp {
        Timestamp::from_unix_millis(self.days * MILLIS_PER_DAY)
    }
}

const MILLIS_PER_DAY: i64 = 86_400_000;

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Weekday {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

impl Weekday {
    pub(crate) const ALL: [Self; 7] = [
        Self::Sunday,
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
    ];
    pub(crate) const NAMES: [&str; 7] = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];

    pub(crate) fn parse(value: &Value) -> Option<Self> {
        let name = value.as_str()?;
        let index = Self::NAMES
            .iter()
            .position(|known| name.eq_ignore_ascii_case(known))?;
        Some(Self::ALL[index])
    }
}

/// Which of a month's matching days (`weekIndex`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs, reason = "the names say it")]
pub enum WeekOfMonth {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

/// On which days a meeting takes place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecurrencePattern {
    /// Every so many days.
    Daily,
    /// On these days of every so many weeks.
    Weekly {
        /// At least one, in the week's order from Sunday, each once.
        days: Vec<Weekday>,
    },
    /// On a day of the month (1 to 31), every so many months.
    MonthlyOnDay {
        /// The day of the month.
        day: u8,
    },
    /// On, for example, the second Thursday, every so many months. With several days, on the
    /// first of them that fits.
    MonthlyOnWeekday {
        /// Which one.
        week: WeekOfMonth,
        /// At least one, as in [`RecurrencePattern::Weekly`].
        days: Vec<Weekday>,
    },
    /// On a date, every so many years.
    YearlyOnDay {
        /// The month (1 to 12).
        month: u8,
        /// The day of the month.
        day: u8,
    },
    /// On, for example, the last Friday of November, every so many years.
    YearlyOnWeekday {
        /// The month (1 to 12).
        month: u8,
        /// Which one.
        week: WeekOfMonth,
        /// At least one, as in [`RecurrencePattern::Weekly`].
        days: Vec<Weekday>,
    },
}

/// When a series ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecurrenceEnd {
    /// It does not.
    Never,
    /// On this day at the latest: the last meeting may be earlier.
    On(CalendarDate),
    /// After so many meetings.
    After(u32),
}

/// How a meeting repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recurrence {
    /// The days.
    pub pattern: RecurrencePattern,
    /// Every so many days, weeks, months or years, as the pattern counts; at least 1.
    pub interval: u32,
    /// The day the series starts to count from; the first meeting may be later.
    pub starts: CalendarDate,
    /// The end.
    pub ends: RecurrenceEnd,
}

/// Reads a `patternedRecurrence`; `None` when there is none, or it lacks what its type needs. (A
/// meeting that repeats in a way not understood is still known to repeat, by its
/// [`EventKind`](crate::EventKind).)
pub(crate) fn parse_recurrence(value: Option<&Value>) -> Option<Recurrence> {
    let object = value?.as_object()?;
    let pattern = object.get("pattern")?.as_object()?;
    let range = object.get("range")?.as_object()?;
    Some(Recurrence {
        pattern: parse_pattern(pattern)?,
        interval: number(pattern, "interval", 1, u32::MAX)?,
        starts: string(range, "startDate").and_then(CalendarDate::parse)?,
        ends: parse_end(range)?,
    })
}

fn parse_pattern(pattern: &Map<String, Value>) -> Option<RecurrencePattern> {
    let kind = string(pattern, "type")?;
    let is = |name: &str| kind.eq_ignore_ascii_case(name);
    let small = |name: &str, most: u32| {
        number(pattern, name, 1, most).and_then(|value| u8::try_from(value).ok())
    };
    Some(if is("daily") {
        RecurrencePattern::Daily
    } else if is("weekly") {
        RecurrencePattern::Weekly {
            days: weekdays(pattern)?,
        }
    } else if is("absoluteMonthly") {
        RecurrencePattern::MonthlyOnDay {
            day: small("dayOfMonth", 31)?,
        }
    } else if is("relativeMonthly") {
        RecurrencePattern::MonthlyOnWeekday {
            week: week(pattern)?,
            days: weekdays(pattern)?,
        }
    } else if is("absoluteYearly") {
        RecurrencePattern::YearlyOnDay {
            month: small("month", 12)?,
            day: small("dayOfMonth", 31)?,
        }
    } else if is("relativeYearly") {
        RecurrencePattern::YearlyOnWeekday {
            month: small("month", 12)?,
            week: week(pattern)?,
            days: weekdays(pattern)?,
        }
    } else {
        return None;
    })
}

fn parse_end(range: &Map<String, Value>) -> Option<RecurrenceEnd> {
    let kind = string(range, "type")?;
    if kind.eq_ignore_ascii_case("noEnd") {
        Some(RecurrenceEnd::Never)
    } else if kind.eq_ignore_ascii_case("endDate") {
        string(range, "endDate")
            .and_then(CalendarDate::parse)
            .map(RecurrenceEnd::On)
    } else if kind.eq_ignore_ascii_case("numbered") {
        number(range, "numberOfOccurrences", 1, u32::MAX).map(RecurrenceEnd::After)
    } else {
        None
    }
}

fn number(object: &Map<String, Value>, name: &str, least: u32, most: u32) -> Option<u32> {
    object
        .get(name)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| (least..=most).contains(value))
}

fn weekdays(pattern: &Map<String, Value>) -> Option<Vec<Weekday>> {
    let named = pattern.get("daysOfWeek")?.as_array()?;
    let days: Vec<Weekday> = Weekday::ALL
        .into_iter()
        .filter(|day| named.iter().any(|name| Weekday::parse(name) == Some(*day)))
        .collect();
    (!days.is_empty()).then_some(days)
}

/// `index`: "Default is `first`".
fn week(pattern: &Map<String, Value>) -> Option<WeekOfMonth> {
    let index = match pattern.get("index") {
        None | Some(Value::Null) => return Some(WeekOfMonth::First),
        Some(index) => index.as_str()?,
    };
    [
        ("first", WeekOfMonth::First),
        ("second", WeekOfMonth::Second),
        ("third", WeekOfMonth::Third),
        ("fourth", WeekOfMonth::Fourth),
        ("last", WeekOfMonth::Last),
    ]
    .into_iter()
    .find_map(|(name, week)| index.eq_ignore_ascii_case(name).then_some(week))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn read(pattern: &Value, range: &Value) -> Option<Recurrence> {
        parse_recurrence(Some(&json!({"pattern": pattern, "range": range})))
    }

    fn forever() -> Value {
        json!({"type": "noEnd", "startDate": "2026-12-17", "endDate": "0001-01-01"})
    }

    fn date(text: &str) -> CalendarDate {
        CalendarDate::parse(text).unwrap()
    }

    #[test]
    fn dates_know_their_parts() {
        let day = date("2026-12-17");
        assert_eq!(day.year_month_day(), (2026, 12, 17));
        assert_eq!(day.weekday(), Weekday::Thursday);
        assert_eq!(date("1970-01-01").weekday(), Weekday::Thursday);
        assert_eq!(date("1969-12-28").weekday(), Weekday::Sunday);
        assert_eq!(day.utc_midnight().unix_millis(), 1_797_465_600_000);
        assert_eq!(date("2026-12-17T00:00:00.0000000"), day);
        for bad in [
            "",
            "2026-12",
            "2026-13-01",
            "2026-02-30",
            "17.12.2026",
            "２０２６",
        ] {
            assert_eq!(CalendarDate::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_pattern_is_read() {
        use RecurrencePattern as P;
        use Weekday::{Friday, Monday, Thursday};
        let cases = [
            (json!({"type": "daily", "interval": 3}), P::Daily, 3),
            (
                json!({"type": "weekly", "interval": 2, "daysOfWeek": ["thursday", "Monday", "monday"], "firstDayOfWeek": "sunday"}),
                P::Weekly {
                    days: vec![Monday, Thursday],
                },
                2,
            ),
            (
                json!({"type": "absoluteMonthly", "interval": 3, "dayOfMonth": 15, "month": 0}),
                P::MonthlyOnDay { day: 15 },
                3,
            ),
            (
                json!({"type": "relativeMonthly", "interval": 1, "daysOfWeek": ["friday"], "index": "last"}),
                P::MonthlyOnWeekday {
                    week: WeekOfMonth::Last,
                    days: vec![Friday],
                },
                1,
            ),
            (
                json!({"type": "absoluteYearly", "interval": 1, "dayOfMonth": 15, "month": 3}),
                P::YearlyOnDay { month: 3, day: 15 },
                1,
            ),
            (
                json!({"type": "relativeYearly", "interval": 1, "daysOfWeek": ["thursday"], "month": 11}),
                P::YearlyOnWeekday {
                    month: 11,
                    week: WeekOfMonth::First,
                    days: vec![Thursday],
                },
                1,
            ),
        ];
        for (pattern, expected, interval) in cases {
            let read = read(&pattern, &forever()).unwrap();
            assert_eq!(read.pattern, expected);
            assert_eq!(read.interval, interval);
            assert_eq!(read.starts, date("2026-12-17"));
            assert_eq!(read.ends, RecurrenceEnd::Never);
        }
    }

    #[test]
    fn every_end_is_read() {
        let ends = |range: Value| {
            read(&json!({"type": "daily", "interval": 1}), &range).map(|read| read.ends)
        };
        assert_eq!(
            ends(json!({"type": "endDate", "startDate": "2026-12-17", "endDate": "2027-03-01"})),
            Some(RecurrenceEnd::On(date("2027-03-01")))
        );
        assert_eq!(
            ends(json!({"type": "numbered", "startDate": "2026-12-17", "numberOfOccurrences": 10})),
            Some(RecurrenceEnd::After(10))
        );
        for bad in [
            json!({"type": "numbered", "startDate": "2026-12-17", "numberOfOccurrences": 0}),
            json!({"type": "endDate", "startDate": "2026-12-17"}),
            json!({"type": "someday", "startDate": "2026-12-17"}),
            json!({"type": "noEnd"}),
            json!({}),
        ] {
            assert_eq!(ends(bad), None);
        }
    }

    #[test]
    fn a_pattern_without_what_it_needs_is_not_guessed() {
        for bad in [
            json!({"type": "daily"}),
            json!({"type": "daily", "interval": 0}),
            json!({"type": "daily", "interval": -1}),
            json!({"type": "weekly", "interval": 1}),
            json!({"type": "weekly", "interval": 1, "daysOfWeek": ["someday"]}),
            json!({"type": "absoluteMonthly", "interval": 1, "dayOfMonth": 32}),
            json!({"type": "absoluteYearly", "interval": 1, "dayOfMonth": 1, "month": 13}),
            json!({"type": "relativeMonthly", "interval": 1, "daysOfWeek": ["friday"], "index": "fifth"}),
            json!({"type": "lunar", "interval": 1}),
            json!({"interval": 1}),
        ] {
            assert_eq!(read(&bad, &forever()), None, "{bad}");
        }
        assert_eq!(parse_recurrence(None), None);
        assert_eq!(parse_recurrence(Some(&json!(null))), None);
        assert_eq!(parse_recurrence(Some(&json!({"pattern": {}}))), None);
    }

    proptest! {
        #[test]
        fn a_date_is_what_was_written(days in 0_i64..200_000) {
            let (year, month, day) = text::civil_from_days(days);
            let read = CalendarDate::parse(&format!("{year:04}-{month:02}-{day:02}"));
            prop_assert_eq!(read.map(CalendarDate::year_month_day), Some((year, month, day)));
        }

        #[test]
        fn no_text_breaks_a_date(text in any::<String>()) {
            let _ = CalendarDate::parse(&text);
        }
    }
}
