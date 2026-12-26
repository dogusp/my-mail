//! The words of the calendar's views (DESIGN §3.27, §3.30): times, places, signs, and the one sentence a screen reader hears of an event.
//! Titles, places and names are what others wrote; the core has cleaned them for one line.

use std::collections::HashMap;
use std::fmt::Write as _;

use my_mail_core::calendar::{
    ClockChange, ListedCalendar, Meaning, MissingMeetings, NowLine, Row, Saving, Shape, ShownDay,
    Title, View, Wall,
};
use my_mail_core::{AccountId, CalendarId, Day, EventPhase, OccurrenceTime, Timestamp};

use super::agenda_text::{self, overlaps};
use super::calendar_change_text::{quoted, short_day};
use super::reading_text::clean;
use super::when::Calendar;

/// What the words need beside the event.
pub(crate) struct Words<'a> {
    pub(crate) calendar: &'a Calendar,
    pub(crate) wall: &'a Wall,
    pub(crate) names: &'a Names,
}

/// The names of the calendars and their accounts, as they are read out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Names {
    pub(crate) accounts: HashMap<AccountId, String>,
    pub(crate) calendars: HashMap<CalendarId, String>,
}

impl Names {
    pub(crate) fn set_calendars(&mut self, listed: &[ListedCalendar]) {
        self.calendars = listed
            .iter()
            .map(|calendar| (calendar.id, calendar.name.clone()))
            .collect();
    }

    /// "Work · Calendar".
    pub(crate) fn of_calendar(&self, account: AccountId, name: &str) -> String {
        match self.accounts.get(&account) {
            Some(account) => format!("{account} · {name}"),
            None => name.to_owned(),
        }
    }

    /// "Work, Calendar."
    fn of(&self, row: &Row) -> String {
        let account = self.accounts.get(&row.account);
        let calendar = row.calendar.and_then(|id| self.calendars.get(&id));
        let names: Vec<&str> = account
            .into_iter()
            .chain(calendar)
            .map(String::as_str)
            .filter(|name| !name.is_empty())
            .collect();
        if names.is_empty() {
            String::new()
        } else {
            format!("{}.", names.join(", "))
        }
    }
}

/// "Work week" as the views name it to each other.
pub(crate) const fn view_id(view: View) -> &'static str {
    match view {
        View::Day => "day",
        View::WorkWeek => "work-week",
        View::Week => "week",
        View::Month => "month",
        View::Agenda => "agenda",
    }
}

pub(crate) fn view_of(id: &str) -> Option<View> {
    [
        View::Day,
        View::WorkWeek,
        View::Week,
        View::Month,
        View::Agenda,
    ]
    .into_iter()
    .find(|view| view_id(*view) == id)
}

pub(crate) const fn shape(shape: Shape) -> &'static str {
    match shape {
        Shape::Square => "square",
        Shape::Diamond => "diamond",
        Shape::Triangle => "triangle",
        Shape::Ring => "ring",
        Shape::Hexagon => "hexagon",
        Shape::Cross => "cross",
    }
}

pub(crate) const fn meaning(meaning: Meaning) -> &'static str {
    match meaning {
        Meaning::Busy => "busy",
        Meaning::Elsewhere => "elsewhere",
        Meaning::Maybe => "maybe",
        Meaning::NotAnswered => "not-answered",
        Meaning::Free => "free",
        Meaning::Away => "away",
        Meaning::Cancelled => "cancelled",
        Meaning::Draft => "draft",
    }
}

/// The icons of an event, from left to right.
pub(crate) fn signs(row: &Row) -> String {
    let signs = [
        ("away", row.meaning == Meaning::Away),
        ("lock", row.is_private),
        ("retry", row.repeats),
        ("pencil", row.meaning == Meaning::Draft),
        (
            "offline",
            matches!(row.saving, Saving::Waiting | Saving::Moving),
        ),
        // What the user has to answer first isn't saved either.
        ("error", matches!(row.saving, Saving::Failed | Saving::Asks)),
        ("warning", row.is_untold || row.saving == Saving::NotMoved),
    ];
    let shown: Vec<&str> = signs
        .into_iter()
        .filter_map(|(sign, is_so)| is_so.then_some(sign))
        .collect();
    shown.join(" ")
}

/// "Room 4 and online".
pub(crate) fn place(row: &Row) -> String {
    let words = agenda_text::place(&row.place);
    match (
        row.is_online && row.place.online.is_none(),
        words.is_empty(),
    ) {
        (false, _) => words,
        (true, true) => "Online".to_owned(),
        (true, false) => format!("{words} and online"),
    }
}

/// The titles of the view bar: what is shown, and beside it the week or where the agenda begins.
pub(crate) fn title(
    title: Title,
    week: Option<u8>,
    narrow: bool,
    calendar: &Calendar,
) -> (String, String) {
    let week = week
        .filter(|_| !narrow)
        .map_or_else(String::new, |week| format!("Week {week}"));
    match title {
        Title::Day(day) if narrow => (calendar.short_date(day), week),
        Title::Day(day) => (calendar.in_full(day), week),
        Title::Days(first, last) => (calendar.stretch(first, last, narrow), week),
        Title::Month(day) => {
            let (year, month, _) = day.date();
            let month = Calendar::month(month);
            if narrow {
                (month.to_owned(), String::new())
            } else {
                (format!("{month} {year}"), String::new())
            }
        }
        Title::AgendaFrom(day) => {
            let from = if narrow {
                String::new()
            } else {
                format!("From {}", calendar.long_date(day))
            };
            ("Agenda".to_owned(), from)
        }
    }
}

/// What is said where nothing is planned; empty where the view has no sentence for it. `can_add`: a click or `Enter` begins an event there.
pub(crate) const fn nothing(view: View, can_add: bool) -> &'static str {
    match (view, can_add) {
        (View::WorkWeek | View::Week, true) => {
            "Nothing this week. Click a time to add something, or press Enter there."
        }
        (View::WorkWeek | View::Week, false) => "Nothing this week.",
        (View::Month, true) => {
            "Nothing this month. Click a day to add something, or press Enter there."
        }
        (View::Month, false) => "Nothing this month.",
        (View::Day | View::Agenda, _) => "",
    }
}

/// The same for the status bar.
pub(crate) const fn nothing_brief(view: View) -> &'static str {
    match view {
        View::WorkWeek | View::Week => "Nothing this week",
        View::Month => "Nothing this month",
        View::Day | View::Agenda => "",
    }
}

/// The day an event begins on.
pub(crate) fn day_it_begins(time: OccurrenceTime, wall: &Wall) -> Day {
    match time {
        OccurrenceTime::AllDay(first, _) => first,
        OccurrenceTime::Timed(start, _) => wall.day_of(start),
    }
}

/// A series that isn't shown in full, in the bar under the view bar.
pub(crate) fn in_part(title: &str, missing: MissingMeetings, words: &Words<'_>) -> String {
    let title = quoted(&clean(title));
    match missing {
        MissingMeetings::After(last) => format!(
            "{title} isn't shown after {}, because it repeats very often.",
            short_day(day_it_begins(last, words.wall), words.calendar)
        ),
        MissingMeetings::Among(..) => {
            format!("{title} isn't shown in full, because it repeats very often.")
        }
    }
}

/// The title of a series in a menu.
pub(crate) fn name_of(title: &str) -> String {
    agenda_text::title(clean(title).trim(), false)
}

/// The same under how it repeats, where the event is looked at.
pub(crate) fn shown_in_part(missing: MissingMeetings, wall: &Wall, calendar: &Calendar) -> String {
    match missing {
        MissingMeetings::After(last) => format!(
            "This repeats very often. my-mail shows it only up to {}.",
            short_day(day_it_begins(last, wall), calendar)
        ),
        MissingMeetings::Among(..) => {
            "This repeats very often. my-mail doesn't show all of it.".to_owned()
        }
    }
}

/// "Clocks go forward", in the hour that is missing.
pub(crate) const fn change(change: ClockChange) -> (u16, u16, &'static str) {
    match change {
        ClockChange::Forward { from, until } => (from, until, "Clocks go forward"),
        ClockChange::Back { from, until } => (from, until, "Clocks go back, this hour comes twice"),
    }
}

impl Words<'_> {
    /// "14:00", and on the day an hour comes twice "02:30 CET".
    pub(crate) fn time(&self, at: Timestamp) -> String {
        let time = self.calendar.time_of_day(at);
        match self.wall.told_apart(at) {
            Some(zone) => format!("{time} {zone}"),
            None => time,
        }
    }

    pub(crate) fn now(&self, now: &NowLine) -> String {
        self.time(now.at)
    }

    /// A time of day that is no moment: "15:00".
    pub(crate) fn clock(&self, minute: u16) -> String {
        let hour = u8::try_from(minute / 60 % 24).unwrap_or(0);
        let minute = u8::try_from(minute % 60).unwrap_or(0);
        self.calendar.hour(hour, minute)
    }

    /// The times of an event on one of its days: "10:00" and "10:00–10:15"; nothing for whole days.
    pub(crate) fn times(&self, time: OccurrenceTime) -> (String, String) {
        match time {
            OccurrenceTime::AllDay(..) => (String::new(), String::new()),
            OccurrenceTime::Timed(start, end) => {
                let from = self.time(start);
                let range = format!("{from}–{}", self.time(end));
                (from, range)
            }
        }
    }

    /// When it is, for the ear: "Tuesday 15 December, 13:00 to 14:00."
    pub(crate) fn spoken_time(&self, time: OccurrenceTime) -> String {
        // With its year where that is not this one: nothing around the sentence says it.
        let date = |day: Day| self.calendar.date(day);
        match time {
            OccurrenceTime::AllDay(first, until) => {
                let last = until.plus(-1).max(first);
                if first == last {
                    format!("{}, all day.", date(first))
                } else {
                    format!("{} to {}, all day.", date(first), date(last))
                }
            }
            OccurrenceTime::Timed(start, end) => {
                let (first, last) = (self.wall.day_of(start), self.wall.day_of(end));
                let (from, to) = (self.time(start), self.time(end));
                if first == last {
                    format!("{}, {from} to {to}.", date(first))
                } else {
                    format!("{}, {from} to {}, {to}.", date(first), date(last))
                }
            }
        }
    }

    /// An event as one sentence, its state first (DESIGN §3.30). `rows` are all of the view.
    pub(crate) fn spoken(&self, row: &Row, rows: &[Row]) -> String {
        let saving = match row.saving {
            Saving::Saved => "",
            Saving::Waiting => "Waiting to be saved.",
            Saving::Asks | Saving::Failed => "Not saved.",
            Saving::Moving => "Still being moved.",
            Saving::NotMoved => "Wasn't moved.",
        };
        let meaning = match row.meaning {
            Meaning::Busy => "",
            Meaning::Elsewhere => "Working elsewhere.",
            Meaning::Maybe => "Maybe.",
            Meaning::NotAnswered => "Not answered.",
            Meaning::Free => "Free.",
            Meaning::Away => "Away.",
            Meaning::Cancelled => "Cancelled.",
            Meaning::Draft => "Draft, only on this computer.",
        };
        let sentence = |words: String| {
            if words.is_empty() {
                words
            } else {
                format!("{words}.")
            }
        };
        let others = row
            .overlaps
            .and_then(|others| Some((rows.get(others.first)?, others.more)));
        let parts = [
            if row.phase == EventPhase::Past {
                "Over."
            } else {
                ""
            }
            .to_owned(),
            saving.to_owned(),
            if row.is_untold {
                "Not sure the others were told."
            } else {
                ""
            }
            .to_owned(),
            meaning.to_owned(),
            if row.is_private { "Private." } else { "" }.to_owned(),
            sentence(agenda_text::title(&row.title, row.is_private)),
            self.spoken_time(row.time),
            sentence(place(row)),
            sentence(others.map_or_else(String::new, |(first, more)| {
                overlaps(Some(&first.title), more)
            })),
            match (row.is_first_only, row.repeats) {
                (true, _) => "Repeats, only the first day is known.",
                (false, true) => "Repeats.",
                (false, false) => "",
            }
            .to_owned(),
            self.names.of(row),
        ];
        let said: Vec<&str> = parts
            .iter()
            .map(String::as_str)
            .filter(|part| !part.is_empty())
            .collect();
        said.join(" ")
    }

    /// "Tuesday 15 December, today, 5 events, 1 all day."
    pub(crate) fn day(&self, day: &ShownDay) -> String {
        let mut words = self.calendar.long_date(day.day);
        if day.is_today {
            words.push_str(", today");
        }
        match day.events {
            0 => words.push_str(", no events"),
            1 => words.push_str(", 1 event"),
            events => {
                let _ = write!(words, ", {events} events");
            }
        }
        if day.all_day > 0 {
            let _ = write!(words, ", {} all day", day.all_day);
        }
        words.push('.');
        match self.wall.change_on(day.day) {
            Some(ClockChange::Forward { from, .. }) => {
                let _ = write!(words, " Clocks go forward at {}.", self.clock(from));
            }
            Some(ClockChange::Back { until, .. }) => {
                let _ = write!(words, " Clocks go back at {}.", self.clock(until));
            }
            None => {}
        }
        words
    }
}
