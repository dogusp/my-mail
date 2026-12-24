//! How a series repeats: read, written, counted out and cut in two.
//!
//! [`Recurrence`] says on which days a meeting takes place, for the words on the screen. A series that is
//! written, or whose days are counted, needs two things more: on which day its weeks begin (every second week
//! is another week when they begin on Monday) and in which zone its days are
//! (<https://learn.microsoft.com/graph/api/resources/recurrencepattern>, `recurrencerange`, and
//! <https://learn.microsoft.com/graph/outlook-schedule-recurring-events>, read 2026-12-23).
//!
//! **What takes place is always asked of the server** (`calendarView`, `instances`), which knows the meetings
//! that were moved or cancelled. Counting is for what is not there yet (the form's "ends after 10 times: 4
//! March") and for cutting a series.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::error::GraphError;
use crate::pages::string;
use crate::recurrence::{
    CalendarDate, Recurrence, RecurrenceEnd, RecurrencePattern, WeekOfMonth, Weekday,
    parse_recurrence,
};
use crate::text;

/// The longest time between two meetings Exchange keeps: 999 days, 99 weeks, 99 months
/// ([MS-OXOCAL] 2.2.1.44.1, `Period`). Years are kept as months.
const MOST_DAYS: u32 = 999;
const MOST_WEEKS_OR_MONTHS: u32 = 99;
const MOST_YEARS: u32 = MOST_WEEKS_OR_MONTHS / 12;
/// No meeting is looked for after this year.
const LAST_YEAR: i64 = 9999;
/// How many months or years in a row a pattern may miss before it counts as one without days.
const MOST_MISSES: u32 = 48;

/// How a series repeats, whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesRule {
    /// The days, how often, and the end.
    pub recurrence: Recurrence,
    /// The day its weeks begin on. It matters for every second week, third week, …
    pub week_starts: Weekday,
    /// The zone its days are in, when it is said; the event's own otherwise.
    pub zone: Option<String>,
}

/// A series cut in two: "this one and all later ones".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeriesSplit {
    /// What is left of the series before the cut; `None` when nothing is, as the cut is at its first meeting:
    /// then the whole series is meant.
    pub before: Option<SeriesRule>,
    /// The series from the cut on. It begins on the day of the cut.
    pub after: SeriesRule,
}

impl SeriesRule {
    /// A rule whose weeks begin on `week_starts`, in the event's own zone.
    #[must_use]
    pub fn new(recurrence: Recurrence, week_starts: Weekday) -> Self {
        Self {
            recurrence,
            week_starts,
            zone: None,
        }
    }

    /// Reads a `patternedRecurrence`; `None` when there is none or it is not understood.
    pub(crate) fn parse(value: Option<&Value>) -> Option<Self> {
        let recurrence = parse_recurrence(value)?;
        let part = |name: &str| value.and_then(|value| value.get(name));
        Some(Self {
            recurrence,
            // "The default is sunday."
            week_starts: part("pattern")
                .and_then(|pattern| pattern.get("firstDayOfWeek"))
                .and_then(Weekday::parse)
                .unwrap_or(Weekday::Sunday),
            zone: part("range")
                .and_then(Value::as_object)
                .and_then(|range| string(range, "recurrenceTimeZone"))
                .map(|zone| text::one_line(zone, 128))
                .filter(|zone| !zone.is_empty()),
        })
    }

    /// Graph's `patternedRecurrence`, with what the type needs and nothing else: "Setting unsupported
    /// properties … causes an error".
    pub(crate) fn to_json(&self) -> Value {
        let Recurrence {
            pattern,
            interval,
            starts,
            ends,
        } = &self.recurrence;
        let mut said = Map::new();
        let mut say = |name: &str, value: Value| said.insert(name.to_owned(), value);
        say("interval", json!(interval));
        let kind = match pattern {
            RecurrencePattern::Daily => "daily",
            RecurrencePattern::Weekly { days } => {
                say("daysOfWeek", names(days));
                say("firstDayOfWeek", json!(name(self.week_starts)));
                "weekly"
            }
            RecurrencePattern::MonthlyOnDay { day } => {
                say("dayOfMonth", json!(day));
                "absoluteMonthly"
            }
            RecurrencePattern::MonthlyOnWeekday { week, days } => {
                say("index", json!(index(*week)));
                say("daysOfWeek", names(days));
                "relativeMonthly"
            }
            RecurrencePattern::YearlyOnDay { month, day } => {
                say("month", json!(month));
                say("dayOfMonth", json!(day));
                "absoluteYearly"
            }
            RecurrencePattern::YearlyOnWeekday { month, week, days } => {
                say("month", json!(month));
                say("index", json!(index(*week)));
                say("daysOfWeek", names(days));
                "relativeYearly"
            }
        };
        say("type", json!(kind));
        let mut range = json!({ "startDate": written(*starts) });
        match ends {
            RecurrenceEnd::Never => range["type"] = json!("noEnd"),
            RecurrenceEnd::On(day) => {
                range["type"] = json!("endDate");
                range["endDate"] = json!(written(*day));
            }
            RecurrenceEnd::After(times) => {
                range["type"] = json!("numbered");
                range["numberOfOccurrences"] = json!(times);
            }
        }
        if let Some(zone) = &self.zone {
            range["recurrenceTimeZone"] = json!(zone);
        }
        json!({ "pattern": said, "range": range })
    }

    /// Whether it can be sent: it has days that exist, an interval Exchange keeps, and **begins on one of its
    /// own days**. Microsoft takes others too and then begins later; what an interval counts from is said
    /// nowhere for them, so my-mail never writes one (the form moves the start, as Outlook does:
    /// [`SeriesRule::first`]).
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidInput`] says what is wrong.
    pub fn check(&self) -> Result<(), GraphError> {
        let Recurrence {
            pattern,
            interval,
            starts,
            ends,
        } = &self.recurrence;
        let (days, most) = match pattern {
            RecurrencePattern::Daily => (None, MOST_DAYS),
            RecurrencePattern::Weekly { days }
            | RecurrencePattern::MonthlyOnWeekday { days, .. } => {
                (Some(days), MOST_WEEKS_OR_MONTHS)
            }
            RecurrencePattern::MonthlyOnDay { .. } => (None, MOST_WEEKS_OR_MONTHS),
            RecurrencePattern::YearlyOnDay { .. } => (None, MOST_YEARS),
            RecurrencePattern::YearlyOnWeekday { days, .. } => (Some(days), MOST_YEARS),
        };
        if days.is_some_and(Vec::is_empty) {
            return Err(GraphError::InvalidInput("a series without a day"));
        }
        if !(1..=most).contains(interval) {
            return Err(GraphError::InvalidInput(
                "a series with an interval Outlook does not keep",
            ));
        }
        if *ends == RecurrenceEnd::After(0) {
            return Err(GraphError::InvalidInput("a series without a meeting"));
        }
        if self.first() == Some(*starts) {
            Ok(())
        } else {
            Err(GraphError::InvalidInput(
                "a series that does not begin on one of its own days, or ends before it begins",
            ))
        }
    }

    /// The day of its first meeting; `None` when it has none.
    #[must_use]
    pub fn first(&self) -> Option<CalendarDate> {
        self.dates().next()
    }

    /// The days of its meetings in order, as the rule says them: without what was moved or cancelled.
    #[must_use]
    pub fn dates(&self) -> SeriesDates<'_> {
        SeriesDates {
            rule: self,
            period: self.first_period(),
            waiting: Vec::new(),
            given: 0,
            misses: 0,
        }
    }

    /// Cuts the series at its meeting of `day`; `None` when it has none on that day.
    ///
    /// Microsoft has no such call: the first part is written over the series, the second is a new series
    /// ([`GraphClient::split_series`](crate::GraphClient::split_series) says what is lost).
    #[must_use]
    pub fn split_at(&self, day: CalendarDate) -> Option<SeriesSplit> {
        let mut last = None;
        for (earlier, date) in (0_u32..).zip(self.dates()) {
            if date > day {
                return None;
            }
            if date == day {
                let mut before = self.clone();
                let mut after = self.clone();
                after.recurrence.starts = day;
                if let RecurrenceEnd::After(times) = self.recurrence.ends {
                    after.recurrence.ends = RecurrenceEnd::After(times - earlier);
                }
                let before = last.map(|last| {
                    before.recurrence.ends = RecurrenceEnd::On(last);
                    before
                });
                return Some(SeriesSplit { before, after });
            }
            last = Some(date);
        }
        None
    }

    /// The series with only its meetings before `day`; `None` when it has none.
    #[must_use]
    pub fn before(&self, day: CalendarDate) -> Option<Self> {
        let last = self.dates().take_while(|date| *date < day).last()?;
        let mut before = self.clone();
        before.recurrence.ends = RecurrenceEnd::On(last);
        Some(before)
    }

    /// Where counting begins: the day, the first day of the week, or the month (counted from the year 0) of the
    /// first meeting.
    ///
    /// Months and years count from the first one that still has its day: Microsoft's own example is "the first
    /// Thursday of every other month" from 29 August, which begins in September.
    fn first_period(&self) -> i64 {
        let starts = self.recurrence.starts;
        let (year, month, _) = starts.year_month_day();
        let month = year * 12 + month - 1;
        match &self.recurrence.pattern {
            RecurrencePattern::Daily => 0,
            RecurrencePattern::Weekly { .. } => {
                -i64::from(days_after(self.week_starts, starts.weekday()))
            }
            RecurrencePattern::MonthlyOnDay { .. } | RecurrencePattern::MonthlyOnWeekday { .. } => {
                let has_begun = in_month(month, &self.recurrence.pattern) >= Some(starts);
                if has_begun { month } else { month + 1 }
            }
            RecurrencePattern::YearlyOnDay { month, .. }
            | RecurrencePattern::YearlyOnWeekday { month, .. } => {
                let month = year * 12 + i64::from(*month) - 1;
                let has_begun = in_month(month, &self.recurrence.pattern) >= Some(starts);
                if has_begun { month } else { month + 12 }
            }
        }
    }

    /// The days of one period, those before the start included.
    fn in_period(&self, period: i64) -> Vec<CalendarDate> {
        let starts = self.recurrence.starts;
        match &self.recurrence.pattern {
            RecurrencePattern::Daily => vec![starts.plus_days(period)],
            RecurrencePattern::Weekly { days } => {
                let mut after: Vec<u8> = days
                    .iter()
                    .map(|day| days_after(self.week_starts, *day))
                    .collect();
                after.sort_unstable();
                after.dedup();
                after
                    .into_iter()
                    .map(|days| starts.plus_days(period + i64::from(days)))
                    .collect()
            }
            pattern => in_month(period, pattern).into_iter().collect(),
        }
    }

    /// How far apart its periods are, in what [`SeriesRule::first_period`] counts.
    fn step(&self) -> i64 {
        let interval = i64::from(self.recurrence.interval.max(1));
        match self.recurrence.pattern {
            RecurrencePattern::Daily
            | RecurrencePattern::MonthlyOnDay { .. }
            | RecurrencePattern::MonthlyOnWeekday { .. } => interval,
            RecurrencePattern::Weekly { .. } => interval * 7,
            RecurrencePattern::YearlyOnDay { .. } | RecurrencePattern::YearlyOnWeekday { .. } => {
                interval * 12
            }
        }
    }
}

/// The days of a series, from its first meeting on ([`SeriesRule::dates`]). One without an end goes on to the
/// year 9999: take as many as are needed.
#[derive(Debug, Clone)]
pub struct SeriesDates<'a> {
    rule: &'a SeriesRule,
    period: i64,
    /// The rest of the period read last, the latest first.
    waiting: Vec<CalendarDate>,
    given: u32,
    misses: u32,
}

impl Iterator for SeriesDates<'_> {
    type Item = CalendarDate;

    fn next(&mut self) -> Option<CalendarDate> {
        let Recurrence { starts, ends, .. } = self.rule.recurrence;
        if matches!(ends, RecurrenceEnd::After(times) if self.given >= times) {
            return None;
        }
        while self.waiting.is_empty() {
            if self.misses > MOST_MISSES {
                return None;
            }
            self.waiting = self.rule.in_period(self.period);
            self.waiting.retain(|day| *day >= starts);
            self.waiting.reverse();
            self.period = self.period.saturating_add(self.rule.step());
            self.misses += 1;
        }
        self.misses = 0;
        let day = self.waiting.pop()?;
        let is_over = matches!(ends, RecurrenceEnd::On(last) if day > last)
            || day.year_month_day().0 > LAST_YEAR;
        if is_over {
            // Nothing after it is any earlier.
            self.waiting.clear();
            self.misses = MOST_MISSES + 1;
            return None;
        }
        self.given += 1;
        Some(day)
    }
}

/// How many days after `from` the next `day` is, 0 to 6.
fn days_after(from: Weekday, day: Weekday) -> u8 {
    let position = |day: Weekday| {
        Weekday::ALL
            .iter()
            .zip(0_u8..)
            .find_map(|(known, position)| (*known == day).then_some(position))
            .unwrap_or(0)
    };
    (7 + position(day) - position(from)) % 7
}

/// The day a monthly or yearly pattern has in a month (counted from the year 0). A month without that day has
/// its last one: "If for a particular month this value is larger than the number of days in the month, the
/// last day of the month is assumed"
/// (<https://learn.microsoft.com/exchange/client-developer/web-service-reference/dayofmonth>; Graph's own page
/// is silent about it).
fn in_month(month: i64, pattern: &RecurrencePattern) -> Option<CalendarDate> {
    let first_of = |month: i64| {
        CalendarDate::new(
            u16::try_from(month.div_euclid(12)).ok()?,
            u8::try_from(month.rem_euclid(12) + 1).ok()?,
            1,
        )
    };
    let first = first_of(month)?;
    let length = match first_of(month + 1) {
        Some(next) => next.days_since(first),
        // December 9999.
        None => 31,
    };
    let (week, days) = match pattern {
        RecurrencePattern::MonthlyOnDay { day } | RecurrencePattern::YearlyOnDay { day, .. } => {
            return Some(first.plus_days(i64::from(*day).clamp(1, length) - 1));
        }
        RecurrencePattern::MonthlyOnWeekday { week, days }
        | RecurrencePattern::YearlyOnWeekday { week, days, .. } => (week, days),
        RecurrencePattern::Daily | RecurrencePattern::Weekly { .. } => return None,
    };
    let mut matching = (0..length)
        .map(|day| first.plus_days(day))
        .filter(|date| days.contains(&date.weekday()));
    match week {
        WeekOfMonth::First => matching.next(),
        WeekOfMonth::Second => matching.nth(1),
        WeekOfMonth::Third => matching.nth(2),
        WeekOfMonth::Fourth => matching.nth(3),
        WeekOfMonth::Last => matching.next_back(),
    }
}

/// `2026-12-24`.
pub(super) fn written(date: CalendarDate) -> String {
    let (year, month, day) = date.year_month_day();
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) fn name(day: Weekday) -> &'static str {
    let at = Weekday::ALL.iter().position(|known| *known == day);
    Weekday::NAMES[at.unwrap_or(0)]
}

fn names(days: &[Weekday]) -> Value {
    days.iter().map(|day| json!(name(*day))).collect()
}

fn index(week: WeekOfMonth) -> &'static str {
    match week {
        WeekOfMonth::First => "first",
        WeekOfMonth::Second => "second",
        WeekOfMonth::Third => "third",
        WeekOfMonth::Fourth => "fourth",
        WeekOfMonth::Last => "last",
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::{self, Weekday as Day};
    use proptest::prelude::*;

    use super::*;

    fn day(text: &str) -> CalendarDate {
        CalendarDate::parse(text).unwrap()
    }

    fn rule(
        pattern: RecurrencePattern,
        interval: u32,
        starts: &str,
        ends: RecurrenceEnd,
    ) -> SeriesRule {
        let recurrence = Recurrence {
            pattern,
            interval,
            starts: day(starts),
            ends,
        };
        SeriesRule::new(recurrence, Weekday::Monday)
    }

    fn first(rule: &SeriesRule, count: usize) -> Vec<String> {
        rule.dates().take(count).map(written).collect()
    }

    #[test]
    fn every_pattern_has_its_days() {
        use RecurrencePattern as P;
        use Weekday::{Friday, Monday, Thursday, Wednesday};
        let never = RecurrenceEnd::Never;
        for (rule, days) in [
            (
                rule(P::Daily, 3, "2026-12-30", never),
                ["2026-12-30", "2027-01-02", "2027-01-05"],
            ),
            (
                rule(
                    P::Weekly {
                        days: vec![Monday, Wednesday],
                    },
                    2,
                    "2026-12-16",
                    never,
                ),
                ["2026-12-16", "2026-12-28", "2026-12-30"],
            ),
            (
                rule(P::MonthlyOnDay { day: 31 }, 1, "2027-01-31", never),
                ["2027-01-31", "2027-02-28", "2027-03-31"],
            ),
            // Microsoft's own example.
            (
                rule(
                    P::MonthlyOnWeekday {
                        week: WeekOfMonth::First,
                        days: vec![Thursday],
                    },
                    2,
                    "2017-08-29",
                    never,
                ),
                ["2017-09-07", "2017-11-02", "2018-01-04"],
            ),
            (
                rule(
                    P::MonthlyOnWeekday {
                        week: WeekOfMonth::Last,
                        days: vec![Monday, Friday],
                    },
                    1,
                    "2026-12-01",
                    never,
                ),
                ["2026-12-28", "2027-01-29", "2027-02-26"],
            ),
            (
                rule(P::YearlyOnDay { month: 2, day: 29 }, 1, "2028-02-29", never),
                ["2028-02-29", "2029-02-28", "2030-02-28"],
            ),
            (
                rule(
                    P::YearlyOnWeekday {
                        month: 11,
                        week: WeekOfMonth::Fourth,
                        days: vec![Thursday],
                    },
                    1,
                    "2026-12-01",
                    never,
                ),
                ["2027-11-25", "2028-11-23", "2029-11-22"],
            ),
        ] {
            assert_eq!(first(&rule, 3), days, "{rule:?}");
        }
    }

    #[test]
    fn every_second_week_depends_on_where_weeks_begin() {
        // RFC 5545 has this example: the same words, two results.
        let days = vec![Weekday::Sunday, Weekday::Tuesday];
        let mut rule = rule(
            RecurrencePattern::Weekly { days },
            2,
            "1997-08-05",
            RecurrenceEnd::After(4),
        );
        assert_eq!(
            first(&rule, 9),
            ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]
        );
        rule.week_starts = Weekday::Sunday;
        assert_eq!(
            first(&rule, 9),
            ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]
        );
    }

    #[test]
    fn a_series_ends_where_it_says() {
        let daily = |ends| rule(RecurrencePattern::Daily, 2, "2026-12-15", ends);
        assert_eq!(first(&daily(RecurrenceEnd::After(2)), 9).len(), 2);
        assert_eq!(
            first(&daily(RecurrenceEnd::On(day("2026-12-18"))), 9),
            ["2026-12-15", "2026-12-17"]
        );
        let over = daily(RecurrenceEnd::On(day("2026-12-14")));
        assert_eq!(over.first(), None);
        assert!(over.check().is_err());
        let last = rule(
            RecurrencePattern::MonthlyOnDay { day: 31 },
            1,
            "9999-11-30",
            RecurrenceEnd::Never,
        );
        assert_eq!(first(&last, 9), ["9999-11-30", "9999-12-31"]);
    }

    #[test]
    fn what_outlook_would_not_keep_is_not_sent() {
        let never = RecurrenceEnd::Never;
        let start = "2026-12-15"; // A Tuesday.
        let good = rule(RecurrencePattern::Daily, 999, start, never);
        assert!(good.check().is_ok());
        for bad in [
            rule(RecurrencePattern::Daily, 1000, start, never),
            rule(RecurrencePattern::Daily, 0, start, never),
            rule(RecurrencePattern::Daily, 1, start, RecurrenceEnd::After(0)),
            rule(RecurrencePattern::Weekly { days: vec![] }, 1, start, never),
            rule(
                RecurrencePattern::Weekly {
                    days: vec![Weekday::Monday],
                },
                1,
                start,
                never,
            ),
            rule(
                RecurrencePattern::Weekly {
                    days: vec![Weekday::Tuesday],
                },
                100,
                start,
                never,
            ),
            rule(RecurrencePattern::MonthlyOnDay { day: 14 }, 1, start, never),
            rule(
                RecurrencePattern::YearlyOnDay { month: 12, day: 15 },
                9,
                start,
                never,
            ),
            rule(
                RecurrencePattern::MonthlyOnWeekday {
                    week: WeekOfMonth::First,
                    days: vec![],
                },
                1,
                start,
                never,
            ),
        ] {
            assert!(
                matches!(bad.check(), Err(GraphError::InvalidInput(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn graphs_form_has_what_the_type_needs_and_no_more() {
        let mut weekly = rule(
            RecurrencePattern::Weekly {
                days: vec![Weekday::Monday, Weekday::Friday],
            },
            2,
            "2026-12-14",
            RecurrenceEnd::On(day("2027-03-01")),
        );
        assert_eq!(
            weekly.to_json(),
            json!({
                "pattern": {"type": "weekly", "interval": 2, "daysOfWeek": ["monday", "friday"], "firstDayOfWeek": "monday"},
                "range": {"type": "endDate", "startDate": "2026-12-14", "endDate": "2027-03-01"}
            })
        );
        weekly.zone = Some("Turkey Standard Time".to_owned());
        assert_eq!(
            weekly.to_json()["range"]["recurrenceTimeZone"],
            "Turkey Standard Time"
        );
        let relative = rule(
            RecurrencePattern::YearlyOnWeekday {
                month: 11,
                week: WeekOfMonth::Last,
                days: vec![Weekday::Friday],
            },
            1,
            "2026-11-27",
            RecurrenceEnd::After(3),
        );
        assert_eq!(
            relative.to_json(),
            json!({
                "pattern": {"type": "relativeYearly", "interval": 1, "month": 11, "index": "last", "daysOfWeek": ["friday"]},
                "range": {"type": "numbered", "startDate": "2026-11-27", "numberOfOccurrences": 3}
            })
        );
    }

    #[test]
    fn a_rule_not_understood_is_none() {
        assert_eq!(SeriesRule::parse(None), None);
        assert_eq!(
            SeriesRule::parse(Some(&json!({"pattern": {}, "range": {}}))),
            None
        );
        let read = SeriesRule::parse(Some(&json!({
            "pattern": {"type": "daily", "interval": 1, "firstDayOfWeek": "someday"},
            "range": {"type": "noEnd", "startDate": "2026-12-14", "recurrenceTimeZone": " "}
        })))
        .unwrap();
        assert_eq!((read.week_starts, read.zone), (Weekday::Sunday, None));
    }

    #[test]
    fn a_series_is_cut_at_one_of_its_meetings() {
        let days = vec![Weekday::Monday, Weekday::Wednesday];
        let rule = rule(
            RecurrencePattern::Weekly { days },
            2,
            "2026-12-14",
            RecurrenceEnd::After(6),
        );
        let split = rule.split_at(day("2026-12-30")).unwrap();
        assert_eq!(
            first(split.before.as_ref().unwrap(), 9),
            ["2026-12-14", "2026-12-16", "2026-12-28"]
        );
        assert_eq!(
            first(&split.after, 9),
            ["2026-12-30", "2027-01-11", "2027-01-13"]
        );
        assert!(split.after.check().is_ok());
        let whole = rule.split_at(day("2026-12-14")).unwrap();
        assert_eq!((whole.before, &whole.after), (None, &rule));
        assert_eq!(rule.split_at(day("2026-12-21")), None);
        assert_eq!(rule.split_at(day("2028-12-21")), None);
        assert_eq!(rule.split_at(day("2020-12-21")), None);
    }

    fn weekday() -> impl Strategy<Value = Weekday> {
        (0_usize..7).prop_map(|index| Weekday::ALL[index])
    }

    fn weekdays() -> impl Strategy<Value = Vec<Weekday>> {
        prop::collection::btree_set(weekday(), 1..=7).prop_map(|days| days.into_iter().collect())
    }

    fn week() -> impl Strategy<Value = WeekOfMonth> {
        prop_oneof![
            Just(WeekOfMonth::First),
            Just(WeekOfMonth::Second),
            Just(WeekOfMonth::Third),
            Just(WeekOfMonth::Fourth),
            Just(WeekOfMonth::Last),
        ]
    }

    fn rules() -> impl Strategy<Value = SeriesRule> {
        let pattern = prop_oneof![
            Just(RecurrencePattern::Daily),
            weekdays().prop_map(|days| RecurrencePattern::Weekly { days }),
            (1_u8..=31).prop_map(|day| RecurrencePattern::MonthlyOnDay { day }),
            (week(), weekdays())
                .prop_map(|(week, days)| RecurrencePattern::MonthlyOnWeekday { week, days }),
            (1_u8..=12, 1_u8..=31)
                .prop_map(|(month, day)| RecurrencePattern::YearlyOnDay { month, day }),
            (1_u8..=12, week(), weekdays()).prop_map(|(month, week, days)| {
                RecurrencePattern::YearlyOnWeekday { month, week, days }
            }),
        ];
        let ends = prop_oneof![
            Just(RecurrenceEnd::Never),
            (0_i64..4000).prop_map(|days| RecurrenceEnd::On(day("2026-01-01").plus_days(days))),
            (1_u32..60).prop_map(RecurrenceEnd::After),
        ];
        (pattern, 1_u32..6, 0_i64..1500, ends, weekday()).prop_map(
            |(pattern, interval, start, ends, week)| {
                let recurrence = Recurrence {
                    pattern,
                    interval,
                    starts: day("2026-01-01").plus_days(start),
                    ends,
                };
                SeriesRule::new(recurrence, week)
            },
        )
    }

    fn theirs(day: Weekday) -> Day {
        match day {
            Weekday::Sunday => Day::Sunday,
            Weekday::Monday => Day::Monday,
            Weekday::Tuesday => Day::Tuesday,
            Weekday::Wednesday => Day::Wednesday,
            Weekday::Thursday => Day::Thursday,
            Weekday::Friday => Day::Friday,
            Weekday::Saturday => Day::Saturday,
        }
    }

    fn civil(date: CalendarDate) -> civil::Date {
        written(date).parse().unwrap()
    }

    /// Whether the pattern alone, without its interval, has `date`: worked out from the date with another
    /// calendar, day by day, where the code above goes from month to month.
    fn fits(pattern: &RecurrencePattern, date: civil::Date) -> bool {
        let among = |days: &[Weekday]| days.iter().any(|day| theirs(*day) == date.weekday());
        let on_day = |day: u8| date.day() == i8::try_from(day).unwrap().min(date.days_in_month());
        let which = |week: WeekOfMonth, days: &[Weekday]| {
            let is_among =
                |other: civil::Date| days.iter().any(|day| theirs(*day) == other.weekday());
            let before = (1..date.day())
                .filter(|day| is_among(civil::date(date.year(), date.month(), *day)));
            let after = (date.day() + 1..=date.days_in_month())
                .filter(|day| is_among(civil::date(date.year(), date.month(), *day)));
            match week {
                WeekOfMonth::First => before.count() == 0,
                WeekOfMonth::Second => before.count() == 1,
                WeekOfMonth::Third => before.count() == 2,
                WeekOfMonth::Fourth => before.count() == 3,
                WeekOfMonth::Last => after.count() == 0,
            }
        };
        match pattern {
            RecurrencePattern::Daily => true,
            RecurrencePattern::Weekly { days } => among(days),
            RecurrencePattern::MonthlyOnDay { day } => on_day(*day),
            RecurrencePattern::MonthlyOnWeekday { week, days } => among(days) && which(*week, days),
            RecurrencePattern::YearlyOnDay { month, day } => {
                date.month() == i8::try_from(*month).unwrap() && on_day(*day)
            }
            RecurrencePattern::YearlyOnWeekday { month, week, days } => {
                date.month() == i8::try_from(*month).unwrap() && among(days) && which(*week, days)
            }
        }
    }

    /// The days of a rule, found by looking at every day of ten years.
    fn counted(rule: &SeriesRule) -> Vec<String> {
        let Recurrence {
            pattern,
            interval,
            starts,
            ends,
        } = &rule.recurrence;
        let start = civil(*starts);
        let week_of = |date: civil::Date| {
            let back = date.weekday().since(theirs(rule.week_starts));
            date.checked_sub(jiff::Span::new().days(back)).unwrap()
        };
        let mut anchor: Option<civil::Date> = None;
        let mut found = Vec::new();
        for date in start.series(jiff::Span::new().days(1)).take(3700) {
            if matches!(ends, RecurrenceEnd::On(last) if date > civil(*last))
                || matches!(ends, RecurrenceEnd::After(times) if found.len() >= *times as usize)
            {
                break;
            }
            if !fits(pattern, date) {
                continue;
            }
            // Weeks and days count from the start, months and years from the first that fits.
            let from = *anchor.get_or_insert(date);
            let months = |date: civil::Date| i32::from(date.year()) * 12 + i32::from(date.month());
            let apart = match pattern {
                RecurrencePattern::Daily => (date - start).get_days(),
                RecurrencePattern::Weekly { .. } => (week_of(date) - week_of(start)).get_days() / 7,
                RecurrencePattern::MonthlyOnDay { .. }
                | RecurrencePattern::MonthlyOnWeekday { .. } => months(date) - months(from),
                _ => i32::from(date.year()) - i32::from(from.year()),
            };
            if apart % i32::try_from(*interval).unwrap() == 0 {
                found.push(date.to_string());
            }
        }
        found
    }

    proptest! {
        #[test]
        fn the_days_are_those_another_calculation_finds(rule in rules()) {
            let expected = counted(&rule);
            let days: Vec<String> = rule
                .dates()
                .take_while(|date| date.days_since(rule.recurrence.starts) < 3700)
                .map(written)
                .collect();
            prop_assert_eq!(days, expected);
        }

        #[test]
        fn a_cut_loses_no_meeting_and_adds_none(rule in rules(), at in 0_usize..40) {
            let all: Vec<_> = rule.dates().take(60).collect();
            if let Some(cut) = all.get(at) {
                let split = rule.split_at(*cut).unwrap();
                let before = split.before.map_or(Vec::new(), |before| before.dates().collect());
                let after = split.after.dates().take(60 - before.len());
                let both: Vec<_> = before.iter().copied().chain(after).collect();
                prop_assert_eq!(both, all);
                prop_assert_eq!(before.len(), at);
            }
        }

        #[test]
        fn a_rule_is_written_and_read_back(rule in rules()) {
            let mut read = SeriesRule::parse(Some(&rule.to_json())).unwrap();
            if !matches!(rule.recurrence.pattern, RecurrencePattern::Weekly { .. }) {
                // Said only where it counts.
                prop_assert_eq!(read.week_starts, Weekday::Sunday);
                read.week_starts = rule.week_starts;
            }
            prop_assert_eq!(read, rule);
        }
    }
}
