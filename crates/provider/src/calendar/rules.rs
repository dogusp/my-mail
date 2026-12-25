//! How a series repeats, between the panel's own words ([`RepeatRule`]) and the rules of the clients.
//!
//! What the panel has no word for is [`Repeats::OwnWay`]: it is shown and kept, and never written anew.

use jiff::civil::Time;
use jiff::tz::TimeZone;
use my_mail_graph::{
    CalendarDate, Recurrence, RecurrenceEnd, RecurrencePattern, SeriesRule, WeekOfMonth,
};
use my_mail_ical::{CalendarTime, Event, Frequency, Property, Rule, Skip, WeekdayOf, zone_named};
use my_mail_model::{
    Day, RepeatEnd, RepeatOn, RepeatProblem, RepeatRule, Repeats, Weekday, WhichWeek,
};

use super::error::Refusal;
use super::times;

/// The longest rule of a stranger that is kept to be shown, in lines and in bytes of one.
const MAX_LINES: usize = 50;
const MAX_LINE: usize = 4_096;
/// The lines that say how something repeats.
const NAMES: [&str; 4] = ["RRULE", "EXRULE", "RDATE", "EXDATE"];

const WEEKDAYS: [(Weekday, jiff::civil::Weekday, my_mail_graph::Weekday); 7] = {
    use jiff::civil::Weekday as Civil;
    use my_mail_graph::Weekday as Graph;
    [
        (Weekday::Monday, Civil::Monday, Graph::Monday),
        (Weekday::Tuesday, Civil::Tuesday, Graph::Tuesday),
        (Weekday::Wednesday, Civil::Wednesday, Graph::Wednesday),
        (Weekday::Thursday, Civil::Thursday, Graph::Thursday),
        (Weekday::Friday, Civil::Friday, Graph::Friday),
        (Weekday::Saturday, Civil::Saturday, Graph::Saturday),
        (Weekday::Sunday, Civil::Sunday, Graph::Sunday),
    ]
};
const WEEKS: [(WhichWeek, i8, WeekOfMonth); 5] = [
    (WhichWeek::First, 1, WeekOfMonth::First),
    (WhichWeek::Second, 2, WeekOfMonth::Second),
    (WhichWeek::Third, 3, WeekOfMonth::Third),
    (WhichWeek::Fourth, 4, WeekOfMonth::Fourth),
    (WhichWeek::Last, -1, WeekOfMonth::Last),
];

fn civil(day: Weekday) -> jiff::civil::Weekday {
    let found = WEEKDAYS.iter().find(|(model, ..)| *model == day);
    found.map_or(jiff::civil::Weekday::Monday, |(_, civil, _)| *civil)
}

pub(super) fn of_civil(day: jiff::civil::Weekday) -> Weekday {
    let found = WEEKDAYS.iter().find(|(_, civil, _)| *civil == day);
    found.map_or(Weekday::Monday, |(model, ..)| *model)
}

fn graph(day: Weekday) -> my_mail_graph::Weekday {
    let found = WEEKDAYS.iter().find(|(model, ..)| *model == day);
    found.map_or(my_mail_graph::Weekday::Monday, |(.., graph)| *graph)
}

pub(super) fn of_graph(day: my_mail_graph::Weekday) -> Weekday {
    let found = WEEKDAYS.iter().find(|(.., graph)| *graph == day);
    found.map_or(Weekday::Monday, |(model, ..)| *model)
}

fn nth(which: WhichWeek, day: Weekday) -> WeekdayOf {
    let found = WEEKS.iter().find(|(model, ..)| *model == which);
    WeekdayOf::nth(found.map_or(1, |(_, number, _)| *number), civil(day))
}

fn of_nth(number: i8) -> Option<WhichWeek> {
    let found = WEEKS.iter().find(|(_, known, _)| *known == number)?;
    Some(found.0)
}

/// The rule for a series that begins at `start`. It ends with a day where that is a day, and with a moment otherwise, as
/// RFC 5545 has it.
pub(super) fn to_ical(
    rule: &RepeatRule,
    start: &CalendarTime,
    own: &TimeZone,
) -> Result<Rule, Refusal> {
    let none = Refusal::Repeats(RepeatProblem::NoSuchDay);
    let month_day = |day: u8| i8::try_from(day).map_err(|_| none);
    let mut made = Rule::every(match rule.on {
        RepeatOn::Days => Frequency::Daily,
        RepeatOn::Weeks { .. } => Frequency::Weekly,
        RepeatOn::MonthDay(_) | RepeatOn::MonthWeekday(..) => Frequency::Monthly,
        RepeatOn::YearDay(..) | RepeatOn::YearWeekday(..) => Frequency::Yearly,
    });
    made.interval = rule.every;
    match rule.on {
        RepeatOn::Days => {}
        RepeatOn::Weeks { days, starts } => {
            made.weekdays = days
                .iter()
                .map(|day| WeekdayOf::every(civil(day)))
                .collect();
            made.week_start = civil(starts);
        }
        RepeatOn::MonthDay(day) => made.month_days = vec![month_day(day)?],
        RepeatOn::MonthWeekday(which, day) => made.weekdays = vec![nth(which, day)],
        RepeatOn::YearDay(month, day) => {
            made.months = vec![month];
            made.month_days = vec![month_day(day)?];
        }
        RepeatOn::YearWeekday(month, which, day) => {
            made.months = vec![month];
            made.weekdays = vec![nth(which, day)];
        }
    }
    match rule.ends {
        RepeatEnd::Never => {}
        RepeatEnd::After(times) => made.count = Some(times),
        RepeatEnd::On(day) => made.until = Some(until(day, start, own).ok_or(none)?),
    }
    Ok(made)
}

/// The end of `day`, on the clock of `start`.
fn until(day: Day, start: &CalendarTime, own: &TimeZone) -> Option<CalendarTime> {
    let day = times::date(day)?;
    let end = day.to_datetime(Time::constant(23, 59, 59, 0));
    Some(match start {
        CalendarTime::Day(_) => CalendarTime::Day(day),
        CalendarTime::Floating(_) => CalendarTime::Floating(end),
        CalendarTime::Utc(_) => CalendarTime::Utc(end),
        CalendarTime::Zoned(_, name) => {
            let zone = zone_named(name).unwrap_or_else(|| own.clone());
            CalendarTime::from_moment(zone.to_timestamp(end).ok()?)
        }
    })
}

/// The last day a series that begins at `start` can take place on.
fn last_day(until: &CalendarTime, start: &CalendarTime, own: &TimeZone) -> Option<Day> {
    let zone = match start {
        CalendarTime::Zoned(_, name) => zone_named(name).unwrap_or_else(|| own.clone()),
        _ => TimeZone::UTC,
    };
    let last = match until {
        CalendarTime::Day(day) => return times::day(*day),
        CalendarTime::Utc(at) if !start.is_day() && !matches!(start, CalendarTime::Floating(_)) => {
            zone.to_datetime(TimeZone::UTC.to_timestamp(*at).ok()?)
        }
        other => other.clock(),
    };
    let day = times::day(last.date())?;
    // It ends before that day's would begin.
    let is_before = !start.is_day() && last.time() < start.clock().time();
    Some(if is_before { day.plus(-1) } else { day })
}

/// What a rule says for a series that begins at `start`; `None` when the panel has no word for it.
pub(super) fn from_ical(rule: &Rule, start: &CalendarTime, own: &TimeZone) -> Option<RepeatRule> {
    let has_more = !(rule.weeks.is_empty()
        && rule.year_days.is_empty()
        && rule.hours.is_empty()
        && rule.minutes.is_empty()
        && rule.seconds.is_empty()
        && rule.skip == Skip::Omit);
    let first = times::day(start.date())?;
    let (_, first_month, first_date) = first.date();
    // "The first Monday" is written in two ways.
    let which = match (rule.weekdays.as_slice(), rule.positions.as_slice()) {
        ([one], []) => Some((one.which, one.day())),
        ([one], [position]) if one.which == 0 => Some((i8::try_from(*position).ok()?, one.day())),
        _ => None,
    };
    let every_week = || {
        let is_plain = rule.positions.is_empty() && rule.weekdays.iter().all(|day| day.which == 0);
        is_plain.then(|| match rule.weekdays.as_slice() {
            [] => [Weekday::of(first)].into_iter().collect(),
            days => days.iter().map(|day| of_civil(day.day())).collect(),
        })
    };
    let date = |usual: u8| match rule.month_days.as_slice() {
        [] => Some(usual),
        [day] => u8::try_from(*day).ok(),
        _ => None,
    };
    let no_weekday = rule.weekdays.is_empty() && rule.positions.is_empty();
    let on = match (rule.frequency, rule.months.as_slice()) {
        _ if has_more => return None,
        (Frequency::Daily, []) if no_weekday && rule.month_days.is_empty() => RepeatOn::Days,
        (Frequency::Weekly, []) if rule.month_days.is_empty() => RepeatOn::Weeks {
            days: every_week()?,
            starts: of_civil(rule.week_start),
        },
        (Frequency::Monthly, []) if no_weekday => RepeatOn::MonthDay(date(first_date)?),
        (Frequency::Monthly, []) if rule.month_days.is_empty() => {
            let (number, day) = which?;
            RepeatOn::MonthWeekday(of_nth(number)?, of_civil(day))
        }
        (Frequency::Yearly, []) if no_weekday && rule.month_days.is_empty() => {
            RepeatOn::YearDay(first_month, first_date)
        }
        (Frequency::Yearly, [month]) if no_weekday => RepeatOn::YearDay(*month, date(first_date)?),
        (Frequency::Yearly, [month]) if rule.month_days.is_empty() => {
            let (number, day) = which?;
            RepeatOn::YearWeekday(*month, of_nth(number)?, of_civil(day))
        }
        _ => return None,
    };
    let ends = match (rule.count, &rule.until) {
        (None, None) => RepeatEnd::Never,
        (Some(times), None) => RepeatEnd::After(times),
        (None, Some(until)) => RepeatEnd::On(last_day(until, start, own)?),
        (Some(_), Some(_)) => return None,
    };
    kept(
        RepeatRule {
            every: rule.interval,
            on,
            ends,
        },
        first,
    )
}

/// The rule, unless it is none. One that does not begin on a day of its own is one all the same: servers have such.
fn kept(rule: RepeatRule, first: Day) -> Option<RepeatRule> {
    match rule.check(first) {
        Ok(()) | Err(RepeatProblem::StartsElsewhere) => Some(rule),
        Err(_) => None,
    }
}

/// How an event of a file repeats; `None` for once.
pub(super) fn of_event(event: &Event, start: &CalendarTime, own: &TimeZone) -> Option<Repeats> {
    let repeats = event.repeats();
    let lines: Vec<&Property> = NAMES
        .iter()
        .flat_map(|name| event.component().all(name))
        .collect();
    let has = |name: &str| {
        lines
            .iter()
            .any(|line| line.name().eq_ignore_ascii_case(name))
    };
    if !repeats.is_series() && repeats.problem.is_none() {
        return None;
    }
    let simple = match repeats.rules.as_slice() {
        [rule] if repeats.problem.is_none() && !has("RDATE") && !has("EXRULE") => {
            from_ical(rule, start, own)
        }
        _ => None,
    };
    Some(simple.map_or_else(
        || {
            let lines = lines.iter().map(|line| line_of(line));
            own_way(lines)
        },
        Repeats::By,
    ))
}

/// Lines as a stranger wrote them, as many as are worth keeping.
pub(super) fn own_way(lines: impl IntoIterator<Item = String>) -> Repeats {
    let lines = lines.into_iter().filter(|line| line.len() <= MAX_LINE);
    Repeats::OwnWay(lines.take(MAX_LINES).collect())
}

fn line_of(property: &Property) -> String {
    let mut line = property.name().to_ascii_uppercase();
    if let Some(zone) = property.parameter("TZID") {
        line.push_str(";TZID=");
        line.push_str(&zone);
    }
    line.push(':');
    line.push_str(property.value());
    line
}

/// The rule for Microsoft, for a series whose first meeting is on `first`.
pub(super) fn to_graph(rule: &RepeatRule, first: Day) -> Result<SeriesRule, Refusal> {
    let none = Refusal::Repeats(RepeatProblem::NoSuchDay);
    let week = |which: WhichWeek| {
        let found = WEEKS.iter().find(|(model, ..)| *model == which);
        found.map_or(WeekOfMonth::First, |(.., graph)| *graph)
    };
    let mut starts = my_mail_graph::Weekday::Monday;
    let pattern = match rule.on {
        RepeatOn::Days => RecurrencePattern::Daily,
        RepeatOn::Weeks { days, starts: day } => {
            starts = graph(day);
            // "In the week's order from Sunday."
            let mut days: Vec<_> = days.iter().map(graph).collect();
            days.sort_unstable();
            RecurrencePattern::Weekly { days }
        }
        RepeatOn::MonthDay(day) => RecurrencePattern::MonthlyOnDay { day },
        RepeatOn::MonthWeekday(which, day) => RecurrencePattern::MonthlyOnWeekday {
            week: week(which),
            days: vec![graph(day)],
        },
        RepeatOn::YearDay(month, day) => RecurrencePattern::YearlyOnDay { month, day },
        RepeatOn::YearWeekday(month, which, day) => RecurrencePattern::YearlyOnWeekday {
            month,
            week: week(which),
            days: vec![graph(day)],
        },
    };
    let ends = match rule.ends {
        RepeatEnd::Never => RecurrenceEnd::Never,
        RepeatEnd::On(day) => RecurrenceEnd::On(times::graph_date(day).ok_or(none)?),
        RepeatEnd::After(times) => RecurrenceEnd::After(times),
    };
    let recurrence = Recurrence {
        pattern,
        interval: rule.every,
        starts: times::graph_date(first).ok_or(none)?,
        ends,
    };
    Ok(SeriesRule::new(recurrence, starts))
}

/// How a series of Microsoft's repeats.
pub(super) fn from_graph(rule: Option<&SeriesRule>) -> Repeats {
    let Some(rule) = rule else {
        return Repeats::OwnWay(Vec::new());
    };
    let said = simple(rule);
    said.map_or_else(|| lines(rule), Repeats::By)
}

fn simple(rule: &SeriesRule) -> Option<RepeatRule> {
    let week = |of: WeekOfMonth| {
        let found = WEEKS.iter().find(|(.., graph)| *graph == of)?;
        Some(found.0)
    };
    let one = |days: &[my_mail_graph::Weekday]| match days {
        [day] => Some(of_graph(*day)),
        _ => None,
    };
    let on = match &rule.recurrence.pattern {
        RecurrencePattern::Daily => RepeatOn::Days,
        RecurrencePattern::Weekly { days } => RepeatOn::Weeks {
            days: days.iter().map(|day| of_graph(*day)).collect(),
            starts: of_graph(rule.week_starts),
        },
        RecurrencePattern::MonthlyOnDay { day } => RepeatOn::MonthDay(*day),
        RecurrencePattern::MonthlyOnWeekday { week: of, days } => {
            RepeatOn::MonthWeekday(week(*of)?, one(days)?)
        }
        RecurrencePattern::YearlyOnDay { month, day } => RepeatOn::YearDay(*month, *day),
        RecurrencePattern::YearlyOnWeekday {
            month,
            week: of,
            days,
        } => RepeatOn::YearWeekday(*month, week(*of)?, one(days)?),
    };
    let ends = match rule.recurrence.ends {
        RecurrenceEnd::Never => RepeatEnd::Never,
        RecurrenceEnd::On(day) => RepeatEnd::On(times::from_graph_date(day)?),
        RecurrenceEnd::After(times) => RepeatEnd::After(times),
    };
    kept(
        RepeatRule {
            every: rule.recurrence.interval,
            on,
            ends,
        },
        times::from_graph_date(rule.recurrence.starts)?,
    )
}

/// "The first Tuesday or Thursday of the month", which Outlook has and the panel has not.
fn lines(rule: &SeriesRule) -> Repeats {
    let (month, week, days) = match &rule.recurrence.pattern {
        RecurrencePattern::MonthlyOnWeekday { week, days } => (None, *week, days),
        RecurrencePattern::YearlyOnWeekday { month, week, days } => (Some(*month), *week, days),
        _ => return Repeats::OwnWay(Vec::new()),
    };
    let mut made = Rule::every(if month.is_some() {
        Frequency::Yearly
    } else {
        Frequency::Monthly
    });
    made.interval = rule.recurrence.interval;
    made.months.extend(month);
    let every = |day: &my_mail_graph::Weekday| WeekdayOf::every(civil(of_graph(*day)));
    made.weekdays = days.iter().map(every).collect();
    made.weekdays.sort_unstable();
    let number = WEEKS.iter().find(|(.., graph)| *graph == week);
    made.positions = vec![number.map_or(1, |(_, number, _)| i16::from(*number))];
    match rule.recurrence.ends {
        RecurrenceEnd::Never => {}
        RecurrenceEnd::After(times) => made.count = Some(times),
        RecurrenceEnd::On(day) => {
            let day = times::from_graph_date(day).and_then(times::date);
            made.until = day.map(CalendarTime::Day);
        }
    }
    Repeats::OwnWay(vec![format!("RRULE:{made}")])
}

/// The rule of Microsoft's series when its first meeting moves from one day to another: a rule for that day follows it, as
/// the end does; one that says something of its own stays. `None` when the new day is none of its own.
pub(super) fn moved(rule: &SeriesRule, from: Day, to: Day) -> Option<SeriesRule> {
    let own = TimeZone::UTC;
    let by = i64::from(to.epoch_days()) - i64::from(from.epoch_days());
    let mut moved = match simple(rule) {
        Some(said) => {
            let (start, end) = (times::date(from)?, times::date(to)?);
            let mut followed = to_ical(&said, &CalendarTime::Day(start), &own).ok()?;
            followed.follow(start, end);
            let followed = from_ical(&followed, &CalendarTime::Day(end), &own)?;
            let mut made = to_graph(&followed, to).ok()?;
            made.recurrence.ends = rule.recurrence.ends;
            made
        }
        None => rule.clone(),
    };
    moved.zone.clone_from(&rule.zone);
    moved.recurrence.starts = times::graph_date(to)?;
    if let RecurrenceEnd::On(day) = moved.recurrence.ends {
        moved.recurrence.ends = RecurrenceEnd::On(CalendarDate::plus_days(day, by));
    }
    moved.check().is_ok().then_some(moved)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn berlin() -> TimeZone {
        zone_named("Europe/Berlin").unwrap()
    }

    fn at(text: &str) -> CalendarTime {
        CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
    }

    fn said(rule: &str, start: &str) -> Option<RepeatRule> {
        from_ical(&Rule::parse(rule).unwrap(), &at(start), &berlin())
    }

    fn day(year: u16, month: u8, day: u8) -> Day {
        Day::new(year, month, day).unwrap()
    }

    #[test]
    fn a_rule_is_understood_however_it_is_written() {
        // 15 December 2026 is the third Tuesday.
        let start = "20261215T090000";
        let rule = |on| RepeatRule {
            every: 1,
            on,
            ends: RepeatEnd::Never,
        };
        let tuesdays = RepeatOn::Weeks {
            days: [Weekday::Tuesday].into_iter().collect(),
            starts: Weekday::Monday,
        };
        let third = RepeatOn::MonthWeekday(WhichWeek::Third, Weekday::Tuesday);
        for (text, on) in [
            ("FREQ=DAILY", RepeatOn::Days),
            ("FREQ=WEEKLY", tuesdays),
            ("FREQ=WEEKLY;BYDAY=TU", tuesdays),
            ("FREQ=MONTHLY", RepeatOn::MonthDay(15)),
            ("FREQ=MONTHLY;BYMONTHDAY=15", RepeatOn::MonthDay(15)),
            ("FREQ=MONTHLY;BYDAY=3TU", third),
            ("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=3", third),
            ("FREQ=YEARLY", RepeatOn::YearDay(12, 15)),
            ("FREQ=YEARLY;BYMONTH=12", RepeatOn::YearDay(12, 15)),
            (
                "FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=15",
                RepeatOn::YearDay(12, 15),
            ),
            (
                "FREQ=YEARLY;BYMONTH=12;BYDAY=-1TU",
                RepeatOn::YearWeekday(12, WhichWeek::Last, Weekday::Tuesday),
            ),
        ] {
            assert_eq!(said(text, start), Some(rule(on)), "{text}");
        }
    }

    #[test]
    fn what_the_panel_has_no_word_for_is_not_bent() {
        for text in [
            "FREQ=HOURLY",
            "FREQ=DAILY;BYDAY=MO,TU",
            "FREQ=DAILY;BYHOUR=9",
            "FREQ=WEEKLY;BYMONTH=1",
            "FREQ=MONTHLY;BYMONTHDAY=-1",
            "FREQ=MONTHLY;BYMONTHDAY=1,15",
            "FREQ=MONTHLY;BYDAY=TU",
            "FREQ=MONTHLY;BYDAY=5TU",
            "FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1",
            "FREQ=YEARLY;BYDAY=1TU",
            "FREQ=YEARLY;BYMONTHDAY=5",
            "FREQ=YEARLY;BYWEEKNO=20",
            "FREQ=YEARLY;BYMONTH=1,7",
        ] {
            assert_eq!(said(text, "20261215T090000"), None, "{text}");
        }
    }

    #[test]
    fn the_last_day_is_the_day_of_the_last_meeting() {
        let ends = |text: &str, start: &str| {
            said(&format!("FREQ=DAILY;UNTIL={text}"), start)
                .unwrap()
                .ends
        };
        let last = RepeatEnd::On(day(2026, 12, 20));
        for until in [
            "20261220",
            "20261220T080000Z",
            "20261220T225959Z",
            "20261221T075959Z",
        ] {
            assert_eq!(ends(until, "20261215T090000"), last, "{until}");
        }
        // The twentieth begins in Berlin while it is still the nineteenth in UTC.
        assert_eq!(ends("20261219T233000Z", "20261215T003000"), last);
        let days = CalendarTime::parse("20261215", None).unwrap();
        let rule = Rule::parse("FREQ=DAILY;UNTIL=20261220").unwrap();
        assert_eq!(from_ical(&rule, &days, &berlin()).unwrap().ends, last);
    }

    #[test]
    fn a_rule_of_microsofts_moves_with_its_first_meeting() {
        let weekly = RepeatRule {
            every: 2,
            on: RepeatOn::Weeks {
                days: [Weekday::Tuesday].into_iter().collect(),
                starts: Weekday::Sunday,
            },
            ends: RepeatEnd::On(day(2027, 1, 12)),
        };
        let rule = to_graph(&weekly, day(2026, 12, 15)).unwrap();
        let later = moved(&rule, day(2026, 12, 15), day(2026, 12, 17)).unwrap();
        assert_eq!(
            from_graph(Some(&later)),
            Repeats::By(RepeatRule {
                on: RepeatOn::Weeks {
                    days: [Weekday::Thursday].into_iter().collect(),
                    starts: Weekday::Sunday
                },
                ends: RepeatEnd::On(day(2027, 1, 14)),
                ..weekly
            })
        );
        // On Tuesdays and Thursdays says something of its own: it can go from one to the other, and nowhere else.
        let both = RepeatRule {
            on: RepeatOn::Weeks {
                days: [Weekday::Tuesday, Weekday::Thursday].into_iter().collect(),
                starts: Weekday::Sunday,
            },
            ..weekly
        };
        let rule = to_graph(&both, day(2026, 12, 15)).unwrap();
        assert!(moved(&rule, day(2026, 12, 15), day(2026, 12, 17)).is_some());
        assert!(moved(&rule, day(2026, 12, 15), day(2026, 12, 16)).is_none());
    }

    #[test]
    fn several_days_of_one_week_are_shown_as_they_are() {
        let mut rule = to_graph(
            &RepeatRule {
                every: 1,
                on: RepeatOn::MonthWeekday(WhichWeek::Last, Weekday::Tuesday),
                ends: RepeatEnd::After(5),
            },
            day(2026, 12, 29),
        )
        .unwrap();
        rule.recurrence.pattern = RecurrencePattern::MonthlyOnWeekday {
            week: WeekOfMonth::Last,
            days: vec![
                my_mail_graph::Weekday::Tuesday,
                my_mail_graph::Weekday::Thursday,
            ],
        };
        let Repeats::OwnWay(lines) = from_graph(Some(&rule)) else {
            panic!("not one of ours");
        };
        assert_eq!(lines.len(), 1);
        let line = lines[0].strip_prefix("RRULE:").unwrap();
        let read = Rule::parse(line).unwrap();
        assert_eq!(
            (read.weekdays.len(), read.positions, read.count),
            (2, vec![-1], Some(5))
        );
        assert_eq!(from_graph(None), Repeats::OwnWay(Vec::new()));
    }

    fn weekday() -> impl Strategy<Value = Weekday> {
        prop::sample::select(Weekday::ALL.to_vec())
    }

    fn week() -> impl Strategy<Value = WhichWeek> {
        prop::sample::select(WEEKS.iter().map(|(week, ..)| *week).collect::<Vec<_>>())
    }

    /// Any rule, with a day it can begin on.
    fn rule() -> impl Strategy<Value = (RepeatRule, Day)> {
        let on = prop_oneof![
            Just(RepeatOn::Days),
            (prop::collection::vec(weekday(), 1..7), weekday()).prop_map(|(days, starts)| {
                RepeatOn::Weeks {
                    days: days.into_iter().collect(),
                    starts,
                }
            }),
            (1_u8..=31).prop_map(RepeatOn::MonthDay),
            (week(), weekday()).prop_map(|(week, day)| RepeatOn::MonthWeekday(week, day)),
            (1_u8..=12, 1_u8..=28).prop_map(|(month, day)| RepeatOn::YearDay(month, day)),
            (1_u8..=12, week(), weekday())
                .prop_map(|(month, week, day)| RepeatOn::YearWeekday(month, week, day)),
        ];
        let ends = prop_oneof![
            Just(None),
            (1_u32..100).prop_map(|times| Some((true, times))),
            (400_u32..4_000).prop_map(|days| Some((false, days))),
        ];
        (1_u32..=8, on, ends, 20_000_i64..22_000).prop_map(|(every, on, ends, from)| {
            let endless = RepeatRule {
                every,
                on,
                ends: RepeatEnd::Never,
            };
            let first = (from..from + 400)
                .filter_map(Day::from_epoch_days)
                .find(|day| endless.check(*day).is_ok())
                .unwrap();
            let ends = match ends {
                None => RepeatEnd::Never,
                Some((true, times)) => RepeatEnd::After(times),
                Some((false, days)) => RepeatEnd::On(first.plus(days.cast_signed())),
            };
            (RepeatRule { every, on, ends }, first)
        })
    }

    proptest! {
        #[test]
        fn a_rule_comes_back_from_everywhere((rule, first) in rule(), hour in 0_i8..24, which in 0..4) {
            let clock = times::date(first).unwrap().at(hour, 30, 0, 0);
            let start = match which {
                0 => CalendarTime::Day(clock.date()),
                1 => CalendarTime::Floating(clock),
                2 => CalendarTime::Utc(clock),
                _ => CalendarTime::Zoned(clock, "America/New_York".to_owned()),
            };
            let written = to_ical(&rule, &start, &berlin()).unwrap().to_string();
            let read = Rule::parse(&written).unwrap();
            let found = from_ical(&read, &start, &berlin());
            // The day weeks begin on is not written where it is Monday, and means nothing for the others.
            prop_assert_eq!(found, Some(rule), "{}", written);
            let graph = to_graph(&rule, first).unwrap();
            prop_assert_eq!(from_graph(Some(&graph)), Repeats::By(rule));
            prop_assert!(rule.every > 8 || graph.check().is_ok());
        }
    }
}
