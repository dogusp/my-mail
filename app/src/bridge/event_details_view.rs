//! What `EventDetails` shows of one event (ARCHITECTURE §9.14, DESIGN §3.28), in the quick look, in a window of its own or beside the results of a
//! search, and what can be done with it.
//! What is offered is the core's to say (`Allowed`). Plain Rust, tested without Qt.
//!
//! Titles, names, places and words are what others wrote, and are shown as plain text.

use std::collections::HashMap;

use my_mail_core::calendar::{
    Act, After, Answer, Asks, AttendeeKind, CalendarCommand, CalendarEvent, ClaimedAddress, Deed,
    Deletes, Details, Edits, EventKind, FileAct, Invited, Key, Looked, Marked, Meaning, Moves,
    Moving, Privacy, Reminders, Reply, Stands, WaitingChange, Wall, WhyNot,
};
use my_mail_core::commands::{KeyPlace, place_key};
use my_mail_core::{
    AccountId, CalendarId, CalendarTime, CategoryName, Chosen, Countdown, EventPhase, FileChoice,
    Mailbox, OccurrenceTime, ParentWindow, Place, Recipient, Subject, Timestamp,
};

use super::agenda_text;
use super::calendar_change::{About, Resolve};
use super::calendar_change_text::{
    self, Doing, Route, Told, and_tell_them, not_cancelled, people, quoted, repeats_until,
    unsure_cancelled, why_not, why_stopped,
};
use super::calendar_text::{self, shape};
use super::calendar_view::editing::Line;
use super::event_desk::Opening;
use super::event_files_view::{FileCard, FilesView};
use super::event_form_text::{reminder_text, show_as};
use super::event_windows_view::QUICK;
use super::meeting_proposal_view::OfCalendar;
use super::message_text::letters;
use super::reading_view::Notice;
use super::when::Calendar;

/// A line with its icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fact {
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) tone: &'static str,
}

/// A button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Button {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) keys: &'static str,
    /// What it leads to, for its description.
    pub(crate) note: &'static str,
}

/// What has to be said over the event, and what one can do about it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Said {
    /// Over the words; empty for none.
    pub(crate) title: &'static str,
    pub(crate) text: String,
    pub(crate) actions: Vec<Button>,
}

/// Somebody in the meeting, where the whole event is shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Person {
    pub(crate) name: String,
    pub(crate) initials: String,
    /// `organiser`, `accepted`, `tentative`, `declined` or `none`; empty for the row that counts the others.
    pub(crate) answer: &'static str,
    pub(crate) answer_text: &'static str,
    pub(crate) optional: bool,
    /// What they wrote with their answer, in quotes.
    pub(crate) words: String,
    pub(crate) spoken: String,
    /// Empty for the user, and where there is none.
    pub(crate) address: String,
}

/// A line under the people: "Shows as", "Busy".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Setting {
    pub(crate) label: &'static str,
    pub(crate) value: String,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    /// The colour of a category.
    pub(crate) dot: &'static str,
}

/// What belongs to the account of the event and not to the event.
#[derive(Debug, Clone, Default)]
pub(crate) struct Whose {
    /// "Work".
    pub(crate) name: String,
    /// The user's own address there.
    pub(crate) address: String,
    pub(crate) colours: HashMap<CategoryName, &'static str>,
    /// What a move of the event names.
    pub(crate) route: Route,
}

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) title: String,
    pub(crate) struck: bool,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    /// Its name and its colour.
    pub(crate) categories: Vec<(String, &'static str)>,
    pub(crate) facts: Vec<Fact>,
    pub(crate) preview: String,
    /// All that is written; empty in the quick look, as the five after it are.
    pub(crate) description: String,
    pub(crate) people_text: String,
    pub(crate) people: Vec<Person>,
    pub(crate) remind: &'static str,
    pub(crate) settings: Vec<Setting>,
    pub(crate) files: Vec<FileCard>,
    pub(crate) notice: Said,
    pub(crate) actions: Vec<Button>,
    pub(crate) foot: Vec<Button>,
    pub(crate) spoken: String,
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    /// Another event is shown.
    Replaced,
    /// There is nothing more to look at.
    Finished,
    Announce(&'static str),
    /// The same about something that has a name.
    Say(String),
    /// Where a file is to be saved is asked, by the number of the question.
    Choose(u64, FileChoice),
    Tell(Notice),
    /// Something is done with the event, from the quick look: a question about it stands at the event in the calendar.
    Perform(Key, Act, Doing),
    /// The same from its own window or its page, where the question about it stands too: the calendar may show other days. The time is the
    /// event's, for its day.
    Ask(Act, Box<About>, OccurrenceTime),
    /// A copy of it, by its title, goes into the calendar for new events.
    CopyEvent(Key, String),
    /// The panel for proposing another time for it.
    Propose(Box<OfCalendar>),
    /// About a change of it that stopped.
    Resolve(Box<WaitingChange>, Resolve),
    /// People are told by mail. What has to be asked about that is asked where this event is shown.
    Mail(CalendarCommand),
    /// The calendars it can go to, and whether this object does it: a page and a window do.
    ChooseCalendar(Key, CalendarId, bool),
    /// The form of the event.
    Form(Opening),
    /// Its own window.
    Window(Key),
    Copy(String),
    Open(String),
    Write {
        account: AccountId,
        to: Vec<Recipient>,
        subject: Subject,
    },
}

/// So much of the description is read into the quick look, which shows three lines.
const PREVIEW: usize = 400;

const fn button(
    id: &'static str,
    text: &'static str,
    icon: &'static str,
    kind: &'static str,
) -> Button {
    Button {
        id,
        text,
        icon,
        kind,
        keys: "",
        note: "",
    }
}

/// The event that is looked at.
#[derive(Debug)]
pub(crate) struct EventLogic {
    /// Its number among the core's looks: [`QUICK`], or that of a window.
    look: u64,
    /// It fills a page beside the results of a search, which stays where it is.
    is_page: bool,
    key: Option<Key>,
    details: Option<Box<Details>>,
    is_gone: bool,
    /// The user takes it out of the calendar or moves it, from its window: when it is gone the window goes too.
    leaves: bool,
    waiting: Vec<WaitingChange>,
    files: FilesView,
    effects: Vec<Effect>,
}

impl Default for EventLogic {
    fn default() -> Self {
        Self {
            look: QUICK,
            is_page: false,
            key: None,
            details: None,
            is_gone: false,
            leaves: false,
            waiting: Vec::new(),
            files: FilesView::default(),
            effects: Vec::new(),
        }
    }
}

impl EventLogic {
    /// What the window of this number shows from its start on. It opens later than the core told of what waits.
    pub(crate) fn in_window(look: u64, key: Key, waiting: Vec<WaitingChange>) -> Self {
        let mut logic = Self {
            look,
            waiting,
            ..Self::default()
        };
        logic.look(key);
        logic
    }

    pub(crate) const fn number(&self) -> u64 {
        self.look
    }

    const fn has_window(&self) -> bool {
        self.look != QUICK
    }

    /// The whole event is shown, and not the quick look, which closes once something is done in it.
    const fn is_whole(&self) -> bool {
        self.has_window() || self.is_page
    }

    fn is_done(&mut self) {
        if !self.is_whole() {
            self.effects.push(Effect::Finished);
        }
    }

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The account whose colours the categories have.
    pub(crate) fn account(&self) -> Option<AccountId> {
        self.details.as_ref().map(|details| details.account)
    }

    /// Looks at this event from now on. The one before goes at once, so that nobody presses a button of it.
    pub(crate) fn look(&mut self, key: Key) {
        if self.key.as_ref() != Some(&key) {
            self.details = None;
            self.files = FilesView::default();
        }
        self.is_gone = false;
        self.leaves = false;
        self.is_page = false;
        self.key = Some(key.clone());
        self.effects.push(Effect::Send(CalendarCommand::LookAt {
            look: self.look,
            key: Some(key),
        }));
        // The quick look shows none, and nobody is asked for them.
        if self.has_window() {
            self.file(FileAct::List);
        }
    }

    fn file(&mut self, act: FileAct) {
        self.effects.push(Effect::Send(CalendarCommand::Files {
            look: self.look,
            act,
        }));
    }

    /// The same for the page beside the results of a search.
    pub(crate) fn look_in_full(&mut self, key: Key) {
        self.look(key);
        self.is_page = true;
        self.file(FileAct::List);
    }

    pub(crate) fn close(&mut self) {
        if self.key.take().is_some() {
            self.details = None;
            self.files = FilesView::default();
            self.effects.push(Effect::Send(CalendarCommand::LookAt {
                look: self.look,
                key: None,
            }));
        }
        self.is_gone = false;
    }

    /// Takes in an event; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &CalendarEvent) -> bool {
        match event {
            CalendarEvent::Changes(waiting) => self.waiting.clone_from(waiting),
            // Those of another event may still be on their way when this one is not here yet.
            CalendarEvent::Files { look, files }
                if *look == self.look && self.details.is_some() =>
            {
                self.files.hear(files);
            }
            CalendarEvent::File { look, file, state } if *look == self.look => {
                if let Some(words) = self.files.tell(file, state) {
                    self.effects.push(Effect::Say(words));
                }
            }
            CalendarEvent::Looked { look, looked } if *look == self.look && self.key.is_some() => {
                match looked {
                    // The answer to a look before this one.
                    Looked::At(details) if self.key.as_ref() != Some(&details.key) => return false,
                    Looked::At(details) => {
                        let is_first = self.details.is_none();
                        self.is_gone = false;
                        self.details = Some(details.clone());
                        if is_first {
                            self.effects.push(Effect::Replaced);
                        }
                    }
                    Looked::NotReadYet => {}
                    Looked::Gone => {
                        self.details = None;
                        self.is_gone = true;
                        // What the user did themselves is said by its toast.
                        if !self.leaves {
                            self.effects.push(Effect::Announce(
                                "This meeting isn't in your calendar any more.",
                            ));
                        }
                        // Without the user's doing a window doesn't vanish: it says why it is empty.
                        if self.leaves || !self.has_window() {
                            self.effects.push(Effect::Finished);
                        }
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// The change of this event that waits for a decision.
    fn stopped(&self) -> Option<&WaitingChange> {
        self.of_this()
            .find(|change| !matches!(change.stands, Stands::OnItsWay { .. }))
    }

    /// The move this event is on.
    fn on_its_way(&self) -> Option<(&WaitingChange, &Moving)> {
        self.of_this()
            .filter(|change| matches!(change.stands, Stands::OnItsWay { .. }))
            .find_map(|change| Some((change, change.moved.as_ref()?)))
    }

    /// The move the notice over the event is about.
    pub(crate) fn moved(&self) -> Option<&Moving> {
        match self.stopped() {
            Some(change) => change.moved.as_ref(),
            None => self.on_its_way().map(|(_, moved)| moved),
        }
    }

    /// The changes of this event. A series is moved with all its meetings.
    fn of_this(&self) -> impl Iterator<Item = &WaitingChange> {
        self.waiting.iter().filter(|change| {
            let Some(key) = &self.key else {
                return false;
            };
            match (&change.moved, key) {
                (Some(moved), Key::Stored { event, .. }) => moved.events.contains(event),
                _ => change.key.as_ref() == Some(key),
            }
        })
    }

    pub(crate) fn face(&self, calendar: &Calendar, wall: &Wall, whose: &Whose) -> Face {
        let Some(details) = &self.details else {
            return Face {
                state: if self.is_gone { "gone" } else { "none" },
                ..Face::default()
            };
        };
        let event = &details.event;
        let title = agenda_text::title(event.title.as_str(), event.privacy != Privacy::Normal);
        let mut facts = facts(details, calendar, wall);
        let mut rest = Face::default();
        if self.is_whole() {
            // The people have rows of their own there; in a window the reminder has one too.
            facts.retain(|fact| fact.icon != "people");
            rest = in_full(details, whose);
            rest.files = self.files.cards();
        }
        if self.has_window() {
            facts.retain(|fact| fact.icon != "bell");
        }
        let mut spoken = vec![title.clone()];
        spoken.extend(facts.iter().map(|fact| fact.text.clone()));
        let words = details.words.as_deref().unwrap_or_default().trim();
        Face {
            state: "event",
            title,
            struck: details.meaning == Meaning::Cancelled,
            shape: shape(details.look.shape),
            colour: details.look.colour(),
            categories: event
                .categories
                .iter()
                .map(|name| {
                    let colour = whose.colours.get(name).copied().unwrap_or_default();
                    (name.as_str().to_owned(), colour)
                })
                .collect(),
            facts,
            preview: words.chars().take(PREVIEW).collect(),
            notice: match self.stopped() {
                Some(change) => {
                    not_moved(change, details, whose, calendar).unwrap_or_else(|| notice(change))
                }
                None => were_they_told(details)
                    .or_else(|| was_held_back(details))
                    .or_else(|| self.on_its_way().map(|(_, moved)| being_moved(moved)))
                    .unwrap_or_default(),
            },
            actions: actions(details, !self.is_whole()),
            // Of what only says when somebody is busy its own window would say no more.
            foot: foot(
                details,
                self.is_whole(),
                self.has_window(),
                !details.is_only_busy,
            ),
            spoken: format!("{}.", spoken.join(". ")),
            ..rest
        }
    }

    // ----- Its files -----

    /// A click on the card of a file.
    pub(crate) fn open_file(&mut self, index: usize, window: ParentWindow) {
        if let Some(act) = self.files.open(index, window) {
            self.file(act);
        }
    }

    pub(crate) fn save_file(&mut self, index: usize) {
        if let Some((request, choice)) = self.files.save(index) {
            self.effects.push(Effect::Choose(request, choice));
        }
    }

    pub(crate) fn retry_file(&mut self, index: usize, window: ParentWindow) {
        if let Some(act) = self.files.retry(index, window) {
            self.file(act);
        }
    }

    /// What the user did in the file chooser.
    pub(crate) fn chosen(&mut self, request: u64, chosen: &Chosen) {
        match self.files.chosen(request, chosen) {
            Some(Ok(act)) => self.file(act),
            Some(Err(words)) => self
                .effects
                .push(Effect::Tell(Notice::error(words.to_owned()))),
            None => {}
        }
    }

    // ----- What the user does -----

    pub(crate) fn act(&mut self, id: &str) {
        let resolves = match id {
            "keep" | "again" => Some(Resolve::GoOn),
            "let-go" => Some(Resolve::LetGo),
            "got-it" if self.stopped().is_some() => Some(Resolve::LetGo),
            _ => None,
        };
        if let Some(how) = resolves {
            if let Some(change) = self.stopped().cloned() {
                self.effects.push(Effect::Resolve(Box::new(change), how));
                self.is_done();
            }
            return;
        }
        if id == "got-it" {
            let late = self.on_its_way().filter(|(_, moved)| moved.is_late);
            let seen = late.map(|(change, _)| CalendarCommand::SeenLate { id: change.id });
            self.effects.extend(seen.map(Effect::Send));
            return;
        }
        let Some(details) = self.details.clone() else {
            return;
        };
        let key = details.key.clone();
        match id {
            "send-by-mail" | "leave-it" | "send-anyway" | "leave-untold" => {
                self.act_on_people(id, &details);
            }
            "join" => {
                if let Some(link) = details.join_link() {
                    self.effects.push(Effect::Open(link.to_owned()));
                }
            }
            "copy-link" => {
                if let Some(link) = details.join_link() {
                    self.effects.push(Effect::Copy(link.to_owned()));
                }
            }
            "accept" => self.answer(&details, Answer::Accepted),
            "maybe" => self.answer(&details, Answer::Tentative),
            "decline" => self.answer(&details, Answer::Declined),
            "propose" => self.propose(&details),
            "delete" | "remove" if details.allowed.deletes == Deletes::Decline => {
                self.answer(&details, Answer::Declined);
            }
            "delete" | "remove" | "cancel-meeting"
                if details.allowed.deletes != Deletes::Nothing =>
            {
                let act = Act::Delete {
                    key,
                    note: String::new(),
                };
                self.leaves = self.has_window();
                self.perform(&details, act, Doing::Delete);
            }
            "copy" if details.allowed.copies => {
                self.is_done();
                let title = details.event.title.as_str().to_owned();
                self.effects.push(Effect::CopyEvent(key, title));
            }
            "window" if !self.has_window() && !details.is_only_busy => {
                self.is_done();
                self.effects.push(Effect::Window(key));
            }
            "edit" if details.allowed.edits != Edits::Nothing => {
                self.is_done();
                self.effects.push(Effect::Form(Opening::Edit {
                    key,
                    title: details.event.title.as_str().to_owned(),
                }));
            }
            "move" => {
                self.effects.push(Effect::ChooseCalendar(
                    key,
                    details.calendar,
                    self.is_whole(),
                ));
            }
            "reply" | "mail-everyone" | "remind" => {
                let to = match id {
                    "remind" => unanswered(&details),
                    id => recipients(&details, id == "reply"),
                };
                if !to.is_empty() {
                    self.is_done();
                    self.effects.push(Effect::Write {
                        account: details.account,
                        to,
                        subject: details.event.title.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    /// What the user says about people who may not have been told, or were not.
    fn act_on_people(&mut self, id: &str, details: &Details) {
        match id {
            // The notice goes when the core says that it is over.
            "send-by-mail" => {
                if let Some(id) = doubtful(details)
                    .filter(|one| one.can_mail)
                    .map(|one| one.id)
                {
                    self.effects
                        .push(Effect::Mail(CalendarCommand::TellByMail { id }));
                }
            }
            // The notice named them, and why: this is the answer to it.
            "send-anyway" => {
                if let Some((id, agreed)) = held_back(details) {
                    self.effects
                        .push(Effect::Mail(CalendarCommand::TellReadably { id, agreed }));
                }
            }
            "leave-untold" => {
                if let Some((id, _)) = held_back(details) {
                    self.effects
                        .push(Effect::Send(CalendarCommand::Seen { id }));
                }
            }
            "leave-it" => {
                let leave = match (doubtful(details), &details.key) {
                    (Some(after), _) => Some(CalendarCommand::Seen { id: after.id }),
                    // Nobody knows what the change was: there is nothing that could be sent.
                    (None, Key::Stored { event, .. }) if details.told_unknown => {
                        Some(CalendarCommand::LeaveUntold { event: *event })
                    }
                    _ => None,
                };
                self.effects.extend(leave.map(Effect::Send));
            }
            _ => {}
        }
    }

    fn answer(&mut self, details: &Details, answer: Answer) {
        if !details.allowed.answers {
            return;
        }
        let act = Act::Answer {
            key: details.key.clone(),
            reply: Reply::new(answer),
        };
        // Where a declined one leaves the calendar, its window goes with it.
        self.leaves = self.has_window() && answer == Answer::Declined;
        self.perform(details, act, Doing::Answer(answer, organiser(details)));
    }

    /// Opens the panel, at the event in the calendar or in its own window.
    fn propose(&mut self, details: &Details) {
        let Some((start, end)) = proposable(details) else {
            return;
        };
        // The panel has all it needs with it.
        self.is_done();
        self.effects.push(Effect::Propose(Box::new(OfCalendar {
            key: details.key.clone(),
            start,
            end,
            wanted: None,
            change: about(details, Doing::Propose(organiser(details))),
            window: self.has_window().then_some(self.look),
        })));
    }

    fn perform(&mut self, details: &Details, act: Act, doing: Doing) {
        if self.is_whole() {
            let about = about(details, doing);
            self.effects
                .push(Effect::Ask(act, Box::new(about), details.time));
        } else {
            // It closes first: a question about it stands at the event itself.
            self.effects.push(Effect::Finished);
            self.effects
                .push(Effect::Perform(details.key.clone(), act, doing));
        }
    }

    /// The calendar it goes to was chosen in its window or its page.
    pub(crate) fn move_to(&mut self, to: CalendarId, name: &str) {
        let Some(details) = self.details.clone() else {
            return;
        };
        let series = details.series.is_some() || matches!(details.event.kind, EventKind::Series(_));
        let doing = Doing::Move {
            to: name.to_owned(),
            series,
        };
        let key = details.key.clone();
        // At another account it is made anew: this one is gone then.
        self.leaves = self.has_window();
        self.perform(&details, Act::Move { key, to }, doing);
    }

    /// It was declined with another time in its window: where that takes it out of the calendar, the window goes with it.
    pub(crate) const fn declined(&mut self) {
        self.leaves = self.has_window();
    }

    /// Nothing came of what was asked for in its window.
    pub(crate) const fn stays(&mut self) {
        self.leaves = false;
    }

    /// `Ctrl+Shift+V`.
    pub(crate) fn move_to_calendar(&mut self) {
        let can = |details: &Details| details.allowed.moves != Moves::Nowhere;
        if self.details.as_deref().is_some_and(can) {
            self.act("move");
        }
    }

    /// The lines of "More".
    pub(crate) fn menu(&self) -> Vec<Line> {
        let Some(details) = &self.details else {
            return Vec::new();
        };
        let line = |id, text, keys, group| Line {
            id,
            text,
            keys,
            group,
            destructive: false,
        };
        let mut lines = Vec::new();
        // An answer can be another one later.
        if details.allowed.answers && has_answered(details) {
            lines.push(line("accept", "Accept", "", "1"));
            lines.push(line("maybe", "Maybe", "", "1"));
            lines.push(line("decline", "Decline", "", "1"));
        }
        // In its own window and on its page it stands in the bar.
        if !self.is_whole() && has_answered(details) && proposable(details).is_some() {
            lines.push(line("propose", "Propose a new time", "", "1"));
        }
        if details.allowed.edits != Edits::Nothing && !edits_first(details) {
            lines.push(line("edit", "Edit", "", "2"));
        }
        if details.allowed.moves != Moves::Nowhere {
            let keys = place_key(KeyPlace::Calendar, "move-to-calendar");
            lines.push(line("move", "Move to a calendar…", keys, "2"));
        }
        lines
    }
}

/// Whether "Edit" stands in the foot: with one's own, unless it is time to join. Elsewhere it is under More, as only one's own part of it can
/// be changed.
fn edits_first(details: &Details) -> bool {
    let is_joined = details.joins && details.join_link().is_some();
    details.allowed.edits == Edits::All && !is_joined
}

/// What the sentences about a change of it need; its day is added where the user's clock is known.
fn about(details: &Details, doing: Doing) -> About {
    About {
        title: details.event.title.as_str().to_owned(),
        calendar: Some(details.calendar),
        doing,
        day: None,
        dropped: None,
        row: -1,
    }
}

/// From when to when it is, where the user can propose another time for it: the core says whether.
fn proposable(details: &Details) -> Option<(Timestamp, Timestamp)> {
    match details.time {
        OccurrenceTime::Timed(start, end) if details.allowed.proposes => Some((start, end)),
        _ => None,
    }
}

fn has_answered(details: &Details) -> bool {
    details
        .event
        .answer
        .is_some_and(|answer| answer != Answer::None)
}

/// The name of whoever invited; empty when nobody says it.
fn organiser(details: &Details) -> String {
    let organiser = details.event.organizer.as_ref();
    organiser.map_or_else(String::new, |who| who.label().to_owned())
}

/// Whoever invited, or everybody in it but the user. Those without an address that mail can be sent to are left out, as a room is.
fn recipients(details: &Details, organiser_only: bool) -> Vec<Recipient> {
    let event = &details.event;
    let organiser = event.organizer.iter().filter(|_| !event.is_own);
    let guests = guests(details).filter(|_| !organiser_only);
    organiser
        .chain(guests.map(|one| &one.who))
        .filter_map(recipient)
        .collect()
}

/// None where nothing can be sent.
pub(crate) fn recipient(who: &Mailbox) -> Option<Recipient> {
    let address = who.address.as_str().parse().ok()?;
    Some(Recipient::new(who.name.as_str(), address))
}

/// Everybody in it but its organiser and the rooms.
fn guests(details: &Details) -> impl Iterator<Item = &Invited> {
    let organiser = details.event.organizer.as_ref().map(|who| &who.address);
    details.event.people.iter().filter(move |one| {
        one.kind != AttendeeKind::Resource && Some(&one.who.address) != organiser
    })
}

/// Those who haven't answered in a meeting of the user's own that is not over.
fn unanswered(details: &Details) -> Vec<Recipient> {
    let is_open = details.event.is_own
        && details.meaning != Meaning::Cancelled
        && details.phase != EventPhase::Past;
    guests(details)
        .filter(|one| is_open && one.answer == Answer::None)
        .filter_map(|one| recipient(&one.who))
        .collect()
}

/// What the quick look has no room for: the words in full, the people, and its settings.
fn in_full(details: &Details, whose: &Whose) -> Face {
    let words = details.words.as_deref().unwrap_or_default().trim();
    Face {
        description: words.to_owned(),
        people_text: people_text(details),
        people: people_of(details, whose),
        remind: if unanswered(details).is_empty() {
            ""
        } else {
            "Remind those who haven't answered"
        },
        settings: settings(details, whose),
        ..Face::default()
    }
}

/// "You invited 5 people · 2 accepted", "Mara Lindqvist invited 4 people".
fn people_text(details: &Details) -> String {
    let count = guests(details).count() + details.event.unread_people;
    if details.event.is_own || count == 0 {
        return who(details);
    }
    let organiser = organiser(details);
    if !organiser.is_empty() {
        format!("{organiser} invited {}", people(count))
    } else if count == 1 {
        "1 person is invited".to_owned()
    } else {
        format!("{} are invited", people(count))
    }
}

/// So many people have a row; the others are counted.
const MOST_PEOPLE: usize = 100;

/// The organiser first, then the others as they are in the event. Rooms are no people.
fn people_of(details: &Details, whose: &Whose) -> Vec<Person> {
    let event = &details.event;
    if guests(details).next().is_none() && event.unread_people == 0 {
        return Vec::new();
    }
    let mine = ClaimedAddress::new(&whose.address).key();
    let is_mine = |who: &Mailbox| !mine.is_empty() && who.address.key() == mine;
    let organiser = event.organizer.iter().map(|who| {
        let is_me = event.is_own || is_mine(who);
        person(who, is_me, ("organiser", "Organiser"))
    });
    let mut rows: Vec<Person> = organiser
        .chain(guests(details).map(|one| {
            let is_me = is_mine(&one.who);
            // What the user said is known here before it is in the list of the people.
            let answer = event.answer.filter(|_| is_me).unwrap_or(one.answer);
            let mut row = person(&one.who, is_me, answer_words(answer));
            if one.kind == AttendeeKind::Optional {
                row.optional = true;
                row.spoken.push_str(", optional");
            }
            let note = one.note.trim();
            if !note.is_empty() {
                row.words = quoted(note);
                row.spoken = format!("{}. {note}", row.spoken);
            }
            row
        }))
        .collect();
    let more = rows.len().saturating_sub(MOST_PEOPLE) + event.unread_people;
    rows.truncate(MOST_PEOPLE);
    if more > 0 {
        let name = format!("{more} more");
        rows.push(Person {
            spoken: name.clone(),
            name,
            ..Person::default()
        });
    }
    rows
}

fn person(
    who: &Mailbox,
    is_me: bool,
    (answer, answer_text): (&'static str, &'static str),
) -> Person {
    let name = match who.label() {
        _ if is_me => "You",
        "" => "(Unknown)",
        label => label,
    };
    Person {
        name: name.to_owned(),
        initials: letters(who),
        answer,
        answer_text,
        spoken: format!("{name}, {answer_text}"),
        address: if is_me {
            String::new()
        } else {
            who.address.as_str().to_owned()
        },
        ..Person::default()
    }
}

const fn answer_words(answer: Answer) -> (&'static str, &'static str) {
    match answer {
        Answer::Accepted => ("accepted", "Accepted"),
        Answer::Tentative => ("tentative", "Maybe"),
        Answer::Declined => ("declined", "Declined"),
        Answer::None => ("none", "No answer yet"),
    }
}

/// Calendar, Shows as, Reminder, Category: those that are known.
fn settings(details: &Details, whose: &Whose) -> Vec<Setting> {
    let event = &details.event;
    let line = |label, value: String| Setting {
        label,
        value,
        ..Setting::default()
    };
    let calendar = format!("{} · {}", whose.name, details.calendar_name);
    let mut lines = vec![
        Setting {
            shape: shape(details.look.shape),
            colour: details.look.colour(),
            ..line("Calendar", calendar)
        },
        line("Shows as", show_as(event.show_as).to_owned()),
    ];
    // Which ones a calendar gives every event is not told here, and one that comes by mail is one too: neither is called "No reminder".
    let has_none = matches!(&event.reminders, Reminders::Own(own) if own.is_empty());
    let shown = event.reminders.shown(&[]);
    if has_none || shown.is_some() {
        lines.push(line("Reminder", reminder_text(shown)));
    }
    let names: Vec<&str> = event.categories.iter().map(CategoryName::as_str).collect();
    if let [first, rest @ ..] = event.categories.as_slice() {
        // One dot can't stand for several.
        let colour = whose.colours.get(first).filter(|_| rest.is_empty());
        lines.push(Setting {
            dot: colour.copied().unwrap_or_default(),
            ..line("Category", names.join(", "))
        });
    }
    lines
}

/// How far it is, in minutes while that is less than an hour.
fn countdown(time: OccurrenceTime, phase: EventPhase, now: Timestamp) -> Option<Countdown> {
    let OccurrenceTime::Timed(start, end) = time else {
        return None;
    };
    let minutes = |until: Timestamp| {
        let left = until.unix_millis() - now.unix_millis();
        u8::try_from(left.max(1).div_euclid(60_000) + i64::from(left.rem_euclid(60_000) > 0))
            .ok()
            .filter(|minutes| (1..60).contains(minutes))
    };
    match phase {
        EventPhase::Ahead => minutes(start).map(Countdown::StartsIn),
        EventPhase::Now => minutes(end).map(Countdown::EndsIn),
        EventPhase::Past => None,
    }
}

fn facts(details: &Details, calendar: &Calendar, wall: &Wall) -> Vec<Fact> {
    let event = &details.event;
    let mut facts = Vec::new();
    let mut fact = |icon, text: String, tone| {
        if !text.is_empty() {
            facts.push(Fact { icon, text, tone });
        }
    };
    let time = match details.time {
        OccurrenceTime::AllDay(first, until) => CalendarTime::AllDay { first, until },
        OccurrenceTime::Timed(start, end) => CalendarTime::Timed { start, end },
    };
    let left = countdown(details.time, details.phase, calendar.now());
    let today = Some(wall.day_of(calendar.now()));
    fact("clock", agenda_text::when(time, left, today, calendar), "");
    let repeats = details.series.as_ref().unwrap_or(event);
    if details.is_first_only {
        fact(
            "warning",
            "This repeats in a way my-mail can't work out. Only the first day is shown, and there are no reminders for the others."
                .to_owned(),
            "warning",
        );
    } else if let EventKind::Series(rule) = &repeats.kind {
        fact("retry", repeats_until(rule, calendar), "");
    }
    if let Some(missing) = details.missing.filter(|_| !details.is_first_only) {
        let text = calendar_text::shown_in_part(missing, wall, calendar);
        fact("info", text, "");
    }
    let (online, service) = match &event.online {
        my_mail_core::calendar::Online::Link { service, .. } => (true, *service),
        _ => (false, None),
    };
    let place = Place {
        room: event.place.as_str().to_owned(),
        online: service,
    };
    let where_to = agenda_text::place_in_full(&place);
    fact(
        if place.room.is_empty() {
            "video"
        } else {
            "place"
        },
        match (online && service.is_none(), where_to.is_empty()) {
            (true, true) => "Online".to_owned(),
            (true, false) => format!("{where_to} and online"),
            (false, _) => where_to,
        },
        "",
    );
    if details.meaning == Meaning::Cancelled {
        let who = organiser(details);
        if !who.is_empty() && !event.is_own {
            fact("info", format!("{who} cancelled this meeting."), "");
        }
        return facts;
    }
    let titles = details.overlaps.first();
    if let Some(first) = titles {
        fact(
            "warning",
            agenda_text::overlaps(
                Some(&agenda_text::title(&first.title, false)),
                details.overlaps.len() - 1,
            ),
            "warning",
        );
    }
    fact("people", who(details), "");
    if details.is_free == Some(true) && details.allowed.answers && !has_answered(details) {
        fact("check", "You are free then".to_owned(), "positive");
    }
    if event.privacy != Privacy::Normal && !details.allowed.answers {
        fact(
            "lock",
            "Private: others see only that you are busy".to_owned(),
            "",
        );
    }
    // Which reminders a calendar gives every event is not told here, so only the event's own is named.
    if let Some(minutes) = event.reminders.shown(&[]) {
        fact("bell", reminder(minutes), "");
    }
    facts
}

/// "Reminder 15 minutes before", "Reminder when it starts".
fn reminder(minutes: u32) -> String {
    if minutes == 0 {
        return "Reminder when it starts".to_owned();
    }
    format!("Reminder {}", super::event_form_text::before(minutes))
}

/// "Priya Raman and 5 people · 3 accepted", "You invited 5 people · 2 accepted".
fn who(details: &Details) -> String {
    let event = &details.event;
    let guests: Vec<_> = guests(details).collect();
    let count = guests.len() + event.unread_people;
    if count == 0 {
        return String::new();
    }
    let accepted = guests
        .iter()
        .filter(|one| one.answer == Answer::Accepted)
        .count();
    let accepted = if accepted == 0 {
        String::new()
    } else {
        format!(" · {accepted} accepted")
    };
    if event.is_own {
        return format!("You invited {}{accepted}", people(count));
    }
    let organiser = organiser(details);
    let all = if organiser.is_empty() {
        people(count)
    } else {
        format!("{organiser} and {}", people(count))
    };
    match event.answer {
        Some(Answer::Accepted) => format!("{all} · you accepted"),
        Some(Answer::Tentative) => format!("{all} · you said maybe"),
        Some(Answer::Declined) => format!("{all} · you declined"),
        Some(Answer::None) | None => format!("{all}{accepted}"),
    }
}

/// The likeliest first. `proposes`: another time stands beside the answers, as it does in the quick look; elsewhere it is in the bar.
fn actions(details: &Details, proposes: bool) -> Vec<Button> {
    if details.allowed.deletes == Deletes::Remove && details.meaning == Meaning::Cancelled {
        return vec![button("remove", "Remove from calendar", "", "secondary")];
    }
    if details.joins && details.join_link().is_some() {
        return vec![
            button("join", "Join", "video", "primary"),
            button("copy-link", "Copy the link", "", "secondary"),
        ];
    }
    if details.allowed.answers && !has_answered(details) {
        let mut answers = vec![
            button("accept", "Accept", "", "primary"),
            button("maybe", "Maybe", "", "secondary"),
            button("decline", "Decline", "", "secondary"),
        ];
        if proposes && proposable(details).is_some() {
            answers.push(button("propose", "Propose a time", "", "link"));
        }
        return answers;
    }
    Vec::new()
}

/// The foot of the quick look, or the bar over the whole event. In its own window calling it off is said in words.
fn foot(details: &Details, is_whole: bool, has_window: bool, opens: bool) -> Vec<Button> {
    if details.meaning == Meaning::Cancelled && details.allowed.deletes == Deletes::Remove {
        return Vec::new();
    }
    let mut foot = Vec::new();
    if edits_first(details) {
        foot.push(button("edit", "Edit", "pencil", "words"));
    }
    if details.allowed.answers && !has_answered(details) {
        if !recipients(details, true).is_empty() {
            foot.push(button("reply", "Reply", "reply", "words"));
        }
    } else if !recipients(details, false).is_empty() {
        foot.push(button("mail-everyone", "Mail everyone", "mail", "words"));
    }
    if details.allowed.copies {
        foot.push(Button {
            note: "Only for you: its people and files don't come along.",
            ..button("copy", calendar_change_text::COPY, "calendar", "words")
        });
    }
    if is_whole && proposable(details).is_some() {
        foot.push(button("propose", "Propose a new time", "calendar", "words"));
    }
    if !has_window && opens {
        foot.push(Button {
            keys: place_key(KeyPlace::Calendar, "open-window"),
            ..button("window", "Open in its own window", "open-window", "icon")
        });
    }
    match details.allowed.deletes {
        Deletes::Nothing => {}
        Deletes::Cancel { .. } if has_window => {
            foot.push(button(
                "cancel-meeting",
                "Cancel the meeting",
                "delete",
                "words",
            ));
        }
        _ => foot.push(Button {
            keys: "Del",
            ..button("delete", "Delete", "delete", "icon")
        }),
    }
    let answered = details.allowed.answers && has_answered(details);
    let is_edited_there = details.allowed.edits != Edits::Nothing && !edits_first(details);
    if answered || is_edited_there || details.allowed.moves != Moves::Nowhere {
        foot.push(button("more", "More", "more", "icon"));
    }
    foot
}

/// What is left of a change of which nobody knows whether people were told.
fn doubtful(details: &Details) -> Option<&After> {
    details.after.iter().find(|after| after.is_doubtful())
}

/// Whether the others were told, where nobody knows it, with the two ways on.
fn were_they_told(details: &Details) -> Option<Said> {
    let after = doubtful(details);
    if after.is_none() && !details.told_unknown {
        return None;
    }
    let told = match after {
        Some(after) => Told::of(after),
        None if details.event.is_own => Told::Change,
        None => Told::Answer,
    };
    let (title, text) = calendar_change_text::were_they_told(
        told,
        details.event.title.as_str(),
        guests(details).count() + details.event.unread_people,
        &organiser(details),
    );
    let mut actions = Vec::new();
    if after.is_some_and(|after| after.can_mail) {
        actions.push(Button {
            note: "They may get it twice.",
            ..button("send-by-mail", "Send it by mail", "", "secondary")
        });
    }
    actions.push(Button {
        note: "If the server didn't tell them, they don't know.",
        ..button("leave-it", "Leave it", "", "secondary")
    });
    Some(Said {
        title,
        text,
        actions,
    })
}

/// The notice about people a mail was held back from, by its number, and who they are.
fn held_back(details: &Details) -> Option<(i64, Marked)> {
    let mut left = details.after.iter();
    left.find_map(|after| Some((after.id, after.held.clone()?)))
}

/// The same, as it is said. Whether others were told comes first: the notices stand one after the other.
fn was_held_back(details: &Details) -> Option<Said> {
    let text = details
        .after
        .iter()
        .find_map(calendar_change_text::held_back)?;
    Some(Said {
        title: "",
        text,
        actions: vec![
            button(
                "send-anyway",
                calendar_change_text::SEND_ANYWAY,
                "",
                "secondary",
            ),
            button("leave-untold", "Leave it", "", "secondary"),
        ],
    })
}

/// It is on its way to another calendar.
fn being_moved(moved: &Moving) -> Said {
    let (title, text) = calendar_change_text::on_its_way(moved);
    Said {
        title,
        text,
        actions: if moved.is_late {
            vec![button("got-it", "Got it", "", "secondary")]
        } else {
            Vec::new()
        },
    }
}

/// It didn't get to the other calendar, and why. `None` where something else is asked about the move.
fn not_moved(
    change: &WaitingChange,
    details: &Details,
    whose: &Whose,
    calendar: &Calendar,
) -> Option<Said> {
    let moved = change.moved.as_ref()?;
    let is_over = matches!(
        change.stands,
        Stands::Failed(_)
            | Stands::Asks(Asks::ChangedElsewhere | Asks::WouldComeBack | Asks::WasItDone)
    );
    if !is_over {
        return None;
    }
    let (title, text) = calendar_change_text::why_not_moved(change, moved, &whose.route, calendar);
    let secondary = |id, text| button(id, text, "", "secondary");
    let mut actions = Vec::new();
    if change.stands != Stands::Asks(Asks::WouldComeBack) {
        actions.push(secondary("again", "Try again"));
    }
    let may_have_mail = change.told.invited || change.told.called_off;
    if may_have_mail && !recipients(details, false).is_empty() {
        actions.push(secondary("mail-everyone", "Mail everyone"));
    }
    actions.push(secondary("got-it", "Got it"));
    Some(Said {
        title,
        text,
        actions,
    })
}

/// What stopped and why, and what can be done about it.
fn notice(change: &WaitingChange) -> Said {
    let secondary = |id, text| button(id, text, "", "secondary");
    let discard = secondary("let-go", "Discard");
    let actions = match change.stands {
        Stands::Asks(Asks::ChangedElsewhere) => vec![
            secondary("let-go", "Take that over"),
            secondary("keep", "Keep mine"),
        ],
        Stands::Asks(Asks::WouldTell) => {
            vec![secondary("keep", and_tell_them(change.deed)), discard]
        }
        Stands::Asks(Asks::WhoTells { .. } | Asks::LosesSomething | Asks::WholeSeries) => {
            vec![secondary("keep", "Go on"), discard]
        }
        // The time of a proposal that has passed doesn't come back.
        Stands::Failed(WhyNot::ProposalPassed)
        | Stands::Asks(
            Asks::WouldComeBack | Asks::WhichMeeting | Asks::MailedInstead | Asks::Unknown,
        )
        | Stands::OnItsWay { .. } => vec![discard],
        Stands::Asks(Asks::WasItDone) | Stands::Failed(_) => {
            vec![secondary("again", "Try again"), discard]
        }
    };
    let title = quoted(&change.title);
    let what = match change.deed {
        Deed::Delete | Deed::DeleteLater
            if matches!(
                change.stands,
                Stands::Asks(Asks::WasItDone) | Stands::Failed(WhyNot::NotSeen)
            ) =>
        {
            unsure_cancelled(&change.title)
        }
        Deed::Delete | Deed::DeleteLater => not_cancelled(&change.title),
        Deed::Move => format!("Couldn't move {title}."),
        _ => format!("Couldn't save {title}."),
    };
    let why = match change.stands {
        Stands::Asks(asks) => why_stopped(asks, change.deed).to_owned(),
        Stands::Failed(why) => why_not(why, "The server"),
        Stands::OnItsWay { .. } => String::new(),
    };
    Said {
        title: "",
        text: format!("{what}{why}"),
        actions,
    }
}

#[cfg(test)]
#[path = "event_details_tests.rs"]
pub(in crate::bridge) mod tests;
