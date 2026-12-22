//! What `SearchDates` shows (DESIGN §3.16, ARCHITECTURE §9.10): a month to pick the two days in that are
//! searched between. Only today and the days before it can be chosen. Plain Rust, tested without Qt.

use my_mail_core::{Day, times};

use super::when::Calendar;

/// The weekdays over the month, in the order of its weeks (`times::month`).
pub(crate) const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Which of the two days is being chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Bound {
    #[default]
    First,
    Last,
}

impl Bound {
    const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Last => "last",
        }
    }
}

/// A day of the month shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    /// "2026-12-15".
    pub(crate) date: String,
    /// "15".
    pub(crate) label: String,
    /// "Tuesday 15 December".
    pub(crate) spoken: String,
    pub(crate) today: bool,
    /// It is of the month before or after.
    pub(crate) outside: bool,
    /// It can be chosen.
    pub(crate) available: bool,
}

/// The words and states of the object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // the object's properties
pub(crate) struct Face {
    pub(crate) month_title: String,
    pub(crate) days: Vec<Cell>,
    pub(crate) date: String,
    pub(crate) date_spoken: String,
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
    pub(crate) end: &'static str,
    pub(crate) first_text: String,
    pub(crate) last_text: String,
    pub(crate) ready: bool,
}

/// The two days and the month.
#[derive(Debug)]
pub(crate) struct DatesView {
    end: Bound,
    first: Option<Day>,
    last: Option<Day>,
    /// The day the keyboard is on.
    at: Day,
    /// A day of the month shown.
    month: Day,
}

fn iso(day: Day) -> String {
    let (year, month, date) = day.date();
    format!("{year:04}-{month:02}-{date:02}")
}

fn parse(text: &str) -> Option<Day> {
    let mut parts = text.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let date = parts.next()?.parse().ok()?;
    Day::new(year, month, date)
}

fn first_of_month(day: Day) -> Day {
    day.plus(1 - i32::from(day.date().2))
}

fn today(calendar: &Calendar) -> Day {
    calendar.today().unwrap_or(Day::EPOCH)
}

impl DatesView {
    pub(crate) fn new(calendar: &Calendar) -> Self {
        let today = today(calendar);
        Self {
            end: Bound::First,
            first: None,
            last: None,
            at: today,
            month: today,
        }
    }

    /// Starts with the days that are set, or with today.
    pub(crate) fn open(&mut self, set: Option<(Day, Day)>, calendar: &Calendar) {
        let today = today(calendar);
        self.end = Bound::First;
        self.first = set.map(|(first, _)| first);
        self.last = set.map(|(_, last)| last);
        self.go(self.first.unwrap_or(today), today);
    }

    pub(crate) fn set_end(&mut self, end: &str, calendar: &Calendar) {
        self.end = match end {
            "first" => Bound::First,
            "last" => Bound::Last,
            _ => return,
        };
        let chosen = match self.end {
            Bound::First => self.first,
            Bound::Last => self.last,
        };
        if let Some(day) = chosen {
            self.go(day, today(calendar));
        }
    }

    /// The keyboard goes to `day`, or to today when that is still to come.
    fn go(&mut self, day: Day, today: Day) {
        self.at = day.min(today);
        self.month = self.at;
    }

    pub(crate) fn step_month(&mut self, step: i32, calendar: &Calendar) {
        let month = times::plus_months(first_of_month(self.month), step);
        if month <= today(calendar) {
            self.month = month;
        }
    }

    pub(crate) fn move_date(&mut self, days: i32, calendar: &Calendar) {
        self.go(self.at.plus(days), today(calendar));
    }

    /// To the first day of the week, or to its last.
    pub(crate) fn move_in_week(&mut self, to_end: bool, calendar: &Calendar) {
        let day = i32::from(self.at.weekday());
        self.move_date(if to_end { 6 - day } else { -day }, calendar);
    }

    pub(crate) fn move_month(&mut self, step: i32, calendar: &Calendar) {
        self.go(times::plus_months(self.at, step), today(calendar));
    }

    /// Chooses a day; false when it cannot be.
    pub(crate) fn choose(&mut self, date: &str, calendar: &Calendar) -> bool {
        match parse(date) {
            Some(day) => self.take(day, calendar),
            None => false,
        }
    }

    fn take(&mut self, day: Day, calendar: &Calendar) -> bool {
        let today = today(calendar);
        if day > today {
            return false;
        }
        self.go(day, today);
        match self.end {
            Bound::First => {
                self.first = Some(day);
                self.end = Bound::Last;
            }
            Bound::Last => self.last = Some(day),
        }
        if let (Some(first), Some(last)) = (self.first, self.last)
            && last < first
        {
            (self.first, self.last) = (Some(last), Some(first));
        }
        true
    }

    /// Enter in the month: chooses the day the keyboard is on; the days, when that was the last thing
    /// to choose.
    pub(crate) fn take_day(&mut self, calendar: &Calendar) -> Option<(Day, Day)> {
        let was_last = self.end == Bound::Last;
        if self.take(self.at, calendar) && was_last {
            self.chosen()
        } else {
            None
        }
    }

    /// Both days, once both are chosen.
    pub(crate) fn chosen(&self) -> Option<(Day, Day)> {
        self.first.zip(self.last)
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let today = today(calendar);
        let (year, month, _) = self.month.date();
        let days = times::month(self.month);
        let with = |word: &str, day: Option<Day>| match day {
            Some(day) => format!("{word} {}", calendar.brief(day)),
            None => word.to_owned(),
        };
        Face {
            month_title: format!("{} {year}", Calendar::month(month)),
            days: days
                .iter()
                .map(|day| {
                    let (_, of, date) = day.date();
                    Cell {
                        date: iso(*day),
                        label: date.to_string(),
                        spoken: calendar.date(*day),
                        today: *day == today,
                        outside: of != month,
                        available: *day <= today,
                    }
                })
                .collect(),
            date: iso(self.at),
            date_spoken: calendar.date(self.at),
            can_go_back: true,
            can_go_forward: times::plus_months(first_of_month(self.month), 1) <= today,
            end: self.end.name(),
            first_text: with("From", self.first),
            last_text: with("To", self.last),
            ready: self.chosen().is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::when::tests::{NOW, american, calendar};
    use super::*;

    fn day(month: u8, date: u8) -> Day {
        Day::new(2026, month, date).expect("a day")
    }

    fn view() -> (DatesView, Calendar) {
        // Thursday 17 December 2026.
        let calendar = calendar(NOW);
        let mut view = DatesView::new(&calendar);
        view.open(None, &calendar);
        (view, calendar)
    }

    #[test]
    fn it_opens_on_today_and_nothing_later_can_be_chosen() {
        let (mut view, calendar) = view();
        let face = view.face(&calendar);
        assert_eq!(face.month_title, "December 2026");
        assert_eq!((face.date.as_str(), face.end), ("2026-12-17", "first"));
        assert_eq!(face.date_spoken, "Thursday 17 December");
        assert_eq!(
            (face.first_text.as_str(), face.last_text.as_str()),
            ("From", "To")
        );
        assert!(face.can_go_back && !face.can_go_forward && !face.ready);
        // From Monday 30 November, in whole weeks.
        assert_eq!(face.days.len(), 35);
        assert_eq!(face.days[0].date, "2026-11-30");
        assert!(face.days[0].outside && face.days[0].available);
        assert!(face.days[17].today && face.days[17].available);
        assert_eq!(face.days[18].label, "18");
        assert!(!face.days[18].available);
        assert!(!view.choose("2026-12-18", &calendar));
        assert!(!view.choose("2026-02-30", &calendar));
        assert!(!view.choose("soon", &calendar));
        assert_eq!(view.chosen(), None);
        // The keyboard stops at today too.
        view.move_date(3, &calendar);
        view.move_in_week(true, &calendar);
        view.move_month(1, &calendar);
        assert_eq!(view.at, day(12, 17));
        view.step_month(1, &calendar);
        assert_eq!(view.face(&calendar).month_title, "December 2026");
    }

    #[test]
    fn the_first_day_goes_on_to_the_last_and_the_order_does_not_matter() {
        let (mut view, calendar) = view();
        assert!(view.choose("2026-12-10", &calendar));
        let face = view.face(&calendar);
        assert_eq!(
            (face.end, face.first_text.as_str()),
            ("last", "From 10 Dec")
        );
        assert!(!face.ready);
        assert!(view.choose("2026-11-03", &calendar));
        let face = view.face(&calendar);
        assert_eq!(
            (face.first_text.as_str(), face.last_text.as_str()),
            ("From 3 Nov", "To 10 Dec")
        );
        assert!(face.ready && face.can_go_forward);
        assert_eq!(view.chosen(), Some((day(11, 3), day(12, 10))));
        // Back to the first: the month shows it.
        view.set_end("last", &calendar);
        assert_eq!(view.face(&calendar).month_title, "December 2026");
        view.set_end("first", &calendar);
        assert_eq!(view.face(&calendar).month_title, "November 2026");
        view.set_end("middle", &calendar);
        assert_eq!(view.face(&calendar).end, "first");
    }

    #[test]
    fn enter_chooses_and_the_last_one_confirms() {
        let (mut view, calendar) = view();
        view.move_date(-7, &calendar);
        assert_eq!(view.take_day(&calendar), None);
        view.move_in_week(true, &calendar);
        assert_eq!(view.at, day(12, 13));
        assert_eq!(view.take_day(&calendar), Some((day(12, 10), day(12, 13))));
        view.move_in_week(false, &calendar);
        assert_eq!(view.at, day(12, 7));
        view.move_month(-1, &calendar);
        assert_eq!(view.at, day(11, 7));
    }

    #[test]
    fn it_opens_with_the_days_that_are_set() {
        let (mut view, _) = view();
        let calendar = american(NOW);
        view.open(Some((day(3, 31), day(4, 2))), &calendar);
        let face = view.face(&calendar);
        assert_eq!(face.month_title, "March 2026");
        assert_eq!(
            (face.first_text.as_str(), face.last_text.as_str()),
            ("From Mar 31", "To Apr 2")
        );
        assert!(face.ready);
        view.move_month(-1, &calendar);
        assert_eq!(view.at, day(2, 28));
        view.step_month(-2, &calendar);
        assert_eq!(view.face(&calendar).month_title, "December 2025");
        assert_eq!(view.at, day(2, 28), "only the month turned");
        // A search may be for days that are still to come.
        view.open(Some((day(12, 20), day(12, 24))), &calendar);
        assert_eq!(view.at, day(12, 17));
    }
}
