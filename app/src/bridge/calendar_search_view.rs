//! What a search among the events shows (DESIGN §3.30, ARCHITECTURE §9.14). Plain Rust, tested without Qt.

use my_mail_core::calendar::{
    CalendarCommand, CalendarEvent, EventDates, EventSearch, EventsFound, FoundRow, Key,
    ListedCalendar, RecentsAct, View, Wall,
};
use my_mail_core::{CalendarId, Day, Event, EventPhase, OccurrenceTime};

use super::agenda_text;
use super::calendar_text::{Names, Words, place, shape};
use super::mail_data::MailData;
use super::when::Calendar;

/// The choices of "Date" (the view adds "Between two dates…").
const RANGES: [(&str, EventDates); 4] = [
    ("Today", EventDates::Today),
    ("Next 7 days", EventDates::Ahead(7)),
    ("Next 30 days", EventDates::Ahead(30)),
    ("This year", EventDates::ThisYear),
];

/// The filters, in the order they stand in: their ids, and their names while they are not set.
const FILTERS: [(Filter, &str, &str); 2] = [
    (Filter::Calendar, "calendar", "Calendar"),
    (Filter::Date, "date", "Date"),
];

pub(crate) const FILTER_IDS: [&str; 2] = [FILTERS[0].1, FILTERS[1].1];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    Calendar,
    Date,
}

fn filter_named(id: &str) -> Option<Filter> {
    let found = FILTERS.into_iter().find(|(_, one, _)| *one == id);
    found.map(|(filter, ..)| filter)
}

/// What a row is, whatever it shows. The parts are "Coming up" (true) and "Earlier"; a series can be in both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Id {
    Part(bool),
    Day(bool, Day),
    Event(bool, Key),
}

/// One row, as the model shows it: those of the agenda, with the calendar's look and what matched.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per role
pub(crate) struct Line {
    pub(crate) id: Id,
    pub(crate) kind: &'static str,
    pub(crate) title: String,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) place: String,
    pub(crate) online: bool,
    pub(crate) past: bool,
    pub(crate) current: bool,
    pub(crate) group_end: bool,
    pub(crate) spoken_name: String,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) marks: String,
    pub(crate) place_marks: String,
}

impl Line {
    fn heading(id: Id, title: String) -> Self {
        Self {
            kind: if matches!(id, Id::Part(_)) {
                "part"
            } else {
                "day"
            },
            id,
            spoken_name: title.clone(),
            title,
            start: String::new(),
            end: String::new(),
            place: String::new(),
            online: false,
            past: false,
            current: false,
            group_end: false,
            shape: "",
            colour: "",
            marks: String::new(),
            place_marks: String::new(),
        }
    }

    /// Headings are passed over.
    pub(crate) fn can_be_chosen(&self) -> bool {
        matches!(self.id, Id::Event(..))
    }
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    /// This event is looked at beside the list.
    Look(Key),
    /// None of them is any more.
    LookAway,
    /// Another search: its list begins at the top.
    FromTheTop,
    Announce(String),
}

/// The properties besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) text: String,
    pub(crate) active: bool,
    pub(crate) state: &'static str,
    pub(crate) title: String,
    pub(crate) count_text: String,
    pub(crate) foot_text: &'static str,
    pub(crate) page_title: String,
    pub(crate) page_note: &'static str,
    pub(crate) widest_time: &'static str,
    pub(crate) recents: Vec<String>,
    pub(crate) filter_texts: Vec<String>,
    pub(crate) filters_set: Vec<&'static str>,
    pub(crate) choice_texts: Vec<String>,
    pub(crate) choice_notes: Vec<String>,
    /// For the status bar: "4 results for “planning”", and where Esc goes.
    pub(crate) status: Option<(String, String)>,
    /// The two days the search is between.
    pub(crate) dates: Option<(Day, Day)>,
}

/// What is on the screen: the last answer, and what it is the answer to.
#[derive(Debug)]
struct Open {
    words: String,
    /// No filter was set.
    is_everything: bool,
    found: Box<EventsFound>,
}

/// The search, from the first word to its end.
#[derive(Debug)]
pub(crate) struct CalendarSearchView {
    data: MailData,
    names: Names,
    calendars: Vec<ListedCalendar>,
    /// What was typed, as it was typed.
    text: String,
    only: Option<CalendarId>,
    dates: EventDates,
    request: u64,
    /// The core has a search.
    runs: bool,
    /// Stays until the next answer is there, so that nothing flickers while one types.
    open: Option<Open>,
    chosen: Option<Id>,
    recents: Vec<String>,
    choices_of: Option<Filter>,
    /// The view behind the results.
    behind: View,
    /// The list is on the screen, and no event covers it.
    is_shown: bool,
    effects: Vec<Effect>,
}

impl Default for CalendarSearchView {
    fn default() -> Self {
        Self {
            data: MailData::default(),
            names: Names::default(),
            calendars: Vec::new(),
            text: String::new(),
            only: None,
            dates: EventDates::Any,
            request: 0,
            runs: false,
            open: None,
            chosen: None,
            recents: Vec::new(),
            choices_of: None,
            behind: View::WorkWeek,
            is_shown: false,
            effects: Vec::new(),
        }
    }
}

/// "Today", "Tomorrow", "Friday 18 December"; in another year with the year.
fn heading(day: Day, calendar: &Calendar) -> String {
    let today = calendar.today();
    let ahead = today.map(|today| i64::from(day.epoch_days()) - i64::from(today.epoch_days()));
    match (ahead.and_then(agenda_text::near), today) {
        (Some(near), _) => near.to_owned(),
        (None, Some(today)) if today.date().0 != day.date().0 => calendar.in_full(day),
        (None, _) => calendar.date(day),
    }
}

/// The day an event stands under.
fn day_of(found: &FoundRow, wall: &Wall) -> Day {
    match found.row.time {
        OccurrenceTime::AllDay(first, _) => first,
        OccurrenceTime::Timed(start, _) => wall.day_of(start),
    }
}

const fn is_all_day(found: &FoundRow) -> bool {
    matches!(found.row.time, OccurrenceTime::AllDay(..))
}

impl CalendarSearchView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn send(&mut self, command: CalendarCommand) {
        self.effects.push(Effect::Send(command));
    }

    /// Takes in an event; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Calendar(CalendarEvent::Found(found)) => return self.found(found),
            Event::Calendar(CalendarEvent::Recents(recents)) => self.recents.clone_from(recents),
            Event::Calendar(CalendarEvent::Shown(view)) => {
                if self.behind == view.view {
                    return false;
                }
                self.behind = view.view;
            }
            Event::Calendar(CalendarEvent::Calendars(listed)) => {
                self.names.set_calendars(listed);
                self.calendars.clone_from(listed);
                // A calendar that is hidden or gone meanwhile is no filter any more.
                if self.only.is_some_and(|id| self.calendar(id).is_none()) {
                    self.only = None;
                    self.ask();
                }
            }
            Event::Calendar(_) => return false,
            event => {
                if !self.data.apply(event) {
                    return false;
                }
                let accounts = self.data.accounts().iter();
                self.names.accounts = accounts
                    .map(|account| (account.id, self.data.name(account.id).to_owned()))
                    .collect();
            }
        }
        true
    }

    /// The calendars that are on: only their events are looked through.
    fn on(&self) -> impl Iterator<Item = &ListedCalendar> {
        let all = self.calendars.iter();
        all.filter(|one| !one.is_hidden && !one.is_going)
    }

    fn calendar(&self, id: CalendarId) -> Option<&ListedCalendar> {
        self.on().find(|one| one.id == id)
    }

    fn found(&mut self, found: &EventsFound) -> bool {
        // An answer to what is not asked any more.
        if !self.runs || found.request != self.request {
            return false;
        }
        let is_new = self
            .open
            .as_ref()
            .is_none_or(|open| open.found.request != found.request);
        self.open = Some(Open {
            words: self.text.trim().to_owned(),
            is_everything: self.only.is_none() && self.dates == EventDates::Any,
            found: Box::new(found.clone()),
        });
        let is_in = |rows: &[FoundRow], key: &Key| rows.iter().any(|one| one.row.key == *key);
        let chosen = match &self.chosen {
            Some(Id::Event(_, key)) if is_in(&found.coming, key) => Some(true),
            // It may be over since.
            Some(Id::Event(_, key)) if is_in(&found.earlier, key) => Some(false),
            _ => None,
        };
        match chosen {
            Some(is_coming) if !is_new => {
                if let Some(Id::Event(coming, _)) = &mut self.chosen {
                    *coming = is_coming;
                }
            }
            _ => self.look_away(),
        }
        if is_new {
            self.effects.push(Effect::FromTheTop);
            let said = self.open.as_ref().map(count_sentence);
            self.effects.extend(said.map(Effect::Announce));
        }
        true
    }

    fn look_away(&mut self) {
        if self.chosen.take().is_some() {
            self.effects.push(Effect::LookAway);
        }
    }

    // ----- What is looked for -----

    fn ask(&mut self) {
        if self.text.trim().is_empty() {
            return;
        }
        self.request += 1;
        self.runs = true;
        self.send(CalendarCommand::Search {
            request: self.request,
            search: EventSearch {
                text: self.text.trim().to_owned(),
                calendar: self.only,
                dates: self.dates,
            },
        });
    }

    /// Something else was typed; nothing ends the search.
    pub(crate) fn set_text(&mut self, text: &str) {
        if text.trim().is_empty() {
            self.close();
            return;
        }
        let is_same = text.trim() == self.text.trim();
        text.clone_into(&mut self.text);
        if !is_same {
            self.ask();
        }
    }

    pub(crate) fn close(&mut self) {
        if std::mem::take(&mut self.runs) {
            self.send(CalendarCommand::EndSearch);
        }
        self.text.clear();
        self.only = None;
        self.dates = EventDates::Any;
        self.choices_of = None;
        self.open = None;
        self.look_away();
    }

    pub(crate) fn tell_recents(&mut self) {
        self.send(CalendarCommand::Recents(RecentsAct::Tell));
    }

    pub(crate) fn use_recent(&mut self, index: i32) {
        let index = usize::try_from(index).ok();
        if let Some(text) = index.and_then(|index| self.recents.get(index).cloned()) {
            self.set_text(&text);
        }
    }

    /// It is gone at once: the core says the same a moment later.
    pub(crate) fn remove_recent(&mut self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && index < self.recents.len()
        {
            let text = self.recents.remove(index);
            self.send(CalendarCommand::Recents(RecentsAct::Forget(text)));
        }
    }

    pub(crate) fn clear_recents(&mut self) {
        self.recents.clear();
        self.send(CalendarCommand::Recents(RecentsAct::Clear));
    }

    // ----- The filters -----

    pub(crate) fn open_filter(&mut self, id: &str) {
        self.choices_of = filter_named(id);
    }

    pub(crate) fn choose_filter(&mut self, id: &str, index: i32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        match filter_named(id) {
            Some(Filter::Calendar) => {
                let Some(calendar) = self.on().nth(index).map(|one| one.id) else {
                    return;
                };
                self.only = Some(calendar);
            }
            Some(Filter::Date) => {
                let Some((_, dates)) = RANGES.get(index) else {
                    return;
                };
                self.dates = *dates;
            }
            None => return,
        }
        self.ask();
    }

    /// Between two days, both included.
    pub(crate) fn set_dates(&mut self, first: Day, last: Day) {
        self.dates = EventDates::Between(first.min(last), first.max(last));
        self.ask();
    }

    pub(crate) fn clear_filter(&mut self, id: &str) {
        match filter_named(id) {
            Some(Filter::Calendar) => self.only = None,
            Some(Filter::Date) => self.dates = EventDates::Any,
            None => return,
        }
        self.ask();
    }

    /// What a filter that is set says.
    fn set_to(&self, filter: Filter, calendar: &Calendar) -> Option<String> {
        match (filter, self.dates) {
            (Filter::Calendar, _) => Some(self.calendar(self.only?)?.name.clone()),
            (Filter::Date, EventDates::Any) => None,
            (Filter::Date, EventDates::Between(first, last)) if first == last => {
                Some(calendar.brief(first))
            }
            (Filter::Date, EventDates::Between(first, last)) => Some(format!(
                "{} to {}",
                calendar.brief(first),
                calendar.brief(last)
            )),
            (Filter::Date, dates) => {
                let range = RANGES.iter().find(|(_, range)| *range == dates)?;
                Some(range.0.to_owned())
            }
        }
    }

    // ----- What is chosen -----

    /// The list came on the screen, or an event in its place covers it.
    pub(crate) fn set_shown(&mut self, is_shown: bool) {
        self.is_shown = is_shown;
    }

    pub(crate) fn select(&mut self, id: &Id) {
        if let Id::Event(_, key) = id
            && self.chosen.as_ref() != Some(id)
        {
            self.chosen = Some(id.clone());
            self.effects.push(Effect::Look(key.clone()));
        }
    }

    // ----- What is shown -----

    pub(crate) fn rows(&self, calendar: &Calendar, wall: &Wall) -> Vec<Line> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        let mut lines = Vec::new();
        for (coming, title, found) in [
            (true, "Coming up", &open.found.coming),
            (false, "Earlier", &open.found.earlier),
        ] {
            if found.is_empty() {
                continue;
            }
            lines.push(Line::heading(Id::Part(coming), title.to_owned()));
            let mut before = None;
            for (at, one) in found.iter().enumerate() {
                let day = day_of(one, wall);
                let is_first = before.replace(day) != Some(day);
                if is_first {
                    lines.push(Line::heading(Id::Day(coming, day), heading(day, calendar)));
                }
                let beside = |other: Option<&FoundRow>| {
                    other.is_some_and(|other| is_all_day(other) && day_of(other, wall) == day)
                };
                let earlier = at.checked_sub(1).and_then(|at| found.get(at));
                let mut line = self.line(coming, one, day, &words);
                if is_all_day(one) {
                    if !beside(earlier) {
                        "All day".clone_into(&mut line.start);
                    }
                    line.group_end = !beside(found.get(at + 1));
                }
                lines.push(line);
            }
        }
        lines
    }

    fn line(&self, coming: bool, found: &FoundRow, day: Day, words: &Words<'_>) -> Line {
        let row = &found.row;
        let id = Id::Event(coming, row.key.clone());
        let (kind, (start, end)) = match row.time {
            OccurrenceTime::AllDay(..) => ("all-day", (String::new(), String::new())),
            OccurrenceTime::Timed(start, end) => (
                "event",
                agenda_text::times((start, end), day, false, words.calendar),
            ),
        };
        Line {
            kind,
            title: agenda_text::title(&row.title, row.is_private),
            start,
            end,
            place: place(row),
            online: row.is_online || row.place.online.is_some(),
            past: row.phase == EventPhase::Past,
            current: self.chosen.as_ref() == Some(&id),
            group_end: false,
            spoken_name: words.spoken(row, &[]),
            shape: shape(row.look.shape),
            colour: row.look.colour(),
            marks: found.title_marks.clone(),
            place_marks: found.place_marks.clone(),
            id,
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let set = |filter| self.set_to(filter, calendar);
        let mut face = Face {
            text: self.text.clone(),
            state: "empty",
            widest_time: calendar.widest_time(),
            recents: self.recents.clone(),
            filter_texts: FILTERS
                .iter()
                .map(|(filter, _, name)| set(*filter).unwrap_or_else(|| (*name).to_owned()))
                .collect(),
            filters_set: FILTERS
                .iter()
                .filter(|(filter, ..)| set(*filter).is_some())
                .map(|(_, id, _)| *id)
                .collect(),
            dates: match self.dates {
                EventDates::Between(first, last) => Some((first, last)),
                _ => None,
            },
            ..Face::default()
        };
        match self.choices_of {
            Some(Filter::Calendar) => {
                (face.choice_texts, face.choice_notes) = self
                    .on()
                    .map(|one| (one.name.clone(), self.data.name(one.account).to_owned()))
                    .unzip();
            }
            Some(Filter::Date) => {
                face.choice_texts = RANGES.map(|(text, _)| text.to_owned()).into();
            }
            None => {}
        }
        let Some(open) = &self.open else {
            return face;
        };
        face.active = true;
        face.title = format!("Results for “{}”", open.words);
        face.status = Some((count_sentence(open), self.way_back()));
        let count = open.count();
        if count == 0 {
            face.page_title = format!("No results for “{}”", open.words);
            face.page_note = "Check the spelling, try fewer words, or look further back.";
        } else {
            face.state = "rows";
            let more = if open.found.is_cut_off { "+" } else { "" };
            face.count_text = format!("{count}{more}");
            face.foot_text = match (open.found.is_cut_off, open.is_everything) {
                (true, _) => "There are more. Type another word, or choose fewer days.",
                (false, true) => "Searched one year back and ahead, in every calendar that is on.",
                (false, false) => "",
            };
        }
        face
    }

    /// "Esc goes back to the week". From an event that covers the results it goes back to them.
    fn way_back(&self) -> String {
        if !self.is_shown {
            return String::new();
        }
        let view = match self.behind {
            View::Day => "day",
            View::WorkWeek | View::Week => "week",
            View::Month => "month",
            View::Agenda => "agenda",
        };
        format!("Esc goes back to the {view}")
    }

    /// How many were found, for the log.
    pub(crate) fn count(&self) -> usize {
        self.open.as_ref().map_or(0, Open::count)
    }
}

impl Open {
    fn count(&self) -> usize {
        self.found.coming.len() + self.found.earlier.len()
    }
}

fn count_sentence(open: &Open) -> String {
    let found = match open.count() {
        count if open.found.is_cut_off => format!("{count} or more results"),
        0 => "No results".to_owned(),
        1 => "1 result".to_owned(),
        count => format!("{count} results"),
    };
    format!("{found} for “{}”", open.words)
}

#[cfg(test)]
#[path = "calendar_search_tests.rs"]
mod tests;
