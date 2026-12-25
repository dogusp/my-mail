//! The time of an event as its form changes it (DESIGN §3.29): on the clocks it is kept on, so that an event of New York stays one. Plain
//! Rust, tested without Qt; what the times mean is the core's (`calendar::moments`).

use my_mail_core::calendar::{EventClock, EventTime, LocalTime, Wall, moments, on_the_wall};
use my_mail_core::{Day, OccurrenceTime, TimeZone, Timestamp, times};

use super::calendar_view::editing::moment;
use super::when::Calendar;

const MINUTE: i64 = 60_000;
const DAY: i64 = 1_440;
/// A time before the start is one of the next day when that is no longer than this: a dinner from 19:00 to 1:00.
const NIGHT: i64 = 12 * 60;

/// An hour and a minute.
pub(crate) type HourMinute = (u8, u8);

/// Which end of the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Start,
    Finish,
}

fn millis(at: LocalTime) -> i64 {
    at.as_utc().unix_millis()
}

fn later(at: LocalTime, millis: i64) -> Option<LocalTime> {
    LocalTime::in_utc(Timestamp::from_unix_millis(
        at.as_utc().unix_millis().checked_add(millis)?,
    ))
}

fn at(day: Day, (hour, minute): HourMinute) -> Option<LocalTime> {
    LocalTime::new(day, hour, minute, 0)
}

/// The hour and the minute a clock shows.
fn hour_minute(at: LocalTime) -> HourMinute {
    let minutes = at.second_of_day() / 60;
    (
        u8::try_from(minutes / 60).unwrap_or(0),
        u8::try_from(minutes % 60).unwrap_or(0),
    )
}

/// The day it begins on, on its own clock.
pub(crate) const fn first_day(time: &EventTime) -> Day {
    match time {
        EventTime::AllDay { first, .. } => *first,
        EventTime::Timed { start, .. } => start.0.day(),
    }
}

/// The last day it is on.
pub(crate) fn last_day(time: &EventTime) -> Day {
    match time {
        EventTime::AllDay { until, .. } => until.plus(-1),
        EventTime::Timed { end, .. } => end.0.day(),
    }
}

/// The two times, as hours and minutes; `None` for whole days.
pub(crate) fn hours(time: &EventTime) -> Option<(HourMinute, HourMinute)> {
    match time {
        EventTime::AllDay { .. } => None,
        EventTime::Timed { start, end } => Some((hour_minute(start.0), hour_minute(end.0))),
    }
}

/// How many minutes it takes by its own clocks; `None` for whole days.
fn local_length(time: &EventTime) -> Option<i64> {
    match time {
        EventTime::AllDay { .. } => None,
        EventTime::Timed { start, end } => Some((millis(end.0) - millis(start.0)) / MINUTE),
    }
}

/// How many minutes it really takes, also over a change of the clocks; `None` for whole days and when it ends before it starts.
pub(crate) fn length(time: &EventTime, wall: &Wall) -> Option<i64> {
    match moments(time, wall) {
        OccurrenceTime::Timed(start, end) if start <= end => {
            Some((end.unix_millis() - start.unix_millis()) / MINUTE)
        }
        _ => None,
    }
}

/// Whether it ends before it starts.
pub(crate) fn ends_early(time: &EventTime, wall: &Wall) -> bool {
    match moments(time, wall) {
        OccurrenceTime::Timed(start, end) => end < start,
        OccurrenceTime::AllDay(first, until) => until <= first,
    }
}

/// "30 min", "1 h", "1 h 30 min".
pub(crate) fn length_words(minutes: i64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// It starts at another time and is as long as it was.
pub(crate) fn starting(time: &EventTime, from: HourMinute) -> Option<EventTime> {
    let EventTime::Timed { start, end } = time else {
        return None;
    };
    let new = at(start.0.day(), from)?;
    let by = millis(new) - millis(start.0);
    Some(EventTime::Timed {
        start: (new, start.1.clone()),
        end: (later(end.0, by)?, end.1.clone()),
    })
}

/// The day on which it ends at `until`: the one it ends on now, or the next one for a time after midnight. `is_whole`: somebody wrote all of
/// the time, and not only the first digit of it.
fn end_day(time: &EventTime, until: HourMinute, is_whole: bool) -> Option<Day> {
    let EventTime::Timed { start, end } = time else {
        return None;
    };
    let (first, last) = (start.0.day(), end.0.day());
    let days = last.epoch_days() - first.epoch_days();
    let is_night = days == 1 && local_length(time).is_some_and(|length| length <= NIGHT);
    if days != 0 && !is_night {
        return Some(last);
    }
    let length = |day: Day| Some((millis(at(day, until)?) - millis(start.0)) / MINUTE);
    if length(first)? >= 0 {
        return Some(first);
    }
    let next = first.plus(1);
    let goes_on = is_whole && (until == (0, 0) || length(next)? <= NIGHT);
    Some(if goes_on { next } else { first })
}

/// It ends at another time.
pub(crate) fn ending(time: &EventTime, until: HourMinute, is_whole: bool) -> Option<EventTime> {
    let day = end_day(time, until, is_whole)?;
    let EventTime::Timed { start, end } = time else {
        return None;
    };
    Some(EventTime::Timed {
        start: start.clone(),
        end: (at(day, until)?, end.1.clone()),
    })
}

/// It starts, or ends, on another day. With its first day it moves as a whole.
pub(crate) fn on_day(time: &EventTime, which: End, day: Day) -> Option<EventTime> {
    let by = day.epoch_days() - first_day(time).epoch_days();
    Some(match (time, which) {
        (EventTime::AllDay { until, .. }, End::Start) => EventTime::AllDay {
            first: day,
            until: until.plus(by),
        },
        (EventTime::AllDay { first, .. }, End::Finish) => EventTime::AllDay {
            first: *first,
            until: day.plus(1),
        },
        (EventTime::Timed { start, end }, End::Start) => EventTime::Timed {
            start: (start.0.on(day), start.1.clone()),
            end: (later(end.0, i64::from(by) * DAY * MINUTE)?, end.1.clone()),
        },
        (EventTime::Timed { start, end }, End::Finish) => EventTime::Timed {
            start: start.clone(),
            end: (end.0.on(day), end.1.clone()),
        },
    })
}

/// The same days as whole days.
pub(crate) fn all_day(time: &EventTime) -> EventTime {
    match time {
        EventTime::AllDay { .. } => time.clone(),
        EventTime::Timed { start, end } => {
            let first = start.0.day();
            // What ends at midnight has nothing of the next day.
            let until = if end.0.second_of_day() == 0 {
                end.0.day()
            } else {
                end.0.day().plus(1)
            };
            EventTime::AllDay {
                first,
                until: until.max(first.plus(1)),
            }
        }
    }
}

/// The same days with hours again: those it had `before`, or an hour in the morning.
pub(crate) fn with_hours(
    time: &EventTime,
    before: Option<&EventTime>,
    wall: &Wall,
) -> Option<EventTime> {
    let EventTime::AllDay { first, until } = time else {
        return Some(time.clone());
    };
    let last = until.plus(-1).max(*first);
    if let Some(before @ EventTime::Timed { start, end }) = before {
        let nights = last_day(before).epoch_days() - first_day(before).epoch_days();
        let days = last.epoch_days() - first.epoch_days();
        // A night that was made whole days and back is that night again.
        let ends_on = if days == 0 && nights > 0 {
            first.plus(nights)
        } else if end.0.second_of_day() == 0 && nights > 0 {
            last.plus(1)
        } else {
            last
        };
        return Some(EventTime::Timed {
            start: (start.0.on(*first), start.1.clone()),
            end: (end.0.on(ends_on), end.1.clone()),
        });
    }
    on_the_wall(
        OccurrenceTime::Timed(moment(*first, 9 * 60, wall), moment(last, 10 * 60, wall)),
        wall,
    )
}

/// The same hours on the clock of another zone.
pub(crate) fn in_zone(time: &EventTime, zone: &str) -> Option<EventTime> {
    let EventTime::Timed { start, end } = time else {
        return None;
    };
    TimeZone::get(zone).ok()?;
    let clock = || {
        if zone == "UTC" {
            EventClock::Utc
        } else {
            EventClock::Zone(zone.to_owned())
        }
    };
    Some(EventTime::Timed {
        start: (start.0, clock()),
        end: (end.0, clock()),
    })
}

/// The city of the clock it starts on, and how many minutes that is before UTC then. An event without a zone has this computer's.
pub(crate) fn zone(time: &EventTime, wall: &Wall) -> Option<(String, i32)> {
    let EventTime::Timed { start, .. } = time else {
        return None;
    };
    let id = match &start.1 {
        EventClock::Utc => return Some(("UTC".to_owned(), 0)),
        EventClock::Zone(name) => name.clone(),
        EventClock::Floating => TimeZone::system().iana_name()?.to_owned(),
    };
    let OccurrenceTime::Timed(from, _) = moments(time, wall) else {
        return None;
    };
    let ahead = (millis(start.0) - from.unix_millis()) / MINUTE;
    let city = id.rsplit('/').next().unwrap_or(&id).replace('_', " ");
    Some((city, i32::try_from(ahead).ok()?))
}

/// The half hours of the day, as the start can be.
pub(crate) fn half_hours(calendar: &Calendar) -> Vec<String> {
    (0..48u8)
        .map(|half| calendar.hour(half / 2, half % 2 * 30))
        .collect()
}

/// The ends that can be chosen, half an hour apart, and how long it is then: until midnight, and in the evening on into the night.
pub(crate) fn ends(time: &EventTime, calendar: &Calendar) -> (Vec<String>, Vec<String>) {
    let EventTime::Timed { start, .. } = time else {
        return (Vec::new(), Vec::new());
    };
    let begins = i64::from(start.0.second_of_day() / 60);
    let most = (DAY - begins).max(NIGHT);
    (1..=48)
        .map(|half| half * 30)
        .take_while(|length| *length <= most)
        .filter_map(|length| {
            let (hour, minute) = hour_minute(later(start.0, length * MINUTE)?);
            Some((calendar.hour(hour, minute), length_words(length)))
        })
        .unzip()
}

/// Reads a time, and whether somebody wrote all of it.
pub(crate) fn read(text: &str) -> Option<(HourMinute, bool)> {
    let time = times::parse_time(text)?;
    let digits = text.chars().filter(char::is_ascii_digit).count();
    Some((time, digits >= 3 || text.trim_end().ends_with(['m', 'M'])))
}

#[cfg(test)]
#[path = "event_time_tests.rs"]
mod tests;
