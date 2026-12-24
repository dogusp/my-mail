//! Where everything stands in a view: in minutes, columns, lanes and lines. What a pixel is, the view knows.
//!
//! Events come as times in the order they are to be shown in, and are named by their place in that order.

use my_mail_model::{Day, OccurrenceTime, Timestamp};

use super::days::{DAY_MINUTES, MINUTE, Wall};

/// The room the shortest event takes, in minutes: its words have to be read.
pub const HALF_HOUR: u16 = 30;
/// The most events beside each other.
pub const MOST_COLUMNS: u8 = 3;
/// The most rows of bars over the hours before the rest is "2 more".
pub const MOST_BARS: usize = 3;
/// The most marks of a day in a narrow month.
pub const MARKS: usize = 4;
/// The most lines for whole days in a narrow month.
const MARK_LANES: usize = 2;

/// An event across the days it lasts: over the hours, or in a week of a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    /// Which event.
    pub row: usize,
    /// Its first day, as a place among the days shown.
    pub first: usize,
    /// How many of the days shown it is on, one at least.
    pub days: usize,
    /// Its row, from the top. It is the same on every day.
    pub lane: usize,
    /// It began before the days shown.
    pub from_earlier: bool,
    /// It goes on after them.
    pub goes_on: bool,
}

/// An event, or a day's part of one, among the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    /// Which event.
    pub row: usize,
    /// When it starts on this day, in minutes since midnight on the wall.
    pub from: u16,
    /// When it ends.
    pub until: u16,
    /// Where the room it takes begins: at least [`HALF_HOUR`], so that its words can be read.
    pub top: u16,
    /// Where that room ends.
    pub bottom: u16,
    /// Its column, from the left.
    pub column: u8,
    /// How many columns it reaches over, as nothing stands in them.
    pub wide: u8,
    /// How many columns there are at this time.
    pub columns: u8,
    /// It began on an earlier day.
    pub from_earlier: bool,
    /// It goes on after this day.
    pub goes_on: bool,
}

/// Events that found no column: "+2" at the right edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct More {
    /// Where the first of them begins, as [`Block::top`].
    pub top: u16,
    /// Where the last of them ends.
    pub bottom: u16,
    /// Which they are.
    pub rows: Vec<usize>,
}

/// A day among the hours.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridDay {
    /// Its events, from the top and then from the left: the order the keys go through them.
    pub blocks: Vec<Block>,
    /// What found no column.
    pub more: Vec<More>,
    /// How many bars are on it.
    pub bars: usize,
    /// How many of them stand below the first [`MOST_BARS`] rows: "2 more".
    pub bars_more: usize,
}

/// A day, a work week or a week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    /// What lasts whole days, over the hours.
    pub bars: Vec<Bar>,
    /// How many rows the bars need when all of them are shown.
    pub lanes: usize,
    /// The days, as they were given.
    pub days: Vec<GridDay>,
}

/// The days an event is on, first and last.
fn days_of(time: OccurrenceTime, wall: &Wall) -> (Day, Day) {
    match time {
        // An event that ends before it begins is on its first day.
        OccurrenceTime::AllDay(first, until) => (first, until.plus(-1).max(first)),
        OccurrenceTime::Timed(start, end) => {
            let last = Timestamp::from_unix_millis(end.unix_millis().saturating_sub(1)).max(start);
            (wall.day_of(start), wall.day_of(last))
        }
    }
}

/// Whether it stands over the hours: it lasts whole days, or 24 hours and more, or all of a day that has fewer.
pub(super) fn is_bar(time: OccurrenceTime, wall: &Wall) -> bool {
    match time {
        OccurrenceTime::AllDay(..) => true,
        OccurrenceTime::Timed(start, end) => {
            let lasts = end.unix_millis().saturating_sub(start.unix_millis());
            let day = wall.day_of(start);
            lasts >= i64::from(DAY_MINUTES) * MINUTE
                || (wall.start_of(day) == start && end >= wall.start_of(day.plus(1)))
        }
    }
}

/// The bars of some events on some days, each in the first row that is free on all of its days. Those that begin first come
/// first, and of these the longest.
fn bars(times: &[OccurrenceTime], days: &[Day], wall: &Wall) -> Vec<Bar> {
    let mut found: Vec<(Day, Day, Bar)> = Vec::new();
    for (row, time) in times.iter().enumerate() {
        if !is_bar(*time, wall) {
            continue;
        }
        let (from, to) = days_of(*time, wall);
        let on: Vec<usize> = days
            .iter()
            .enumerate()
            .filter(|(_, day)| (from..=to).contains(day))
            .map(|(index, _)| index)
            .collect();
        if let (Some(first), Some(last)) = (on.first(), on.last()) {
            let bar = Bar {
                row,
                first: *first,
                days: last - first + 1,
                lane: 0,
                from_earlier: from < days[*first],
                goes_on: to > days[*last],
            };
            found.push((from, to, bar));
        }
    }
    found.sort_by_key(|(from, to, bar)| (bar.first, *from, std::cmp::Reverse(*to), bar.row));
    let mut placed: Vec<Bar> = Vec::with_capacity(found.len());
    // Where each row is free again.
    let mut free: Vec<usize> = Vec::new();
    for (.., mut bar) in found {
        bar.lane = free
            .iter()
            .position(|from| *from <= bar.first)
            .unwrap_or(free.len());
        if bar.lane == free.len() {
            free.push(0);
        }
        free[bar.lane] = bar.first + bar.days;
        placed.push(bar);
    }
    placed
}

/// The part of an event on a day, without its column.
fn part(row: usize, start: Timestamp, end: Timestamp, day: Day, wall: &Wall) -> Option<Block> {
    let (begins, ends) = (wall.start_of(day), wall.start_of(day.plus(1)));
    // One that takes no time is there at its moment.
    if start >= ends || (end <= begins && start < begins) {
        return None;
    }
    let from = if start < begins {
        0
    } else {
        wall.at(start).minute
    };
    let last = end.min(ends).max(start);
    let until = if last >= ends {
        DAY_MINUTES
    } else if last <= start {
        from
    } else {
        // The end of the last minute it has a part of, on the clock as it was then.
        let last = Timestamp::from_unix_millis(last.unix_millis() - 1);
        wall.at(last).minute + 1
    };
    // Where the clocks were set back within it, it can end at an earlier time than it began: then its length is shown.
    let until = if until < from || (until == from && last > start) {
        let lasts = (last.unix_millis() - start.max(begins).unix_millis() + MINUTE - 1) / MINUTE;
        from.saturating_add(u16::try_from(lasts).unwrap_or(DAY_MINUTES))
            .min(DAY_MINUTES)
    } else {
        until
    };
    let top = from.min(DAY_MINUTES - HALF_HOUR);
    Some(Block {
        row,
        from,
        until,
        top,
        bottom: until.max(top + HALF_HOUR),
        column: 0,
        wide: 1,
        columns: 1,
        from_earlier: start < begins,
        goes_on: end > ends,
    })
}

const fn meet(one: &Block, other: &Block) -> bool {
    one.top < other.bottom && other.top < one.bottom
}

/// Gives the parts of a day their columns, `most` at most, and says what found none.
fn columns(mut parts: Vec<Block>, most: u8) -> (Vec<Block>, Vec<More>) {
    parts.sort_by_key(|part| (part.top, std::cmp::Reverse(part.bottom), part.row));
    let (mut blocks, mut more): (Vec<Block>, Vec<More>) = (Vec::new(), Vec::new());
    let mut rest = parts.into_iter().peekable();
    while let Some(first) = rest.next() {
        // Everything that hangs together by overlapping shares its columns.
        let mut bottom = first.bottom;
        let mut group = vec![first];
        while let Some(next) = rest.next_if(|next| next.top < bottom) {
            bottom = bottom.max(next.bottom);
            group.push(next);
        }
        let from = blocks.len();
        // Where each column is free again.
        let mut free: Vec<u16> = Vec::new();
        for mut part in group {
            let column = free.iter().position(|bottom| *bottom <= part.top);
            match column {
                Some(column) => free[column] = part.bottom,
                None if free.len() < usize::from(most) => free.push(part.bottom),
                None => {
                    hide(&mut more, &part);
                    continue;
                }
            }
            part.column = u8::try_from(column.unwrap_or(free.len() - 1)).unwrap_or(0);
            blocks.push(part);
        }
        let count = u8::try_from(free.len()).unwrap_or(1);
        for index in from..blocks.len() {
            let own = blocks[index];
            let next = blocks[from..]
                .iter()
                .filter(|other| other.column > own.column && meet(&own, other))
                .map(|other| other.column)
                .min();
            blocks[index].wide = next.unwrap_or(count) - own.column;
            blocks[index].columns = count;
        }
    }
    (blocks, more)
}

/// Puts an event to those that found no column at that time.
fn hide(more: &mut Vec<More>, part: &Block) {
    match more.last_mut() {
        Some(last) if part.top < last.bottom => {
            last.bottom = last.bottom.max(part.bottom);
            last.rows.push(part.row);
        }
        _ => more.push(More {
            top: part.top,
            bottom: part.bottom,
            rows: vec![part.row],
        }),
    }
}

/// Lays out days with their hours. `most` is how many columns have room in a day, 1 to [`MOST_COLUMNS`].
#[must_use]
pub fn grid(times: &[OccurrenceTime], days: &[Day], wall: &Wall, most: u8) -> Grid {
    let bars = bars(times, days, wall);
    let most = most.clamp(1, MOST_COLUMNS);
    let days = days
        .iter()
        .enumerate()
        .map(|(index, day)| {
            let parts = times
                .iter()
                .enumerate()
                .filter_map(|(row, time)| match time {
                    OccurrenceTime::Timed(start, end) if !is_bar(*time, wall) => {
                        part(row, *start, *end, *day, wall)
                    }
                    _ => None,
                });
            let (blocks, more) = columns(parts.collect(), most);
            let on = || {
                bars.iter()
                    .filter(move |bar| (bar.first..bar.first + bar.days).contains(&index))
            };
            GridDay {
                blocks,
                more,
                bars: on().count(),
                bars_more: on().filter(|bar| bar.lane >= MOST_BARS).count(),
            }
        })
        .collect();
    Grid {
        lanes: bars.iter().map(|bar| bar.lane + 1).max().unwrap_or(0),
        bars,
        days,
    }
}

/// What is known of a day of a month: a few of its events, and how many it has.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DayCounts {
    /// Its first events, in the order they are to be shown in.
    pub rows: Vec<usize>,
    /// How many it has, with these.
    pub all: usize,
}

/// How much room a day of a month has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// So many lines under its number, "+3 more" among them. One is always there.
    Lines(usize),
    /// Marks in place of titles, [`MARKS`] at most: the window is narrow.
    Marks,
}

/// A day of a month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthCell {
    /// Which.
    pub day: Day,
    /// How many lines the bars of its week take over its own first one.
    pub under: usize,
    /// Its events with a time, each a line (or a mark).
    pub rows: Vec<usize>,
    /// How many events have no room: "+3 more".
    pub more: usize,
    /// How many events it has.
    pub all: usize,
}

/// A week of a month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthWeek {
    /// What lasts whole days and has room on all of them; places are days of this week.
    pub bars: Vec<Bar>,
    /// Its seven days.
    pub days: Vec<MonthCell>,
}

/// A month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthGrid {
    /// Its weeks.
    pub weeks: Vec<MonthWeek>,
}

/// Lays out a month whose days are `counts`, one after the other from `first`. The events of a day that are known have to be
/// as many as it has lines, or all there are.
#[must_use]
pub fn month(
    times: &[OccurrenceTime],
    counts: &[DayCounts],
    first: Day,
    wall: &Wall,
    room: Room,
) -> MonthGrid {
    let days: Vec<Day> = (0_i32..)
        .zip(counts)
        .map(|(ahead, _)| first.plus(ahead))
        .collect();
    MonthGrid {
        weeks: days
            .chunks(7)
            .zip(counts.chunks(7))
            .map(|(days, counts)| week(times, counts, days, wall, room))
            .collect(),
    }
}

fn week(
    times: &[OccurrenceTime],
    counts: &[DayCounts],
    days: &[Day],
    wall: &Wall,
    room: Room,
) -> MonthWeek {
    let mut bars = bars(times, days, wall);
    let is_on = |bar: &Bar, day: usize| (bar.first..bar.first + bar.days).contains(&day);
    let hourly: Vec<Vec<usize>> = counts
        .iter()
        .map(|day| {
            let rows = day.rows.iter().copied();
            rows.filter(|row| times.get(*row).is_some_and(|time| !is_bar(*time, wall)))
                .collect()
        })
        .collect();
    match room {
        Room::Marks => bars.retain(|bar| bar.lane < MARK_LANES),
        Room::Lines(lines) => {
            let lines = lines.max(1);
            // A day without room for everything needs its last line for "+3 more".
            let is_full = |index: usize| {
                let on = bars.iter().filter(|bar| is_on(bar, index));
                let under = on.map(|bar| bar.lane + 1).max().unwrap_or(0);
                let known = under + hourly.get(index).map_or(0, Vec::len);
                known > lines
                    || counts
                        .get(index)
                        .is_some_and(|day| day.all > day.rows.len())
            };
            let full: Vec<bool> = (0..days.len()).map(is_full).collect();
            // A bar is on all of its days or on none, so that nobody takes it for a shorter one.
            bars.retain(|bar| {
                let ends = bar.first + bar.days;
                bar.lane + 1 < lines
                    || (bar.lane + 1 == lines && !full[bar.first..ends].contains(&true))
            });
        }
    }
    let cells = days.iter().zip(counts).zip(hourly).enumerate();
    let days = cells
        .map(|(index, ((day, counts), mut rows))| {
            let on = || bars.iter().filter(|bar| is_on(bar, index));
            let under = on().map(|bar| bar.lane + 1).max().unwrap_or(0);
            let has_room = match room {
                Room::Marks => MARKS,
                Room::Lines(lines) => {
                    let lines = lines.max(1);
                    let is_all =
                        on().count() + rows.len() >= counts.all && under + rows.len() <= lines;
                    let kept = if is_all { lines } else { lines - 1 };
                    kept.saturating_sub(under)
                }
            };
            rows.truncate(has_room);
            MonthCell {
                day: *day,
                under,
                more: counts.all.saturating_sub(on().count() + rows.len()),
                rows,
                all: counts.all,
            }
        })
        .collect();
    MonthWeek { bars, days }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::days::tests::{ZONES, day, wall};
    use super::*;

    fn tuesday() -> Day {
        day(2026, 12, 15)
    }

    /// An event of 15 December 2026 in Berlin, in minutes since midnight.
    fn at(from: i32, until: i32) -> OccurrenceTime {
        let start = wall("Europe/Berlin").start_of(tuesday()).unix_millis();
        let moment = |minute: i32| Timestamp::from_unix_millis(start + i64::from(minute) * MINUTE);
        OccurrenceTime::Timed(moment(from), moment(until))
    }

    fn one_day(times: &[OccurrenceTime], most: u8) -> GridDay {
        grid(times, &[tuesday()], &wall("Europe/Berlin"), most)
            .days
            .remove(0)
    }

    fn places(day: &GridDay) -> Vec<(usize, u8, u8, u8)> {
        let blocks = day.blocks.iter();
        blocks
            .map(|one| (one.row, one.column, one.wide, one.columns))
            .collect()
    }

    #[test]
    fn events_at_the_same_time_stand_side_by_side() {
        let day = one_day(&[at(600, 660), at(630, 690), at(700, 760)], 3);
        assert_eq!(places(&day), [(0, 0, 1, 2), (1, 1, 1, 2), (2, 0, 1, 1)]);
        assert_eq!(day.more, []);
    }

    #[test]
    fn an_event_takes_the_columns_nobody_stands_in() {
        // Three at ten, and one that overlaps only the first at eleven.
        let day = one_day(&[at(600, 720), at(600, 630), at(600, 630), at(660, 720)], 3);
        assert_eq!(
            places(&day),
            [(0, 0, 1, 3), (1, 1, 1, 3), (2, 2, 1, 3), (3, 1, 2, 3)]
        );
    }

    #[test]
    fn what_finds_no_column_is_counted() {
        let times = [
            at(600, 660),
            at(600, 660),
            at(600, 660),
            at(610, 640),
            at(650, 700),
        ];
        let day = one_day(&times, 3);
        assert_eq!(day.blocks.len(), 3);
        let more = More {
            top: 610,
            bottom: 640,
            rows: vec![3],
        };
        let other = More {
            top: 650,
            bottom: 700,
            rows: vec![4],
        };
        assert_eq!(day.more, [more, other]);
        assert_eq!(one_day(&times, 1).more.len(), 1);
        assert_eq!(one_day(&times, 0), one_day(&times, 1));
        assert_eq!(one_day(&times, 200), day);
    }

    #[test]
    fn a_short_event_has_room_for_its_words_and_its_true_length() {
        let day = one_day(
            &[at(600, 610), at(615, 620), at(1_430, 1_440), at(700, 700)],
            3,
        );
        let first = day.blocks[0];
        assert_eq!(
            (first.from, first.until, first.top, first.bottom),
            (600, 610, 600, 630)
        );
        assert_eq!(day.blocks[1].column, 1);
        let moment = day.blocks[2];
        assert_eq!((moment.from, moment.until, moment.bottom), (700, 700, 730));
        let late = day.blocks[3];
        assert_eq!(
            (late.from, late.until, late.top, late.bottom),
            (1_430, 1_440, 1_410, 1_440)
        );
    }

    #[test]
    fn an_event_over_midnight_is_on_both_days() {
        let days = [tuesday(), tuesday().plus(1), tuesday().plus(2)];
        let grid = grid(
            &[at(1_380, 1_500), at(1_380, 1_440)],
            &days,
            &wall("Europe/Berlin"),
            3,
        );
        let of = |day: usize| -> Vec<_> {
            let blocks = grid.days[day].blocks.iter();
            blocks
                .map(|one| (one.row, one.from, one.until, one.from_earlier, one.goes_on))
                .collect()
        };
        assert_eq!(
            of(0),
            [
                (0, 1_380, 1_440, false, true),
                (1, 1_380, 1_440, false, false)
            ]
        );
        assert_eq!(of(1), [(0, 0, 60, true, false)]);
        assert_eq!(of(2), []);
    }

    #[test]
    fn a_moment_at_midnight_is_on_the_day_that_begins() {
        let days = [tuesday().plus(-1), tuesday(), tuesday().plus(1)];
        let midnight = [at(0, 0), at(1_440, 1_440)];
        let grid = grid(&midnight, &days, &wall("Europe/Berlin"), 3);
        let rows = grid.days.iter().map(|day| {
            let blocks = day.blocks.iter();
            blocks
                .map(|one| (one.row, one.from, one.bottom))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            rows.collect::<Vec<_>>(),
            [vec![], vec![(0, 0, 30)], vec![(1, 0, 30)]]
        );
    }

    #[test]
    fn whole_days_stand_over_the_hours_in_one_row_on_all_their_days() {
        let monday = tuesday().plus(-1);
        let days: Vec<Day> = (0..5).map(|ahead| monday.plus(ahead)).collect();
        let whole =
            |from: i32, until: i32| OccurrenceTime::AllDay(monday.plus(from), monday.plus(until));
        let times = [
            whole(2, 3),
            whole(-1, 3),
            whole(0, 1),
            whole(3, 9),
            at(0, 1_440),
            at(600, 2_040),
        ];
        let grid = grid(&times, &days, &wall("Europe/Berlin"), 3);
        let bars: Vec<_> = grid
            .bars
            .iter()
            .map(|bar| {
                (
                    bar.row,
                    bar.first,
                    bar.days,
                    bar.lane,
                    bar.from_earlier,
                    bar.goes_on,
                )
            })
            .collect();
        assert_eq!(
            bars,
            [
                (1, 0, 3, 0, true, false),
                (2, 0, 1, 1, false, false),
                (5, 1, 2, 1, false, false),
                (4, 1, 1, 2, false, false),
                (0, 2, 1, 2, false, false),
                (3, 3, 2, 0, false, true),
            ]
        );
        assert_eq!(grid.lanes, 3);
        assert_eq!(grid.days[1].blocks, []);
        assert_eq!((grid.days[1].bars, grid.days[1].bars_more), (3, 0));
        // An event that ends before it begins is there all the same.
        let odd = [whole(1, 0); 5];
        let grid = super::grid(&odd, &days, &wall("Europe/Berlin"), 3);
        assert_eq!(
            (grid.lanes, grid.days[1].bars_more, grid.days[0].bars),
            (5, 2, 0)
        );
    }

    #[test]
    fn the_day_the_clocks_change_has_its_events() {
        let berlin = wall("Europe/Berlin");
        let autumn = day(2027, 10, 31);
        let start = berlin.start_of(autumn).unix_millis();
        let moment = |minutes: i64| Timestamp::from_unix_millis(start + minutes * MINUTE);
        // 02:45 the first time to 02:15 the second: half an hour, 01:30 to 02:30 the second time: two hours.
        let times = [
            OccurrenceTime::Timed(moment(165), moment(195)),
            OccurrenceTime::Timed(moment(90), moment(210)),
            OccurrenceTime::Timed(moment(0), moment(25 * 60)),
        ];
        let grid = grid(&times, &[autumn], &berlin, 3);
        let parts: Vec<_> = grid.days[0]
            .blocks
            .iter()
            .map(|one| (one.row, one.from, one.until))
            .collect();
        assert_eq!(parts, [(1, 90, 150), (0, 165, 195)]);
        assert_eq!(grid.bars.len(), 1);
        // Until the hour that is left out, until a part of a minute after it, and over it.
        let start = berlin.start_of(day(2027, 3, 28)).unix_millis();
        let moment = |minutes: i64| start + minutes * MINUTE;
        let times = [
            (moment(60), moment(120)),
            (moment(60), moment(120) + 1),
            (moment(90), moment(150)),
        ]
        .map(|(from, until)| {
            let at = Timestamp::from_unix_millis;
            OccurrenceTime::Timed(at(from), at(until))
        });
        let shown = times.map(|time| {
            let grid = super::grid(&[time], &[day(2027, 3, 28)], &berlin, 3);
            let block = grid.days[0].blocks[0];
            (block.from, block.until, block.bottom)
        });
        assert_eq!(shown, [(60, 120, 120), (60, 181, 181), (90, 210, 210)]);
        // All of a day of 23 hours is a whole day.
        let spring = day(2027, 3, 28);
        let all = OccurrenceTime::Timed(berlin.start_of(spring), berlin.start_of(spring.plus(1)));
        assert_eq!(super::grid(&[all], &[spring], &berlin, 3).bars.len(), 1);
    }

    fn counts(days: &[(&[usize], usize)]) -> Vec<DayCounts> {
        days.iter()
            .map(|(rows, all)| DayCounts {
                rows: rows.to_vec(),
                all: *all,
            })
            .collect()
    }

    #[test]
    fn a_day_of_a_month_shows_what_it_has_room_for() {
        let whole = OccurrenceTime::AllDay(tuesday(), tuesday().plus(2));
        let times = [
            whole,
            at(600, 660),
            at(660, 720),
            at(720, 780),
            at(780, 840),
        ];
        let days = counts(&[(&[0, 1, 2, 3, 4], 5), (&[0], 1), (&[], 0)]);
        let shown = |room| {
            let month = month(&times, &days, tuesday(), &wall("Europe/Berlin"), room);
            let week = month.weeks[0].clone();
            let cells: Vec<_> = week
                .days
                .iter()
                .map(|day| (day.under, day.rows.clone(), day.more))
                .collect();
            (week.bars.len(), cells)
        };
        assert_eq!(
            shown(Room::Lines(5)),
            (
                1,
                vec![(1, vec![1, 2, 3, 4], 0), (1, vec![], 0), (0, vec![], 0)]
            )
        );
        assert_eq!(
            shown(Room::Lines(4)),
            (1, vec![(1, vec![1, 2], 2), (1, vec![], 0), (0, vec![], 0)])
        );
        assert_eq!(
            shown(Room::Lines(0)),
            (0, vec![(0, vec![], 5), (0, vec![], 1), (0, vec![], 0)])
        );
        assert_eq!(
            shown(Room::Marks),
            (
                1,
                vec![(1, vec![1, 2, 3, 4], 0), (1, vec![], 0), (0, vec![], 0)]
            )
        );
    }

    #[test]
    fn more_than_is_known_is_counted_too() {
        let times = [at(600, 660), at(660, 720)];
        let month = month(
            &times,
            &counts(&[(&[0, 1], 9)]),
            tuesday(),
            &wall("Europe/Berlin"),
            Room::Lines(2),
        );
        let cell = &month.weeks[0].days[0];
        assert_eq!(
            (cell.rows.as_slice(), cell.more, cell.all),
            (&[0][..], 8, 9)
        );
    }

    /// Events around some days, whole days and others.
    fn events() -> impl Strategy<Value = Vec<OccurrenceTime>> {
        let timed =
            (-2_000_i64..12_000, 0_i64..3_000).prop_map(|(from, lasts)| (false, from, lasts));
        let short = (0_i64..10_000, 0_i64..180).prop_map(|(from, lasts)| (false, from, lasts));
        let whole = (-3_i64..9, 0_i64..6).prop_map(|(from, lasts)| (true, from, lasts));
        proptest::collection::vec(prop_oneof![1 => timed, 3 => short, 1 => whole], 0..24).prop_map(
            |events| {
                let first = day(2027, 10, 28);
                let start = i64::from(first.epoch_days()) * i64::from(DAY_MINUTES);
                events
                    .into_iter()
                    .map(|(is_whole, from, lasts)| {
                        let moment =
                            |minute: i64| Timestamp::from_unix_millis((start + minute) * MINUTE);
                        let of = |ahead: i64| first.plus(i32::try_from(ahead).unwrap());
                        if is_whole {
                            OccurrenceTime::AllDay(of(from), of(from + lasts))
                        } else {
                            OccurrenceTime::Timed(moment(from), moment(from + lasts))
                        }
                    })
                    .collect()
            },
        )
    }

    proptest! {
        #[test]
        fn nothing_stands_over_anything_and_nothing_is_lost(
            times in events(),
            zone in proptest::sample::select(&ZONES[..]),
            most in 1_u8..=3,
        ) {
            let wall = wall(zone);
            let days: Vec<Day> = (0..7).map(|ahead| day(2027, 10, 28).plus(ahead)).collect();
            let grid = grid(&times, &days, &wall, most);
            for (index, shown) in grid.days.iter().enumerate() {
                for (at, one) in shown.blocks.iter().enumerate() {
                    prop_assert!(one.from <= one.until && one.until <= DAY_MINUTES);
                    prop_assert!(one.top <= one.from && one.until <= one.bottom);
                    prop_assert!(one.bottom <= DAY_MINUTES && one.bottom - one.top >= HALF_HOUR);
                    prop_assert!(one.wide >= 1 && one.column + one.wide <= one.columns);
                    prop_assert!(one.columns <= most);
                    for other in &shown.blocks[at + 1..] {
                        let beside = one.column + one.wide <= other.column
                            || other.column + other.wide <= one.column;
                        prop_assert!(!meet(one, other) || beside);
                        prop_assert!(!meet(one, other) || one.columns == other.columns);
                    }
                }
                let begins = wall.start_of(days[index]);
                let ends = wall.start_of(days[index].plus(1));
                for (row, time) in times.iter().enumerate() {
                    let is_here = match *time {
                        OccurrenceTime::AllDay(from, until) => {
                            from <= days[index] && days[index] < until.max(from.plus(1))
                        }
                        OccurrenceTime::Timed(start, end) => {
                            start < ends && (end > begins || start >= begins)
                        }
                    };
                    let blocks = shown.blocks.iter().filter(|one| one.row == row).count();
                    let more = shown.more.iter().flat_map(|more| &more.rows);
                    let hidden = more.filter(|one| **one == row).count();
                    let bars = grid.bars.iter().filter(|bar| {
                        bar.row == row && (bar.first..bar.first + bar.days).contains(&index)
                    });
                    prop_assert_eq!(blocks + hidden + bars.count(), usize::from(is_here));
                }
            }
            for (at, one) in grid.bars.iter().enumerate() {
                for other in &grid.bars[at + 1..] {
                    let apart = one.first + one.days <= other.first
                        || other.first + other.days <= one.first;
                    prop_assert!(one.lane != other.lane || apart);
                }
            }
        }

        #[test]
        fn a_month_counts_every_event(times in events(), lines in 0_usize..8, narrow in any::<bool>()) {
            let berlin = wall("Europe/Berlin");
            let first = day(2027, 10, 25);
            // As the store does it: whole days first, then as they begin; so many of each day as there are lines.
            let mut order: Vec<usize> = (0..times.len()).collect();
            order.sort_by_key(|row| match times[*row] {
                OccurrenceTime::AllDay(from, until) => {
                    (0, i64::from(from.epoch_days()), -i64::from(until.epoch_days()))
                }
                OccurrenceTime::Timed(start, end) => (1, start.unix_millis(), -end.unix_millis()),
            });
            let of = |time: OccurrenceTime| days_of(time, &berlin);
            let counts: Vec<DayCounts> = (0..14)
                .map(|ahead| {
                    let day = first.plus(ahead);
                    let mut rows: Vec<usize> = order
                        .iter()
                        .copied()
                        .filter(|row| {
                            let (from, to) = of(times[*row]);
                            (from..=to).contains(&day)
                        })
                        .collect();
                    let all = rows.len();
                    rows.truncate(if narrow { 8 } else { lines.max(1) });
                    DayCounts { rows, all }
                })
                .collect();
            // Only what one of the days has is known.
            let known: Vec<usize> = counts.iter().flat_map(|day| day.rows.clone()).collect();
            let times: Vec<OccurrenceTime> = times
                .iter()
                .enumerate()
                .map(|(row, time)| if known.contains(&row) {
                    *time
                } else {
                    OccurrenceTime::AllDay(day(2000, 1, 1), day(2000, 1, 2))
                })
                .collect();
            let room = if narrow { Room::Marks } else { Room::Lines(lines) };
            let month = month(&times, &counts, first, &berlin, room);
            prop_assert_eq!(month.weeks.len(), 2);
            for week in &month.weeks {
                for (index, cell) in week.days.iter().enumerate() {
                    let on: Vec<&Bar> = week
                        .bars
                        .iter()
                        .filter(|bar| (bar.first..bar.first + bar.days).contains(&index))
                        .collect();
                    prop_assert_eq!(on.len() + cell.rows.len() + cell.more, cell.all);
                    if !narrow {
                        let used = cell.under + cell.rows.len() + usize::from(cell.more > 0);
                        prop_assert!(used <= lines.max(1), "{} of {}", used, lines);
                    }
                    for bar in on {
                        prop_assert!(bar.lane < cell.under);
                    }
                }
            }
        }
    }
}
