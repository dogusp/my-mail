//! What `SmallMonth` shows (DESIGN §3.27, ARCHITECTURE §9.14): the month in the calendar's left pane. Plain Rust, tested without Qt.
//!
//! It goes along with the view: when other days come on screen, their month comes too. In between one can look through other months
//! without the view moving.

use my_mail_core::Day;
use my_mail_core::calendar::{Preferences, ShownView, Stretch, Title, View, WorkWeek, week_number};
use my_mail_core::times::plus_months;

use super::when::Calendar;

/// A day of the month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) number: String,
    pub(crate) today: bool,
    /// It is of the month before or after.
    pub(crate) outside: bool,
    /// The view has it on screen.
    pub(crate) shown: bool,
    /// "Tuesday 15 December, today, week 51".
    pub(crate) spoken: String,
}

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    /// "December 2026".
    pub(crate) title: String,
    /// The first letters of the days, in the order of the week.
    pub(crate) weekdays: Vec<String>,
    /// The numbers of the weeks; none where they are not shown.
    pub(crate) weeks: Vec<String>,
    pub(crate) cells: Vec<Cell>,
    /// The cell the keys are on.
    pub(crate) cursor: i32,
}

impl Face {
    /// What the day says that the keys are on.
    pub(crate) fn at_cursor(&self) -> Option<&str> {
        let cell = self.cells.get(usize::try_from(self.cursor).ok()?)?;
        Some(&cell.spoken)
    }
}

/// Where one is. The day can be of the month before or after, as some of those stand in it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct At {
    /// The first of the month.
    month: Day,
    /// The day the keys are on.
    cursor: Day,
}

/// The small month.
#[derive(Debug)]
pub(crate) struct MonthLogic {
    at: Option<At>,
    /// How the user's week is, as the views have it.
    week: WorkWeek,
    week_numbers: bool,
    /// The days the view has on screen, and the number of the request they answered.
    shown: Vec<Day>,
    request: u64,
}

impl Default for MonthLogic {
    fn default() -> Self {
        Self {
            at: None,
            week: WorkWeek::default(),
            week_numbers: true,
            shown: Vec::new(),
            request: 0,
        }
    }
}

fn first_of(day: Day) -> Day {
    let (.., date) = day.date();
    day.plus(1 - i32::from(date))
}

/// The weeks that show a month, as the month view has them.
fn days_of(month: Day, week: WorkWeek) -> Vec<Day> {
    Stretch::new(View::Month, month, 7, &week).days
}

impl MonthLogic {
    /// Without a view so far it is the month of today.
    fn at(&self, calendar: &Calendar) -> Option<At> {
        self.at.or_else(|| {
            let today = calendar.today()?;
            Some(At {
                month: first_of(today),
                cursor: today,
            })
        })
    }

    /// What counts for the user's week. The core tells it as long as the calendar is on screen.
    pub(crate) fn follow(&mut self, preferences: &Preferences) {
        self.week.starts = preferences.week_starts;
        self.week.works = preferences.works;
        self.week_numbers = preferences.week_numbers;
    }

    /// The view shows something. The same days once more, because an event changed, leave the month where the user turned it to.
    pub(crate) fn told(&mut self, view: &ShownView, calendar: &Calendar) {
        if view.request < self.request {
            return;
        }
        let days: Vec<Day> = view.days.iter().map(|day| day.day).collect();
        let is_other = view.request > self.request || days != self.shown;
        self.request = view.request;
        self.shown = days;
        if is_other && let Some(at) = self.at(calendar) {
            self.at = self.beside(view, at, calendar).or(self.at);
        }
    }

    /// Where the month goes with these days: it stays as long as one of them is of it.
    fn beside(&self, view: &ShownView, at: At, calendar: &Calendar) -> Option<At> {
        let first = *self.shown.first()?;
        let month = match view.title {
            Title::Month(day) => first_of(day),
            _ if self.shown.iter().any(|day| first_of(*day) == at.month) => at.month,
            _ => first_of(first),
        };
        let is_near = |day: &Day| {
            self.shown.contains(day)
                && (first_of(*day) == month || !matches!(view.title, Title::Month(_)))
        };
        let chosen = view.chosen.and_then(|chosen| self.shown.get(chosen.day));
        let cursor = Some(at.cursor)
            .into_iter()
            .chain(chosen.copied())
            .chain(calendar.today())
            .find(is_near)
            .unwrap_or(first.max(month));
        // The days of a view can go on beyond the weeks of the month.
        let is_here = days_of(month, self.week).contains(&cursor);
        Some(At {
            month: if is_here { month } else { first_of(cursor) },
            cursor,
        })
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let Some(at) = self.at(calendar) else {
            return Face::default();
        };
        let days = days_of(at.month, self.week);
        let number = |day: Day| week_number(day, self.week.starts);
        let today = calendar.today();
        let (year, month, _) = at.month.date();
        let cell = |day: &Day| Cell {
            number: day.date().2.to_string(),
            today: Some(*day) == today,
            outside: first_of(*day) != at.month,
            shown: self.shown.contains(day),
            spoken: format!(
                "{}{}{}",
                calendar.long_date(*day),
                if Some(*day) == today { ", today" } else { "" },
                if self.week_numbers {
                    format!(", week {}", number(*day))
                } else {
                    String::new()
                }
            ),
        };
        let letter = |day: &Day| Calendar::weekday(*day).chars().take(1).collect();
        Face {
            title: format!("{} {year}", Calendar::month(month)),
            weekdays: days.iter().take(7).map(letter).collect(),
            weeks: days
                .iter()
                .step_by(7)
                .filter(|_| self.week_numbers)
                .map(|day| number(*day).to_string())
                .collect(),
            cursor: days
                .iter()
                .position(|day| *day == at.cursor)
                .and_then(|at| i32::try_from(at).ok())
                .unwrap_or(0),
            cells: days.iter().map(cell).collect(),
        }
    }

    /// A month on or back, on the same date.
    pub(crate) fn go_month(&mut self, step: i32, calendar: &Calendar) {
        if let Some(at) = self.at(calendar) {
            let from = if first_of(at.cursor) == at.month {
                at.cursor
            } else {
                at.month
            };
            self.stand_on(plus_months(from, step.signum()));
        }
    }

    /// So many days on or back; the month turns with it.
    pub(crate) fn move_cursor(&mut self, days: i32, calendar: &Calendar) {
        if let Some(at) = self.at(calendar) {
            self.stand_on(at.cursor.plus(days));
        }
    }

    fn stand_on(&mut self, day: Day) {
        self.at = Some(At {
            month: first_of(day),
            cursor: day,
        });
    }

    /// The day of this cell, which the view goes to. Nothing for a cell that isn't there.
    pub(crate) fn choose(&mut self, cell: i32, calendar: &Calendar) -> Option<Day> {
        let at = self.at(calendar)?;
        let cell = usize::try_from(cell).ok()?;
        let day = *days_of(at.month, self.week).get(cell)?;
        self.at = Some(At { cursor: day, ..at });
        Some(day)
    }
}

#[cfg(test)]
#[path = "small_month_tests.rs"]
mod tests;
