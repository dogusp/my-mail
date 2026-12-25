//! An event taken by the pointer or moved with the keys: where it would be. Nothing is stored or sent here.
//!
//! What is dragged goes by the clock on the wall: a meeting at nine that is dragged to the next day is at nine there, also when
//! the clocks change in between. Its length stays as it is in real time, except that what lasts a day or more ends at the
//! same time of day as before.

use jiff::tz::TimeZone;
use my_mail_model::{Clock, Day, EventTime, LocalTime, OccurrenceTime, Timestamp};

use super::days::{DAY_MINUTES, MINUTE, Wall, WallTime};
use super::layout::is_bar;

/// The least an event can be resized to, in minutes, and how far one press of a key goes.
const QUARTER: i64 = 15;

/// A time, and the clock that shows it.
type OnClock = (LocalTime, Clock);

/// In which steps a drag goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    /// A quarter of an hour.
    Quarter,
    /// Five minutes, with `Shift`.
    Five,
}

impl Step {
    const fn minutes(self) -> i64 {
        match self {
            Self::Quarter => QUARTER,
            Self::Five => 5,
        }
    }

    /// The nearest step to a time.
    fn nearest(self, minutes: i64) -> i64 {
        let step = self.minutes();
        (minutes + step / 2).div_euclid(step) * step
    }
}

/// An event under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pull {
    /// It was taken at its lower edge, or at the end of its bar: only its end moves.
    pub is_end: bool,
    /// Where the pointer took it. In a month the minutes are those of `to`, so that the time of day stays.
    pub from: WallTime,
    /// Where the pointer is.
    pub to: WallTime,
    /// In which steps it goes.
    pub step: Step,
}

/// One press of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Nudge {
    /// `Ctrl+Shift+Up`: a quarter of an hour earlier.
    Earlier,
    /// `Ctrl+Shift+Down`: a quarter of an hour later.
    Later,
    /// `Ctrl+Shift+Left`: on the day before.
    DayBefore,
    /// `Ctrl+Shift+Right`: on the day after.
    DayAfter,
    /// `Shift+Up`: a quarter of an hour shorter, or a day.
    Shorter,
    /// `Shift+Down`: a quarter of an hour longer, or a day.
    Longer,
}

fn later(at: Timestamp, minutes: i64) -> Timestamp {
    Timestamp::from_unix_millis(at.unix_millis().saturating_add(minutes * MINUTE))
}

/// The moment `minutes` later than `at`, when the wall shows `shown`, at the nearest step if there is one.
fn along(
    at: Timestamp,
    shown: WallTime,
    minutes: i64,
    step: Option<Step>,
    wall: &Wall,
) -> Timestamp {
    let there = shown.in_minutes() + minutes;
    if let Some(step) = step {
        return wall.moment(WallTime::from_minutes(step.nearest(there)));
    }
    // The seconds it has are its own.
    let seconds = at.unix_millis().rem_euclid(MINUTE);
    let moment = wall.moment(WallTime::from_minutes(there));
    Timestamp::from_unix_millis(moment.unix_millis().saturating_add(seconds))
}

/// The event `minutes` later on the wall.
fn moved(
    (start, end): (Timestamp, Timestamp),
    minutes: i64,
    step: Option<Step>,
    wall: &Wall,
) -> OccurrenceTime {
    let to = along(start, wall.at(start), minutes, step, wall);
    let until = if is_bar(OccurrenceTime::Timed(start, end), wall) {
        let went = wall.at(to).in_minutes() - wall.at(start).in_minutes();
        along(end, wall.at_end(end), went, None, wall)
    } else {
        let lasts = end.unix_millis().saturating_sub(start.unix_millis());
        Timestamp::from_unix_millis(to.unix_millis().saturating_add(lasts))
    };
    OccurrenceTime::Timed(to, until)
}

/// When an event would be if it were dropped now. What lasts whole days goes by days.
#[must_use]
pub fn pulled(time: OccurrenceTime, pull: &Pull, wall: &Wall) -> OccurrenceTime {
    let days = pull.to.day.epoch_days() - pull.from.day.epoch_days();
    match time {
        OccurrenceTime::AllDay(first, until) if pull.is_end => {
            OccurrenceTime::AllDay(first, until.plus(days).max(first.plus(1)))
        }
        OccurrenceTime::AllDay(first, until) => {
            OccurrenceTime::AllDay(first.plus(days), until.plus(days))
        }
        OccurrenceTime::Timed(start, end) => {
            let minutes = pull.to.in_minutes() - pull.from.in_minutes();
            if minutes == 0 {
                return time;
            }
            // By whole days it keeps its time, also one that is on no step.
            let is_by_days = pull.from.minute == pull.to.minute;
            let step = (!is_by_days).then_some(pull.step);
            if pull.is_end {
                let least = later(start, pull.step.minutes());
                let end = along(end, wall.at_end(end), minutes, step, wall);
                OccurrenceTime::Timed(start, end.max(least))
            } else {
                moved((start, end), minutes, step, wall)
            }
        }
    }
}

/// When an event is after one press of a key. `None` when that can't be: whole days have no quarters of an hour, and nothing
/// gets shorter than one.
#[must_use]
pub fn nudged(time: OccurrenceTime, nudge: Nudge, wall: &Wall) -> Option<OccurrenceTime> {
    let day = i64::from(DAY_MINUTES);
    Some(match (time, nudge) {
        (OccurrenceTime::AllDay(first, until), _) => {
            let (from, to) = match nudge {
                Nudge::Earlier | Nudge::Later => return None,
                Nudge::DayBefore => (first.plus(-1), until.plus(-1)),
                Nudge::DayAfter => (first.plus(1), until.plus(1)),
                Nudge::Shorter => (first, until.plus(-1)),
                Nudge::Longer => (first, until.plus(1)),
            };
            if from >= to {
                return None;
            }
            OccurrenceTime::AllDay(from, to)
        }
        // In real time, so that each press goes on, also through the hour the clocks show twice.
        (OccurrenceTime::Timed(start, end), Nudge::Earlier) => {
            OccurrenceTime::Timed(later(start, -QUARTER), later(end, -QUARTER))
        }
        (OccurrenceTime::Timed(start, end), Nudge::Later) => {
            OccurrenceTime::Timed(later(start, QUARTER), later(end, QUARTER))
        }
        (OccurrenceTime::Timed(start, end), Nudge::DayBefore) => {
            moved((start, end), -day, None, wall)
        }
        (OccurrenceTime::Timed(start, end), Nudge::DayAfter) => {
            moved((start, end), day, None, wall)
        }
        (OccurrenceTime::Timed(start, end), Nudge::Longer) => {
            OccurrenceTime::Timed(start, later(end, QUARTER))
        }
        (OccurrenceTime::Timed(start, end), Nudge::Shorter) => {
            let until = later(end, -QUARTER);
            if until < later(start, QUARTER) {
                return None;
            }
            OccurrenceTime::Timed(start, until)
        }
    })
}

/// Which of `others`, each with its place, are at the same time. What takes no time, and whole days, overlap nothing.
#[must_use]
pub fn overlapping(
    time: OccurrenceTime,
    others: impl IntoIterator<Item = (usize, OccurrenceTime)>,
) -> Vec<usize> {
    let span = |time| match time {
        OccurrenceTime::Timed(start, end) if start < end => Some((start, end)),
        _ => None,
    };
    let Some((start, end)) = span(time) else {
        return Vec::new();
    };
    others
        .into_iter()
        .filter(|(_, other)| span(*other).is_some_and(|(from, to)| from < end && start < to))
        .map(|(place, _)| place)
        .collect()
}

/// What an event overlaps with, as far as that is said: "Overlaps with Supplier call and 2 more".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlapped {
    /// The earliest of them, as its place in the rows.
    pub first: usize,
    /// How many others there are.
    pub more: usize,
}

/// What each of many events overlaps with; those that overlap with nothing are left out. `spans` are places, starts and ends,
/// each longer than nothing, by the time they start.
///
/// The pairs are never gone through: two thousand events at the same time are two million of them.
pub(super) fn all_overlapping<T: Ord + Copy>(spans: &[(usize, T, T)]) -> Vec<(usize, Overlapped)> {
    let mut ends: Vec<T> = spans.iter().map(|(_, _, end)| *end).collect();
    ends.sort_unstable();
    // The latest end of all up to each one.
    let mut latest: Vec<T> = Vec::with_capacity(spans.len());
    for (_, _, end) in spans {
        latest.push(latest.last().map_or(*end, |before| *end.max(before)));
    }
    let overlapped = |(at, (place, start, end)): (usize, &(usize, T, T))| {
        let begun = spans.partition_point(|(_, from, _)| from < end);
        let over = ends.partition_point(|until| until <= start);
        // Itself is among those that have begun and are not over.
        let count = begun.saturating_sub(over + 1);
        let more = count.checked_sub(1)?;
        let first = match latest[..at].partition_point(|until| until <= start) {
            before if before < at => before,
            _ => at + 1,
        };
        let first = spans.get(first)?.0;
        Some((*place, Overlapped { first, more }))
    };
    spans.iter().enumerate().filter_map(overlapped).collect()
}

/// A moment as the clock of `clock` shows it, to the second.
fn shown_on(at: Timestamp, clock: &Clock, wall: &Wall) -> Option<(LocalTime, Clock)> {
    let zone = match clock {
        Clock::Utc => return Some((LocalTime::in_utc(at)?, Clock::Utc)),
        Clock::Zone(name) => Wall::new(TimeZone::get(name).ok()?),
        Clock::Floating => wall.clone(),
    };
    let WallTime { day, minute } = zone.at(at);
    let second = u8::try_from(at.unix_millis().div_euclid(1_000).rem_euclid(60)).ok()?;
    let shown = LocalTime::new(
        day,
        u8::try_from(minute / 60).ok()?,
        u8::try_from(minute % 60).ok()?,
        second,
    )?;
    // The second time the clocks show an hour, only a clock without such an hour can say which one is meant.
    let is_second = matches!(clock, Clock::Zone(_))
        && zone.moment(WallTime { day, minute }).unix_millis()
            < at.unix_millis().div_euclid(MINUTE) * MINUTE;
    if is_second {
        return Some((LocalTime::in_utc(at)?, Clock::Utc));
    }
    Some((shown, clock.clone()))
}

/// The time of an event as it is written: on the clocks it had before, `was`. An event that is kept on New York's clock stays
/// on it, wherever it is dragged. `None` for a zone nobody knows here, or when whole days and hours would be mixed.
#[must_use]
pub fn on_own_clock(was: &EventTime, time: OccurrenceTime, wall: &Wall) -> Option<EventTime> {
    match (was, time) {
        (EventTime::AllDay { .. }, OccurrenceTime::AllDay(first, until)) => {
            Some(EventTime::AllDay { first, until })
        }
        (
            EventTime::Timed {
                start: (_, starts_on),
                end: (_, ends_on),
            },
            OccurrenceTime::Timed(start, end),
        ) => Some(EventTime::Timed {
            start: shown_on(start, starts_on, wall)?,
            end: shown_on(end, ends_on, wall)?,
        }),
        _ => None,
    }
}

/// The time of a new event, written on the clock of the wall. A zone without a name is written in UTC: nobody else could read it.
#[must_use]
pub fn on_the_wall(time: OccurrenceTime, wall: &Wall) -> Option<EventTime> {
    let clock = wall
        .zone
        .iana_name()
        .map_or(Clock::Utc, |name| Clock::Zone(name.to_owned()));
    match time {
        OccurrenceTime::AllDay(first, until) => Some(EventTime::AllDay { first, until }),
        OccurrenceTime::Timed(start, _) => {
            let at = (LocalTime::in_utc(start)?, clock);
            let was = EventTime::Timed {
                start: at.clone(),
                end: at,
            };
            on_own_clock(&was, time, wall)
        }
    }
}

/// The time of a whole series, said of its first occurrence, when one of its occurrences is dropped as `pull` says; it takes
/// place at `time`. All of them go as far, on the clocks the series is kept on. So a night from 22:00 to 06:00 is one after a
/// drag by a day, also when the clocks change in the night it is dropped on: that night is an hour shorter or longer, and not the
/// series. `None` when whole days and hours would be mixed, or for a zone nobody knows here.
#[must_use]
pub fn series_pulled(
    first: &EventTime,
    time: OccurrenceTime,
    pull: &Pull,
    wall: &Wall,
) -> Option<EventTime> {
    match (first, time) {
        (EventTime::AllDay { first, until }, OccurrenceTime::AllDay(..)) => {
            days_only(pulled(OccurrenceTime::AllDay(*first, *until), pull, wall))
        }
        (EventTime::Timed { start, end }, OccurrenceTime::Timed(starts, ends)) => {
            let minutes = pull.to.in_minutes() - pull.from.in_minutes();
            if minutes == 0 {
                return Some(first.clone());
            }
            let is_by_days = pull.from.minute == pull.to.minute;
            // How far that is from what the wall shows, and not from what is there after a change of the clocks.
            let far = |shown: WallTime| {
                let shown = shown.in_minutes();
                if is_by_days {
                    minutes
                } else {
                    pull.step.nearest(shown + minutes) - shown
                }
            };
            if !pull.is_end {
                let far = far(wall.at(starts));
                return Some(EventTime::Timed {
                    start: shifted(start, far)?,
                    end: shifted(end, far)?,
                });
            }
            let end = shifted(end, far(wall.at_end(ends)))?;
            let missing = pull.step.minutes() - lasting(start, &end, wall)?;
            Some(EventTime::Timed {
                start: start.clone(),
                end: shifted(&end, missing.max(0))?,
            })
        }
        _ => None,
    }
}

/// The time of a whole series, said of its first occurrence, after one press of a key on one of its occurrences: as
/// [`series_pulled`] says. `None` also when that can't be, as in [`nudged`].
#[must_use]
pub fn series_nudged(first: &EventTime, nudge: Nudge, wall: &Wall) -> Option<EventTime> {
    let (start, end) = match first {
        EventTime::AllDay { first, until } => {
            let time = OccurrenceTime::AllDay(*first, *until);
            return days_only(nudged(time, nudge, wall)?);
        }
        EventTime::Timed { start, end } => (start, end),
    };
    let day = i64::from(DAY_MINUTES);
    let (from, until) = match nudge {
        Nudge::Earlier => (-QUARTER, -QUARTER),
        Nudge::Later => (QUARTER, QUARTER),
        Nudge::DayBefore => (-day, -day),
        Nudge::DayAfter => (day, day),
        Nudge::Shorter => (0, -QUARTER),
        Nudge::Longer => (0, QUARTER),
    };
    if nudge == Nudge::Shorter && lasting(start, end, wall)? < 2 * QUARTER {
        return None;
    }
    Some(EventTime::Timed {
        start: shifted(start, from)?,
        end: shifted(end, until)?,
    })
}

fn days_only(time: OccurrenceTime) -> Option<EventTime> {
    match time {
        OccurrenceTime::AllDay(first, until) => Some(EventTime::AllDay { first, until }),
        OccurrenceTime::Timed(..) => None,
    }
}

/// `time`, so many minutes later on its own clock.
fn shifted((time, clock): &OnClock, minutes: i64) -> Option<OnClock> {
    let there = later(time.as_utc(), minutes);
    Some((LocalTime::in_utc(there)?, clock.clone()))
}

/// How many minutes it is from one to the other: on their clock if they have the same, otherwise in real time.
fn lasting(start: &OnClock, end: &OnClock, wall: &Wall) -> Option<i64> {
    let moment = |(time, clock): &OnClock| {
        let there = match clock {
            Clock::Utc => return Some(time.as_utc()),
            Clock::Zone(name) => Wall::new(TimeZone::get(name).ok()?),
            Clock::Floating => wall.clone(),
        };
        let minute = u16::try_from(time.second_of_day() / 60).ok()?;
        let day = time.day();
        Some(there.moment(WallTime { day, minute }))
    };
    let (from, until) = if start.1 == end.1 {
        (start.0.as_utc(), end.0.as_utc())
    } else {
        (moment(start)?, moment(end)?)
    };
    Some((until.unix_millis() - from.unix_millis()).div_euclid(MINUTE))
}

/// The time of a whole series, said of its first occurrence, when the user writes `now` in place of `was` for one of its
/// occurrences: the start and the end of all of them go as far as those did. For what was dragged there is [`series_pulled`], as
/// what is there after a drag says no more what was meant. `None` when the three are not on the same clocks.
#[must_use]
pub fn series_time(first: &EventTime, was: &EventTime, now: &EventTime) -> Option<EventTime> {
    let days = |from: Day, to: Day| to.epoch_days() - from.epoch_days();
    match (first, was, now) {
        (
            EventTime::AllDay { first, until },
            EventTime::AllDay {
                first: was_first,
                until: was_until,
            },
            EventTime::AllDay {
                first: now_first,
                until: now_until,
            },
        ) => Some(EventTime::AllDay {
            first: first.plus(days(*was_first, *now_first)),
            until: until.plus(days(*was_until, *now_until)),
        }),
        (
            EventTime::Timed { start, end },
            EventTime::Timed {
                start: was_start,
                end: was_end,
            },
            EventTime::Timed {
                start: now_start,
                end: now_end,
            },
        ) => Some(EventTime::Timed {
            start: as_far(start, was_start, now_start)?,
            end: as_far(end, was_end, now_end)?,
        }),
        _ => None,
    }
}

/// `first`, as much later as `now` is later than `was` on their common clock.
fn as_far(first: &OnClock, was: &OnClock, now: &OnClock) -> Option<OnClock> {
    if first.1 != was.1 || was.1 != now.1 {
        return None;
    }
    let millis = |time: LocalTime| time.as_utc().unix_millis();
    let there = millis(first.0) + millis(now.0) - millis(was.0);
    let time = LocalTime::in_utc(Timestamp::from_unix_millis(there))?;
    Some((time, first.1.clone()))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::cmp::Ordering;

    use proptest::collection::vec;
    use proptest::prelude::*;

    use super::super::days::tests::{ZONES, day, time, wall};
    use super::*;

    fn timed(wall: &Wall, on: Day, from: u16, until: u16) -> OccurrenceTime {
        let at = |minute| wall.moment(WallTime { day: on, minute });
        OccurrenceTime::Timed(at(from), at(until))
    }

    /// What the wall shows, as "15 11:00–12:30".
    fn shown(time: OccurrenceTime, wall: &Wall) -> String {
        match time {
            OccurrenceTime::AllDay(first, until) => {
                format!("{}–{}", first.date().2, until.date().2)
            }
            OccurrenceTime::Timed(start, end) => {
                let (from, to) = (wall.at(start), wall.at(end));
                let clock = |at: WallTime| format!("{:02}:{:02}", at.minute / 60, at.minute % 60);
                format!("{} {}–{}", from.day.date().2, clock(from), clock(to))
            }
        }
    }

    /// Every pair, compared.
    fn pairs(spans: &[(usize, u32, u32)]) -> Vec<(usize, Overlapped)> {
        let all = spans.iter().filter_map(|(place, start, end)| {
            let mut others = spans
                .iter()
                .filter(|(other, from, until)| other != place && from < end && start < until);
            let first = others.next()?.0;
            let more = others.count();
            Some((*place, Overlapped { first, more }))
        });
        all.collect()
    }

    proptest! {
        #[test]
        fn overlaps_are_those_of_every_pair(times in vec((0_u32..40, 1_u32..20), 0..40)) {
            let mut times = times;
            times.sort_unstable();
            // Their places have gaps: what is free is not among them.
            let spans: Vec<_> = times
                .iter()
                .enumerate()
                .map(|(at, (start, length))| (at * 2, *start, start + length))
                .collect();
            prop_assert_eq!(all_overlapping(&spans), pairs(&spans));
        }
    }

    thread_local! {
        static COMPARED: Cell<usize> = const { Cell::new(0) };
    }

    /// A time that counts how often it is compared.
    #[derive(Clone, Copy)]
    struct Counted(u32);

    impl Ord for Counted {
        fn cmp(&self, other: &Self) -> Ordering {
            COMPARED.set(COMPARED.get() + 1);
            self.0.cmp(&other.0)
        }
    }
    impl PartialOrd for Counted {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }
    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            self.cmp(other).is_eq()
        }
    }
    impl Eq for Counted {}

    #[test]
    fn a_crowd_is_not_compared_pair_by_pair() {
        let crowd: Vec<_> = (0..2_000).map(|at| (at, Counted(9), Counted(10))).collect();
        let found = all_overlapping(&crowd);
        assert_eq!(found.len(), 2_000);
        assert_eq!(
            found[0].1,
            Overlapped {
                first: 1,
                more: 1_998
            }
        );
        assert_eq!(
            found[7].1,
            Overlapped {
                first: 0,
                more: 1_998
            }
        );
        // Four million by pairs.
        assert!(COMPARED.get() < 2_000 * 60, "{} steps", COMPARED.get());
    }

    #[test]
    fn a_drag_goes_in_steps_of_the_wall_clock() {
        let berlin = wall("Europe/Berlin");
        let tuesday = day(2026, 12, 15);
        let event = timed(&berlin, tuesday, 610, 700);
        let drag = |is_end, to: WallTime, step| {
            let from = time(tuesday, 10, 20);
            shown(
                pulled(
                    event,
                    &Pull {
                        is_end,
                        from,
                        to,
                        step,
                    },
                    &berlin,
                ),
                &berlin,
            )
        };
        // Taken at 10:20 and let go at 11:18 two days later: 58 minutes on, and that is 11:08.
        let thursday = tuesday.plus(2);
        assert_eq!(
            drag(false, time(thursday, 11, 18), Step::Quarter),
            "17 11:15–12:45"
        );
        assert_eq!(
            drag(false, time(thursday, 11, 18), Step::Five),
            "17 11:10–12:40"
        );
        // By a day it keeps its odd time.
        assert_eq!(
            drag(false, time(thursday, 10, 20), Step::Quarter),
            "17 10:10–11:40"
        );
        assert_eq!(
            drag(false, time(tuesday, 10, 20), Step::Quarter),
            "15 10:10–11:40"
        );
        assert_eq!(
            drag(true, time(tuesday, 11, 0), Step::Quarter),
            "15 10:10–12:15"
        );
        // Nothing ends before it has begun.
        assert_eq!(
            drag(true, time(tuesday, 7, 0), Step::Quarter),
            "15 10:10–10:25"
        );
        assert_eq!(
            drag(true, time(tuesday, 7, 0), Step::Five),
            "15 10:10–10:15"
        );
    }

    #[test]
    fn whole_days_go_by_days() {
        let berlin = wall("Europe/Berlin");
        let tuesday = day(2026, 12, 15);
        let event = OccurrenceTime::AllDay(tuesday, tuesday.plus(2));
        let drag = |is_end, ahead: i32| {
            let pull = Pull {
                is_end,
                from: time(tuesday, 0, 0),
                to: time(tuesday.plus(ahead), 7, 0),
                step: Step::Quarter,
            };
            shown(pulled(event, &pull, &berlin), &berlin)
        };
        assert_eq!(drag(false, 3), "18–20");
        assert_eq!(drag(true, 3), "15–20");
        assert_eq!(drag(true, -6), "15–16");
        let press = |nudge| nudged(event, nudge, &berlin).map(|time| shown(time, &berlin));
        assert_eq!(press(Nudge::Earlier), None);
        assert_eq!(press(Nudge::Later), None);
        assert_eq!(press(Nudge::DayBefore).as_deref(), Some("14–16"));
        assert_eq!(press(Nudge::DayAfter).as_deref(), Some("16–18"));
        assert_eq!(press(Nudge::Shorter).as_deref(), Some("15–16"));
        assert_eq!(press(Nudge::Longer).as_deref(), Some("15–18"));
        let one = OccurrenceTime::AllDay(tuesday, tuesday.plus(1));
        assert_eq!(nudged(one, Nudge::Shorter, &berlin), None);
    }

    #[test]
    fn keys_go_a_quarter_or_a_day() {
        let berlin = wall("Europe/Berlin");
        let event = timed(&berlin, day(2026, 12, 15), 600, 630);
        let press = |event, nudge| nudged(event, nudge, &berlin).map(|time| shown(time, &berlin));
        for (nudge, expected) in [
            (Nudge::Earlier, "15 09:45–10:15"),
            (Nudge::Later, "15 10:15–10:45"),
            (Nudge::DayBefore, "14 10:00–10:30"),
            (Nudge::DayAfter, "16 10:00–10:30"),
            (Nudge::Shorter, "15 10:00–10:15"),
            (Nudge::Longer, "15 10:00–10:45"),
        ] {
            assert_eq!(press(event, nudge).as_deref(), Some(expected));
        }
        let short = timed(&berlin, day(2026, 12, 15), 600, 620);
        assert_eq!(press(short, Nudge::Shorter), None);
    }

    #[test]
    fn over_the_change_of_the_clocks_the_time_of_day_stays() {
        let berlin = wall("Europe/Berlin");
        let saturday = day(2027, 3, 27);
        let next = |event| nudged(event, Nudge::DayAfter, &berlin).unwrap();
        assert_eq!(
            shown(next(timed(&berlin, saturday, 540, 600)), &berlin),
            "28 09:00–10:00"
        );
        // 02:30 is skipped that day, and the hour it lasts stays one.
        assert_eq!(
            shown(next(timed(&berlin, saturday, 150, 210)), &berlin),
            "28 03:30–04:30"
        );
        // From midnight to midnight stays that, on a day of 23 hours too.
        let all = timed(&berlin, saturday, 0, 1_440);
        assert_eq!(shown(next(all), &berlin), "28 00:00–00:00");
        assert_eq!(berlin.length_of(day(2027, 3, 28)), 1_380);
        // Each press goes on through the hour that comes twice.
        let mut event = timed(&berlin, day(2027, 10, 31), 105, 120);
        for _ in 0..5 {
            event = nudged(event, Nudge::Later, &berlin).unwrap();
        }
        assert_eq!(shown(event, &berlin), "31 02:00–02:15");
    }

    #[test]
    fn what_is_at_the_same_time() {
        let berlin = wall("Europe/Berlin");
        let at = |from, until| timed(&berlin, day(2026, 12, 15), from, until);
        let whole = OccurrenceTime::AllDay(day(2026, 12, 15), day(2026, 12, 16));
        let others = [
            at(540, 600),
            at(570, 610),
            at(630, 630),
            at(600, 660),
            whole,
            at(650, 700),
        ];
        let with = |time| overlapping(time, others.iter().copied().enumerate());
        assert_eq!(with(at(600, 650)), [1, 3]);
        assert_eq!(with(at(600, 600)), [0; 0]);
        assert_eq!(with(whole), [0; 0]);
    }

    fn zoned(name: &str) -> Clock {
        Clock::Zone(name.to_owned())
    }

    fn local(on: Day, hour: u8, minute: u8) -> LocalTime {
        LocalTime::new(on, hour, minute, 0).unwrap()
    }

    #[test]
    fn an_event_stays_on_its_own_clocks() {
        let berlin = wall("Europe/Berlin");
        let tuesday = day(2026, 12, 15);
        let was = EventTime::Timed {
            start: (local(tuesday, 9, 0), zoned("America/New_York")),
            end: (local(tuesday, 15, 30), Clock::Utc),
        };
        // 16:00 to 17:30 in Berlin.
        let now = on_own_clock(&was, timed(&berlin, tuesday, 960, 1_050), &berlin);
        assert_eq!(
            now,
            Some(EventTime::Timed {
                start: (local(tuesday, 10, 0), zoned("America/New_York")),
                end: (local(tuesday, 16, 30), Clock::Utc),
            })
        );
        let floating = EventTime::Timed {
            start: (local(tuesday, 9, 0), Clock::Floating),
            end: (local(tuesday, 10, 0), Clock::Floating),
        };
        assert_eq!(
            on_own_clock(&floating, timed(&berlin, tuesday, 660, 720), &berlin),
            Some(EventTime::Timed {
                start: (local(tuesday, 11, 0), Clock::Floating),
                end: (local(tuesday, 12, 0), Clock::Floating),
            })
        );
        let whole = OccurrenceTime::AllDay(tuesday, tuesday.plus(1));
        assert_eq!(on_own_clock(&was, whole, &berlin), None);
        let days = EventTime::AllDay {
            first: tuesday.plus(-1),
            until: tuesday,
        };
        assert_eq!(
            on_own_clock(&days, whole, &berlin),
            Some(EventTime::AllDay {
                first: tuesday,
                until: tuesday.plus(1)
            })
        );
        let nowhere = EventTime::Timed {
            start: (local(tuesday, 9, 0), zoned("Mars/Olympus")),
            end: (local(tuesday, 9, 0), Clock::Utc),
        };
        assert_eq!(
            on_own_clock(&nowhere, timed(&berlin, tuesday, 0, 60), &berlin),
            None
        );
    }

    #[test]
    fn a_new_event_is_kept_on_the_clock_of_the_wall() {
        let berlin = wall("Europe/Berlin");
        let tuesday = day(2026, 12, 15);
        assert_eq!(
            on_the_wall(timed(&berlin, tuesday, 840, 900), &berlin),
            Some(EventTime::Timed {
                start: (local(tuesday, 14, 0), zoned("Europe/Berlin")),
                end: (local(tuesday, 15, 0), zoned("Europe/Berlin")),
            })
        );
        let days = OccurrenceTime::AllDay(tuesday, tuesday.plus(2));
        assert_eq!(
            on_the_wall(days, &berlin),
            Some(EventTime::AllDay {
                first: tuesday,
                until: tuesday.plus(2)
            })
        );
        // Nobody else knows a zone without a name.
        let nameless = Wall::new(TimeZone::fixed(jiff::tz::offset(3)));
        let there = on_the_wall(timed(&nameless, tuesday, 840, 900), &nameless);
        assert_eq!(
            there,
            Some(EventTime::Timed {
                start: (local(tuesday, 11, 0), Clock::Utc),
                end: (local(tuesday, 12, 0), Clock::Utc),
            })
        );
    }

    #[test]
    fn the_second_of_two_hours_is_said_on_a_clock_that_has_one() {
        let berlin = wall("Europe/Berlin");
        let autumn = day(2027, 10, 31);
        let was = EventTime::Timed {
            start: (local(autumn, 9, 0), zoned("Europe/Berlin")),
            end: (local(autumn, 10, 0), zoned("Europe/Berlin")),
        };
        let first = berlin.moment(time(autumn, 2, 30));
        let again = later(first, 60);
        let now = on_own_clock(&was, OccurrenceTime::Timed(first, again), &berlin).unwrap();
        assert_eq!(
            now,
            EventTime::Timed {
                start: (local(autumn, 2, 30), zoned("Europe/Berlin")),
                end: (local(autumn, 1, 30), Clock::Utc),
            }
        );
    }

    #[test]
    fn a_series_goes_as_far_as_one_of_it() {
        let at = |on, hour, clock: &Clock| (local(on, hour, 0), clock.clone());
        let berlin = zoned("Europe/Berlin");
        let timed = |on, from, until, clock| EventTime::Timed {
            start: at(on, from, clock),
            end: at(on, until, clock),
        };
        let (october, december) = (day(2026, 10, 6), day(2026, 12, 15));
        // From nine to eleven, a day later and an hour longer.
        let first = timed(october, 9, 10, &berlin);
        let was = timed(december, 9, 10, &berlin);
        let now = timed(december.plus(1), 11, 13, &berlin);
        assert_eq!(
            series_time(&first, &was, &now),
            Some(timed(october.plus(1), 11, 13, &berlin))
        );
        assert_eq!(
            series_time(&first, &was, &timed(december, 9, 10, &Clock::Utc)),
            None
        );
        let whole = |on: Day, days| EventTime::AllDay {
            first: on,
            until: on.plus(days),
        };
        assert_eq!(
            series_time(
                &whole(october, 1),
                &whole(december, 1),
                &whole(december.plus(-1), 3)
            ),
            Some(whole(october.plus(-1), 3))
        );
        assert_eq!(series_time(&whole(october, 1), &was, &now), None);
    }

    /// From `minute` on `on`, so long on the clock of `zone`.
    fn on_clock(zone: &str, on: Day, minute: i64, lasts: i64) -> EventTime {
        let at = |minute: i64| {
            let WallTime { day, minute } =
                WallTime::from_minutes(WallTime { day: on, minute: 0 }.in_minutes() + minute);
            let minute = u8::try_from(minute / 60).unwrap()..u8::try_from(minute % 60).unwrap();
            (local(day, minute.start, minute.end), zoned(zone))
        };
        EventTime::Timed {
            start: at(minute),
            end: at(minute + lasts),
        }
    }

    /// When an event takes place.
    fn taking_place(time: &EventTime, wall: &Wall) -> OccurrenceTime {
        let EventTime::Timed { start, end } = time else {
            panic!("it has a time")
        };
        let at = |time: LocalTime| {
            let minute = u16::try_from(time.second_of_day() / 60).unwrap();
            wall.moment(WallTime {
                day: time.day(),
                minute,
            })
        };
        OccurrenceTime::Timed(at(start.0), at(end.0))
    }

    #[test]
    fn a_series_keeps_its_times_over_the_change_of_the_clocks() {
        let berlin = wall("Europe/Berlin");
        let night = |on| on_clock("Europe/Berlin", on, 22 * 60, 8 * 60);
        let first = night(day(2027, 1, 4));
        for (on, single) in [
            // The next night is an hour shorter, and an hour longer.
            (day(2027, 3, 26), "27 22:00–07:00"),
            (day(2027, 10, 29), "30 22:00–05:00"),
        ] {
            let time = taking_place(&night(on), &berlin);
            let pull = Pull {
                is_end: false,
                from: time_on(on, 23),
                to: time_on(on.plus(1), 23),
                step: Step::Quarter,
            };
            // The one meeting keeps its length.
            assert_eq!(shown(pulled(time, &pull, &berlin), &berlin), single);
            let next = Some(night(day(2027, 1, 5)));
            assert_eq!(series_pulled(&first, time, &pull, &berlin), next);
            assert_eq!(series_nudged(&first, Nudge::DayAfter, &berlin), next);
        }
        // An end that is dropped at 02:30 of the night without that time is at 02:30 on the others.
        let on = day(2027, 3, 27);
        let first = on_clock("Europe/Berlin", day(2027, 1, 4), 22 * 60, 3 * 60);
        let time = taking_place(&on_clock("Europe/Berlin", on, 22 * 60, 3 * 60), &berlin);
        let mut pull = Pull {
            is_end: true,
            from: time_on(on.plus(1), 1),
            to: WallTime {
                day: on.plus(1),
                minute: 150,
            },
            step: Step::Quarter,
        };
        assert_eq!(
            shown(pulled(time, &pull, &berlin), &berlin),
            "27 22:00–03:30"
        );
        assert_eq!(
            series_pulled(&first, time, &pull, &berlin),
            Some(on_clock("Europe/Berlin", day(2027, 1, 4), 22 * 60, 270))
        );
        // One that ends as that hour is left out ends at two, also for the drag.
        let short = |on| on_clock("Europe/Berlin", on, 60, 60);
        let half = Pull {
            to: WallTime {
                day: on.plus(1),
                minute: 90,
            },
            ..pull
        };
        assert_eq!(
            series_pulled(
                &short(day(2027, 1, 4)),
                taking_place(&short(on.plus(1)), &berlin),
                &half,
                &berlin
            ),
            Some(on_clock("Europe/Berlin", day(2027, 1, 4), 60, 90))
        );
        // It never ends before it has begun.
        pull.to = time_on(on, 5);
        assert_eq!(
            series_pulled(&first, time, &pull, &berlin),
            Some(on_clock("Europe/Berlin", day(2027, 1, 4), 22 * 60, 15))
        );
        pull.to = pull.from;
        assert_eq!(
            series_pulled(&first, time, &pull, &berlin),
            Some(first.clone())
        );
        let whole = OccurrenceTime::AllDay(on, on.plus(1));
        assert_eq!(series_pulled(&first, whole, &pull, &berlin), None);
    }

    fn time_on(on: Day, hour: u16) -> WallTime {
        time(on, hour, 0)
    }

    #[test]
    fn a_series_on_two_clocks_has_a_length() {
        let berlin = wall("Europe/Berlin");
        let on = day(2026, 12, 15);
        // Half an hour, though the clocks say the opposite: it is 15:00 in Berlin when it is nine there.
        let flight = |minute| EventTime::Timed {
            start: (local(on, 15, 0), zoned("Europe/Berlin")),
            end: (local(on, 9, minute), zoned("America/New_York")),
        };
        let shorter = |time: EventTime| series_nudged(&time, Nudge::Shorter, &berlin);
        assert_eq!(shorter(flight(30)), Some(flight(15)));
        assert_eq!(shorter(flight(15)), None);
        assert_eq!(shorter(on_clock("Europe/Berlin", on, 600, 29)), None);
        let nowhere = EventTime::Timed {
            start: (local(on, 15, 0), zoned("Mars/Olympus")),
            end: (local(on, 16, 0), Clock::Floating),
        };
        assert_eq!(shorter(nowhere), None);
        let days = |from: i32, until: i32| EventTime::AllDay {
            first: on.plus(from),
            until: on.plus(until),
        };
        let press = |nudge| series_nudged(&days(0, 2), nudge, &berlin);
        assert_eq!(press(Nudge::DayAfter), Some(days(1, 3)));
        assert_eq!(press(Nudge::Shorter), Some(days(0, 1)));
        assert_eq!(press(Nudge::Later), None);
    }

    /// Days before, on and after which clocks change somewhere, and others.
    fn some_day() -> impl Strategy<Value = Day> {
        let changes = [
            day(2027, 3, 14),
            day(2027, 3, 28),
            day(2027, 4, 4),
            day(2027, 10, 3),
            day(2027, 10, 31),
            day(2027, 11, 7),
        ];
        prop_oneof![
            (proptest::sample::select(changes.to_vec()), -3_i32..3)
                .prop_map(|(change, ahead)| change.plus(ahead)),
            (0_i32..800).prop_map(|ahead| day(2026, 6, 1).plus(ahead)),
        ]
    }

    proptest! {
        #[test]
        fn a_series_goes_by_the_clock_and_a_single_meeting_keeps_its_length(
            zone in proptest::sample::select(&ZONES[..]),
            on in some_day(),
            later_on in 0_i32..400,
            minute in 0_i64..1_440,
            lasts in 1_i64..3_000,
            taken in 0_u16..1_440,
            dropped in 0_u16..1_440,
            days in -9_i32..9,
            step in proptest::sample::select(&[Step::Quarter, Step::Five][..]),
        ) {
            let wall = wall(zone);
            let first = on_clock(zone, on.plus(-later_on), minute, lasts);
            let time = taking_place(&on_clock(zone, on, minute, lasts), &wall);
            let OccurrenceTime::Timed(start, end) = time else { unreachable!() };
            // What the clocks leave out begins later than the series says.
            prop_assume!(start < end && i64::from(wall.at(start).minute) == minute);
            let from = WallTime { day: on, minute: taken };
            let to = WallTime { day: on.plus(days), minute: dropped };

            // By days everything stays at its time.
            let pull = Pull { is_end: false, from, to: WallTime { minute: taken, ..to }, step };
            let by_days = Some(on_clock(zone, on.plus(days - later_on), minute, lasts));
            prop_assert_eq!(series_pulled(&first, time, &pull, &wall), by_days);
            let OccurrenceTime::Timed(now, until) = pulled(time, &pull, &wall) else { unreachable!() };
            if !is_bar(time, &wall) {
                prop_assert_eq!(until.unix_millis() - now.unix_millis(), end.unix_millis() - start.unix_millis());
            }

            // Otherwise both ends go as far, to a step.
            let pull = Pull { to, ..pull };
            let Some(EventTime::Timed { start: (begins, _), end: (ends, _) }) =
                series_pulled(&first, time, &pull, &wall) else { unreachable!() };
            let minutes = |from: LocalTime, until: LocalTime| {
                (until.as_utc().unix_millis() - from.as_utc().unix_millis()) / MINUTE
            };
            prop_assert_eq!(minutes(begins, ends), lasts);
            if taken != dropped {
                prop_assert_eq!(i64::from(begins.second_of_day() / 60) % step.minutes(), 0);
            }

            // At its end only that moves, and it never ends before it has begun.
            let pull = Pull { is_end: true, ..pull };
            let Some(EventTime::Timed { start: (same, _), end: (ends, _) }) =
                series_pulled(&first, time, &pull, &wall) else { unreachable!() };
            let EventTime::Timed { start: (was, _), .. } = first else { unreachable!() };
            prop_assert_eq!(same, was);
            prop_assert!(minutes(same, ends) >= step.minutes().min(lasts));
        }

        #[test]
        fn a_series_of_whole_days_goes_by_days(
            on in some_day(),
            lasts in 1_i32..5,
            days in -9_i32..9,
            minute in 0_u16..1_440,
        ) {
            let berlin = wall("Europe/Berlin");
            let first = EventTime::AllDay { first: on, until: on.plus(lasts) };
            let time = OccurrenceTime::AllDay(on.plus(70), on.plus(70 + lasts));
            let to = WallTime { day: on.plus(days), minute };
            let mut pull = Pull { is_end: false, from: WallTime { day: on, minute: 0 }, to, step: Step::Quarter };
            let dropped = EventTime::AllDay { first: on.plus(days), until: on.plus(days + lasts) };
            prop_assert_eq!(series_pulled(&first, time, &pull, &berlin), Some(dropped));
            pull.is_end = true;
            let resized = EventTime::AllDay { first: on, until: on.plus((days + lasts).max(1)) };
            prop_assert_eq!(series_pulled(&first, time, &pull, &berlin), Some(resized));
        }

        #[test]
        fn a_drag_keeps_the_length_and_lands_on_a_step(
            zone in proptest::sample::select(&ZONES[..]),
            begins in 0_i64..60_000_000,
            lasts in 1_i64..1_300,
            days in -40_i32..40,
            minute in 0_u16..1_440,
            to in 0_u16..1_440,
            step in proptest::sample::select(&[Step::Quarter, Step::Five][..]),
        ) {
            let wall = wall(zone);
            let start = Timestamp::from_unix_millis(begins * MINUTE);
            let event = OccurrenceTime::Timed(start, later(start, lasts));
            prop_assume!(!is_bar(event, &wall));
            let from = WallTime { day: wall.day_of(start), minute };
            let to = WallTime { day: from.day.plus(days), minute: to };
            let pull = Pull { is_end: false, from, to, step };
            let OccurrenceTime::Timed(now, until) = pulled(event, &pull, &wall) else {
                return Err(TestCaseError::fail("it had a time"));
            };
            prop_assert_eq!(until, later(now, lasts));
            let there = wall.at(now);
            let is_whole = wall.length_of(there.day) == DAY_MINUTES;
            if from.minute != to.minute && is_whole {
                prop_assert_eq!(i64::from(there.minute) % step.minutes(), 0);
            }
            if from.minute == to.minute && is_whole {
                prop_assert_eq!(there.minute, wall.at(start).minute);
            }
            let pull = Pull { is_end: true, ..pull };
            let OccurrenceTime::Timed(same, until) = pulled(event, &pull, &wall) else {
                return Err(TestCaseError::fail("it had a time"));
            };
            prop_assert_eq!(same, start);
            prop_assert!(until > start);
        }

        #[test]
        fn an_event_on_its_own_clock_is_at_the_same_moment(
            here in proptest::sample::select(&ZONES[..]),
            there in proptest::sample::select(&ZONES[..]),
            begins in 0_i64..3_600_000_000,
        ) {
            let start = Timestamp::from_unix_millis(begins * 1_000);
            let was = EventTime::Timed {
                start: (local(day(2026, 1, 1), 9, 0), zoned(there)),
                end: (local(day(2026, 1, 1), 9, 0), zoned(there)),
            };
            let now = on_own_clock(&was, OccurrenceTime::Timed(start, start), &wall(here)).unwrap();
            let EventTime::Timed { start: (time, clock), .. } = now else {
                return Err(TestCaseError::fail("it had a time"));
            };
            let second = time.second_of_day();
            let back = if clock == Clock::Utc {
                time.as_utc()
            } else {
                let minute = u16::try_from(second / 60).unwrap();
                let moment = wall(there).moment(WallTime { day: time.day(), minute });
                Timestamp::from_unix_millis(moment.unix_millis() + i64::from(second % 60) * 1_000)
            };
            prop_assert_eq!(back, start);
        }
    }
}
