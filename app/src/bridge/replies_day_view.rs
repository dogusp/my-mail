//! The month a day of the automatic replies is chosen in (DESIGN §3.22), where days before today cannot be
//! chosen, one of the mail to be saved (§3.43), where those after today cannot, or one of an event (§3.29). Plain Rust, tested without Qt; the arithmetic is the core's (`times`).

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

/// What a day is chosen for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Replies(End),
    Saving(End),
}

impl Asked {
    pub(crate) fn of(name: &str) -> Option<Self> {
        Some(match name {
            "first" => Self::Saving(End::From),
            "last" => Self::Saving(End::Until),
            name => Self::Replies(End::of(name)?),
        })
    }
}

#[derive(Debug)]
pub(crate) struct DayView {
    asked: Asked,
    today: Day,
    /// The days that can be chosen.
    first: Day,
    last: Day,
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
            asked: Asked::Replies(End::From),
            today,
            first: today,
            last: times::plus_months(today, FAR),
            date: today,
            month: today,
        }
    }

    /// Starts on `day`, or on today when that cannot be chosen.
    pub(crate) fn open(&mut self, asked: Asked, day: Option<Day>, today: Day) {
        *self = Self::new(today);
        self.asked = asked;
        if let Asked::Saving(_) = asked {
            (self.first, self.last) = (Day::EPOCH, today);
        }
        self.pick(day.unwrap_or(today));
    }

    /// Starts on `day` of an event, which can be long gone by; `first` is the earliest one that can be chosen.
    pub(crate) fn open_from(&mut self, day: Day, first: Option<Day>, today: Day) {
        *self = Self::new(today);
        self.first = first.unwrap_or(Day::EPOCH);
        self.last = self.last.max(times::plus_months(day, FAR));
        self.pick(day);
    }

    fn pick(&mut self, day: Day) {
        self.date = day.max(self.first).min(self.last);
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
        (shown > month_of(self.first), shown < month_of(self.last))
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
    pub(crate) fn choose(&mut self, date: &str) -> Option<(Asked, Day)> {
        let day = parse_date(date).filter(|day| *day >= self.first && *day <= self.last)?;
        self.pick(day);
        Some(self.take())
    }

    /// The day the keyboard is on.
    pub(crate) fn take(&self) -> (Asked, Day) {
        (self.asked, self.date)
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
            available: day >= self.first && day <= self.last,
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
        view.open(Asked::Replies(End::Until), Some(on), day(12, 17));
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
        let chosen = Some((Asked::Replies(End::Until), day(12, 31)));
        assert_eq!(view.choose("2026-12-31"), chosen);
        view.step_month(-1);
        assert_eq!(view.face(&calendar(NOW)).month_title, "December 2026");
    }

    /// Mail that is saved lies behind: there every day up to today can be chosen, and none after it.
    #[test]
    fn a_day_for_saving_is_one_gone_by() {
        let mut view = DayView::new(day(12, 17));
        view.open(Asked::Saving(End::From), None, day(12, 17));
        let face = view.face(&calendar(NOW));
        assert_eq!(face.date, "2026-12-17");
        assert!(face.can_go_back && !face.can_go_forward);
        assert_eq!(view.choose("2026-12-18"), None);
        let long_ago = Day::new(2014, 3, 3).expect("a day");
        let chosen = Some((Asked::Saving(End::From), long_ago));
        assert_eq!(view.choose("2014-03-03"), chosen);
        view.move_date(100_000);
        assert_eq!(view.take().1, day(12, 17));
    }

    #[test]
    fn a_day_of_an_event_can_be_long_ago_and_never_before_its_first() {
        let (today, long_ago) = (day(12, 17), Day::new(2020, 2, 3).expect("a day"));
        let mut view = DayView::new(today);
        view.open_from(long_ago, None, today);
        let face = view.face(&calendar(NOW));
        assert_eq!((face.date.as_str(), face.can_go_back), ("2020-02-03", true));
        view.move_date(-10);
        assert_eq!(view.take().1, long_ago.plus(-10));
        view.open_from(long_ago, Some(long_ago), today);
        view.move_date(-1);
        assert_eq!(view.take().1, long_ago);
        assert!(!view.face(&calendar(NOW)).can_go_back);
        assert_eq!(view.choose("2020-02-02"), None);
        assert_eq!(
            view.choose("2026-12-31").map(|(_, day)| day),
            Some(day(12, 31))
        );
        // Far ahead of today there is room as well.
        let far = Day::new(2040, 1, 1).expect("a day");
        view.open_from(far, Some(far), today);
        assert_eq!(view.take().1, far);
        assert!(view.face(&calendar(NOW)).can_go_forward);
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
