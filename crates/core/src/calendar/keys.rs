//! Where the keys go in a view: the next stop from the one they are on. A stop is a free half hour, an event, or what stands for
//! those without room.
//!
//! Up and down go through a day in one order: what lasts all day, then everything by the time it begins, events beside each
//! other from left to right. Left and right keep the time of day.

use super::days::{DAY_MINUTES, Direction};
use super::layout::{Bar, Block, Grid, HALF_HOUR, MOST_BARS, MonthGrid, More};

/// The days of a week in a month.
const WEEK: usize = 7;

/// A key, by what it asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Press {
    /// Half an hour or an event up; in a month a week.
    Up,
    /// The same down.
    Down,
    /// The day before.
    Left,
    /// The day after.
    Right,
    /// The beginning of the work day; in a month of the week.
    Home,
    /// Its end.
    End,
    /// A screen up; in a month the one before.
    PageUp,
    /// A screen down; in a month the next.
    PageDown,
    /// The next event, on whichever day shown.
    NextEvent,
    /// The one before.
    PreviousEvent,
}

/// What the keys are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum On {
    /// Free time, from a minute until another.
    Free {
        /// Where it begins.
        from: u16,
        /// Where it ends.
        until: u16,
    },
    /// A day of a month itself.
    Day,
    /// An event, by its place in the rows.
    Event(usize),
    /// "+2", by its place in [`super::GridDay::more`]; in a month "+3 more", which is always 0.
    More(usize),
    /// "2 more" over the hours.
    MoreBars,
}

/// Where the keys are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cursor {
    /// The day, as a place among those shown.
    pub day: usize,
    /// The time of day, in minutes, which left and right keep.
    pub minute: u16,
    /// What is there.
    pub on: On,
}

/// What a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Went {
    /// It goes there; where there is nothing further, it stays.
    To(Cursor),
    /// It leaves the days shown. The view goes on that way, and [`landed`] says where the keys are then.
    Beyond(Direction),
}

/// What the keys need to know of the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hours {
    /// When the work day begins, in minutes.
    pub from: u16,
    /// When it ends.
    pub until: u16,
    /// So many minutes are on the screen.
    pub screen: u16,
}

impl Cursor {
    fn free(day: usize, from: u16) -> Self {
        let until = from + HALF_HOUR;
        Self::at(day, from, On::Free { from, until })
    }

    const fn at(day: usize, minute: u16, on: On) -> Self {
        Self { day, minute, on }
    }

    /// Whether it is the same stop of a day. Free time is, however long it was made.
    fn same_stop(&self, other: &Self) -> bool {
        match (self.on, other.on) {
            (On::Free { from: one, .. }, On::Free { from: other, .. }) => one == other,
            (one, other) => one == other,
        }
    }
}

/// The half hour a minute is in.
fn slot(minute: u16) -> u16 {
    minute.min(DAY_MINUTES - 1) / HALF_HOUR * HALF_HOUR
}

/// What stands on a day over the hours, from the top. `minute` is the time the keys come from.
fn bars_on(grid: &Grid, day: usize, minute: u16) -> Vec<Cursor> {
    let is_on =
        |bar: &&Bar| bar.lane < MOST_BARS && (bar.first..bar.first + bar.days).contains(&day);
    let mut on: Vec<&Bar> = grid.bars.iter().filter(is_on).collect();
    on.sort_by_key(|bar| bar.lane);
    let more = grid.days.get(day).is_some_and(|there| there.bars_more > 0);
    on.into_iter()
        .map(|bar| On::Event(bar.row))
        .chain(more.then_some(On::MoreBars))
        .map(|on| Cursor::at(day, minute, on))
        .collect()
}

/// What stands among the hours of a day.
struct Taken {
    top: u16,
    bottom: u16,
    /// Its column; "+2" is at the right of all.
    column: u8,
    stop: Cursor,
}

fn taken(grid: &Grid, day: usize) -> Vec<Taken> {
    let Some(there) = grid.days.get(day) else {
        return Vec::new();
    };
    let event = |block: &Block| Taken {
        top: block.top,
        bottom: block.bottom,
        column: block.column,
        stop: Cursor::at(day, block.top, On::Event(block.row)),
    };
    let more = |(index, more): (usize, &More)| Taken {
        top: more.top,
        bottom: more.bottom,
        column: u8::MAX,
        stop: Cursor::at(day, more.top, On::More(index)),
    };
    let blocks = there.blocks.iter().map(event);
    blocks
        .chain(there.more.iter().enumerate().map(more))
        .collect()
}

/// Every stop among the hours of a day, in the order the keys go through them.
fn timed_on(grid: &Grid, day: usize) -> Vec<Cursor> {
    let taken = taken(grid, day);
    let is_free = |from: &u16| {
        taken
            .iter()
            .all(|one| one.bottom <= *from || one.top >= *from + HALF_HOUR)
    };
    let free = (0..DAY_MINUTES)
        .step_by(usize::from(HALF_HOUR))
        .filter(is_free)
        .map(|from| Cursor::free(day, from));
    let mut stops: Vec<Cursor> = taken.iter().map(|one| one.stop).chain(free).collect();
    // Those of one time keep their order: from left to right, and "+2" last.
    stops.sort_by_key(|stop| stop.minute);
    stops
}

/// The stop at a time of day: free time, or the event that takes it, the leftmost of several.
fn at_time(grid: &Grid, day: usize, minute: u16) -> Cursor {
    let from = slot(minute);
    let taken = taken(grid, day);
    let covering = taken
        .iter()
        .filter(|one| (one.top..one.bottom).contains(&minute));
    let there = covering.min_by_key(|one| one.column).or_else(|| {
        // Some minutes of the half hour are free, but it isn't one that can be chosen.
        taken
            .iter()
            .find(|one| one.top < from + HALF_HOUR && from < one.bottom)
    });
    let stop = there.map_or_else(|| Cursor::free(day, from), |one| one.stop);
    Cursor { minute, ..stop }
}

/// Where the keys are when a day comes on the screen, or what they were on is gone: at that time of day.
#[must_use]
pub fn landed(grid: &Grid, day: usize, minute: u16) -> Cursor {
    let day = day.min(grid.days.len().saturating_sub(1));
    at_time(grid, day, minute.min(DAY_MINUTES - 1))
}

/// Where an event is, on the first of the days it is on; `None` when it has no room or isn't there.
#[must_use]
pub fn found(grid: &Grid, row: usize) -> Option<Cursor> {
    let is_it = |stop: &Cursor| stop.on == On::Event(row);
    (0..grid.days.len()).find_map(|day| {
        let bars = bars_on(grid, day, 0).into_iter();
        bars.chain(taken(grid, day).into_iter().map(|one| one.stop))
            .find(is_it)
    })
}

/// Where `press` goes from `from` in a day or a week.
#[must_use]
pub fn pressed(grid: &Grid, from: Cursor, press: Press, hours: Hours) -> Went {
    if grid.days.is_empty() {
        return Went::To(from);
    }
    let from = Cursor {
        day: from.day.min(grid.days.len() - 1),
        ..from
    };
    let went = match press {
        Press::Up | Press::Down => along(grid, from, press == Press::Down),
        Press::Left => return aside(grid, from, Direction::Earlier),
        Press::Right => return aside(grid, from, Direction::Later),
        Press::Home => at_time(grid, from.day, hours.from.min(DAY_MINUTES - 1)),
        Press::End => {
            let last = hours.until.clamp(HALF_HOUR, DAY_MINUTES) - HALF_HOUR;
            at_time(grid, from.day, last)
        }
        Press::PageUp | Press::PageDown => {
            // A screen of less than a stop goes on all the same.
            let step = hours.screen.max(HALF_HOUR);
            let to = if press == Press::PageUp {
                from.minute.saturating_sub(step)
            } else {
                from.minute
                    .saturating_add(step)
                    .min(DAY_MINUTES - HALF_HOUR)
            };
            at_time(grid, from.day, to)
        }
        Press::NextEvent | Press::PreviousEvent => {
            let days = 0..grid.days.len();
            let stops = days.flat_map(|day| {
                let mut stops = bars_on(grid, day, 0);
                // One that lasts several days is one stop.
                stops.retain(|stop| starts_on(grid, stop));
                stops.extend(timed_on(grid, day));
                stops
            });
            let next = next_event(&stops.collect::<Vec<_>>(), from, press == Press::NextEvent);
            let is_over = match next.on {
                On::Event(row) => grid.bars.iter().any(|bar| bar.row == row),
                On::MoreBars => true,
                _ => false,
            };
            // What lasts all day has no time of its own.
            let minute = if is_over { from.minute } else { next.minute };
            Cursor { minute, ..next }
        }
    };
    Went::To(went)
}

/// Whether a stop over the hours begins on its day.
fn starts_on(grid: &Grid, stop: &Cursor) -> bool {
    let On::Event(row) = stop.on else {
        return true;
    };
    let bar = grid.bars.iter().find(|bar| bar.row == row);
    bar.is_none_or(|bar| bar.first == stop.day)
}

/// The stop before or after, on the same day.
fn along(grid: &Grid, from: Cursor, down: bool) -> Cursor {
    let mut stops = bars_on(grid, from.day, from.minute);
    stops.extend(timed_on(grid, from.day));
    // The free time chosen may have been longer, or be taken by now.
    let here = stops.iter().position(|stop| stop.same_stop(&from));
    let here = here.or_else(|| {
        let there = at_time(grid, from.day, from.minute);
        stops.iter().position(|stop| stop.same_stop(&there))
    });
    let next = here.and_then(|here| {
        if down {
            here.checked_add(1)
        } else {
            here.checked_sub(1)
        }
    });
    next.and_then(|next| stops.get(next))
        .copied()
        .unwrap_or(from)
}

/// The stop beside this one: over the hours in the same row, among them at the same time.
fn aside(grid: &Grid, from: Cursor, direction: Direction) -> Went {
    let bar = match from.on {
        On::Event(row) => grid.bars.iter().find(|bar| bar.row == row),
        _ => None,
    };
    let to = match direction {
        // One that lasts several days is left as a whole.
        Direction::Earlier => bar.map_or(from.day, |bar| bar.first).checked_sub(1),
        Direction::Later => Some(bar.map_or(from.day, |bar| bar.first + bar.days - 1) + 1),
    };
    let Some(day) = to.filter(|day| *day < grid.days.len()) else {
        return Went::Beyond(direction);
    };
    if bar.is_some() || from.on == On::MoreBars {
        let lane = bar.map_or(MOST_BARS, |bar| bar.lane);
        let there = bars_on(grid, day, from.minute);
        let of = |stop: &Cursor| match stop.on {
            On::Event(row) => {
                let bar = grid.bars.iter().find(|bar| bar.row == row);
                bar.map_or(MOST_BARS, |bar| bar.lane)
            }
            _ => MOST_BARS,
        };
        // In the nearest row there is.
        if let Some(stop) = there.iter().min_by_key(|stop| of(stop).abs_diff(lane)) {
            return Went::To(*stop);
        }
    }
    Went::To(at_time(grid, day, from.minute))
}

/// The event before or after among all stops of a view, which come in their order.
fn next_event(stops: &[Cursor], from: Cursor, forward: bool) -> Cursor {
    let same = |stop: &Cursor| stop.same_stop(&from);
    let here = stops
        .iter()
        .position(|stop| same(stop) && stop.day == from.day)
        // One that lasts several days, on a later one of them.
        .or_else(|| match from.on {
            On::Event(_) => stops.iter().position(same),
            _ => None,
        });
    // What the keys were on may be gone, or be a part of a half hour: then it goes on from that time.
    let (before, after) = here.map_or_else(
        || {
            let is_earlier = |stop: &Cursor| (stop.day, stop.minute) < (from.day, from.minute);
            let there = stops.partition_point(is_earlier);
            (there, there)
        },
        |here| (here, here + 1),
    );
    let is_event = |stop: &&Cursor| !matches!(stop.on, On::Free { .. } | On::Day);
    let next = if forward {
        stops[after..].iter().find(is_event)
    } else {
        stops[..before].iter().rev().find(is_event)
    };
    next.copied().unwrap_or(from)
}

/// `Shift+Up` and `Shift+Down` on free time: half an hour shorter or longer. It has half an hour at least and ends with the day.
#[must_use]
pub fn stretched(cursor: Cursor, longer: bool) -> Cursor {
    let On::Free { from, until } = cursor.on else {
        return cursor;
    };
    let until = if longer {
        until.saturating_add(HALF_HOUR).min(DAY_MINUTES)
    } else {
        until.saturating_sub(HALF_HOUR).max(from + HALF_HOUR)
    };
    Cursor {
        on: On::Free { from, until },
        ..cursor
    }
}

/// Where `press` goes from `from` in a month. The arrows go from day to day; the events are reached one after the other.
#[must_use]
pub fn pressed_in_month(month: &MonthGrid, from: Cursor, press: Press) -> Went {
    let count = month.weeks.len() * WEEK;
    if count == 0 {
        return Went::To(from);
    }
    let day = from.day.min(count - 1);
    let first = day - day % WEEK;
    let to = match press {
        Press::PageUp => None,
        Press::PageDown => Some(count),
        Press::Left => day.checked_sub(1),
        Press::Right => Some(day + 1),
        Press::Up => day.checked_sub(WEEK),
        Press::Down => Some(day + WEEK),
        Press::Home => Some(first),
        Press::End => Some(first + WEEK - 1),
        Press::NextEvent | Press::PreviousEvent => {
            let stops = (0..count).flat_map(|day| month_stops(month, day, from.minute));
            let from = Cursor { day, ..from };
            let forward = press == Press::NextEvent;
            return Went::To(next_event(&stops.collect::<Vec<_>>(), from, forward));
        }
    };
    match to {
        None => Went::Beyond(Direction::Earlier),
        Some(day) if day >= count => Went::Beyond(Direction::Later),
        Some(day) => Went::To(Cursor::at(day, from.minute, On::Day)),
    }
}

/// A day of a month, then what begins on it: bars from the top, events, "+3 more".
fn month_stops(month: &MonthGrid, day: usize, minute: u16) -> Vec<Cursor> {
    let Some(week) = month.weeks.get(day / WEEK) else {
        return Vec::new();
    };
    let mut bars: Vec<&Bar> = week.bars.iter().collect();
    // What goes on from the week before was a stop there.
    bars.retain(|bar| bar.first == day % WEEK && (day < WEEK || !bar.from_earlier));
    bars.sort_by_key(|bar| bar.lane);
    let bars = bars.into_iter().map(|bar| On::Event(bar.row));
    let cell = week.days.get(day % WEEK);
    let lines = cell.into_iter().flat_map(|cell| &cell.rows);
    let more = cell.filter(|cell| cell.more > 0).map(|_| On::More(0));
    std::iter::once(On::Day)
        .chain(bars)
        .chain(lines.map(|row| On::Event(*row)))
        .chain(more)
        .map(|on| Cursor::at(day, minute, on))
        .collect()
}

#[cfg(test)]
mod tests {
    use my_mail_model::{Day, OccurrenceTime, Timestamp};
    use proptest::prelude::*;

    use super::super::days::MINUTE;
    use super::super::days::tests::{ZONES, day, wall};
    use super::super::layout::{DayCounts, Room, grid, month};
    use super::*;

    const HOURS: Hours = Hours {
        from: 480,
        until: 1_020,
        screen: 600,
    };

    fn monday() -> Day {
        day(2026, 12, 14)
    }

    fn days(count: i32) -> Vec<Day> {
        (0..count).map(|ahead| monday().plus(ahead)).collect()
    }

    /// From a minute of a day to another of the same day, by the clock of a place that never changes it.
    fn at(on: i32, from: i64, until: i64) -> OccurrenceTime {
        let start = wall("UTC").start_of(monday().plus(on)).unix_millis();
        let moment = |minute: i64| Timestamp::from_unix_millis(start + minute * MINUTE);
        OccurrenceTime::Timed(moment(from), moment(until))
    }

    fn whole(on: i32, count: i32) -> OccurrenceTime {
        OccurrenceTime::AllDay(monday().plus(on), monday().plus(on + count))
    }

    fn week(times: &[OccurrenceTime]) -> Grid {
        grid(times, &days(5), &wall("UTC"), 3)
    }

    fn to(went: Went) -> Cursor {
        match went {
            Went::To(cursor) => cursor,
            Went::Beyond(direction) => panic!("beyond: {direction:?}"),
        }
    }

    fn go(grid: &Grid, from: Cursor, press: Press) -> Cursor {
        to(pressed(grid, from, press, HOURS))
    }

    const fn free(from: u16) -> On {
        On::Free {
            from,
            until: from + 30,
        }
    }

    fn place(cursor: Cursor) -> (usize, u16, On) {
        (cursor.day, cursor.minute, cursor.on)
    }

    #[test]
    fn free_time_goes_by_half_hours_and_an_event_is_one_stop() {
        let grid = week(&[at(1, 600, 720)]);
        let mut cursor = landed(&grid, 1, 555);
        assert_eq!(place(cursor), (1, 555, free(540)));
        let mut seen = Vec::new();
        for _ in 0..3 {
            cursor = go(&grid, cursor, Press::Down);
            seen.push(place(cursor));
        }
        let expected = [
            (1, 570, free(570)),
            (1, 600, On::Event(0)),
            (1, 720, free(720)),
        ];
        assert_eq!(seen, expected);
        assert_eq!(place(go(&grid, cursor, Press::Up)), expected[1]);
    }

    #[test]
    fn events_beside_each_other_come_from_left_to_right() {
        let grid = week(&[
            at(0, 600, 660),
            at(0, 600, 660),
            at(0, 600, 660),
            at(0, 600, 660),
        ]);
        let mut cursor = Cursor::free(0, 570);
        for on in [
            On::Event(0),
            On::Event(1),
            On::Event(2),
            On::More(0),
            free(660),
        ] {
            cursor = go(&grid, cursor, Press::Down);
            assert_eq!(cursor.on, on);
        }
        assert_eq!(cursor.minute, 660);
    }

    #[test]
    fn left_and_right_keep_the_time() {
        let grid = week(&[at(1, 600, 720), at(2, 675, 705)]);
        let mut cursor = Cursor::free(0, 660);
        let mut seen = Vec::new();
        for _ in 0..4 {
            cursor = go(&grid, cursor, Press::Right);
            seen.push(place(cursor));
        }
        let expected = [
            (1, 660, On::Event(0)),
            // A part of the half hour is taken.
            (2, 660, On::Event(1)),
            (3, 660, free(660)),
            (4, 660, free(660)),
        ];
        assert_eq!(seen, expected);
        let further = pressed(&grid, cursor, Press::Right, HOURS);
        assert_eq!(further, Went::Beyond(Direction::Later));
        let first = pressed(&grid, Cursor::free(0, 660), Press::Left, HOURS);
        assert_eq!(first, Went::Beyond(Direction::Earlier));
    }

    #[test]
    fn beside_the_leftmost_of_several_is_chosen() {
        // The second column is free again at eleven, the first at twelve.
        let grid = week(&[at(1, 600, 720), at(1, 600, 660), at(1, 660, 720)]);
        let cursor = go(&grid, Cursor::free(0, 660), Press::Right);
        assert_eq!(cursor.on, On::Event(0));
    }

    #[test]
    fn what_lasts_all_day_stands_over_the_hours() {
        let grid = week(&[whole(0, 2), whole(0, 1), whole(3, 1)]);
        let top = Cursor::free(0, 0);
        let second = go(&grid, top, Press::Up);
        assert_eq!(second.on, On::Event(1));
        let first = go(&grid, second, Press::Up);
        assert_eq!(first.on, On::Event(0));
        assert_eq!(go(&grid, first, Press::Up), first);
        // It is left as a whole, to a day that has none, and there the time counts.
        let cursor = Cursor {
            minute: 540,
            ..first
        };
        assert_eq!(place(go(&grid, cursor, Press::Right)), (2, 540, free(540)));
        // From row to row where there are some.
        let last = go(&grid, Cursor::free(3, 0), Press::Up);
        assert_eq!(last.on, On::Event(2));
        assert_eq!(
            pressed(&grid, first, Press::Left, HOURS),
            Went::Beyond(Direction::Earlier)
        );
    }

    #[test]
    fn two_more_over_the_hours_is_a_stop() {
        let grid = week(&[whole(0, 2), whole(0, 2), whole(0, 2), whole(0, 2)]);
        let more = go(&grid, Cursor::free(0, 0), Press::Up);
        assert_eq!(more.on, On::MoreBars);
        assert_eq!(place(go(&grid, more, Press::Right)), (1, 0, On::MoreBars));
        assert_eq!(found(&grid, 3), None);
        assert_eq!(found(&grid, 2).map(place), Some((0, 0, On::Event(2))));
    }

    #[test]
    fn home_end_and_a_screen() {
        let grid = week(&[at(0, 480, 540)]);
        let cursor = Cursor::free(0, 720);
        assert_eq!(
            place(go(&grid, cursor, Press::Home)),
            (0, 480, On::Event(0))
        );
        assert_eq!(go(&grid, cursor, Press::End), Cursor::free(0, 990));
        assert_eq!(go(&grid, cursor, Press::PageUp), Cursor::free(0, 120));
        assert_eq!(go(&grid, cursor, Press::PageDown), Cursor::free(0, 1_320));
        let late = Cursor::free(0, 1_320);
        assert_eq!(go(&grid, late, Press::PageDown), Cursor::free(0, 1_410));
        let all_day = Hours {
            from: 0,
            until: 0,
            screen: 0,
        };
        assert_eq!(
            to(pressed(&grid, cursor, Press::End, all_day)),
            Cursor::free(0, 0)
        );
        assert_eq!(
            to(pressed(&grid, cursor, Press::PageDown, all_day)),
            Cursor::free(0, 750)
        );
    }

    #[test]
    fn free_time_is_made_longer_and_shorter() {
        let cursor = Cursor::free(0, 1_380);
        assert_eq!(cursor.on, free(1_380));
        let longer = stretched(cursor, true);
        let until_midnight = On::Free {
            from: 1_380,
            until: 1_440,
        };
        assert_eq!(longer.on, until_midnight);
        assert_eq!(stretched(longer, true), longer);
        assert_eq!(stretched(longer, false), cursor);
        assert_eq!(stretched(cursor, false), cursor);
        let event = Cursor::at(0, 600, On::Event(0));
        assert_eq!(stretched(event, true), event);
        // The next key goes on from where it begins.
        let grid = week(&[]);
        assert_eq!(go(&grid, longer, Press::Up), Cursor::free(0, 1_350));
    }

    #[test]
    fn what_is_gone_leaves_the_keys_at_its_time() {
        let cursor = Cursor::at(9, 600, On::Event(7));
        let grid = week(&[at(4, 660, 720)]);
        assert_eq!(go(&grid, cursor, Press::Down), Cursor::free(4, 630));
        assert_eq!(go(&grid, cursor, Press::NextEvent).on, On::Event(0));
        assert_eq!(place(landed(&grid, 9, 5_000)), (4, 1_439, free(1_410)));
        let nothing = grid_of_nothing();
        assert_eq!(
            pressed(&nothing, cursor, Press::Down, HOURS),
            Went::To(cursor)
        );
    }

    fn grid_of_nothing() -> Grid {
        grid(&[], &[], &wall("UTC"), 3)
    }

    /// Six weeks with these events, so many on each day known.
    fn six_weeks(times: &[OccurrenceTime], room: Room) -> MonthGrid {
        let there = wall("UTC");
        let counts: Vec<DayCounts> = days(42)
            .iter()
            .map(|day| {
                let one = grid(times, &[*day], &there, 3);
                let hourly = one.days[0].blocks.iter().map(|block| block.row);
                let hidden = one.days[0].more.iter().flat_map(|more| more.rows.clone());
                let mut rows: Vec<usize> = one.bars.iter().map(|bar| bar.row).collect();
                rows.extend(hourly.chain(hidden));
                rows.sort_unstable();
                DayCounts {
                    all: rows.len(),
                    rows,
                }
            })
            .collect();
        month(times, &counts, monday(), &there, room)
    }

    #[test]
    fn a_month_goes_by_days_and_weeks() {
        let month = six_weeks(&[], Room::Lines(3));
        let on = |day: usize| Cursor::at(day, 540, On::Day);
        let go = |from: usize, press: Press| pressed_in_month(&month, on(from), press);
        assert_eq!(go(8, Press::Left), Went::To(on(7)));
        assert_eq!(go(8, Press::Right), Went::To(on(9)));
        assert_eq!(go(8, Press::Up), Went::To(on(1)));
        assert_eq!(go(8, Press::Down), Went::To(on(15)));
        assert_eq!(go(8, Press::Home), Went::To(on(7)));
        assert_eq!(go(8, Press::End), Went::To(on(13)));
        for (from, press) in [(0, Press::Left), (6, Press::Up), (20, Press::PageUp)] {
            assert_eq!(go(from, press), Went::Beyond(Direction::Earlier));
        }
        for (from, press) in [(41, Press::Right), (35, Press::Down), (0, Press::PageDown)] {
            assert_eq!(go(from, press), Went::Beyond(Direction::Later));
        }
        // Nothing is in it.
        assert_eq!(go(8, Press::NextEvent), Went::To(on(8)));
        let empty = MonthGrid { weeks: Vec::new() };
        assert_eq!(
            pressed_in_month(&empty, on(8), Press::Down),
            Went::To(on(8))
        );
    }

    #[test]
    fn the_events_of_a_month_come_one_after_the_other() {
        let times = [
            whole(5, 4),
            at(5, 600, 660),
            at(6, 600, 660),
            at(6, 610, 660),
            at(6, 620, 660),
        ];
        let month = six_weeks(&times, Room::Lines(3));
        let mut cursor = Cursor::at(0, 540, free(540));
        let mut seen = Vec::new();
        for _ in 0..5 {
            cursor = to(pressed_in_month(&month, cursor, Press::NextEvent));
            seen.push((cursor.day, cursor.on));
        }
        let expected = [
            (5, On::Event(0)),
            (5, On::Event(1)),
            (6, On::Event(2)),
            (6, On::More(0)),
            // The last one: it stays.
            (6, On::More(0)),
        ];
        assert_eq!(seen, expected);
        for expected in expected[..3].iter().rev() {
            cursor = to(pressed_in_month(&month, cursor, Press::PreviousEvent));
            assert_eq!((cursor.day, cursor.on), *expected);
        }
        // The arrows leave an event for the day beside.
        let right = to(pressed_in_month(&month, cursor, Press::Right));
        assert_eq!((right.day, right.on), (6, On::Day));
    }

    const PRESSES: [Press; 10] = [
        Press::Up,
        Press::Down,
        Press::Left,
        Press::Right,
        Press::Home,
        Press::End,
        Press::PageUp,
        Press::PageDown,
        Press::NextEvent,
        Press::PreviousEvent,
    ];

    /// Some events around five days, with what lasts for days among them.
    fn some_events() -> impl Strategy<Value = Vec<OccurrenceTime>> {
        let timed = (-1_i32..6, 0_i64..1_440, 0_i64..400)
            .prop_map(|(on, from, lasts)| at(on, from, from + lasts));
        let long = (-2_i32..6, 1_i32..5).prop_map(|(on, count)| whole(on, count));
        prop::collection::vec(prop_oneof![4 => timed, 1 => long], 0..25)
    }

    /// Every stop of a day, from the top.
    fn all_on(grid: &Grid, day: usize) -> Vec<Cursor> {
        let mut stops = bars_on(grid, day, 0);
        stops.extend(timed_on(grid, day));
        stops
    }

    fn is_a_stop(grid: &Grid, cursor: Cursor) -> bool {
        cursor.day < grid.days.len()
            && all_on(grid, cursor.day)
                .iter()
                .any(|stop| stop.same_stop(&cursor))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// From the top of a day down, everything that stands there is met once, and every half hour that is free; and
        /// the way up is the same.
        #[test]
        fn down_and_up_meet_everything_once(
            times in some_events(),
            zone in prop::sample::select(&ZONES[..]),
            most in 1_u8..4,
        ) {
            let grid = grid(&times, &days(5), &wall(zone), most);
            for (day, there) in grid.days.iter().enumerate() {
                let mut cursor = Cursor::free(day, 0);
                cursor = landed(&grid, day, cursor.minute);
                for _ in 0..200 {
                    cursor = go(&grid, cursor, Press::Up);
                }
                let mut down = vec![cursor];
                loop {
                    let next = go(&grid, cursor, Press::Down);
                    if next.same_stop(&cursor) {
                        break;
                    }
                    cursor = next;
                    down.push(cursor);
                    prop_assert!(down.len() < 200);
                }
                for block in &there.blocks {
                    let on = On::Event(block.row);
                    prop_assert_eq!(down.iter().filter(|stop| stop.on == on).count(), 1);
                }
                for more in 0..there.more.len() {
                    prop_assert!(down.iter().any(|stop| stop.on == On::More(more)));
                }
                let over = grid.bars.iter().filter(|bar| {
                    bar.lane < MOST_BARS && (bar.first..bar.first + bar.days).contains(&day)
                });
                for bar in over {
                    prop_assert!(down.iter().any(|stop| stop.on == On::Event(bar.row)));
                }
                prop_assert_eq!(down.iter().any(|stop| stop.on == On::MoreBars), there.bars_more > 0);
                for from in (0..DAY_MINUTES).step_by(30) {
                    let rooms = there.blocks.iter().map(|one| (one.top, one.bottom));
                    let mut rooms = rooms.chain(there.more.iter().map(|one| (one.top, one.bottom)));
                    let is_free = rooms.all(|(top, bottom)| bottom <= from || top >= from + 30);
                    let is_stop = down.iter().any(|stop| *stop == Cursor::free(day, from));
                    prop_assert_eq!(is_free, is_stop, "{} o'clock", from);
                }
                // Among the hours the time never goes back.
                let timed = down.iter().filter(|stop| match stop.on {
                    On::Event(row) => grid.bars.iter().all(|bar| bar.row != row),
                    On::MoreBars => false,
                    _ => true,
                });
                prop_assert!(timed.map(|stop| stop.minute).is_sorted());
                let mut up = vec![cursor];
                for _ in 1..down.len() {
                    cursor = go(&grid, cursor, Press::Up);
                    up.push(cursor);
                }
                up.reverse();
                prop_assert!(up.iter().zip(&down).all(|(one, other)| one.same_stop(other)));
            }
        }

        /// Whatever is pressed, the keys are on something that is there, or leave the days at one of the ends.
        #[test]
        fn the_keys_are_always_somewhere(
            times in some_events(),
            zone in prop::sample::select(&ZONES[..]),
            presses in prop::collection::vec(prop::sample::select(&PRESSES[..]), 1..60),
            (day, minute) in (0_usize..7, 0_u16..2_000),
        ) {
            let grid = grid(&times, &days(5), &wall(zone), 3);
            let mut cursor = landed(&grid, day, minute);
            prop_assert!(is_a_stop(&grid, cursor));
            for press in presses {
                match pressed(&grid, cursor, press, HOURS) {
                    Went::To(next) => cursor = next,
                    Went::Beyond(direction) => {
                        prop_assert!(matches!(press, Press::Left | Press::Right));
                        prop_assert_eq!(direction == Direction::Later, press == Press::Right);
                        let day = if press == Press::Left { grid.days.len() - 1 } else { 0 };
                        cursor = landed(&grid, day, cursor.minute);
                    }
                }
                prop_assert!(is_a_stop(&grid, cursor), "{:?} after {:?}", cursor, press);
                prop_assert!(cursor.minute < DAY_MINUTES);
            }
        }

        /// Among the hours, a day further and back is the same time of day.
        #[test]
        fn left_undoes_right(
            times in some_events(),
            (day, minute) in (0_usize..4, 0_u16..1_440),
        ) {
            let grid = week(&times);
            let from = landed(&grid, day, minute);
            let right = go(&grid, from, Press::Right);
            prop_assert_eq!(right.day, day + 1);
            prop_assert_eq!(right.minute, from.minute);
            let back = go(&grid, right, Press::Left);
            prop_assert_eq!(back.day, day);
            prop_assert_eq!(back.minute, from.minute);
            prop_assert!(back.same_stop(&from));
        }

        /// From event to event, every one that is seen is met once, in both directions.
        #[test]
        fn no_event_is_passed_over(times in some_events(), minute in 0_u16..1_440) {
            let grid = week(&times);
            let mut wanted: Vec<(usize, On)> = Vec::new();
            for (day, there) in grid.days.iter().enumerate() {
                wanted.extend(there.blocks.iter().map(|one| (day, On::Event(one.row))));
                wanted.extend((0..there.more.len()).map(|more| (day, On::More(more))));
                wanted.extend((there.bars_more > 0).then_some((day, On::MoreBars)));
            }
            let over = grid.bars.iter().filter(|bar| bar.lane < MOST_BARS);
            wanted.extend(over.map(|bar| (bar.first, On::Event(bar.row))));
            wanted.sort_unstable_by_key(|(day, on)| (*day, format!("{on:?}")));
            for press in [Press::NextEvent, Press::PreviousEvent] {
                let (day, minute, end) = if press == Press::NextEvent {
                    (0, 0, Press::Up)
                } else {
                    (4, 1_439, Press::Down)
                };
                let mut cursor = landed(&grid, day, minute);
                for _ in 0..200 {
                    cursor = go(&grid, cursor, end);
                }
                let mut seen: Vec<(usize, On)> = Vec::new();
                if !matches!(cursor.on, On::Free { .. }) {
                    // One that lasts several days counts for its first.
                    let on = go(&grid, cursor, press);
                    let back = match press {
                        Press::NextEvent => Press::PreviousEvent,
                        _ => Press::NextEvent,
                    };
                    let first = if on == cursor { cursor } else { go(&grid, on, back) };
                    seen.push((first.day, first.on));
                }
                loop {
                    let next = go(&grid, cursor, press);
                    if next.same_stop(&cursor) && next.day == cursor.day {
                        break;
                    }
                    cursor = next;
                    seen.push((cursor.day, cursor.on));
                    prop_assert!(seen.len() <= 200);
                }
                seen.sort_unstable_by_key(|(day, on)| (*day, format!("{on:?}")));
                seen.dedup();
                prop_assert_eq!(&seen, &wanted);
            }
            // And from anywhere it goes to one that is there.
            let near = go(&grid, landed(&grid, 2, minute), Press::NextEvent);
            prop_assert!(is_a_stop(&grid, near));
        }

        /// The same for a month, in both of its forms.
        #[test]
        fn no_event_of_a_month_is_passed_over(
            times in some_events(),
            lines in prop::option::of(1_usize..6),
        ) {
            let month = six_weeks(&times, lines.map_or(Room::Marks, Room::Lines));
            let mut wanted: Vec<(usize, On)> = Vec::new();
            for (index, week) in month.weeks.iter().enumerate() {
                let bars = week.bars.iter().filter(|bar| index == 0 || !bar.from_earlier);
                wanted.extend(bars.map(|bar| (index * 7 + bar.first, On::Event(bar.row))));
                for (day, cell) in week.days.iter().enumerate() {
                    let day = index * 7 + day;
                    wanted.extend(cell.rows.iter().map(|row| (day, On::Event(*row))));
                    wanted.extend((cell.more > 0).then_some((day, On::More(0))));
                }
            }
            wanted.sort_unstable_by_key(|(day, on)| (*day, format!("{on:?}")));
            let mut cursor = Cursor::at(0, 540, free(540));
            let mut seen = Vec::new();
            loop {
                let next = to(pressed_in_month(&month, cursor, Press::NextEvent));
                if next == cursor {
                    break;
                }
                cursor = next;
                seen.push(cursor);
                prop_assert!(seen.len() <= wanted.len());
            }
            let mut met: Vec<_> = seen.iter().map(|stop| (stop.day, stop.on)).collect();
            met.sort_unstable_by_key(|(day, on)| (*day, format!("{on:?}")));
            prop_assert_eq!(met, wanted);
            for expected in seen.iter().rev().skip(1) {
                cursor = to(pressed_in_month(&month, cursor, Press::PreviousEvent));
                prop_assert_eq!(cursor, *expected);
            }
        }
    }
}
