//! What `SearchDates` shows (DESIGN §3.16, ARCHITECTURE §9.10): a month to pick the two days in that are
//! searched between. Among mail only today and the days before it can be chosen, among events a year back and ahead
//! (§3.30). Plain Rust, tested without Qt.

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

/// What is searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Among {
    #[default]
    Mail,
    Events,
}

/// How far a search among the events goes at most, in months, back and ahead (`calendar::EventDates`).
const EVENT_MONTHS: i32 = 12;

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
    among: Among,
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
    /// The first and the last day that can be chosen; mail has no first one.
    fn reach(&self, calendar: &Calendar) -> (Option<Day>, Day) {
        let today = today(calendar);
        match self.among {
            Among::Mail => (None, today),
            Among::Events => (
                Some(times::plus_months(today, -EVENT_MONTHS)),
                times::plus_months(today, EVENT_MONTHS),
            ),
        }
    }

    pub(crate) const fn among(&self) -> Among {
        self.among
    }

    pub(crate) fn new(calendar: &Calendar) -> Self {
        let today = today(calendar);
        Self {
            among: Among::Mail,
            end: Bound::First,
            first: None,
            last: None,
            at: today,
            month: today,
        }
    }

    /// Starts with the days that are set, or with today.
    pub(crate) fn open(&mut self, among: Among, set: Option<(Day, Day)>, calendar: &Calendar) {
        self.among = among;
        self.end = Bound::First;
        self.first = set.map(|(first, _)| first);
        self.last = set.map(|(_, last)| last);
        self.go(self.first.unwrap_or_else(|| today(calendar)), calendar);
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
            self.go(day, calendar);
        }
    }

    /// The keyboard goes to `day`, or to the nearest one that can be chosen.
    fn go(&mut self, day: Day, calendar: &Calendar) {
        let (first, last) = self.reach(calendar);
        self.at = first.map_or(day, |first| day.max(first)).min(last);
        self.month = self.at;
    }

    pub(crate) fn step_month(&mut self, step: i32, calendar: &Calendar) {
        let month = times::plus_months(first_of_month(self.month), step);
        let (first, last) = self.reach(calendar);
        if month <= last && first.is_none_or(|first| first_of_month(first) <= month) {
            self.month = month;
        }
    }

    pub(crate) fn move_date(&mut self, days: i32, calendar: &Calendar) {
        self.go(self.at.plus(days), calendar);
    }

    /// To the first day of the week, or to its last.
    pub(crate) fn move_in_week(&mut self, to_end: bool, calendar: &Calendar) {
        let day = i32::from(self.at.weekday());
        self.move_date(if to_end { 6 - day } else { -day }, calendar);
    }

    pub(crate) fn move_month(&mut self, step: i32, calendar: &Calendar) {
        self.go(times::plus_months(self.at, step), calendar);
    }

    /// Chooses a day; false when it cannot be.
    pub(crate) fn choose(&mut self, date: &str, calendar: &Calendar) -> bool {
        match parse(date) {
            Some(day) => self.take(day, calendar),
            None => false,
        }
    }

    fn take(&mut self, day: Day, calendar: &Calendar) -> bool {
        let (first, last) = self.reach(calendar);
        if day > last || first.is_some_and(|first| day < first) {
            return false;
        }
        self.go(day, calendar);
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
        let (from, until) = self.reach(calendar);
        let shown = first_of_month(self.month);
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
                        available: *day <= until && from.is_none_or(|from| from <= *day),
                    }
                })
                .collect(),
            date: iso(self.at),
            date_spoken: calendar.date(self.at),
            can_go_back: from.is_none_or(|from| first_of_month(from) < shown),
            can_go_forward: times::plus_months(shown, 1) <= until,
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
        view.open(Among::Mail, None, &calendar);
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
        view.open(Among::Mail, Some((day(3, 31), day(4, 2))), &calendar);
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
        view.open(Among::Mail, Some((day(12, 20), day(12, 24))), &calendar);
        assert_eq!(view.at, day(12, 17));
    }

    /// Events are looked for a year back and ahead, and no further.
    #[test]
    fn among_the_events_a_year_back_and_ahead() {
        let (mut view, calendar) = view();
        view.open(Among::Events, None, &calendar);
        assert_eq!(view.among(), Among::Events);
        let face = view.face(&calendar);
        assert_eq!(face.date, "2026-12-17");
        assert!(face.can_go_back && face.can_go_forward);
        assert!(face.days.iter().all(|day| day.available));
        view.step_month(12, &calendar);
        let face = view.face(&calendar);
        assert_eq!(face.month_title, "December 2027");
        assert!(face.can_go_back && !face.can_go_forward);
        let at = |face: &Face, date: &str| {
            let day = face.days.iter().find(|day| day.date == date);
            day.expect("a day of the month").available
        };
        assert!(at(&face, "2027-12-17") && !at(&face, "2027-12-18"));
        view.step_month(1, &calendar);
        assert_eq!(view.face(&calendar).month_title, "December 2027");
        view.step_month(-24, &calendar);
        let face = view.face(&calendar);
        assert_eq!(face.month_title, "December 2025");
        assert!(!face.can_go_back && face.can_go_forward);
        assert!(at(&face, "2025-12-17") && !at(&face, "2025-12-16"));
        view.step_month(-1, &calendar);
        assert_eq!(view.face(&calendar).month_title, "December 2025");
        assert!(!view.choose("2025-12-16", &calendar));
        assert!(!view.choose("2027-12-18", &calendar));
        // The keyboard stops at both ends.
        view.move_month(-30, &calendar);
        assert_eq!(view.face(&calendar).date, "2025-12-17");
        view.move_month(30, &calendar);
        assert_eq!(view.face(&calendar).date, "2027-12-17");
        assert!(view.choose("2027-01-08", &calendar));
        assert!(view.choose("2026-12-01", &calendar));
        let ahead = Day::new(2027, 1, 8).expect("a day");
        assert_eq!(view.chosen(), Some((day(12, 1), ahead)));
        // Mail's own days again.
        view.open(Among::Mail, None, &calendar);
        assert!(!view.choose("2027-01-08", &calendar));
    }
}
