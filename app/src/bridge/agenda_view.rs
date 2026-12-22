//! What the `Agenda` model shows: today and the next 7 days as one list, which row is chosen, and
//! what its invokables ask of the core (ARCHITECTURE §9.9, §9.10). Plain Rust, tested without Qt.
//!
//! It compares no time with now: what is over, what can be joined and where the present time goes
//! are the core's. A row is known by its day and its event, so the chosen one stays where it is
//! while others come and go.

use std::collections::HashSet;

use my_mail_core::{
    Agenda, AgendaCommand, AgendaDay, AgendaEvent, AgendaRow, CalendarTime, CardContent, Countdown,
    Day, Event, EventKey, EventPhase, Known, ParentWindow, Timestamp, Trouble,
};

use super::agenda_text as words;
use super::list_rows::common;
use super::mail_data::MailData;
use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// How many events that last all day a day shows; the rest wait behind "2 more".
const ALL_DAY_SHOWN: usize = 3;

/// What a row stands for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Day(Day),
    AllDay(Day, EventKey),
    More(Day),
    Timed(Day, EventKey),
    Now,
    Nothing,
}

impl Key {
    /// The event of the row.
    fn event(&self) -> Option<&EventKey> {
        match self {
            Self::AllDay(_, event) | Self::Timed(_, event) => Some(event),
            Self::Day(_) | Self::More(_) | Self::Now | Self::Nothing => None,
        }
    }

    /// Whether the keys can stand on it.
    fn can_be_chosen(&self) -> bool {
        matches!(self, Self::AllDay(..) | Self::More(_) | Self::Timed(..))
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Day(_) => "day",
            Self::AllDay(..) => "all-day",
            Self::More(_) => "more",
            Self::Timed(..) => "event",
            Self::Now => "now",
            Self::Nothing => "nothing",
        }
    }
}

/// One row, as the model shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per role
pub(crate) struct Row {
    pub(crate) key: Key,
    pub(crate) kind: &'static str,
    pub(crate) title: String,
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) place: String,
    pub(crate) online: bool,
    pub(crate) overlap: String,
    pub(crate) past: bool,
    pub(crate) joinable: bool,
    pub(crate) current: bool,
    pub(crate) group_end: bool,
    pub(crate) spoken_name: String,
}

impl Row {
    fn new(key: Key, title: String) -> Self {
        Self {
            kind: key.kind(),
            key,
            spoken_name: title.clone(),
            title,
            start: String::new(),
            end: String::new(),
            place: String::new(),
            online: false,
            overlap: String::new(),
            past: false,
            joinable: false,
            current: false,
            group_end: false,
        }
    }
}

/// A step that turns the rows shown into new ones; positions are those of the moment it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    Remove { first: usize, count: usize },
    Insert { first: usize, rows: Vec<Row> },
    Change { at: usize, row: Row },
}

/// How `old` becomes `new`, in ranges: what stays keeps its place.
pub(crate) fn plan(old: &[Row], new: &[Row]) -> Vec<Step> {
    let keys = |rows: &[Row]| rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
    let stay = common(&keys(old), &keys(new));
    let mut steps = Vec::new();
    // From the end, so that the places before stay what they were.
    let mut end = (old.len(), new.len());
    let bounds = stay
        .iter()
        .rev()
        .map(|&(from, to)| (Some(from), Some(to)))
        .chain([(None, None)]);
    for (from, to) in bounds {
        let after = |at: Option<usize>| at.map_or(0, |at| at + 1);
        let (first, first_new) = (after(from), after(to));
        if first < end.0 {
            steps.push(Step::Remove {
                first,
                count: end.0 - first,
            });
        }
        if first_new < end.1 {
            steps.push(Step::Insert {
                first,
                rows: new[first_new..end.1].to_vec(),
            });
        }
        end = (from.unwrap_or(0), to.unwrap_or(0));
    }
    for (from, to) in stay {
        if old[from] != new[to] {
            steps.push(Step::Change {
                at: to,
                row: new[to].clone(),
            });
        }
    }
    steps
}

/// The properties besides the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) date_text: String,
    pub(crate) page_title: String,
    pub(crate) page_note: String,
    pub(crate) page_action: &'static str,
    pub(crate) widest_time: &'static str,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(AgendaCommand),
    /// Another event is chosen, or none: the details show it.
    Choose(Option<EventKey>),
    /// Bring the row a third from the top.
    Reveal(usize),
    Announce(String),
    Tell(Notice),
}

/// What is to be brought on screen as soon as it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    /// The present time.
    Now,
    /// The chosen meeting.
    Chosen,
}

/// The agenda.
#[derive(Debug, Default)]
pub(crate) struct AgendaView {
    /// The accounts, for their names.
    data: MailData,
    agenda: Option<Agenda>,
    /// In how many minutes the next meeting starts, when that is soon: the card's.
    starts_in: Option<u8>,
    /// The present minute, while somebody sees the agenda.
    now: Option<Timestamp>,
    shown: bool,
    chosen: Option<Key>,
    /// The days whose events that last all day are all shown.
    unfolded: HashSet<Day>,
    reveal: Option<Reveal>,
    /// The page that was said aloud last.
    said: &'static str,
    effects: Vec<Effect>,
}

impl AgendaView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Takes in an event; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) -> bool {
        match event {
            Event::Agenda(AgendaEvent::Agenda(agenda)) => {
                self.unfolded
                    .retain(|day| agenda.days.iter().any(|known| known.day == *day));
                self.agenda = Some(agenda.clone());
                self.keep_the_choice(calendar);
            }
            Event::Agenda(AgendaEvent::Card(card)) => {
                self.starts_in = match &card.content {
                    CardContent::Meeting(meeting) => match meeting.countdown {
                        Countdown::StartsIn(minutes) => Some(minutes),
                        _ => None,
                    },
                    _ => None,
                };
            }
            Event::Agenda(AgendaEvent::Now(now)) => {
                // One that was on its way when the agenda was left is old when it is seen again.
                if self.shown {
                    self.now = Some(*now);
                }
            }
            Event::Agenda(AgendaEvent::LinkFailed { link, .. }) => {
                self.effects.push(Effect::Tell(Notice {
                    text: "Couldn't open your browser.".to_owned(),
                    offer: Some(("Copy the link", Offer::Copy(link.0.clone()))),
                    error: true,
                    undoable: false,
                }));
            }
            Event::Agenda(_) => return false,
            event => {
                if !self.data.apply(event) {
                    return false;
                }
            }
        }
        self.settle(calendar);
        true
    }

    /// The chosen event may be on another day now, or gone; the details say what became of it.
    fn keep_the_choice(&mut self, calendar: &Calendar) {
        let Some(chosen) = &self.chosen else {
            return;
        };
        let rows = self.rows(calendar);
        if rows.iter().any(|row| row.key == *chosen) {
            return;
        }
        let elsewhere = chosen.event().cloned().and_then(|event| self.find(&event));
        self.chosen = elsewhere;
    }

    /// The first row of an event; it is unfolded when it is behind "2 more".
    fn find(&mut self, event: &EventKey) -> Option<Key> {
        for day in &self.agenda.as_ref()?.days {
            if let Some(at) = day.all_day.iter().position(|row| row.id == *event) {
                if at >= ALL_DAY_SHOWN {
                    self.unfolded.insert(day.day);
                }
                return Some(Key::AllDay(day.day, event.clone()));
            }
            if day.timed.iter().any(|row| row.id == *event) {
                return Some(Key::Timed(day.day, event.clone()));
            }
        }
        None
    }

    /// Brings on screen what waited for it, and says aloud that there is a page instead.
    fn settle(&mut self, calendar: &Calendar) {
        if !self.shown {
            return;
        }
        let face = self.face(calendar);
        if face.state != self.said {
            self.said = face.state;
            if matches!(face.state, "offline" | "failed" | "none") {
                let text = format!("{}. {}", face.page_title, face.page_note);
                self.effects.push(Effect::Announce(text));
            }
        }
        let Some(reveal) = self.reveal.filter(|_| face.state == "rows") else {
            return;
        };
        let rows = self.rows(calendar);
        let row = match reveal {
            Reveal::Chosen => rows.iter().position(|row| row.current),
            // The core tells the time in a moment.
            Reveal::Now if self.now.is_none() => return,
            // Without one, today has no times: from its top.
            Reveal::Now => rows.iter().position(|row| row.key == Key::Now),
        };
        self.reveal = None;
        self.effects.push(Effect::Reveal(row.unwrap_or(0)));
    }

    // ----- What the object shows -----

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let today = self
            .agenda
            .as_ref()
            .and_then(|agenda| agenda.days.first())
            .map(|day| day.day)
            .or_else(|| calendar.today());
        let mut face = Face {
            state: "loading",
            date_text: today.map(|day| calendar.date(day)).unwrap_or_default(),
            page_note: "Loading your agenda…".to_owned(),
            widest_time: calendar.widest_time(),
            ..Face::default()
        };
        let Some(agenda) = &self.agenda else {
            return face;
        };
        match agenda.known {
            Known::Loading => {}
            Known::Current | Known::AsOf { .. } => {
                face.state = "rows";
                face.page_note = String::new();
            }
            Known::Unavailable { offline: true } => {
                face.state = "offline";
                "Your agenda isn't on this computer yet".clone_into(&mut face.page_title);
                "It loads when you're back online.".clone_into(&mut face.page_note);
                face.page_action = "Try again";
            }
            Known::Unavailable { offline: false } => {
                face.state = "failed";
                "Couldn't load your agenda".clone_into(&mut face.page_title);
                (face.page_note, face.page_action) = self.why(agenda);
            }
            Known::NoCalendar => {
                face.state = "none";
                "No calendar".clone_into(&mut face.page_title);
                "None of your accounts has one that my-mail can read."
                    .clone_into(&mut face.page_note);
            }
        }
        face
    }

    /// Why nothing could be read, and what helps. What the user can do comes first.
    fn why(&self, agenda: &Agenda) -> (String, &'static str) {
        let of = |trouble| {
            agenda
                .troubles
                .iter()
                .find(move |account| account.trouble == trouble)
        };
        if of(Trouble::KeyringLocked).is_some() {
            return ("Your keyring is locked.".to_owned(), "Try again");
        }
        if of(Trouble::NoAnswer).is_none()
            && let Some(account) = of(Trouble::SignInAgain)
        {
            // Trying again changes nothing; the bar at the bottom signs in.
            let name = self.data.name(account.account);
            return (format!("{name} needs you to sign in again."), "");
        }
        (
            "Microsoft didn't answer. my-mail keeps trying.".to_owned(),
            "Try again",
        )
    }

    /// What the status bar says while the agenda is shown: "Today · 5 meetings, next in 12 min".
    pub(crate) fn status_text(&self, calendar: &Calendar) -> Option<String> {
        if !self.shown {
            return None;
        }
        let agenda = self
            .agenda
            .as_ref()
            .filter(|agenda| matches!(agenda.known, Known::Current | Known::AsOf { .. }));
        let Some(agenda) = agenda else {
            return Some(String::new());
        };
        let count = match agenda.meetings_today {
            0 => return Some("Today · no meetings".to_owned()),
            1 => "1 meeting".to_owned(),
            count => format!("{count} meetings"),
        };
        let next = match (self.starts_in, &agenda.upcoming) {
            (Some(minutes), _) => format!(", next in {minutes} min"),
            (None, Some(next)) if next.ahead == 0 => {
                format!(", next at {}", calendar.time_of_day(next.start))
            }
            _ => String::new(),
        };
        Some(format!("Today · {count}{next}"))
    }

    /// The rows in order.
    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<Row> {
        let mut rows = Vec::new();
        let Some(agenda) = &self.agenda else {
            return rows;
        };
        for day in &agenda.days {
            let heading = words::heading(day.day, day.ahead, calendar);
            rows.push(Row::new(Key::Day(day.day), heading));
            self.all_day(day, &mut rows);
            for (at, row) in day.timed.iter().enumerate() {
                if day.ahead == 0 && at == agenda.begun {
                    self.now_line(calendar, &mut rows);
                }
                rows.push(timed(day.day, row, calendar));
            }
            if day.ahead > 0 {
                continue;
            }
            if day.timed.is_empty() && day.all_day.is_empty() {
                let mut nothing = Row::new(Key::Nothing, "Nothing today".to_owned());
                if let Some(next) = &agenda.upcoming {
                    nothing.place = words::upcoming(next.start, next.ahead, calendar);
                    nothing.spoken_name = format!("Nothing today. {}", nothing.place);
                }
                rows.push(nothing);
            } else if !day.timed.is_empty() && agenda.begun >= day.timed.len() {
                self.now_line(calendar, &mut rows);
            }
        }
        if let Some(chosen) = &self.chosen
            && let Some(row) = rows.iter_mut().find(|row| row.key == *chosen)
        {
            row.current = true;
        }
        rows
    }

    fn now_line(&self, calendar: &Calendar, rows: &mut Vec<Row>) {
        if let Some(now) = self.now {
            let time = calendar.time_of_day(now);
            rows.push(Row {
                spoken_name: format!("Now, {time}"),
                start: time,
                ..Row::new(Key::Now, String::new())
            });
        }
    }

    fn all_day(&self, day: &AgendaDay, rows: &mut Vec<Row>) {
        let first = rows.len();
        let shown = if self.unfolded.contains(&day.day) {
            day.all_day.len()
        } else {
            day.all_day.len().min(ALL_DAY_SHOWN)
        };
        for row in &day.all_day[..shown] {
            let title = words::title(&row.title, row.private);
            rows.push(Row {
                spoken_name: words::spoken([title.as_str(), "all day"]),
                past: row.phase == EventPhase::Past,
                ..Row::new(Key::AllDay(day.day, row.id.clone()), title)
            });
        }
        let more = day.all_day.len() - shown;
        if more > 0 {
            rows.push(Row {
                spoken_name: format!("{more} more, all day"),
                ..Row::new(Key::More(day.day), format!("{more} more"))
            });
        }
        if let Some(row) = rows.get_mut(first) {
            "All day".clone_into(&mut row.start);
        }
        if rows.len() > first
            && let Some(row) = rows.last_mut()
        {
            row.group_end = true;
        }
    }

    // ----- What the user does -----

    /// Somebody sees the agenda, or no longer does.
    pub(crate) fn set_shown(&mut self, shown: bool, calendar: &Calendar) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        self.now = None;
        self.effects
            .push(Effect::Send(AgendaCommand::Show { shown }));
        if shown {
            self.said = "";
            self.reveal.get_or_insert(Reveal::Now);
            self.settle(calendar);
        } else {
            self.reveal = None;
        }
    }

    pub(crate) fn select(&mut self, row: &Key) {
        if !row.can_be_chosen() || self.chosen.as_ref() == Some(row) {
            return;
        }
        self.chosen = Some(row.clone());
        self.effects.push(Effect::Choose(row.event().cloned()));
    }

    /// Shows the rest of a day's events that last all day. Where the keys stood on "2 more", they
    /// stand on the first of them.
    pub(crate) fn show_more(&mut self, row: &Key) {
        let Key::More(day) = row else {
            return;
        };
        self.unfolded.insert(*day);
        if self.chosen.as_ref() == Some(row) {
            self.chosen = None;
            let first = self.agenda.as_ref().and_then(|agenda| {
                let day = agenda.days.iter().find(|known| known.day == *day)?;
                let row = day.all_day.get(ALL_DAY_SHOWN)?;
                Some(Key::AllDay(day.day, row.id.clone()))
            });
            if let Some(first) = first {
                self.select(&first);
            }
        }
    }

    /// Joins the meeting of a row that has "Join".
    pub(crate) fn join(&mut self, row: &Row, window: ParentWindow) {
        if let Some(event) = row.key.event().filter(|_| row.joinable) {
            self.effects.push(Effect::Send(AgendaCommand::Join {
                event: event.clone(),
                window,
            }));
        }
    }

    pub(crate) fn try_again(&mut self) {
        self.effects.push(Effect::Send(AgendaCommand::Refresh));
    }

    /// The card opened the agenda at this meeting: it is chosen, and on screen as soon as the agenda is.
    pub(crate) fn open_at(&mut self, event: &EventKey, calendar: &Calendar) {
        let row = self.find(event);
        self.reveal = Some(if row.is_some() {
            Reveal::Chosen
        } else {
            Reveal::Now
        });
        if self.chosen != row || row.is_none() {
            // One that is not there any more: the details say so.
            self.chosen = row;
            self.effects.push(Effect::Choose(Some(event.clone())));
        }
        self.settle(calendar);
    }

    /// The card's "Today": the agenda at the present time.
    pub(crate) fn open_today(&mut self, calendar: &Calendar) {
        self.reveal = Some(Reveal::Now);
        self.settle(calendar);
    }
}

/// A meeting's row.
fn timed(day: Day, row: &AgendaRow, calendar: &Calendar) -> Row {
    let title = words::title(&row.title, row.private);
    let place = words::place_and_answer(&row.place, row.answer);
    let overlap = words::overlaps(&row.overlaps);
    let past = row.phase == EventPhase::Past;
    let (start, end) = match row.time {
        CalendarTime::Timed { start, end } => {
            words::times((start, end), day, row.from_earlier, calendar)
        }
        CalendarTime::AllDay { .. } => (String::new(), String::new()),
    };
    let times = match (start.as_str(), end.as_str()) {
        ("until", end) => format!("until {end}"),
        ("", _) => String::new(),
        (start, end) => format!("{start} to {end}"),
    };
    let spoken_place = match place.strip_prefix("Online") {
        Some(rest) if row.place.room.is_empty() => format!("online{rest}"),
        _ => place.clone(),
    };
    let over = if past { "over" } else { "" };
    let spoken_name = words::spoken([
        title.as_str(),
        times.as_str(),
        spoken_place.as_str(),
        overlap.as_str(),
        over,
    ]);
    Row {
        spoken_name,
        start,
        end,
        online: row.place.online.is_some(),
        place,
        overlap,
        past,
        joinable: row.join,
        ..Row::new(Key::Timed(day, row.id.clone()), title)
    }
}

/// The next row the keys can stand on, up (`step` -1) or down (1).
pub(crate) fn next(rows: &[Row], row: i32, step: i32) -> Option<usize> {
    let last = i64::try_from(rows.len()).ok()?;
    let step = i64::from(step.signum());
    if step == 0 {
        return None;
    }
    let mut at = i64::from(row) + step;
    while (0..last).contains(&at) {
        let index = usize::try_from(at).ok()?;
        if rows[index].key.can_be_chosen() {
            return Some(index);
        }
        at += step;
    }
    None
}

#[cfg(test)]
#[path = "agenda_view_tests.rs"]
mod tests;
