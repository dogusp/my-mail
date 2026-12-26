//! What `CalendarView` shows (ARCHITECTURE §9.14): what is asked of the core's calendar, and its answers as the pieces, words and
//! numbers the views draw. Plain Rust, tested without Qt.
//!
//! The core knows the days, what is chosen and the present time. Here nothing is worked out about them; they are written down.

use my_mail_core::calendar::{
    Act, After, By, CalendarCommand, CalendarEvent, Cursor, Direction, EventId, Fits, Goal, Key,
    MARKS, MissingMeetings, On, Pointed, Press, Room, SeriesInPart, ShownView, View, ViewBody,
    Wall, half_hours,
};
use my_mail_core::{AccountId, CalendarId, Day, Event, Known, OccurrenceTime, Trouble};

use self::editing::{EditFace, Editing};
use super::calendar_change::About;
use super::calendar_change_text::day_of;
use super::calendar_rows::{self as rows, DayFace, Piece, PieceKey};
use super::calendar_since;
use super::calendar_text::{self as words, Names, Words};
use super::event_desk::Opening;
use super::mail_data::MailData;
use super::reading_view::Notice;
use super::when::Calendar;

#[path = "calendar_editing.rs"]
pub(crate) mod editing;

/// The heights of an hour, before the text size (DESIGN §3.27).
const HEIGHTS: [i32; 3] = [48, 72, 96];
/// Until the calendar has told how much of the day is on the screen.
const SOME_HOURS: u16 = 600;
const DAY_MINUTES: u16 = 1_440;

/// What the views draw besides the pieces.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) page_title: &'static str,
    pub(crate) page_note: String,
    pub(crate) page_action: &'static str,
    pub(crate) view: &'static str,
    pub(crate) title: String,
    pub(crate) week: String,
    pub(crate) days: Vec<DayFace>,
    /// The numbers of a month's weeks; none where they are not shown.
    pub(crate) weeks: Vec<String>,
    pub(crate) week_numbers: bool,
    pub(crate) hours: Vec<String>,
    pub(crate) second_hours: Vec<String>,
    pub(crate) zone_here: String,
    pub(crate) zone_there: String,
    pub(crate) work: (i32, i32),
    pub(crate) hour_height: i32,
    pub(crate) can_grow: bool,
    pub(crate) can_shrink: bool,
    pub(crate) lanes: i32,
    /// The present: its day, its minute and its time.
    pub(crate) now: Option<(i32, i32, String)>,
    pub(crate) empty: &'static str,
    /// The free time or the day that is chosen, in minutes.
    pub(crate) cursor: Option<(i32, i32, i32)>,
    pub(crate) cursor_spoken: String,
    pub(crate) widest_time: &'static str,
    pub(crate) marks: bool,
    pub(crate) bars: Vec<Bar>,
    pub(crate) edit: EditFace,
}

/// A bar under the view bar: an account that has to be signed in again, a series that was changed while it was cut, or series that aren't
/// shown in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Bar {
    pub(crate) id: String,
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) actions: Vec<BarAction>,
}

/// A button of a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarAction {
    SignIn,
    /// The one series, in its window.
    ShowEvent,
    /// A menu of them.
    ShowWhich,
    /// What happened to a series while it was cut.
    ShowWhat,
    Dismiss,
}

impl BarAction {
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::SignIn => "sign-in",
            Self::ShowEvent => "show",
            Self::ShowWhich => "which",
            Self::ShowWhat => "what",
            Self::Dismiss => "dismiss",
        }
    }

    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::SignIn => "Sign in",
            Self::ShowEvent => "Show event",
            Self::ShowWhich => "Show which",
            Self::ShowWhat => "Show what",
            Self::Dismiss => "Dismiss",
        }
    }

    /// How `CalendarActions` draws it.
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::Dismiss => "link",
            Self::SignIn | Self::ShowEvent | Self::ShowWhich | Self::ShowWhat => "secondary",
        }
    }
}

/// The bar of the series that aren't shown in full, and what begins the names of the lines of its menu.
const OFTEN: &str = "often";
const SERIES: &str = "series-";
/// What begins the name of the bar of a series that was changed while it was cut; the number of what is left to say follows.
const SPLIT: &str = "split-";

/// A series as a whole has a window of its own.
fn window_of(event: EventId) -> Effect {
    Effect::Window(Key::Stored {
        event,
        occurrence: None,
    })
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    /// The keys came somewhere: it is scrolled into view.
    KeyMoved,
    /// Scroll the hours to this minute: a third from the top, or to the top.
    Reveal(i32, bool),
    Announce(String),
    /// The list of a day opens at the piece the keys are on, or in the middle.
    ListDay(Day, bool),
    /// The quick look at the event of this piece.
    Look(Key, i32),
    /// Its own window.
    Window(Key),
    /// Something is done with an event: the questions about it are another object's.
    Act(Act, About),
    /// The panel of a new event, at this time and with what was typed already.
    Quick(OccurrenceTime, String),
    /// The form of an event.
    Form(Opening),
    /// The calendars this event can go to; it is in that one.
    ChooseCalendar(Key, Option<CalendarId>),
    Tell(Notice),
    /// The dialog of what happened to this series while it was cut.
    ShowWhat(i64),
    SignIn(AccountId),
    AddAccount,
}

/// What a press on the grid began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pull {
    day: Day,
    from: u16,
    until: u16,
}

/// The calendar.
#[derive(Debug)]
pub(crate) struct CalendarLogic {
    data: MailData,
    names: Names,
    shown: Option<Box<ShownView>>,
    /// The pieces of `shown`, the chosen one marked, and the place of the one the keys are on.
    pieces: Vec<Piece>,
    current: Option<usize>,
    /// The number of the last request.
    request: u64,
    view: View,
    is_seen: bool,
    fits: Option<Fits>,
    /// The event the user came for from outside of the calendar, and its day, until that day is shown.
    came_for: Option<(Key, Day)>,
    narrow: bool,
    /// How many marks of a narrow month have room before a "+2".
    marks: usize,
    height: usize,
    pull: Option<Pull>,
    /// The first view after the calendar came, or another day was asked for, says where it is scrolled to.
    reveals: bool,
    /// The accounts whose organisation says no, as far as that was told.
    forbidden: Vec<AccountId>,
    /// The page that was said aloud last.
    said: &'static str,
    editing: Editing,
    /// The series that aren't shown in full, and those the menu was opened with.
    in_part: Vec<SeriesInPart>,
    menu_of_series: Vec<EventId>,
    /// What happened to series while they were cut, until the user read it.
    cut: Vec<After>,
    effects: Vec<Effect>,
}

impl Default for CalendarLogic {
    fn default() -> Self {
        Self {
            data: MailData::default(),
            names: Names::default(),
            shown: None,
            pieces: Vec::new(),
            current: None,
            request: 0,
            view: View::WorkWeek,
            is_seen: false,
            fits: None,
            came_for: None,
            narrow: false,
            marks: MARKS,
            height: 0,
            pull: None,
            reveals: true,
            forbidden: Vec::new(),
            said: "",
            editing: Editing::default(),
            in_part: Vec::new(),
            menu_of_series: Vec::new(),
            cut: Vec::new(),
            effects: Vec::new(),
        }
    }
}

fn whole(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

impl CalendarLogic {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The piece the keys are on.
    pub(crate) fn current(&self) -> Option<usize> {
        self.current
    }

    // ----- What the core tells -----

    /// Whether an event is handed to [`Self::apply`].
    pub(crate) const fn wants(event: &Event) -> bool {
        matches!(
            event,
            Event::Accounts(_)
                | Event::Calendar(
                    CalendarEvent::Shown(_)
                        | CalendarEvent::Chosen(_)
                        | CalendarEvent::Calendars(_)
                        | CalendarEvent::Status(_)
                        | CalendarEvent::After(_)
                )
        )
    }

    /// Takes in an event; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar, wall: &Wall) -> bool {
        if !Self::wants(event) {
            return false;
        }
        match event {
            Event::Calendar(CalendarEvent::Shown(view)) => {
                // Only a smaller number is an older answer: the same one comes again when something changed.
                if view.request < self.request || !self.is_seen {
                    return false;
                }
                self.view = view.view;
                self.shown = Some(view.clone());
                self.view_came(calendar, wall);
                if view.request == self.request
                    && let Some((key, day)) = self.came_for.take()
                {
                    self.send(CalendarCommand::Point(Pointed::Event { key, day }));
                }
                self.forbidden_told();
                self.lay_out(calendar, wall);
                self.settle(calendar, wall);
            }
            Event::Calendar(CalendarEvent::Chosen(cursor)) => {
                self.chosen(*cursor, calendar, wall);
            }
            Event::Calendar(CalendarEvent::Calendars(listed)) => {
                self.names.set_calendars(listed);
                self.editing.set_calendars(listed);
                self.lay_out(calendar, wall);
            }
            // It comes before the view it is about, whose bars are drawn with it.
            Event::Calendar(CalendarEvent::Status(status)) => {
                self.in_part.clone_from(&status.in_part);
            }
            Event::Calendar(CalendarEvent::After(after)) => {
                let is_news = |one: &&After| {
                    matches!(
                        calendar_since::what(one),
                        calendar_since::What::Later | calendar_since::What::Earlier
                    )
                };
                self.cut = after.iter().filter(is_news).cloned().collect();
            }
            Event::Calendar(_) => return false,
            event => {
                if !self.data.apply(event) {
                    return false;
                }
                self.names.accounts = self
                    .data
                    .accounts()
                    .iter()
                    .map(|account| (account.id, self.data.name(account.id).to_owned()))
                    .collect();
                if matches!(event, Event::Accounts(_)) {
                    self.forget_the_gone();
                }
                self.lay_out(calendar, wall);
            }
        }
        true
    }

    /// Nothing of an account that was removed stays, also while nobody looks and the core says nothing. It tells what is left.
    fn forget_the_gone(&mut self) {
        let is_gone = |id| self.data.account(id).is_none();
        if let Some(view) = &self.shown
            && view.rows.iter().any(|row| is_gone(row.account))
        {
            (self.shown, self.current) = (None, None);
            self.pieces.clear();
        }
    }

    /// Makes the pieces anew: the view, a name or the clock's conventions changed.
    pub(crate) fn lay_out(&mut self, calendar: &Calendar, wall: &Wall) {
        let Some(view) = &self.shown else {
            return;
        };
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        self.pieces = rows::pieces(view, &words, self.has_marks().then_some(self.marks));
        self.current = rows::choose(&mut self.pieces, view.chosen, &view.rows);
        // The names are lent to the words, so they stand aside while the logic is changed.
        let names = std::mem::take(&mut self.names);
        self.lay_over(&Words {
            calendar,
            wall,
            names: &names,
        });
        self.names = names;
    }

    fn chosen(&mut self, cursor: Cursor, calendar: &Calendar, wall: &Wall) {
        let Some(view) = &mut self.shown else {
            return;
        };
        let before = view.chosen.replace(cursor);
        self.editing
            .went_to(view.days.get(cursor.day).map(|day| day.day));
        self.current = rows::choose(&mut self.pieces, view.chosen, &view.rows);
        // While the pointer pulls, the time is under it.
        if self.pull.is_some() {
            return;
        }
        // On entering a day it is said what it has.
        if before.is_none_or(|before| before.day != cursor.day)
            && let Some(day) = view.days.get(cursor.day)
        {
            let words = Words {
                calendar,
                wall,
                names: &self.names,
            };
            self.effects.push(Effect::Announce(words.day(day)));
        }
        self.effects.push(Effect::KeyMoved);
    }

    /// Says once that an organisation doesn't allow it, and again when it did meanwhile.
    fn forbidden_told(&mut self) {
        let Some(view) = &self.shown else {
            return;
        };
        let now: Vec<AccountId> = view
            .troubles
            .iter()
            .filter(|trouble| trouble.trouble == Trouble::Forbidden)
            .map(|trouble| trouble.account)
            .collect();
        for account in now.iter().filter(|id| !self.forbidden.contains(id)) {
            let name = self.data.name(*account);
            self.effects.push(Effect::Tell(Notice::error(format!(
                "{name} doesn't let my-mail use its calendar: your organisation decides that."
            ))));
        }
        self.forbidden = now;
    }

    /// Brings on screen what waited for the view, and says aloud that there is a page instead.
    fn settle(&mut self, calendar: &Calendar, wall: &Wall) {
        let face = self.face(calendar, wall);
        if face.state != self.said {
            self.said = face.state;
            if matches!(face.state, "offline" | "none") {
                let text = format!("{}. {}", face.page_title, face.page_note);
                self.effects.push(Effect::Announce(text));
            }
        }
        let is_grid = matches!(
            self.shown.as_ref().map(|view| &view.body),
            Some(ViewBody::Hours(_))
        );
        if self.reveals && is_grid {
            self.reveals = false;
            self.effects.push(match face.now {
                Some((_, minute, _)) => Effect::Reveal(minute, true),
                None => Effect::Reveal(face.work.0, false),
            });
        }
    }

    // ----- What the views draw -----

    fn has_marks(&self) -> bool {
        self.narrow && self.view == View::Month
    }

    pub(crate) fn face(&self, calendar: &Calendar, wall: &Wall) -> Face {
        let mut face = Face {
            state: "loading",
            view: words::view_id(self.view),
            hours: (0..24).map(|hour| calendar.hour_name(hour)).collect(),
            work: (480, 1_020),
            hour_height: HEIGHTS[self.height],
            can_grow: self.height + 1 < HEIGHTS.len(),
            can_shrink: self.height > 0,
            widest_time: calendar.widest_time(),
            marks: self.has_marks(),
            ..Face::default()
        };
        let Some(view) = &self.shown else {
            return face;
        };
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        (face.title, face.week) = words::title(view.title, view.week, self.narrow, calendar);
        let is_month = matches!(view.body, ViewBody::Month(_));
        face.days = view
            .days
            .iter()
            .map(|day| rows::day(day, is_month, &words))
            .collect();
        face.week_numbers = view.week_numbers;
        if is_month && view.week_numbers {
            face.weeks = view
                .days
                .iter()
                .step_by(7)
                .map(|day| day.week.to_string())
                .collect();
        }
        if let Some(second) = &view.second_clock {
            face.second_hours = second
                .hours
                .iter()
                .map(|time| calendar.hour_name(u8::try_from(time.minute / 60).unwrap_or(0)))
                .collect();
            face.zone_here.clone_from(&second.here);
            face.zone_there.clone_from(&second.there);
        }
        face.work = (view.work.from.into(), view.work.until.into());
        face.lanes = whole(rows::lanes(&view.body));
        face.now = view
            .now
            .as_ref()
            .map(|now| (whole(now.day), now.minute.into(), words.now(now)));
        self.cursor(view, &words, &mut face);
        self.page(view, &mut face);
        if face.state == "ready" && view.rows.is_empty() && view.not_here.is_empty() {
            // A narrow month shows a day's list first.
            let can_add = self.editing.can_add() && !self.has_marks();
            face.empty = words::nothing(view.view, can_add);
        }
        face.bars = self.bars(view, &words);
        face.edit = self.edit_face(calendar, wall);
        face
    }

    fn cursor(&self, view: &ShownView, words: &Words<'_>, face: &mut Face) {
        let Some(cursor) = view.chosen else {
            return;
        };
        let Some(day) = view.days.get(cursor.day) else {
            return;
        };
        match cursor.on {
            On::Free { from, until } => {
                face.cursor = Some((whole(cursor.day), from.into(), until.into()));
                face.cursor_spoken = format!(
                    "{}, {}. Free.",
                    words.calendar.long_date(day.day),
                    words.clock(from)
                );
            }
            On::Day => {
                face.cursor = Some((whole(cursor.day), 0, 0));
                face.cursor_spoken = words.day(day);
            }
            On::Event(_) | On::More(_) | On::MoreBars => {}
        }
    }

    /// What there is in place of the calendar, when there is nothing of it here.
    fn page(&self, view: &ShownView, face: &mut Face) {
        match view.known {
            Known::Loading => {}
            Known::Current | Known::AsOf { .. } => face.state = "ready",
            Known::Unavailable { offline } => {
                face.state = "offline";
                face.page_title = "Your calendar isn't on this computer yet";
                (face.page_note, face.page_action) = if offline {
                    ("It loads when you're back online.".to_owned(), "Try again")
                } else {
                    self.why(view)
                };
            }
            Known::NoCalendar => {
                face.state = "none";
                face.page_title = "None of your accounts has a calendar";
                "Mail works as before. A calendar comes with a Microsoft 365, Outlook.com or Google \
                 account, or from a CalDAV server."
                    .clone_into(&mut face.page_note);
                face.page_action = "Add a calendar account";
            }
        }
    }

    /// Why nothing could be read, though there is a connection. What the user can do comes first.
    fn why(&self, view: &ShownView) -> (String, &'static str) {
        let of = |trouble| view.troubles.iter().find(move |one| one.trouble == trouble);
        if of(Trouble::KeyringLocked).is_some() {
            return ("Your keyring is locked.".to_owned(), "Try again");
        }
        // Signing in is offered by the bar above the page.
        if let Some(account) = of(Trouble::SignInAgain) {
            return (format!("{}.", self.data.needs_words(account.account)), "");
        }
        if let Some(account) = of(Trouble::Forbidden) {
            let name = self.data.name(account.account);
            let text = format!(
                "{name} doesn't let my-mail use its calendar: your organisation decides that."
            );
            return (text, "Try again");
        }
        if let Some(account) = of(Trouble::NoAnswer) {
            let name = self.data.name(account.account);
            return (
                format!("The calendar server of {name} doesn't answer."),
                "Try again",
            );
        }
        // Offline has words of its own, and an account without a calendar is no trouble.
        (String::new(), "Try again")
    }

    /// The accounts whose calendars stand still until one signs in, and the series something is missing of on these days.
    fn bars(&self, view: &ShownView, words: &Words<'_>) -> Vec<Bar> {
        let as_of = match view.known {
            Known::AsOf { read_at, .. } => {
                format!(" This is as of {}.", words.calendar.time(read_at))
            }
            _ => String::new(),
        };
        let signed_out = view
            .troubles
            .iter()
            .filter(|trouble| trouble.trouble == Trouble::SignInAgain)
            .map(|trouble| Bar {
                id: trouble.account.to_string(),
                icon: "warning",
                actions: vec![BarAction::SignIn],
                text: format!(
                    "Sign in again to keep the calendars of {} up to date.{as_of}",
                    self.data.name(trouble.account)
                ),
            });
        let missed: Vec<&SeriesInPart> = self.missed_on(view, words.wall).collect();
        let often = match missed.as_slice() {
            [] => None,
            [one] => Some((
                words::in_part(one.title.as_str(), one.missing, words),
                BarAction::ShowEvent,
            )),
            several => Some((
                format!(
                    "{} series aren't shown in full, because they repeat very often.",
                    several.len()
                ),
                BarAction::ShowWhich,
            )),
        };
        let cut = self.cut.iter().filter_map(|after| {
            let account = self.data.account(after.account)?;
            Some(Bar {
                id: format!("{SPLIT}{}", after.id),
                icon: "warning",
                text: calendar_since::bar(after, account.kind)?,
                actions: vec![BarAction::ShowWhat, BarAction::Dismiss],
            })
        });
        signed_out
            .chain(cut)
            .chain(often.map(|(text, action)| Bar {
                id: OFTEN.to_owned(),
                icon: "info",
                text,
                actions: vec![action],
            }))
            .collect()
    }

    /// The series of which meetings can be missing on the days of this view.
    fn missed_on(&self, view: &ShownView, wall: &Wall) -> impl Iterator<Item = &SeriesInPart> {
        let days = view.days.first().zip(view.days.last());
        let days = days.map(|(first, last)| (first.day, last.day));
        self.in_part.iter().filter(move |one| {
            days.is_some_and(|(first, last)| match one.missing {
                MissingMeetings::After(until) => words::day_it_begins(until, wall) < last,
                MissingMeetings::Among(from, until) => {
                    day_of(from) <= last && day_of(until) >= first
                }
            })
        })
    }

    // ----- What the user does -----

    /// Asks for days; nothing before it is known what has room.
    fn ask(&mut self, view: View, goal: Goal) {
        // The calendar comes to the screen for an event, or gets another room before that was shown.
        let (view, goal) = match (&self.came_for, goal) {
            (Some((_, day)), Goal::Here) => (View::Day, Goal::Day(*day)),
            _ => (view, goal),
        };
        if goal != Goal::Here
            && self
                .came_for
                .as_ref()
                .is_some_and(|(_, day)| goal != Goal::Day(*day))
        {
            self.came_for = None;
        }
        self.view = view;
        let Some(fits) = self.fits.filter(|_| self.is_seen) else {
            return;
        };
        self.request += 1;
        self.effects.push(Effect::Send(CalendarCommand::Show {
            request: self.request,
            view,
            goal,
            fits,
        }));
    }

    fn send(&mut self, command: CalendarCommand) {
        self.effects.push(Effect::Send(command));
    }

    pub(crate) fn set_shown(&mut self, is_seen: bool) {
        if self.is_seen == is_seen {
            return;
        }
        self.is_seen = is_seen;
        self.said = "";
        if is_seen {
            self.reveals = true;
            self.ask(self.view, Goal::Here);
        } else {
            self.pull = None;
            self.send(CalendarCommand::Hide);
        }
    }

    pub(crate) fn set_room(&mut self, days: i32, columns: i32, lines: i32, narrow: bool) {
        let count = |number: i32| usize::try_from(number).unwrap_or(0).max(1);
        let fits = Fits {
            days: count(days),
            columns: u8::try_from(count(columns)).unwrap_or(u8::MAX),
            month: if narrow {
                Room::Marks
            } else {
                Room::Lines(count(lines))
            },
        };
        self.narrow = narrow;
        if narrow {
            self.marks = count(lines);
        }
        if self.fits.replace(fits) != Some(fits) {
            self.ask(self.view, Goal::Here);
        }
    }

    pub(crate) fn show_view(&mut self, id: &str) {
        if let Some(view) = words::view_of(id) {
            self.reveals = true;
            // The agenda is always the coming days, whatever was shown before.
            let goal = if view == View::Agenda {
                Goal::Today
            } else {
                Goal::Here
            };
            self.ask(view, goal);
        }
    }

    pub(crate) fn go(&mut self, step: i32, by: By) {
        if self.view == View::Agenda {
            return;
        }
        let direction = if step < 0 {
            Direction::Earlier
        } else {
            Direction::Later
        };
        self.ask(self.view, Goal::Go { direction, by });
    }

    pub(crate) fn go_today(&mut self) {
        self.reveals = true;
        self.ask(self.view, Goal::Today);
    }

    /// Another day was named. The agenda has no other days: it gives way to the day.
    pub(crate) fn go_to(&mut self, day: Day) {
        self.reveals = true;
        let view = if self.view == View::Agenda {
            View::Day
        } else {
            self.view
        };
        self.ask(view, Goal::Day(day));
    }

    /// Ctrl + and Ctrl -: false when it is as tall or as low as it gets.
    pub(crate) fn taller(&mut self, step: i32) -> bool {
        let height = if step > 0 {
            (self.height + 1).min(HEIGHTS.len() - 1)
        } else {
            self.height.saturating_sub(1)
        };
        std::mem::replace(&mut self.height, height) != height
    }

    /// `screen` is how many minutes of the day are on it.
    pub(crate) fn press(&mut self, direction: &str, screen: i32) {
        let press = match direction {
            "up" => Press::Up,
            "down" => Press::Down,
            "left" => Press::Left,
            "right" => Press::Right,
            "home" => Press::Home,
            "end" => Press::End,
            "page-up" => Press::PageUp,
            "page-down" => Press::PageDown,
            "next-event" => Press::NextEvent,
            "previous-event" => Press::PreviousEvent,
            _ => return,
        };
        let screen = u16::try_from(screen)
            .ok()
            .filter(|minutes| *minutes > 0)
            .map_or(SOME_HOURS, |minutes| minutes.min(DAY_MINUTES));
        self.send(CalendarCommand::Press { press, screen });
    }

    /// Makes the free time that is chosen longer or shorter.
    pub(crate) fn stretch(&mut self, step: i32, calendar: &Calendar, wall: &Wall) {
        // On an event the same keys change the event.
        if self.is_held() || self.chosen_key().is_some() {
            let what = if step > 0 { "longer" } else { "shorter" };
            self.nudge(what, calendar, wall);
            return;
        }
        self.send(CalendarCommand::Stretch { longer: step > 0 });
    }

    /// The day in a place of the view.
    fn day_at(&self, day: usize) -> Option<Day> {
        Some(self.shown.as_ref()?.days.get(day)?.day)
    }

    /// A press on a piece: it is chosen; on "+2" its day opens.
    pub(crate) fn open(&mut self, row: usize) {
        self.press_on(row, Effect::Look);
    }

    /// A double click, or `Ctrl+O`: the event has a window of its own. What was written and not sent has its form, and what is known only from
    /// the agenda before its calendar is read, or only as time that is taken, has nothing to fill a window with.
    pub(crate) fn open_window(&mut self, row: usize) {
        let is_only_busy = self
            .pieces
            .get(row)
            .and_then(|piece| match &piece.key {
                PieceKey::Bar(key, _) | PieceKey::Timed(key, _) => self.row_of(key),
                _ => None,
            })
            .is_some_and(|row| self.editing.is_only_busy(row));
        self.press_on(row, |key, row| match key {
            Key::Stored { .. } if !is_only_busy => Effect::Window(key),
            key => Effect::Look(key, row),
        });
    }

    fn press_on(&mut self, row: usize, shows: impl FnOnce(Key, i32) -> Effect) {
        let Some(piece) = self.pieces.get(row) else {
            return;
        };
        let on = piece.week * 7 + piece.day;
        let Some(day) = self.day_at(on) else {
            return;
        };
        let event = match &piece.key {
            PieceKey::Bar(key, _) | PieceKey::Timed(key, _) => Some(key.clone()),
            _ => None,
        };
        let (pointed, opens) = match &piece.key {
            PieceKey::Bar(key, _) | PieceKey::Timed(key, _) => {
                let key = key.clone();
                (Pointed::Event { key, day }, false)
            }
            PieceKey::More(_, place) => {
                let place = *place;
                (Pointed::More { day, place }, true)
            }
            PieceKey::MoreBars(_) => (Pointed::MoreBars(day), true),
            // It is being moved or written, and is no event to open.
            PieceKey::Floating => return,
        };
        self.send(CalendarCommand::Point(pointed));
        if let Some(key) = event {
            self.effects.push(shows(key, whole(row)));
        }
        if opens {
            self.list_day(day, true);
        }
    }

    fn list_day(&mut self, day: Day, at_piece: bool) {
        self.send(CalendarCommand::ListDay { day: Some(day) });
        self.effects.push(Effect::ListDay(day, at_piece));
    }

    /// `Enter`: the day of a "more", or of a narrow month; the quick look at an event; and a new event at a free time.
    pub(crate) fn open_chosen(&mut self, calendar: &Calendar, wall: &Wall) {
        let Some(cursor) = self.shown.as_ref().and_then(|view| view.chosen) else {
            return;
        };
        let Some(day) = self.day_at(cursor.day) else {
            return;
        };
        match cursor.on {
            On::More(_) | On::MoreBars => self.list_day(day, true),
            On::Day | On::Event(_) if self.has_marks() => self.list_day(day, false),
            On::Event(_) => {
                if let (Some(key), Some(row)) = (self.chosen_key(), self.current) {
                    self.effects.push(Effect::Look(key, whole(row)));
                }
            }
            On::Free { .. } | On::Day => self.begin_new("", None, calendar, wall),
        }
    }

    /// A press on free time; the time goes with the pointer until it is let go.
    pub(crate) fn press_time(&mut self, day: i32, minute: i32) {
        let Some(day) = usize::try_from(day).ok().and_then(|day| self.day_at(day)) else {
            return;
        };
        let from = minute_of(minute);
        self.pull = Some(Pull {
            day,
            from,
            until: from,
        });
        self.send(CalendarCommand::Point(Pointed::Free {
            day,
            from,
            until: from,
        }));
    }

    pub(crate) fn pull_time(&mut self, minute: i32) {
        // Free time is on one day: the one it was pressed on.
        if let Some(pull) = &mut self.pull {
            pull.until = minute_of(minute);
            let Pull { day, from, until } = *pull;
            self.send(CalendarCommand::Point(Pointed::Free { day, from, until }));
        }
    }

    /// The time that was pressed or pulled over is that of a new event.
    pub(crate) fn release_time(&mut self, calendar: &Calendar, wall: &Wall) {
        if let Some(Pull { day, from, until }) = self.pull.take() {
            let (from, until) = half_hours(from, until);
            let time = OccurrenceTime::Timed(
                editing::moment(day, from, wall),
                editing::moment(day, until, wall),
            );
            self.begin_new("", Some(time), calendar, wall);
        }
    }

    /// The press was taken away: nothing begins.
    pub(crate) fn let_go_time(&mut self) {
        self.pull = None;
    }

    /// A click on the free room of a day in a month.
    pub(crate) fn press_day(&mut self, day: i32) {
        let Some(day) = usize::try_from(day).ok().and_then(|day| self.day_at(day)) else {
            return;
        };
        self.send(CalendarCommand::Point(Pointed::Day(day)));
        if self.has_marks() {
            self.list_day(day, false);
        } else {
            let time = OccurrenceTime::AllDay(day, day.plus(1));
            self.effects.push(Effect::Quick(time, String::new()));
        }
    }

    /// The pointer or a finger chose a day of a month, and nothing opens.
    pub(crate) fn choose_day(&mut self, day: i32) {
        if let Some(day) = usize::try_from(day).ok().and_then(|day| self.day_at(day)) {
            self.send(CalendarCommand::Point(Pointed::Day(day)));
        }
    }

    /// Its number was pressed: the day alone.
    pub(crate) fn open_day(&mut self, day: i32) {
        if let Some(day) = usize::try_from(day).ok().and_then(|day| self.day_at(day)) {
            self.show_day(day);
        }
    }

    pub(crate) fn show_day(&mut self, day: Day) {
        self.reveals = true;
        self.ask(View::Day, Goal::Day(day));
    }

    /// Shows an event on its day and chooses it, now or as soon as the calendar is on the screen.
    pub(crate) fn show_chosen(&mut self, key: Key, day: Day) {
        self.came_for = Some((key, day));
        self.show_day(day);
    }

    pub(crate) fn page_acted(&mut self) {
        match self.shown.as_ref().map(|view| view.known) {
            Some(Known::NoCalendar) => self.effects.push(Effect::AddAccount),
            Some(_) => self.send(CalendarCommand::Refresh),
            None => {}
        }
    }

    /// A button of a bar: "Sign in" for an account, "Show event" or "Show which" for series, "Show what" or "Dismiss" for one that was cut.
    /// The lines of the menu it opens, if it has one.
    pub(crate) fn bar_acted(
        &mut self,
        bar: &str,
        action: &str,
        wall: &Wall,
    ) -> Option<Vec<(String, String)>> {
        if let Some(id) = bar.strip_prefix(SPLIT) {
            let one = self.cut.iter().find(|one| one.id.to_string() == id)?;
            let id = one.id;
            if action == BarAction::ShowWhat.id() {
                self.effects.push(Effect::ShowWhat(id));
            } else if action == BarAction::Dismiss.id() {
                self.cut.retain(|one| one.id != id);
                self.send(CalendarCommand::SeenCut { id });
            }
            return None;
        }
        if bar == OFTEN {
            let view = self.shown.as_ref()?;
            let missed: Vec<(EventId, String)> = self
                .missed_on(view, wall)
                .map(|one| (one.event, words::name_of(one.title.as_str())))
                .collect();
            if let [(event, _)] = missed.as_slice() {
                self.effects.push(window_of(*event));
                return None;
            }
            self.menu_of_series = missed.iter().map(|(event, _)| *event).collect();
            let lines = missed.into_iter().enumerate();
            return Some(
                lines
                    .map(|(at, (_, title))| (format!("{SERIES}{at}"), title))
                    .collect(),
            );
        }
        let account = self.shown.as_ref().and_then(|view| {
            let mut troubles = view.troubles.iter().map(|trouble| trouble.account);
            troubles.find(|account| account.to_string() == bar)
        });
        if let Some(account) = account {
            self.effects.push(Effect::SignIn(account));
        }
        None
    }
}

fn minute_of(minute: i32) -> u16 {
    u16::try_from(minute.clamp(0, DAY_MINUTES.into())).unwrap_or(0)
}

#[cfg(test)]
#[path = "calendar_view_tests.rs"]
mod tests;
