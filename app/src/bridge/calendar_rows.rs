//! The pieces the calendar's views draw (ARCHITECTURE §9.14): what the core laid out in days, columns and lanes as one flat list.
//!
//! A row is one piece on the screen; an event of three days in two weeks of a month is two. A piece is known by its event and where it
//! belongs, so that a change touches only the pieces it is about and the views make nothing anew for the rest.

use my_mail_core::calendar::{
    Bar, Block, Cursor, DayList, Grid, GridDay, HALF_HOUR, Key, MOST_BARS, MonthCell, MonthGrid,
    On, Row, ShownDay, ShownView, ViewBody,
};
use my_mail_core::{Day, EventPhase, OccurrenceTime};

use super::agenda_text;
use super::calendar_text::{self as words, Words};
use super::when::Calendar;

/// The days of a week in a month.
const WEEK: usize = 7;

/// Which piece it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum PieceKey {
    /// An event from a day on, over the hours or across a week.
    Bar(Key, usize),
    /// An event among the hours of a day, or a line of it.
    Timed(Key, usize),
    /// Those of a day without room, by their place.
    More(usize, usize),
    /// Those over the hours of a day without room.
    MoreBars(usize),
    /// What is dragged, where it would go; or a new event.
    Floating,
}

/// One piece, as the model shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per role")]
pub(crate) struct Piece {
    pub(crate) key: PieceKey,
    pub(crate) kind: &'static str,
    /// The same for all pieces of an event, and only of it.
    pub(crate) event: String,
    pub(crate) week: usize,
    pub(crate) day: usize,
    pub(crate) days: usize,
    pub(crate) lane: usize,
    pub(crate) top: u16,
    pub(crate) bottom: u16,
    pub(crate) from: u16,
    pub(crate) until: u16,
    pub(crate) column: usize,
    pub(crate) wide: u8,
    pub(crate) columns: u8,
    pub(crate) crowded: bool,
    pub(crate) from_earlier: bool,
    pub(crate) goes_on: bool,
    pub(crate) title: String,
    pub(crate) time: String,
    pub(crate) range: String,
    pub(crate) place: String,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) meaning: &'static str,
    pub(crate) over: bool,
    pub(crate) signs: String,
    pub(crate) current: bool,
    pub(crate) more: String,
    pub(crate) spoken: String,
    /// `lifted` for the old place of what is dragged, `new` for where it would go.
    pub(crate) held: &'static str,
    /// What a drag does: `move`, or nothing.
    pub(crate) movable: &'static str,
}

impl Piece {
    /// A piece without an event.
    fn empty(key: PieceKey, kind: &'static str, day: usize) -> Self {
        Self {
            key,
            kind,
            event: String::new(),
            week: 0,
            day,
            days: 1,
            lane: 0,
            top: 0,
            bottom: 0,
            from: 0,
            until: 0,
            column: 0,
            wide: 1,
            columns: 1,
            crowded: false,
            from_earlier: false,
            goes_on: false,
            title: String::new(),
            time: String::new(),
            range: String::new(),
            place: String::new(),
            shape: "",
            colour: "",
            meaning: "",
            over: false,
            signs: String::new(),
            current: false,
            more: String::new(),
            spoken: String::new(),
            held: "",
            movable: "",
        }
    }

    /// What is said of an event wherever it stands.
    pub(crate) fn of(
        key: PieceKey,
        kind: &'static str,
        day: usize,
        row: &Row,
        rows: &[Row],
        words: &Words<'_>,
    ) -> Self {
        let (time, range) = words.times(row.time);
        Self {
            event: format!("{:?}", row.key),
            title: agenda_text::title(&row.title, row.is_private),
            time,
            range,
            place: words::place(row),
            shape: words::shape(row.look.shape),
            colour: row.look.colour(),
            meaning: words::meaning(row.meaning),
            over: row.phase == EventPhase::Past,
            signs: words::signs(row),
            spoken: words.spoken(row, rows),
            ..Self::empty(key, kind, day)
        }
    }

    /// Whether the event of `row` is on it.
    pub(super) fn shows(&self, row: &Key) -> bool {
        matches!(&self.key, PieceKey::Bar(key, _) | PieceKey::Timed(key, _) if key == row)
    }

    /// Whether it stands on the `day`th day shown.
    fn is_on(&self, day: usize) -> bool {
        let first = self.week * WEEK + self.day;
        (first..first + self.days).contains(&day)
    }
}

/// Where an event would stand that isn't laid out by the core: the one that is dragged, or a new one. It lies over the others, as wide as
/// its day. Nothing on a day that isn't shown.
pub(crate) fn floating(
    row: &Row,
    view: &ShownView,
    words: &Words<'_>,
    lane: usize,
) -> Option<Piece> {
    let place = |day: Day| view.days.iter().position(|shown| shown.day == day);
    let is_month = matches!(view.body, ViewBody::Month(_));
    let in_week = |on: usize| {
        if is_month {
            (on / WEEK, on % WEEK)
        } else {
            (0, on)
        }
    };
    let piece = match row.time {
        OccurrenceTime::AllDay(first, until) => {
            let shown = view.days.iter().enumerate();
            let on: Vec<usize> = shown
                .filter(|(_, day)| day.day >= first && day.day < until.max(first.plus(1)))
                .map(|(index, _)| index)
                .collect();
            let (from, to) = (*on.first()?, *on.last()?);
            let (week, day) = in_week(from);
            let days = if is_month {
                (to - from + 1).min(WEEK - day)
            } else {
                to - from + 1
            };
            Piece {
                week,
                days,
                lane,
                from_earlier: view.days.get(from).is_some_and(|day| day.day != first),
                goes_on: from + days <= to,
                ..Piece::of(PieceKey::Floating, "bar", day, row, &view.rows, words)
            }
        }
        OccurrenceTime::Timed(start, end) => {
            let (from, to) = (words.wall.at(start), words.wall.at(end));
            let (week, day) = in_week(place(from.day)?);
            let until = if to.day > from.day { 1_440 } else { to.minute };
            Piece {
                week,
                lane: if is_month { lane } else { 0 },
                top: from.minute.min(1_440 - HALF_HOUR),
                bottom: until.max(from.minute + HALF_HOUR).min(1_440),
                from: from.minute,
                until,
                goes_on: to.day > from.day && to.minute > 0,
                ..Piece::of(
                    PieceKey::Floating,
                    if is_month { "line" } else { "block" },
                    day,
                    row,
                    &view.rows,
                    words,
                )
            }
        }
    };
    Some(piece)
}

/// The pieces of a view, without a choice. A narrow month has marks, and this many have room before a "+2" of one digit. The agenda
/// has a list of its own.
pub(crate) fn pieces(view: &ShownView, words: &Words<'_>, marks: Option<usize>) -> Vec<Piece> {
    match &view.body {
        ViewBody::Hours(grid) => hours(view, grid, words),
        ViewBody::Month(grid) => month(view, grid, words, marks),
        ViewBody::Agenda(_) => Vec::new(),
    }
}

/// How many rows stand over the hours, "2 more" among them.
pub(crate) fn lanes(body: &ViewBody) -> usize {
    let ViewBody::Hours(grid) = body else {
        return 0;
    };
    let has_more = grid.days.iter().any(|day| day.bars_more > 0);
    grid.lanes.min(MOST_BARS) + usize::from(has_more)
}

fn hours(view: &ShownView, grid: &Grid, words: &Words<'_>) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for bar in grid.bars.iter().filter(|bar| bar.lane < MOST_BARS) {
        if let Some(row) = view.rows.get(bar.row) {
            pieces.push(over(bar, row, &view.rows, words));
        }
    }
    for (index, (day, shown)) in grid.days.iter().zip(&view.days).enumerate() {
        if day.bars_more > 0 {
            pieces.push(Piece {
                lane: MOST_BARS,
                more: format!("{} more", day.bars_more),
                spoken: format!(
                    "{} more all day. {}.",
                    day.bars_more,
                    words.calendar.long_date(shown.day)
                ),
                ..Piece::empty(PieceKey::MoreBars(index), "more-bars", index)
            });
        }
        let is_crowded = crowds(day);
        for block in &day.blocks {
            let Some(row) = view.rows.get(block.row) else {
                continue;
            };
            let key = PieceKey::Timed(row.key.clone(), index);
            pieces.push(Piece {
                top: block.top,
                bottom: block.bottom,
                from: block.from,
                until: block.until,
                column: usize::from(block.column),
                wide: block.wide,
                columns: block.columns,
                crowded: is_crowded(block),
                from_earlier: block.from_earlier,
                goes_on: block.goes_on,
                ..Piece::of(key, "block", index, row, &view.rows, words)
            });
        }
        for (place, more) in day.more.iter().enumerate() {
            let count = more.rows.len();
            pieces.push(Piece {
                top: more.top,
                bottom: more.bottom,
                from: more.top,
                until: more.bottom,
                more: format!("+{count}"),
                spoken: format!(
                    "{count} more at {}. {}.",
                    words.clock(more.top),
                    words.calendar.long_date(shown.day)
                ),
                ..Piece::empty(PieceKey::More(index, place), "more", index)
            });
        }
    }
    pieces
}

fn over(bar: &Bar, row: &Row, rows: &[Row], words: &Words<'_>) -> Piece {
    Piece {
        days: bar.days,
        lane: bar.lane,
        from_earlier: bar.from_earlier,
        goes_on: bar.goes_on,
        ..Piece::of(
            PieceKey::Bar(row.key.clone(), bar.first),
            "bar",
            bar.first,
            row,
            rows,
            words,
        )
    }
}

/// Says of a block of `day` whether a "+2" stands beside it, or beside one it hangs together with by overlapping: they share what
/// is left of the day's width then.
fn crowds(day: &GridDay) -> impl Fn(&Block) -> bool + use<> {
    let mut spans: Vec<(u16, u16, bool)> = day
        .blocks
        .iter()
        .map(|block| (block.top, block.bottom, false))
        .chain(day.more.iter().map(|more| (more.top, more.bottom, true)))
        .collect();
    spans.sort_unstable();
    let mut groups: Vec<(u16, u16, bool)> = Vec::new();
    for (top, bottom, is_more) in spans {
        match groups.last_mut() {
            Some(last) if top < last.1 => {
                last.1 = last.1.max(bottom);
                last.2 |= is_more;
            }
            _ => groups.push((top, bottom, is_more)),
        }
    }
    move |block| {
        groups
            .iter()
            .any(|(top, bottom, has_more)| *has_more && (*top..*bottom).contains(&block.top))
    }
}

/// What a day of a month shows, and how many it leaves to "+2". The marks of a narrow one make room for that: `marks` before a number
/// of one digit, one less for each further digit.
fn with_room(cell: &MonthCell, marks: Option<usize>) -> (&[usize], usize) {
    let rows = cell.rows.as_slice();
    let Some(marks) = marks.filter(|_| cell.more > 0) else {
        return (rows, cell.more);
    };
    let kept = |more: usize| {
        let digits = more.checked_ilog10().unwrap_or(0) as usize;
        rows.len().min(marks.saturating_sub(digits))
    };
    // Leaving one out can make the number longer by a digit.
    let left = kept(cell.more + rows.len() - kept(cell.more));
    (&rows[..left], cell.more + rows.len() - left)
}

fn month(
    view: &ShownView,
    grid: &MonthGrid,
    words: &Words<'_>,
    marks: Option<usize>,
) -> Vec<Piece> {
    let narrow = marks.is_some();
    let mut pieces = Vec::new();
    for (index, week) in grid.weeks.iter().enumerate() {
        for bar in &week.bars {
            if let Some(row) = view.rows.get(bar.row) {
                let first = index * WEEK + bar.first;
                pieces.push(Piece {
                    key: PieceKey::Bar(row.key.clone(), first),
                    kind: if narrow { "mark-bar" } else { "bar" },
                    week: index,
                    ..over(bar, row, &view.rows, words)
                });
            }
        }
        for (day, cell) in week.days.iter().enumerate() {
            let on = index * WEEK + day;
            let (rows, more) = with_room(cell, marks);
            for (place, row) in rows.iter().enumerate() {
                let Some(row) = view.rows.get(*row) else {
                    continue;
                };
                let key = PieceKey::Timed(row.key.clone(), on);
                pieces.push(Piece {
                    week: index,
                    // Marks stand beside each other under the bars, lines below each other.
                    lane: cell.under + if narrow { 0 } else { place },
                    column: place,
                    ..Piece::of(
                        key,
                        if narrow { "mark" } else { "line" },
                        day,
                        row,
                        &view.rows,
                        words,
                    )
                });
            }
            if more > 0 {
                let count = more;
                pieces.push(Piece {
                    week: index,
                    lane: cell.under + if narrow { 0 } else { rows.len() },
                    column: rows.len(),
                    more: if narrow {
                        format!("+{count}")
                    } else {
                        format!("+{count} more")
                    },
                    spoken: format!("{count} more. {}.", words.calendar.long_date(cell.day)),
                    ..Piece::empty(PieceKey::More(on, 0), "more", day)
                });
            }
        }
    }
    pieces
}

/// Marks what `cursor` is on: every piece of an event, or the one that stands for those without room. Gives the piece the keys are
/// at; `None` when they are on free time or a day.
pub(crate) fn choose(pieces: &mut [Piece], cursor: Option<Cursor>, rows: &[Row]) -> Option<usize> {
    let cursor = cursor?;
    let mut at = None;
    for (index, piece) in pieces.iter_mut().enumerate() {
        piece.current = match cursor.on {
            On::Free { .. } | On::Day => false,
            On::Event(row) => rows.get(row).is_some_and(|row| piece.shows(&row.key)),
            On::More(place) => piece.key == PieceKey::More(cursor.day, place),
            On::MoreBars => piece.key == PieceKey::MoreBars(cursor.day),
        };
        // An event in two weeks: the one of the day the keys are on.
        if piece.current && (at.is_none() || piece.is_on(cursor.day)) {
            at = Some(index);
        }
    }
    at
}

/// A day of the list of one day, "+3 more".
pub(crate) fn day_list(list: &DayList, words: &Words<'_>) -> Vec<Piece> {
    let rows = &list.rows;
    let all_day = list.list.all_day.iter().map(|row| (row, "bar"));
    let timed = list.list.timed.iter().map(|row| (row, "line"));
    all_day
        .chain(timed)
        .filter_map(|(row, kind)| {
            let row = rows.get(*row)?;
            let key = match kind {
                "bar" => PieceKey::Bar(row.key.clone(), 0),
                _ => PieceKey::Timed(row.key.clone(), 0),
            };
            Some(Piece::of(key, kind, 0, row, rows, words))
        })
        .collect()
}

/// A day as the views need it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per value")]
pub(crate) struct DayFace {
    pub(crate) key: String,
    pub(crate) number: String,
    pub(crate) label: String,
    pub(crate) weekday: &'static str,
    pub(crate) today: bool,
    pub(crate) work: bool,
    pub(crate) outside: bool,
    pub(crate) spoken: String,
    pub(crate) clock: Option<(u16, u16, &'static str)>,
}

pub(crate) fn day(shown: &ShownDay, is_month: bool, words: &Words<'_>) -> DayFace {
    let (year, month, date) = shown.day.date();
    // "1 Jan" where a month begins, and "30 Nov" where the one before ends in this one's first week.
    let is_last = shown.day.plus(1).date().2 == 1;
    let is_edge = is_month && (date == 1 || (is_last && !shown.is_of_month));
    DayFace {
        key: format!("{year:04}-{month:02}-{date:02}"),
        number: date.to_string(),
        label: if is_edge {
            words.calendar.month_and_day(shown.day)
        } else {
            date.to_string()
        },
        weekday: Calendar::weekday_short(shown.day),
        today: shown.is_today,
        work: shown.is_work_day,
        outside: is_month && !shown.is_of_month,
        spoken: words.day(shown),
        clock: words.wall.change_on(shown.day).map(words::change),
    }
}

#[cfg(test)]
#[path = "calendar_rows_tests.rs"]
pub(in crate::bridge) mod tests;
