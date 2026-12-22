//! The month a day of the automatic replies is chosen in (DESIGN §3.22). Days before today cannot be
//! chosen. Plain Rust, tested without Qt; the arithmetic is the core's (`times`).

use my_mail_core::{Day, times};

use super::replies_view::End;
use super::time_choices_view::{Cell, FAR, iso, parse_date};
use super::when::Calendar;

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) month_title: String,
    pub(crate) days: Vec<Cell>,
    pub(crate) date: String,
    pub(crate) date_spoken: String,
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
}

#[derive(Debug)]
pub(crate) struct DayView {
    end: End,
    today: Day,
    date: Day,
    /// A day of the month shown.
    month: Day,
}

fn month_of(day: Day) -> (u16, u8) {
    let (year, month, _) = day.date();
    (year, month)
}

impl DayView {
    pub(crate) fn new(today: Day) -> Self {
        Self {
            end: End::From,
            today,
            date: today,
            month: today,
        }
    }

    /// Starts on `day`, or on today when that is gone by.
    pub(crate) fn open(&mut self, end: End, day: Option<Day>, today: Day) {
        *self = Self::new(today);
        self.end = end;
        self.pick(day.unwrap_or(today));
    }

    fn last(&self) -> Day {
        times::plus_months(self.today, FAR)
    }

    fn pick(&mut self, day: Day) {
        self.date = day.max(self.today).min(self.last());
        self.month = self.date;
    }

    pub(crate) fn step_month(&mut self, step: i32) {
        let (back, forward) = self.ways();
        if (step < 0 && back) || (step > 0 && forward) {
            self.month = times::plus_months(self.month, step.signum());
        }
    }

    fn ways(&self) -> (bool, bool) {
        let shown = month_of(self.month);
        (shown > month_of(self.today), shown < month_of(self.last()))
    }

    pub(crate) fn move_date(&mut self, days: i32) {
        self.pick(self.date.plus(days));
    }

    /// To the first or the last day of the week.
    pub(crate) fn move_in_week(&mut self, to_end: bool) {
        let at = i32::from(self.date.weekday());
        self.move_date(if to_end { 6 - at } else { -at });
    }

    pub(crate) fn move_month(&mut self, step: i32) {
        self.pick(times::plus_months(self.date, step));
    }

    /// Chooses a day of the month; `None` when it cannot be.
    pub(crate) fn choose(&mut self, date: &str) -> Option<(End, Day)> {
        let day = parse_date(date).filter(|day| *day >= self.today && *day <= self.last())?;
        self.pick(day);
        Some(self.take())
    }

    /// The day the keyboard is on.
    pub(crate) fn take(&self) -> (End, Day) {
        (self.end, self.date)
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let (year, month) = month_of(self.month);
        let (can_go_back, can_go_forward) = self.ways();
        let days = times::month(self.month).into_iter().map(|day| Cell {
            date: iso(day),
            label: day.date().2.to_string(),
            spoken: calendar.due(day),
            today: day == self.today,
            outside: month_of(day) != (year, month),
            available: day >= self.today && day <= self.last(),
        });
        Face {
            month_title: format!("{} {year}", Calendar::month(month)),
            days: days.collect(),
            date: iso(self.date),
            date_spoken: calendar.due(self.date),
            can_go_back,
            can_go_forward,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn day(month: u8, date: u8) -> Day {
        let year = if month == 12 { 2026 } else { 2027 };
        Day::new(year, month, date).expect("a day")
    }

    fn view(on: Day) -> DayView {
        let mut view = DayView::new(day(12, 17));
        view.open(End::Until, Some(on), day(12, 17));
        view
    }

    #[test]
    fn it_starts_on_the_day_that_was_chosen() {
        let face = view(day(1, 4)).face(&calendar(NOW));
        assert_eq!(face.month_title, "January 2027");
        assert_eq!(face.date, "2027-01-04");
        assert_eq!(face.date_spoken, "Monday 4 January 2027");
        assert!(face.can_go_back && face.can_go_forward);
        assert!(face.days.iter().any(|cell| cell.outside && cell.available));
    }

    #[test]
    fn a_day_gone_by_is_today_and_cannot_be_chosen() {
        let mut view = view(day(12, 1));
        let face = view.face(&calendar(NOW));
        assert_eq!(face.date, "2026-12-17");
        assert!(!face.can_go_back);
        let cell = |date: &str| face.days.iter().find(|cell| cell.date == date);
        assert!(cell("2026-12-16").is_some_and(|cell| !cell.available));
        assert!(cell("2026-12-17").is_some_and(|cell| cell.available && cell.today));
        for wrong in ["2026-12-16", "2026-13-01", "", "2040-01-01", "tomorrow"] {
            assert_eq!(view.choose(wrong), None, "{wrong}");
        }
        assert_eq!(view.choose("2026-12-31"), Some((End::Until, day(12, 31))));
        view.step_month(-1);
        assert_eq!(view.face(&calendar(NOW)).month_title, "December 2026");
    }

    #[test]
    fn the_keyboard_walks_over_the_days_to_come() {
        let mut view = view(day(12, 17));
        view.move_date(-1);
        assert_eq!(view.take().1, day(12, 17));
        view.move_in_week(true);
        assert_eq!(view.take().1, day(12, 20));
        view.move_in_week(false);
        assert_eq!(view.take().1, day(12, 17), "Monday is gone by");
        view.move_month(1);
        assert_eq!(view.take().1, day(1, 17));
        view.step_month(1);
        assert_eq!(view.face(&calendar(NOW)).month_title, "February 2027");
        assert_eq!(view.take().1, day(1, 17), "the day stays");
        view.move_date(i32::MAX);
        assert!(!view.face(&calendar(NOW)).can_go_forward);
    }
}
