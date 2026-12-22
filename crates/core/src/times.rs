//! The times snoozing and flagging offer, and the calendar their pickers show
//! (`docs/ARCHITECTURE.md` §9.6, `docs/DESIGN.md` §3.5 and §3.13). Pure: the caller says what time it is
//! and where.

use jiff::tz::TimeZone;
use my_mail_model::{Day, Timestamp};

/// The hour a day begins with: what is put off to a day comes back then.
const MORNING: u8 = 8;

/// The times of day "Later today" can mean, each offered until an hour before.
const LATER: [u8; 2] = [13, 18];

/// The times of day the picker offers beside its field.
pub const USUAL_TIMES: [(u8, u8); 3] = [(8, 0), (13, 0), (18, 0)];

/// A time offered by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum When {
    /// Later today (snooze).
    LaterToday,
    /// Today (flag).
    Today,
    /// Tomorrow.
    Tomorrow,
    /// The Friday of this week (flag).
    ThisWeek,
    /// Saturday (snooze).
    ThisWeekend,
    /// Next Monday.
    NextWeek,
}

impl When {
    /// Its id in the interface.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::LaterToday => "later-today",
            Self::Today => "today",
            Self::Tomorrow => "tomorrow",
            Self::ThisWeek => "this-week",
            Self::ThisWeekend => "weekend",
            Self::NextWeek => "next-week",
        }
    }

    /// Its name as drawn.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LaterToday => "Later today",
            Self::Today => "Today",
            Self::Tomorrow => "Tomorrow",
            Self::ThisWeek => "This week",
            Self::ThisWeekend => "This weekend",
            Self::NextWeek => "Next week",
        }
    }
}

/// The day it is at `now` in `zone`.
#[must_use]
pub fn today(now: Timestamp, zone: &TimeZone) -> Day {
    local(now, zone).map_or(Day::EPOCH, |(day, ..)| day)
}

/// The day and the time of day of `at` in `zone`; `None` outside the calendar.
#[must_use]
pub fn local(at: Timestamp, zone: &TimeZone) -> Option<(Day, u8, u8)> {
    let there = jiff::Timestamp::from_millisecond(at.unix_millis())
        .ok()?
        .to_zoned_datetime(zone.clone());
    let number = |value: i8| u8::try_from(value).ok();
    let day = Day::new(
        u16::try_from(there.year()).ok()?,
        number(there.month())?,
        number(there.day())?,
    )?;
    Some((day, number(there.hour())?, number(there.minute())?))
}

/// The moment it is `hour`:`minute` on `day` in `zone`; `None` for a time that is not after `now`, or
/// is none. A time the clocks skip in spring is the one as far after the change.
#[must_use]
pub fn at(day: Day, hour: u8, minute: u8, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
    let (year, month, date) = day.date();
    let moment = jiff::civil::Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(date).ok()?,
    )
    .ok()?
    .to_datetime(
        jiff::civil::Time::new(i8::try_from(hour).ok()?, i8::try_from(minute).ok()?, 0, 0).ok()?,
    )
    .to_zoned_datetime(zone.clone())
    .ok()?
    .timestamp();
    let moment = Timestamp::from_unix_millis(moment.as_millisecond());
    (moment.unix_millis() > now.unix_millis()).then_some(moment)
}

/// Until when a message can be snoozed by name: what makes sense at `now`, each moment once.
#[must_use]
pub fn snooze_choices(now: Timestamp, zone: &TimeZone) -> Vec<(When, Timestamp)> {
    let Some((today, hour, _)) = local(now, zone) else {
        return Vec::new();
    };
    let later = LATER
        .into_iter()
        .find(|later| hour + 1 < *later)
        .map(|hour| (When::LaterToday, today, hour));
    let weekday = i32::from(today.weekday());
    let days = [
        Some((When::Tomorrow, today.plus(1))),
        // On a Friday it is tomorrow.
        (weekday < 4).then(|| (When::ThisWeekend, today.plus(5 - weekday))),
        // On a Sunday it is tomorrow.
        (weekday < 6).then(|| (When::NextWeek, today.plus(7 - weekday))),
    ];
    later
        .into_iter()
        .chain(
            days.into_iter()
                .flatten()
                .map(|(when, day)| (when, day, MORNING)),
        )
        .filter_map(|(when, day, hour)| Some((when, at(day, hour, 0, now, zone)?)))
        .collect()
}

/// The days a message can be flagged for by name, each once.
#[must_use]
pub fn flag_choices(today: Day) -> Vec<(When, Day)> {
    let weekday = i32::from(today.weekday());
    let mut choices = vec![(When::Today, today), (When::Tomorrow, today.plus(1))];
    // On a Thursday it is tomorrow, on a Friday today.
    if weekday < 3 {
        choices.push((When::ThisWeek, today.plus(4 - weekday)));
    }
    if weekday < 6 {
        choices.push((When::NextWeek, today.plus(7 - weekday)));
    }
    choices
}

/// The weeks that show the month of `day`, Monday first, with the days of its neighbours that
/// fill them.
#[must_use]
pub fn month(day: Day) -> Vec<Day> {
    let (_, month, date) = day.date();
    let first = day.plus(1 - i32::from(date));
    let mut at = first.plus(-i32::from(first.weekday()));
    let mut days = Vec::with_capacity(42);
    while at < first || at.date().1 == month || !days.len().is_multiple_of(7) {
        days.push(at);
        let next = at.plus(1);
        if next == at {
            // The end of the calendar.
            break;
        }
        at = next;
    }
    days
}

/// The same date `months` later (or earlier); the last of the month when that is shorter.
#[must_use]
pub fn plus_months(day: Day, months: i32) -> Day {
    let (year, month, date) = day.date();
    let count = i32::from(year) * 12 + i32::from(month) - 1 + months;
    let (Ok(year), Ok(month)) = (
        u16::try_from(count.div_euclid(12)),
        u8::try_from(count.rem_euclid(12) + 1),
    ) else {
        return day;
    };
    (1..=date)
        .rev()
        .find_map(|date| Day::new(year, month, date))
        .unwrap_or(day)
}

/// Reads a time of day as people type it: "8", "08", "0800", "8:00", "8.30", "8 PM", "8:30pm".
#[must_use]
pub fn parse_time(text: &str) -> Option<(u8, u8)> {
    let text = text.trim().to_ascii_lowercase();
    let half = |half: &str| text.strip_suffix(half).map(str::trim_end);
    let (text, afternoon) = match (half("am"), half("pm")) {
        (Some(text), _) => (text, Some(false)),
        (_, Some(text)) => (text, Some(true)),
        _ => (&*text, None),
    };
    let (hour, minute) = match text.split_once([':', '.']) {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        Some(_) => return None,
        None if text.len() >= 3 => text.split_at_checked(text.len() - 2)?,
        None => (text, "00"),
    };
    let number = |text: &str| {
        ((1..=2).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<u8>().ok())
            .flatten()
    };
    let (hour, minute) = (number(hour)?, number(minute)?);
    let hour = match afternoon {
        None => hour,
        Some(afternoon) if (1..=12).contains(&hour) => hour % 12 + if afternoon { 12 } else { 0 },
        Some(_) => return None,
    };
    (hour < 24 && minute < 60).then_some((hour, minute))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: u16, month: u8, day: u8) -> Day {
        Day::new(year, month, day).unwrap()
    }

    fn zone() -> TimeZone {
        TimeZone::get("Europe/Berlin").unwrap()
    }

    fn moment(on: Day, hour: u8, minute: u8) -> Timestamp {
        at(
            on,
            hour,
            minute,
            Timestamp::from_unix_millis(i64::MIN),
            &zone(),
        )
        .unwrap()
    }

    fn snoozes(on: Day, hour: u8, minute: u8) -> Vec<String> {
        snooze_choices(moment(on, hour, minute), &zone())
            .into_iter()
            .map(|(when, at)| {
                let (day, hour, minute) = local(at, &zone()).unwrap();
                format!("{} {day} {hour:02}:{minute:02}", when.id())
            })
            .collect()
    }

    #[test]
    fn a_snooze_is_offered_as_on_the_board() {
        // Tuesday 15 December 2026.
        assert_eq!(
            snoozes(day(2026, 12, 15), 9, 30),
            [
                "later-today 2026-12-15 13:00",
                "tomorrow 2026-12-16 08:00",
                "weekend 2026-12-19 08:00",
                "next-week 2026-12-21 08:00"
            ]
        );
    }

    #[test]
    fn what_makes_no_sense_now_is_left_out() {
        let first = |hour, minute| snoozes(day(2026, 12, 15), hour, minute).remove(0);
        assert_eq!(first(11, 59), "later-today 2026-12-15 13:00");
        assert_eq!(first(12, 0), "later-today 2026-12-15 18:00");
        assert_eq!(first(16, 59), "later-today 2026-12-15 18:00");
        assert_eq!(first(17, 0), "tomorrow 2026-12-16 08:00");
        let names = |on| {
            snoozes(on, 20, 0)
                .into_iter()
                .map(|one| one.split(' ').next().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(day(2026, 12, 17)),
            ["tomorrow", "weekend", "next-week"]
        );
        assert_eq!(names(day(2026, 12, 18)), ["tomorrow", "next-week"]);
        assert_eq!(names(day(2026, 12, 19)), ["tomorrow", "next-week"]);
        assert_eq!(names(day(2026, 12, 20)), ["tomorrow"]);
    }

    #[test]
    fn a_flag_is_offered_as_on_the_board_and_no_day_twice() {
        let ids = |on: Day| {
            flag_choices(on)
                .into_iter()
                .map(|(when, day)| format!("{} {}", when.id(), day.date().2))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(day(2026, 12, 15)),
            ["today 15", "tomorrow 16", "this-week 18", "next-week 21"]
        );
        for (on, count) in [(14, 4), (16, 4), (17, 3), (18, 3), (19, 3), (20, 2)] {
            let choices = flag_choices(day(2026, 12, on));
            assert_eq!(choices.len(), count, "{on}");
            let mut days: Vec<Day> = choices.iter().map(|(_, day)| *day).collect();
            days.dedup();
            assert_eq!(days.len(), count, "{on}");
        }
    }

    #[test]
    fn a_picked_moment_is_in_the_future_and_real() {
        let now = moment(day(2026, 12, 15), 9, 30);
        let zone = zone();
        assert_eq!(at(day(2026, 12, 15), 9, 30, now, &zone), None);
        assert_eq!(at(day(2026, 12, 14), 23, 0, now, &zone), None);
        assert_eq!(at(day(2026, 12, 16), 24, 0, now, &zone), None);
        assert!(at(day(2026, 12, 15), 9, 31, now, &zone).is_some());
        // The clocks go from 02:00 to 03:00 on 28 March 2027.
        let skipped = at(day(2027, 3, 28), 2, 30, now, &zone).unwrap();
        assert_eq!(local(skipped, &zone), Some((day(2027, 3, 28), 3, 30)));
        assert_eq!(today(now, &zone), day(2026, 12, 15));
        assert_eq!(
            today(Timestamp::from_unix_millis(i64::MAX), &zone),
            Day::EPOCH
        );
    }

    #[test]
    fn a_month_is_whole_weeks_from_monday() {
        let december = month(day(2026, 12, 22));
        assert_eq!(december.len(), 35);
        assert_eq!(december[0], day(2026, 11, 30));
        assert_eq!(december[34], day(2027, 1, 3));
        // 28 days from a Monday: four weeks.
        assert_eq!(month(day(2027, 2, 28)).len(), 28);
        assert_eq!(month(day(2027, 5, 5)).len(), 42);
        assert!(month(day(9999, 12, 31)).contains(&day(9999, 12, 31)));
    }

    #[test]
    fn months_keep_the_date_when_they_can() {
        assert_eq!(plus_months(day(2027, 1, 31), 1), day(2027, 2, 28));
        assert_eq!(plus_months(day(2028, 1, 31), 1), day(2028, 2, 29));
        assert_eq!(plus_months(day(2026, 12, 15), 1), day(2027, 1, 15));
        assert_eq!(plus_months(day(2027, 1, 15), -1), day(2026, 12, 15));
        assert_eq!(plus_months(day(9999, 12, 15), 1), day(9999, 12, 15));
        assert_eq!(plus_months(day(1, 1, 15), -1), day(1, 1, 15));
    }

    #[test]
    fn times_are_read_as_people_type_them() {
        for (text, time) in [
            ("8", (8, 0)),
            (" 08 ", (8, 0)),
            ("0800", (8, 0)),
            ("800", (8, 0)),
            ("8:00", (8, 0)),
            ("8.30", (8, 30)),
            ("23:59", (23, 59)),
            ("0", (0, 0)),
            ("8 PM", (20, 0)),
            ("8:30pm", (20, 30)),
            ("12 am", (0, 0)),
            ("12pm", (12, 0)),
            ("11.59 AM", (11, 59)),
        ] {
            assert_eq!(parse_time(text), Some(time), "{text}");
        }
        for text in [
            "", "24", "8:60", "8:5", "8:", ":30", "abc", "08000", "+8", "8:0é", "é00", "1:2:3",
            "13 pm", "0 am", "pm", "8 p",
        ] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }

    #[test]
    fn every_time_has_its_name() {
        let all = [
            When::LaterToday,
            When::Today,
            When::Tomorrow,
            When::ThisWeek,
            When::ThisWeekend,
            When::NextWeek,
        ];
        let mut ids: Vec<_> = all.iter().map(|when| when.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
        assert_eq!(When::ThisWeekend.name(), "This weekend");
    }
}
