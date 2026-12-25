//! What is chosen in the open view, for the pointer and the keys, and where it is when the view changes under it.
//!
//! An event stays chosen by what it is and not by its place, as others come and go before it. When it is gone, the free time where it
//! was is chosen.

use my_mail_model::Day;

use super::days::{DAY_MINUTES, Direction, Stretch, View, WorkHours};
use super::keys::{
    Cursor, Hours, On, Press, Went, found, landed, pressed, pressed_in_month, stretched,
};
use super::layout::{Grid, HALF_HOUR, MonthGrid};
use super::view::{Key, Pointed, Row, ShownView, ViewBody};
use crate::times::plus_months;

/// The days of a week in a month.
const WEEK: usize = 7;

/// What is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Chosen {
    cursor: Cursor,
    /// The day the cursor is on. Other days may stand at its place in another view.
    day: Day,
    /// Which event, when it is one.
    key: Option<Key>,
    /// It has just come to this day, and takes what is there at its time.
    lands: bool,
}

/// What a key did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Gone {
    /// Something of the view is chosen now, or what was before.
    To(Chosen),
    /// The view has to go on in this direction, or to this day. The keys are on [`Landing`] then.
    Beyond(Landing),
}

/// Where the keys are once the view has gone on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Landing {
    /// On the last day of what comes before, or the first of what comes after.
    Beside(Direction),
    /// On this day of a month.
    On(Day),
}

impl Chosen {
    /// The free time at `minute` of a day, or what takes it.
    pub(super) const fn landing(day: Day, minute: u16) -> Self {
        Self {
            cursor: Cursor {
                day: 0,
                minute,
                on: On::Day,
            },
            day,
            key: None,
            lands: true,
        }
    }

    pub(super) const fn minute(&self) -> u16 {
        self.cursor.minute
    }

    pub(super) const fn day(&self) -> Day {
        self.day
    }

    pub(super) const fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// The same, on another day.
    pub(super) const fn on_day(&self, day: Day) -> Self {
        Self::landing(day, self.cursor.minute)
    }

    /// The view shows what comes before or after: the same place in it.
    pub(super) fn beside(&self, stretch: &Stretch) -> Self {
        let place = self.cursor.day.min(stretch.days.len().saturating_sub(1));
        let day = stretch.days.get(place).copied();
        self.on_day(day.unwrap_or(stretch.anchor))
    }

    /// What `cursor` is on in `view`.
    fn at(view: &ShownView, cursor: Cursor) -> Option<Self> {
        let key = match cursor.on {
            On::Event(row) => Some(view.rows.get(row)?.key.clone()),
            On::Free { .. } | On::Day | On::More(_) | On::MoreBars => None,
        };
        Some(Self {
            cursor,
            day: view.days.get(cursor.day)?.day,
            key,
            lands: false,
        })
    }

    /// The same in `view`, which has other events or shows other days. `None` in a list, which has a choice of its own.
    pub(super) fn settled(&self, view: &ShownView) -> Option<Self> {
        if view.days.is_empty() {
            return None;
        }
        let day = view.days.iter().position(|shown| shown.day == self.day);
        // A work week has no Saturday.
        let day = day.unwrap_or_else(|| {
            let before = view.days.iter().filter(|shown| shown.day < self.day);
            before.count().saturating_sub(1)
        });
        let row = self.key.as_ref().and_then(|key| place_of(key, &view.rows));
        let cursor = match &view.body {
            ViewBody::Hours(grid) => self.among_hours(grid, day, row),
            ViewBody::Month(month) => self.in_month(month, day, row),
            ViewBody::Agenda(_) => return None,
        };
        Self::at(view, cursor)
    }

    fn among_hours(&self, grid: &Grid, day: usize, row: Option<usize>) -> Cursor {
        let there = || landed(grid, day, self.cursor.minute);
        if self.lands {
            return there();
        }
        let same = Cursor { day, ..self.cursor };
        match self.cursor.on {
            On::Event(_) => {
                let Some(row) = row else {
                    return there();
                };
                let same = Cursor {
                    on: On::Event(row),
                    ..same
                };
                if stands_on(grid, day, row) {
                    // Moved to another time of its day, the keys go with it.
                    let blocks = grid.days.get(day).map(|day| &day.blocks);
                    let block = blocks.and_then(|blocks| blocks.iter().find(|one| one.row == row));
                    return match block {
                        Some(block) if !(block.top..block.bottom).contains(&same.minute) => {
                            Cursor {
                                minute: block.top,
                                ..same
                            }
                        }
                        _ => same,
                    };
                }
                // Moved to another day, or without room now.
                found(grid, row).unwrap_or_else(there)
            }
            On::Free { .. } => same,
            On::More(place) => {
                let more = grid.days.get(day).map_or(0, |day| day.more.len());
                if place < more { same } else { there() }
            }
            On::MoreBars => {
                let more = grid.days.get(day).map_or(0, |day| day.bars_more);
                if more > 0 { same } else { there() }
            }
            On::Day => there(),
        }
    }

    fn in_month(&self, month: &MonthGrid, day: usize, row: Option<usize>) -> Cursor {
        let minute = self.cursor.minute;
        let whole = Cursor {
            day,
            minute,
            on: On::Day,
        };
        if self.lands {
            return whole;
        }
        match self.cursor.on {
            On::Event(_) => {
                let days = std::iter::once(day).chain(0..month.weeks.len() * WEEK);
                let there = row.and_then(|row| {
                    let mut days = days.filter(|day| is_named(month, *day, row));
                    Some((days.next()?, row))
                });
                there.map_or(whole, |(day, row)| Cursor {
                    day,
                    minute,
                    on: On::Event(row),
                })
            }
            On::More(_) | On::MoreBars => {
                let cell = month.weeks.get(day / WEEK).map(|week| &week.days);
                let cell = cell.and_then(|days| days.get(day % WEEK));
                match cell {
                    Some(cell) if cell.more > 0 => Cursor {
                        on: On::More(0),
                        ..whole
                    },
                    _ => whole,
                }
            }
            On::Free { .. } | On::Day => whole,
        }
    }

    /// What `press` does in `view`, where `self` is chosen. `screen` is how many minutes are on the screen.
    pub(super) fn pressed(
        &self,
        view: &ShownView,
        press: Press,
        work: WorkHours,
        screen: u16,
    ) -> Gone {
        let hours = Hours {
            from: work.from,
            until: work.until,
            screen,
        };
        let went = match &view.body {
            ViewBody::Hours(grid) => pressed(grid, self.cursor, press, hours),
            ViewBody::Month(month) => pressed_in_month(month, self.cursor, press),
            ViewBody::Agenda(_) => return Gone::To(self.clone()),
        };
        match went {
            Went::To(cursor) => Gone::To(Self::at(view, cursor).unwrap_or_else(|| self.clone())),
            Went::Beyond(direction) if view.view == View::Month => {
                let sign = match direction {
                    Direction::Earlier => -1,
                    Direction::Later => 1,
                };
                Gone::Beyond(Landing::On(match press {
                    Press::Up | Press::Down => self.day.plus(sign * 7),
                    Press::PageUp | Press::PageDown => plus_months(self.day, sign),
                    _ => self.day.plus(sign),
                }))
            }
            Went::Beyond(direction) => Gone::Beyond(Landing::Beside(direction)),
        }
    }

    /// Free time made half an hour longer or shorter.
    pub(super) fn stretched(&self, longer: bool) -> Self {
        Self {
            cursor: stretched(self.cursor, longer),
            ..self.clone()
        }
    }

    /// What the pointer chose; `None` for something that went meanwhile.
    pub(super) fn pointed(view: &ShownView, pointed: &Pointed, minute: u16) -> Option<Self> {
        let place = |day: Day| view.days.iter().position(|shown| shown.day == day);
        let cursor = match pointed {
            Pointed::Event { key, day } => Cursor {
                day: place(*day)?,
                minute: match &view.body {
                    ViewBody::Hours(grid) => {
                        let row = place_of(key, &view.rows)?;
                        let mut blocks = grid.days.get(place(*day)?)?.blocks.iter();
                        blocks
                            .find(|one| one.row == row)
                            .map_or(minute, |one| one.top)
                    }
                    ViewBody::Month(_) | ViewBody::Agenda(_) => minute,
                },
                on: On::Event(place_of(key, &view.rows)?),
            },
            Pointed::Free { day, from, until } => {
                let (from, until) = half_hours(*from, *until);
                Cursor {
                    day: place(*day)?,
                    minute: from,
                    on: On::Free { from, until },
                }
            }
            Pointed::Day(day) => Cursor {
                day: place(*day)?,
                minute,
                on: On::Day,
            },
            Pointed::More { day, place: which } => Cursor {
                day: place(*day)?,
                minute: match &view.body {
                    ViewBody::Hours(grid) => grid.days.get(place(*day)?)?.more.get(*which)?.top,
                    ViewBody::Month(_) | ViewBody::Agenda(_) => minute,
                },
                on: On::More(*which),
            },
            Pointed::MoreBars(day) => Cursor {
                day: place(*day)?,
                minute,
                on: On::MoreBars,
            },
        };
        Self::at(view, cursor)
    }
}

/// The whole half hours from where the pointer was pressed to where it is, in either direction; at least one.
#[must_use]
pub fn half_hours(pressed: u16, now: u16) -> (u16, u16) {
    let last = DAY_MINUTES - 1;
    let (low, high) = (
        pressed.min(now).min(last),
        pressed.max(now).min(DAY_MINUTES),
    );
    let from = low / HALF_HOUR * HALF_HOUR;
    let until = high.div_ceil(HALF_HOUR) * HALF_HOUR;
    (from, until.max(from + HALF_HOUR))
}

/// The place of an event in the rows.
fn place_of(key: &Key, rows: &[Row]) -> Option<usize> {
    rows.iter().position(|row| row.key == *key)
}

/// Whether an event is drawn on a day.
fn stands_on(grid: &Grid, day: usize, row: usize) -> bool {
    let mut bars = grid.bars.iter();
    let is_bar = bars.any(|bar| {
        bar.row == row
            && bar.lane < super::layout::MOST_BARS
            && (bar.first..bar.first + bar.days).contains(&day)
    });
    let blocks = grid.days.get(day).map(|day| &day.blocks);
    is_bar || blocks.is_some_and(|blocks| blocks.iter().any(|one| one.row == row))
}

/// Whether an event is named on a day of a month.
fn is_named(month: &MonthGrid, day: usize, row: usize) -> bool {
    let Some(week) = month.weeks.get(day / WEEK) else {
        return false;
    };
    let on = day % WEEK;
    let mut bars = week.bars.iter();
    bars.any(|bar| bar.row == row && (bar.first..bar.first + bar.days).contains(&on))
        || week
            .days
            .get(on)
            .is_some_and(|cell| cell.rows.contains(&row))
}
