//! When to snooze to, or to flag for (DESIGN §3.13): the lines of the menu, then a month and a time
//! to choose from. Plain Rust, tested without Qt; the arithmetic is the core's (`times`).

use my_mail_core::times::{self, USUAL_TIMES};
use my_mail_core::{Day, FlagChange, FlagDates, MailAction, SelectionFacts, TimeZone, Timestamp};

use super::when::Calendar;

/// How far ahead the calendar goes, in months.
pub(crate) const FAR: i32 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    #[default]
    Snooze,
    Flag,
}

/// A line of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
    /// "Wed 08:00", or "Fri 18 Dec".
    pub(crate) when: String,
    action: MailAction,
}

/// A day of the month shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    /// ISO: "2026-12-18".
    pub(crate) date: String,
    pub(crate) label: String,
    pub(crate) spoken: String,
    pub(crate) today: bool,
    /// It is of the month before or after.
    pub(crate) outside: bool,
    /// It is not gone by.
    pub(crate) available: bool,
}

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) kind: &'static str,
    pub(crate) page: &'static str,
    pub(crate) choices: Vec<Choice>,
    pub(crate) can_clear: bool,
    pub(crate) month_title: String,
    pub(crate) days: Vec<Cell>,
    pub(crate) date: String,
    pub(crate) date_spoken: String,
    pub(crate) can_go_back: bool,
    pub(crate) can_go_forward: bool,
    pub(crate) usual_times: Vec<String>,
    pub(crate) time: String,
    pub(crate) time_problem: String,
    pub(crate) summary: String,
    pub(crate) ready: bool,
}

/// The picker.
#[derive(Debug)]
pub(crate) struct TimesView {
    kind: Kind,
    dating: bool,
    choices: Vec<Choice>,
    can_clear: bool,
    /// The day it is, and the time chosen before for the message.
    today: Day,
    before: Option<(Day, u8, u8)>,
    /// A day of the month shown.
    month: Day,
    date: Day,
    time: (u8, u8),
    /// What was typed is no time.
    unread: bool,
}

/// The snooze choices as the palette lists them.
pub(crate) fn snooze_choices(calendar: &Calendar, now: Timestamp, zone: &TimeZone) -> Vec<Choice> {
    let choices = times::snooze_choices(now, zone).into_iter();
    choices
        .map(|(when, at)| Choice {
            id: when.id(),
            text: when.name(),
            when: calendar.ahead_short(at),
            action: MailAction::Snooze(at),
        })
        .collect()
}

impl Choice {
    pub(crate) fn action(&self) -> MailAction {
        self.action.clone()
    }
}

impl TimesView {
    pub(crate) fn new(now: Timestamp, zone: &TimeZone) -> Self {
        let today = times::today(now, zone);
        Self {
            kind: Kind::Snooze,
            dating: false,
            choices: Vec::new(),
            can_clear: false,
            today,
            before: None,
            month: today,
            date: today,
            time: USUAL_TIMES[0],
            unread: false,
        }
    }

    /// Starts anew: `facts` is what is known about the messages it is for.
    pub(crate) fn open(
        &mut self,
        kind: Kind,
        facts: &SelectionFacts,
        calendar: &Calendar,
        now: Timestamp,
        zone: &TimeZone,
    ) {
        *self = Self::new(now, zone);
        self.kind = kind;
        match kind {
            Kind::Snooze => {
                self.choices = snooze_choices(calendar, now, zone);
                self.before = facts.snoozed_until.and_then(|at| times::local(at, zone));
            }
            Kind::Flag => {
                let today = self.today;
                let choices = times::flag_choices(today).into_iter();
                self.choices = choices
                    .map(|(when, day)| Choice {
                        id: when.id(),
                        text: when.name(),
                        when: calendar.short_date(day),
                        action: MailAction::Flag(FlagChange::Until(FlagDates::until(day, today))),
                    })
                    .collect();
                self.can_clear = facts.flagged > 0;
                self.before = facts.flag_dates.map(|dates| (dates.due, 8, 0));
            }
        }
    }

    /// What a line of the menu does.
    pub(crate) fn choose(&self, id: &str) -> Option<MailAction> {
        match (self.kind, id) {
            (Kind::Flag, "no-date") => Some(MailAction::Flag(FlagChange::Set)),
            (Kind::Flag, "clear") => Some(MailAction::Flag(FlagChange::Clear)),
            _ => {
                let choice = self.choices.iter().find(|choice| choice.id == id);
                choice.map(Choice::action)
            }
        }
    }

    /// The month: on what was chosen before, else on tomorrow.
    pub(crate) fn start_date(&mut self) {
        self.dating = true;
        self.unread = false;
        self.time = USUAL_TIMES[0];
        let before = self.before.filter(|(day, ..)| *day >= self.today);
        let day = before.map_or_else(
            || self.today.plus(1),
            |(day, hour, minute)| {
                self.time = (hour, minute);
                day
            },
        );
        self.pick(day);
    }

    /// The month alone, on this day and at this time (`meeting_proposal_view.rs`).
    pub(crate) fn start_at(&mut self, day: Day, time: (u8, u8)) {
        self.dating = true;
        self.unread = false;
        self.time = time;
        self.pick(day);
    }

    pub(crate) fn back(&mut self) {
        self.dating = false;
    }

    /// The day that is chosen.
    pub(crate) fn date(&self) -> Day {
        self.date
    }

    /// The moment that is chosen; `None` for one that is over, or while what was typed is no time.
    pub(crate) fn moment(&self, now: Timestamp, zone: &TimeZone) -> Option<Timestamp> {
        if self.unread {
            return None;
        }
        times::at(self.date, self.time.0, self.time.1, now, zone)
    }

    fn pick(&mut self, day: Day) {
        self.date = day.max(self.today).min(self.last());
        self.month = self.date;
    }

    fn last(&self) -> Day {
        times::plus_months(self.today, FAR)
    }

    /// Another month is shown; the day stays.
    pub(crate) fn step_month(&mut self, step: i32) {
        let (back, forward) = self.ways();
        if (step < 0 && back) || (step > 0 && forward) {
            self.month = times::plus_months(self.month, step.signum());
        }
    }

    /// Whether there is a month before and after.
    fn ways(&self) -> (bool, bool) {
        let month = |day: Day| {
            let (year, month, _) = day.date();
            (year, month)
        };
        (
            month(self.month) > month(self.today),
            month(self.month) < month(self.last()),
        )
    }

    pub(crate) fn choose_date(&mut self, date: &str) {
        if let Some(day) = parse_date(date).filter(|day| *day >= self.today) {
            self.pick(day);
        }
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

    /// A usual time as it is written on its chip, or what was typed.
    pub(crate) fn set_time(&mut self, text: &str, calendar: &Calendar) {
        let usual = USUAL_TIMES
            .into_iter()
            .find(|(hour, minute)| calendar.hour(*hour, *minute) == text);
        match usual.or_else(|| times::parse_time(text)) {
            Some(time) => {
                self.time = time;
                self.unread = false;
            }
            None => self.unread = true,
        }
    }

    /// What the button does; `None` while the moment cannot be.
    pub(crate) fn confirm(&self, now: Timestamp, zone: &TimeZone) -> Option<MailAction> {
        if !self.dating {
            return None;
        }
        match self.kind {
            Kind::Flag => Some(MailAction::Flag(FlagChange::Until(FlagDates::until(
                self.date, self.today,
            )))),
            Kind::Snooze => self.moment(now, zone).map(MailAction::Snooze),
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar, now: Timestamp, zone: &TimeZone) -> Face {
        let time = calendar.hour(self.time.0, self.time.1);
        let day = calendar.due(self.date);
        let ready = self.confirm(now, zone).is_some();
        let (year, month, _) = self.month.date();
        let (can_go_back, can_go_forward) = self.ways();
        let cells = times::month(self.month).into_iter().map(|day| {
            let (_, of, date) = day.date();
            Cell {
                date: iso(day),
                label: date.to_string(),
                spoken: calendar.due(day),
                today: day == self.today,
                outside: of != month,
                available: day >= self.today && day <= self.last(),
            }
        });
        Face {
            kind: match self.kind {
                Kind::Snooze => "snooze",
                Kind::Flag => "flag",
            },
            page: if self.dating { "date" } else { "choices" },
            choices: self.choices.clone(),
            can_clear: self.can_clear,
            month_title: format!("{} {year}", Calendar::month(month)),
            days: cells.collect(),
            date: iso(self.date),
            can_go_back,
            can_go_forward,
            usual_times: USUAL_TIMES
                .iter()
                .map(|(hour, minute)| calendar.hour(*hour, *minute))
                .collect(),
            time_problem: match (self.dating && self.kind == Kind::Snooze, self.unread) {
                (true, true) => "Type a time like 08:00.".to_owned(),
                (true, false) if !ready => "Choose a time that is still to come.".to_owned(),
                _ => String::new(),
            },
            summary: match self.kind {
                Kind::Snooze => format!("{day}, {time}"),
                Kind::Flag => format!("Due {day}"),
            },
            date_spoken: day,
            time,
            ready,
        }
    }
}

/// "2026-12-18".
pub(crate) fn iso(day: Day) -> String {
    let (year, month, date) = day.date();
    format!("{year:04}-{month:02}-{date:02}")
}

pub(crate) fn parse_date(text: &str) -> Option<Day> {
    let mut parts = text.split('-');
    let day = Day::new(
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    day.filter(|_| parts.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn at(back: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + back)
    }

    fn opened(kind: Kind, facts: &SelectionFacts) -> TimesView {
        let mut view = TimesView::new(at(0), &TimeZone::UTC);
        view.open(kind, facts, &calendar(NOW), at(0), &TimeZone::UTC);
        view
    }

    fn face(view: &TimesView) -> Face {
        view.face(&calendar(NOW), at(0), &TimeZone::UTC)
    }

    #[test]
    fn the_menu_says_when_each_is() {
        let snooze = opened(Kind::Snooze, &SelectionFacts::default());
        let shown = face(&snooze);
        assert_eq!((shown.kind, shown.page), ("snooze", "choices"));
        let lines: Vec<_> = shown
            .choices
            .iter()
            .map(|choice| (choice.text, choice.when.as_str()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Later today", "13:00"),
                ("Tomorrow", "Fri 08:00"),
                ("This weekend", "Sat 08:00"),
                ("Next week", "Mon 08:00"),
            ]
        );
        assert_eq!(
            snooze.choose("tomorrow"),
            Some(MailAction::Snooze(at(22 * HOUR)))
        );
        assert_eq!(snooze.choose("clear"), None);
        let flag = opened(
            Kind::Flag,
            &SelectionFacts {
                flagged: 1,
                ..SelectionFacts::default()
            },
        );
        let shown = face(&flag);
        assert!(shown.can_clear);
        assert_eq!(shown.choices[0].when, "Thu 17 Dec");
        assert_eq!(
            flag.choose("no-date"),
            Some(MailAction::Flag(FlagChange::Set))
        );
        assert_eq!(
            flag.choose("clear"),
            Some(MailAction::Flag(FlagChange::Clear))
        );
        assert!(matches!(
            flag.choose("today"),
            Some(MailAction::Flag(FlagChange::Until(_)))
        ));
        assert_eq!(flag.confirm(at(0), &TimeZone::UTC), None, "no date yet");
    }

    #[test]
    fn a_day_and_a_time_are_chosen() {
        let mut view = opened(Kind::Snooze, &SelectionFacts::default());
        view.start_date();
        let shown = face(&view);
        assert_eq!(shown.page, "date");
        assert_eq!(shown.month_title, "December 2026");
        assert_eq!(shown.date, "2026-12-18");
        assert_eq!(shown.summary, "Friday 18 December, 08:00");
        assert!(shown.ready && !shown.can_go_back && shown.can_go_forward);
        assert_eq!(shown.days.len() % 7, 0);
        assert_eq!(shown.days[0].date, "2026-11-30");
        assert!(shown.days[0].outside && !shown.days[0].available);
        assert!(shown.days[17].today && shown.days[17].available);
        // The keys.
        view.move_date(-7);
        assert_eq!(face(&view).date, "2026-12-17", "not before today");
        let early = face(&view);
        assert_eq!(early.time_problem, "Choose a time that is still to come.");
        assert!(!early.ready);
        view.move_in_week(true);
        assert_eq!(face(&view).date, "2026-12-20");
        view.move_in_week(false);
        assert_eq!(face(&view).date, "2026-12-17");
        view.move_month(1);
        assert_eq!(face(&view).date, "2027-01-17");
        assert_eq!(face(&view).month_title, "January 2027");
        view.choose_date("2026-12-22");
        view.choose_date("2026-12-01");
        view.choose_date("no date");
        view.choose_date("2026-12-22-1");
        assert_eq!(face(&view).date, "2026-12-22");
        // The time.
        view.set_time("8:30", &calendar(NOW));
        assert_eq!(face(&view).summary, "Tuesday 22 December, 08:30");
        view.set_time("soon", &calendar(NOW));
        let shown = face(&view);
        assert_eq!(shown.time_problem, "Type a time like 08:00.");
        assert!(!shown.ready);
        assert_eq!(view.confirm(at(0), &TimeZone::UTC), None);
        view.set_time("13:00", &calendar(NOW));
        assert!(face(&view).usual_times.contains(&face(&view).time));
        assert_eq!(
            view.confirm(at(0), &TimeZone::UTC),
            Some(MailAction::Snooze(at((5 * 24 + 3) * HOUR)))
        );
        view.back();
        assert_eq!(face(&view).page, "choices");
    }

    #[test]
    fn months_go_from_this_one_to_ten_years_on() {
        let mut view = opened(Kind::Flag, &SelectionFacts::default());
        view.start_date();
        view.step_month(-1);
        assert_eq!(face(&view).month_title, "December 2026");
        for _ in 0..200 {
            view.step_month(1);
        }
        let shown = face(&view);
        assert_eq!(shown.month_title, "December 2036");
        assert!(shown.can_go_back && !shown.can_go_forward);
        assert_eq!(shown.date, "2026-12-18", "the day stays");
        assert_eq!(shown.summary, "Due Friday 18 December");
        view.move_month(500);
        assert_eq!(face(&view).date, "2036-12-17");
    }

    #[test]
    fn what_was_chosen_before_is_where_it_starts() {
        let mut view = opened(
            Kind::Snooze,
            &SelectionFacts {
                snoozed_until: Some(at(5 * 24 * HOUR)),
                ..SelectionFacts::default()
            },
        );
        view.start_date();
        assert_eq!(face(&view).summary, "Tuesday 22 December, 10:00");
        // A date that has gone by is no place to start.
        let today = Day::new(2026, 12, 17).expect("a day");
        let mut view = opened(
            Kind::Flag,
            &SelectionFacts {
                flag_dates: Some(FlagDates::until(today.plus(-3), today.plus(-3))),
                ..SelectionFacts::default()
            },
        );
        view.start_date();
        assert_eq!(face(&view).date, "2026-12-18");
    }
}
