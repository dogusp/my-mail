//! The calendars of each account in the calendar's left pane (DESIGN §3.27, ARCHITECTURE §9.14): which there are, what may be done with
//! each, and the talk with the core about it. Plain Rust, tested without Qt.
//!
//! A name that is typed stays open until the core took it. What is asked has a number, and only its own answer changes anything.

use std::collections::{BTreeSet, HashMap};

use my_mail_core::calendar::{
    Asks, CalendarCommand, CalendarEvent, Decision, Deed, Goes, ItemChangeId, ListAct, ListAnswer,
    ListCannot, ListedCalendar, Removal, SWATCHES, Stands, ToldGuests, WaitingChange,
};
use my_mail_core::{AccountId, CATEGORY_COLOURS, CalendarId, Command, Event};

use super::actions_text::not_done;
use super::calendar_change_text::provider as server;
use super::calendar_text::shape;
use super::calendars_text::{self as words, Question};
use super::contacts_text::spoken;
use super::mail_data::{MailData, provider};
use super::reading_view::{Notice, Offer};
use super::shared_calendar_text::{self as shared, Letter, Person};
use super::when::Calendar;

/// A row: an account, or a calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "one flag per role")]
pub(crate) struct Line {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) provider: &'static str,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) shown: bool,
    pub(crate) read_only: bool,
    pub(crate) expanded: bool,
    pub(crate) needs_sign_in: bool,
    /// Something about it is not at the server yet.
    pub(crate) waits: bool,
    /// The server didn't take it.
    pub(crate) failed: bool,
    /// Why it can't be read any more; empty while it can.
    pub(crate) closed: &'static str,
    pub(crate) spoken_name: String,
    at: At,
}

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Account(AccountId),
    Calendar(CalendarId),
    /// A new one whose name is being typed.
    New(AccountId),
    /// A new one that the server doesn't have yet.
    Making(ItemChangeId),
}

/// Whose name is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Naming {
    Calendar(CalendarId),
    New(AccountId),
}

/// A line of the menu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Entry {
    pub(crate) command: &'static str,
    pub(crate) text: String,
    pub(crate) keys: &'static str,
    pub(crate) group: &'static str,
    pub(crate) destructive: bool,
    /// Why it is off.
    pub(crate) reason: String,
    /// It can have a check mark, and has it or not.
    pub(crate) marked: Option<bool>,
    /// The eight colours stand here.
    pub(crate) special: bool,
}

impl Entry {
    fn new(
        group: &'static str,
        command: &'static str,
        text: impl Into<String>,
        keys: &'static str,
    ) -> Self {
        Self {
            command,
            text: text.into(),
            keys,
            group,
            ..Self::default()
        }
    }
}

/// What the object shows besides the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) edit_row: i32,
    pub(crate) edit_text: String,
    pub(crate) edit_problem: String,
    pub(crate) menu: Vec<Entry>,
    /// The colour of the calendar the menu is of.
    pub(crate) swatch: &'static str,
    pub(crate) question_title: String,
    pub(crate) question_text: String,
    pub(crate) question_details: String,
    pub(crate) question_remark: &'static str,
}

impl Default for Face {
    fn default() -> Self {
        Self {
            edit_row: -1,
            edit_text: String::new(),
            edit_problem: String::new(),
            menu: Vec::new(),
            swatch: "",
            question_title: String::new(),
            question_text: String::new(),
            question_details: String::new(),
            question_remark: "",
        }
    }
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    Tell(Notice),
    SignIn(AccountId),
    /// "Open a shared calendar…" at this account, and whether the keyboard chose it.
    OpenShared(AccountId, bool),
    /// A mail to the colleague whose calendar it is.
    Write(Letter),
    /// This row is wanted: it comes into sight and has the keyboard.
    Reveal(i32),
    /// The question before a calendar is deleted opens.
    Ask,
    /// This change is let go, and others go with it: that is asked first.
    LetGo(Box<WaitingChange>),
}

/// What the core was asked, by its number.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    /// Another name, or a new calendar, with the name as it was typed.
    Name(Naming, String),
    Delete(CalendarId),
    TakeOut(CalendarId, String),
    /// Only that it could not be written is said.
    Plain,
}

/// The names of the colours, as the menu reads them.
pub(crate) fn swatches() -> impl Iterator<Item = (&'static str, &'static str)> {
    SWATCHES.into_iter().map(|id| {
        let known = CATEGORY_COLOURS.iter().find(|(name, ..)| *name == id);
        (id, known.map_or(id, |(_, name, _)| *name))
    })
}

/// The list.
#[derive(Debug, Default)]
pub(crate) struct CalendarsView {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    /// The changes of calendars themselves that the server doesn't have.
    waiting: Vec<WaitingChange>,
    /// The accounts whose calendars are folded away.
    closed: BTreeSet<AccountId>,
    naming: Option<Naming>,
    problem: String,
    menu: Vec<Entry>,
    about: Option<At>,
    /// The question that is open, and what it says; the words stay while it closes.
    deleting: Option<(CalendarId, Goes)>,
    question: Question,
    asked: HashMap<u64, Asked>,
    last: u64,
    /// The calendar whose row is wanted, until the list has it.
    going_to: Option<CalendarId>,
    effects: Vec<Effect>,
}

/// It is a change of a calendar itself.
pub(crate) const fn is_of_calendar(change: &WaitingChange) -> bool {
    matches!(
        change.deed,
        Deed::MakeCalendar | Deed::ChangeCalendar | Deed::DeleteCalendar
    )
}

const fn has_failed(change: &WaitingChange) -> bool {
    !matches!(change.stands, Stands::OnItsWay { .. })
}

/// Does once more what the server didn't take. Where the core asks, that is the answer to it.
pub(crate) fn again(change: &WaitingChange) -> CalendarCommand {
    let id = change.id;
    match change.stands {
        Stands::Asks(Asks::ChangedElsewhere | Asks::WasItDone) => CalendarCommand::Decide {
            id,
            decision: Decision::GoOn,
            knows: ToldGuests::default(),
        },
        _ => CalendarCommand::TryAgain { id },
    }
}

impl CalendarsView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Something was told; `false` for what this has nothing to do with.
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar) -> bool {
        match event {
            Event::Calendar(CalendarEvent::Calendars(listed)) => {
                self.calendars.clone_from(listed);
                self.still_there();
                self.arrive();
            }
            Event::Calendar(CalendarEvent::Changes(waiting)) => {
                self.waiting = waiting
                    .iter()
                    .filter(|one| is_of_calendar(one))
                    .cloned()
                    .collect();
            }
            Event::Calendar(CalendarEvent::ListAnswer { request, answer }) => {
                self.answered(*request, answer, calendar);
            }
            event => {
                if !self.data.apply(event) {
                    return false;
                }
                self.still_there();
            }
        }
        true
    }

    /// Nobody types the name of what is gone.
    fn still_there(&mut self) {
        let is_there = match self.naming {
            None => true,
            Some(Naming::Calendar(id)) => self.calendar(id).is_some(),
            Some(Naming::New(account)) => self.data.account(account).is_some(),
        };
        if !is_there {
            self.cancel_name();
        }
    }

    fn calendar(&self, id: CalendarId) -> Option<&ListedCalendar> {
        self.calendars.iter().find(|one| one.id == id)
    }

    /// The change of this calendar that the server didn't take. The core tells which one it is by its name, and no two of an account have
    /// the same.
    fn failed(&self, calendar: &ListedCalendar) -> Option<&WaitingChange> {
        self.waiting.iter().find(|change| {
            has_failed(change)
                && change.deed != Deed::MakeCalendar
                && change.account == calendar.account
                && change.title == calendar.name
        })
    }

    // ----- What is shown -----

    pub(crate) fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for account in self.data.accounts() {
            let of_account = || {
                self.calendars
                    .iter()
                    .filter(|one| one.account == account.id)
            };
            let making = || {
                self.waiting.iter().filter(|change| {
                    change.deed == Deed::MakeCalendar && change.account == account.id
                })
            };
            if of_account().next().is_none() && making().next().is_none() {
                continue;
            }
            let expanded = !self.closed.contains(&account.id);
            let name = self.data.name(account.id).to_owned();
            let needs_sign_in = self.data.needs_sign_in(account.id);
            lines.push(Line {
                kind: "account",
                provider: provider(account.kind),
                expanded,
                needs_sign_in,
                spoken_name: spoken(&[
                    &name,
                    if needs_sign_in {
                        "needs you to sign in again"
                    } else {
                        provider(account.kind)
                    },
                ]),
                name: name.clone(),
                ..Self::row(At::Account(account.id))
            });
            if !expanded {
                continue;
            }
            let own = of_account().filter(|one| !one.is_opened);
            lines.extend(own.map(|one| self.line(one, &name)));
            lines.extend(making().map(|change| Self::being_made(change, &name)));
            if self.naming == Some(Naming::New(account.id)) {
                lines.push(Line {
                    name: words::NEW.to_owned(),
                    shown: true,
                    spoken_name: spoken(&[words::NEW, &name]),
                    ..Self::row(At::New(account.id))
                });
            }
            let theirs = of_account().filter(|one| one.is_opened);
            lines.extend(theirs.map(|one| self.line(one, &name)));
        }
        lines
    }

    const fn row(at: At) -> Line {
        Line {
            kind: "calendar",
            name: String::new(),
            provider: "",
            shape: "",
            colour: "",
            shown: false,
            read_only: false,
            expanded: false,
            needs_sign_in: false,
            waits: false,
            failed: false,
            closed: "",
            spoken_name: String::new(),
            at,
        }
    }

    /// "Team events, Work, shown".
    fn line(&self, one: &ListedCalendar, account: &str) -> Line {
        let read_only = !(one.rights.add || one.rights.change || one.rights.delete);
        let failed = self.failed(one).is_some();
        let waits = (one.waits || one.is_going) && !failed;
        let closed = if one.is_closed { words::NO_ACCESS } else { "" };
        Line {
            name: one.name.clone(),
            shape: shape(one.look.shape),
            colour: one.look.colour(),
            shown: !one.is_hidden,
            read_only,
            waits,
            failed,
            closed,
            spoken_name: spoken(&[
                &one.name,
                account,
                if one.is_hidden { "hidden" } else { "shown" },
                if read_only { "can only be read" } else { "" },
                Self::said(failed, waits),
                closed,
            ]),
            ..Self::row(At::Calendar(one.id))
        }
    }

    /// A new one that is on its way to the server, or that the server didn't take.
    fn being_made(change: &WaitingChange, account: &str) -> Line {
        let failed = has_failed(change);
        Line {
            name: change.title.clone(),
            shown: true,
            waits: !failed,
            failed,
            spoken_name: spoken(&[&change.title, account, Self::said(failed, !failed)]),
            ..Self::row(At::Making(change.id))
        }
    }

    const fn said(failed: bool, waits: bool) -> &'static str {
        if failed {
            "not saved"
        } else if waits {
            "waiting to be saved"
        } else {
            ""
        }
    }

    pub(crate) fn face(&self) -> Face {
        let row = self.naming.and_then(|naming| {
            let at = match naming {
                Naming::Calendar(id) => At::Calendar(id),
                Naming::New(account) => At::New(account),
            };
            self.lines().iter().position(|line| line.at == at)
        });
        let edit_text = match self.naming {
            Some(Naming::Calendar(id)) => self.calendar(id).map(|one| one.name.clone()),
            Some(Naming::New(_)) => Some(words::NEW.to_owned()),
            None => None,
        };
        let swatch = match self.about {
            Some(At::Calendar(id)) => self.calendar(id).map_or("", |one| one.look.colour()),
            _ => "",
        };
        Face {
            edit_row: row.and_then(|row| i32::try_from(row).ok()).unwrap_or(-1),
            edit_text: edit_text.unwrap_or_default(),
            edit_problem: self.problem.clone(),
            menu: self.menu.clone(),
            swatch,
            question_title: self.question.title.clone(),
            question_text: self.question.text.clone(),
            question_details: self.question.details.clone(),
            question_remark: self.question.remark,
        }
    }

    // ----- What the user does -----

    fn at(&self, row: i32) -> Option<At> {
        let lines = self.lines();
        lines.get(usize::try_from(row).ok()?).map(|line| line.at)
    }

    fn calendar_at(&self, row: i32) -> Option<&ListedCalendar> {
        match self.at(row)? {
            At::Calendar(id) => self.calendar(id),
            _ => None,
        }
    }

    fn number(&mut self, asked: Asked) -> u64 {
        self.last += 1;
        self.asked.insert(self.last, asked);
        self.last
    }

    fn list(&mut self, act: ListAct, asked: Asked) {
        let request = self.number(asked);
        self.effects
            .push(Effect::Send(CalendarCommand::List { request, act }));
    }

    pub(crate) fn set_shown(&mut self, row: i32, is_shown: bool) {
        if let Some(calendar) = self.calendar_at(row).map(|one| one.id) {
            self.list(ListAct::Show { calendar, is_shown }, Asked::Plain);
        }
    }

    pub(crate) fn set_expanded(&mut self, row: i32, open: bool) {
        if let Some(At::Account(account)) = self.at(row) {
            if open {
                self.closed.remove(&account);
            } else {
                self.closed.insert(account);
            }
        }
    }

    pub(crate) fn open_menu(&mut self, row: i32) {
        self.about = self.at(row);
        self.menu = match self.about {
            Some(At::Account(account)) => self.menu_of_account(account),
            Some(At::Calendar(id)) => self.menu_of(id),
            Some(At::Making(id)) => {
                let failed = |one: &WaitingChange| one.id == id && has_failed(one);
                if self.waiting.iter().any(failed) {
                    Self::menu_of_failed()
                } else {
                    Vec::new()
                }
            }
            Some(At::New(_)) | None => Vec::new(),
        };
    }

    fn menu_of_account(&self, id: AccountId) -> Vec<Entry> {
        let mut menu = vec![Entry::new("1", "new", "New calendar…", "")];
        let account = self.data.account(id);
        if account.is_some_and(|account| account.kind.opens_shared_calendars()) {
            menu.push(Entry::new("1", "shared", shared::OPEN, ""));
        }
        menu
    }

    fn menu_of_failed() -> Vec<Entry> {
        vec![
            Entry::new("0", "again", "Try again", ""),
            Entry::new("0", "discard", "Discard", ""),
        ]
    }

    fn menu_of(&self, id: CalendarId) -> Vec<Entry> {
        let Some(one) = self.calendar(id).filter(|one| !one.is_going) else {
            return Vec::new();
        };
        let mut menu = if self.failed(one).is_some() {
            Self::menu_of_failed()
        } else {
            Vec::new()
        };
        menu.push(Entry::new("1", "only", "Show only this one", ""));
        menu.push(Entry {
            special: true,
            ..Entry::new("2", "colour", "", "")
        });
        if one.rights.add {
            menu.push(Entry {
                marked: Some(one.offers.is_for_new),
                ..Entry::new("3", "default", "Use for new events", "")
            });
        }
        if one.offers.rename {
            menu.push(Entry::new("3", "rename", "Rename…", "F2"));
        }
        if let Some(colleague) = &one.colleague {
            let person = Person::of(colleague, &one.name);
            menu.push(Entry::new("4", "write", shared::write(&person), ""));
            if colleague.only_busy || !one.rights.see_details {
                menu.push(Entry::new("4", "ask", shared::ask_for_more(&person), ""));
            }
        }
        if one.offers.delete == Removal::FromList {
            menu.push(Entry::new("5", "delete", "Take out of my list", "Delete"));
        } else {
            menu.push(Entry {
                destructive: true,
                reason: words::why_off(one.offers.delete, self.server(one.account)),
                ..Entry::new("3", "delete", "Delete calendar…", "Delete")
            });
        }
        menu
    }

    pub(crate) fn run_menu(&mut self, command: &str, by_keyboard: bool) {
        match (command, self.about) {
            ("new", Some(At::Account(account))) => self.begin_new(account),
            ("shared", Some(At::Account(account))) => {
                self.effects.push(Effect::OpenShared(account, by_keyboard));
            }
            ("write", Some(At::Calendar(calendar))) => self.write(calendar, Letter::blank),
            ("ask", Some(At::Calendar(calendar))) => self.write(calendar, Letter::asking),
            ("only", Some(At::Calendar(calendar))) => {
                self.list(ListAct::ShowOnly { calendar }, Asked::Plain);
            }
            ("default", Some(At::Calendar(calendar))) => self.use_for_new(calendar),
            ("rename", Some(At::Calendar(calendar))) => self.begin_rename(calendar),
            ("delete", Some(At::Calendar(calendar))) => self.delete(calendar),
            ("again" | "discard", Some(at)) => self.decide(at, command == "again"),
            _ => {}
        }
    }

    /// A mail to whoever the calendar is of, which the user sends.
    fn write(&mut self, calendar: CalendarId, letter: fn(AccountId, &Person) -> Letter) {
        let one = self.calendar(calendar);
        let letter = one.and_then(|one| {
            let person = Person::of(one.colleague.as_ref()?, &one.name);
            Some(letter(one.account, &person))
        });
        self.effects.extend(letter.map(Effect::Write));
    }

    /// The row of this calendar is wanted, whatever is folded away.
    pub(crate) fn go_to(&mut self, calendar: CalendarId) {
        self.going_to = Some(calendar);
        self.arrive();
    }

    /// It is there now, or the next list has it.
    fn arrive(&mut self) {
        let one = self.going_to.and_then(|id| self.calendar(id));
        let Some((id, account)) = one.map(|one| (one.id, one.account)) else {
            return;
        };
        self.going_to = None;
        self.closed.remove(&account);
        let lines = self.lines();
        let row = lines.iter().position(|line| line.at == At::Calendar(id));
        let row = row.and_then(|row| i32::try_from(row).ok());
        self.effects.extend(row.map(Effect::Reveal));
    }

    /// What the server didn't take is tried again, or given up.
    fn decide(&mut self, at: At, is_again: bool) {
        let change = match at {
            At::Making(id) => self.waiting.iter().find(|change| change.id == id),
            At::Calendar(id) => self.calendar(id).and_then(|one| self.failed(one)),
            At::Account(_) | At::New(_) => None,
        };
        let effect = change.filter(|change| has_failed(change)).map(|change| {
            if is_again {
                Effect::Send(again(change))
            } else if !change.needed_by.is_empty() {
                Effect::LetGo(Box::new(change.clone()))
            } else {
                // Nobody is told of a calendar.
                Effect::Send(CalendarCommand::LetGo {
                    id: change.id,
                    knows: ToldGuests::default(),
                    with: Vec::new(),
                })
            }
        });
        self.effects.extend(effect);
    }

    pub(crate) fn set_colour(&mut self, colour: &str) {
        let swatch = SWATCHES.iter().position(|known| *known == colour);
        if let (Some(At::Calendar(calendar)), Some(swatch)) = (self.about, swatch) {
            self.list(ListAct::Colour { calendar, swatch }, Asked::Plain);
        }
    }

    /// New events go there, chosen here or in Settings.
    pub(crate) fn use_for_new(&mut self, calendar: CalendarId) {
        self.list(ListAct::UseForNew { calendar }, Asked::Plain);
    }

    // ----- Names -----

    fn begin_new(&mut self, account: AccountId) {
        self.closed.remove(&account);
        self.problem.clear();
        self.naming = Some(Naming::New(account));
    }

    fn begin_rename(&mut self, calendar: CalendarId) {
        if self.calendar(calendar).is_some_and(|one| one.offers.rename) {
            self.problem.clear();
            self.naming = Some(Naming::Calendar(calendar));
        }
    }

    pub(crate) fn rename(&mut self, row: i32) {
        if let Some(calendar) = self.calendar_at(row).map(|one| one.id) {
            self.begin_rename(calendar);
        }
    }

    /// The field stays open until the core took the name.
    pub(crate) fn accept_name(&mut self, text: &str) {
        let Some(naming) = self.naming else {
            return;
        };
        // The same problem once more is said once more.
        self.problem.clear();
        let name = text.to_owned();
        let act = match naming {
            Naming::Calendar(calendar) => ListAct::Rename { calendar, name },
            Naming::New(account) => ListAct::Make { account, name },
        };
        self.list(act, Asked::Name(naming, text.to_owned()));
    }

    pub(crate) fn cancel_name(&mut self) {
        self.naming = None;
        self.problem.clear();
    }

    // ----- Deleting -----

    pub(crate) fn delete_row(&mut self, row: i32) {
        if let Some(calendar) = self.calendar_at(row).map(|one| one.id) {
            self.delete(calendar);
        }
    }

    fn delete(&mut self, calendar: CalendarId) {
        let Some(one) = self.calendar(calendar) else {
            return;
        };
        let cannot = match one.offers.delete {
            Removal::Yes => {
                let act = ListAct::Delete {
                    calendar,
                    knows: None,
                };
                return self.list(act, Asked::Delete(calendar));
            }
            Removal::FromList => {
                let name = one.name.clone();
                let act = ListAct::TakeOut { calendar };
                return self.list(act, Asked::TakeOut(calendar, name));
            }
            Removal::Going => return,
            Removal::Main => ListCannot::Main,
            Removal::NotAllowed => ListCannot::NotAllowed,
            Removal::Offline => ListCannot::Offline,
            Removal::StillMoving => ListCannot::StillMoving,
        };
        self.not_deleted(calendar, cannot);
    }

    /// The question was answered.
    pub(crate) fn answer(&mut self, is_yes: bool) {
        if let Some((calendar, goes)) = self.deleting.take()
            && is_yes
        {
            let act = ListAct::Delete {
                calendar,
                knows: Some(goes),
            };
            self.list(act, Asked::Delete(calendar));
        }
    }

    fn not_deleted(&mut self, calendar: CalendarId, why: ListCannot) {
        if why == ListCannot::Gone {
            self.tell(words::GONE.to_owned(), None);
            return;
        }
        let Some(one) = self.calendar(calendar) else {
            return;
        };
        let is_main = why == ListCannot::Main;
        let mut offer = None;
        let text = match why {
            ListCannot::Main | ListCannot::NotAllowed => {
                let is_hidden = one.is_hidden;
                let text = words::not_deleted(
                    is_main,
                    &one.name,
                    self.data.name(one.account),
                    self.server(one.account),
                    is_hidden,
                );
                if !is_hidden {
                    let act = ListAct::Show {
                        calendar,
                        is_shown: false,
                    };
                    offer = Some(("Hide it", self.offer(act)));
                }
                text
            }
            ListCannot::Offline => words::why_off(Removal::Offline, ""),
            ListCannot::StillMoving => words::why_off(Removal::StillMoving, ""),
            ListCannot::HasChanges(_) => words::NOT_ONLINE.to_owned(),
            // Said before, or about a name.
            ListCannot::Gone
            | ListCannot::NotWritten
            | ListCannot::NoName
            | ListCannot::NameTooLong
            | ListCannot::NameTaken => return,
        };
        self.tell(text, offer);
    }

    /// The button of a toast that does something with a calendar.
    fn offer(&mut self, act: ListAct) -> Offer {
        let request = self.number(Asked::Plain);
        Offer::Send(Command::Calendar(CalendarCommand::List { request, act }))
    }

    fn tell(&mut self, text: String, offer: Option<(&'static str, Offer)>) {
        self.effects.push(Effect::Tell(Notice {
            text,
            undoable: offer.as_ref().is_some_and(|(words, _)| *words == "Undo"),
            offer,
            error: false,
        }));
    }

    // ----- What came of it -----

    fn answered(&mut self, request: u64, answer: &ListAnswer, calendar: &Calendar) {
        let Some(asked) = self.asked.remove(&request) else {
            return;
        };
        match (asked, answer) {
            // Escape was pressed meanwhile, or another name is typed.
            (Asked::Name(naming, _), _) if self.naming != Some(naming) => {}
            (Asked::Name(naming, typed), ListAnswer::Cannot(why)) => {
                let account = match naming {
                    Naming::New(account) => Some(account),
                    Naming::Calendar(id) => self.calendar(id).map(|one| one.account),
                };
                let server = account.map_or("", |account| self.server(account));
                match words::name_problem(*why, &typed, server) {
                    Some(problem) => self.problem = problem,
                    None => {
                        self.cancel_name();
                        if let Some(text) = words::why_not(*why) {
                            self.tell(text, None);
                        }
                    }
                }
            }
            (Asked::Name(..), _) => self.cancel_name(),
            (_, ListAnswer::Cannot(ListCannot::NotWritten)) => {
                self.effects.push(Effect::Tell(not_done()));
            }
            (Asked::Delete(id), ListAnswer::AsksToDelete(goes)) => self.ask(id, goes, calendar),
            (Asked::Delete(_), ListAnswer::Done) => self.tell("Deleted calendar".to_owned(), None),
            (Asked::TakeOut(..), ListAnswer::Cannot(ListCannot::HasChanges(changes))) => {
                self.tell(words::has_changes(*changes), None);
            }
            (Asked::Delete(id) | Asked::TakeOut(id, _), ListAnswer::Cannot(why)) => {
                self.not_deleted(id, *why);
            }
            (Asked::TakeOut(calendar, name), ListAnswer::TakenOut) => {
                let undo = self.offer(ListAct::BringBack { calendar });
                self.tell(words::taken_out(&name), Some(("Undo", undo)));
            }
            (Asked::Plain, ListAnswer::Cannot(why)) => {
                if let Some(text) = words::why_not(*why) {
                    self.tell(text, None);
                }
            }
            // It is done, which the list shows.
            (
                Asked::Delete(_) | Asked::TakeOut(..) | Asked::Plain,
                ListAnswer::Done | ListAnswer::TakenOut | ListAnswer::AsksToDelete(_),
            ) => {}
        }
    }

    fn ask(&mut self, id: CalendarId, goes: &Goes, calendar: &Calendar) {
        let Some(one) = self.calendar(id) else {
            return;
        };
        let to = goes.new_events_go_to.and_then(|to| self.calendar(to));
        let to = to.map_or_else(String::new, |to| {
            format!("{} · {}", self.data.name(to.account), to.name)
        });
        self.question = words::question(&one.name, goes, &to, calendar);
        self.deleting = Some((id, goes.clone()));
        self.effects.push(Effect::Ask);
    }

    // ----- Dragging, and the accounts -----

    /// An event that is dragged could go there.
    pub(crate) fn takes(&self, row: i32) -> bool {
        self.calendar_at(row)
            .is_some_and(|one| one.rights.add && !one.is_going)
    }

    pub(crate) fn id_of(&self, row: i32) -> String {
        self.calendar_at(row)
            .map_or_else(String::new, |one| one.id.to_string())
    }

    /// "Move to Team events", and its marks.
    pub(crate) fn drop_text(&self, row: i32) -> (String, String) {
        self.calendar_at(row)
            .map_or_else(Default::default, |one| words::drop_text(&one.name))
    }

    pub(crate) fn sign_in_again(&mut self, row: i32) {
        if let Some(At::Account(account)) = self.at(row) {
            self.effects.push(Effect::SignIn(account));
        }
    }

    /// Whoever keeps the calendars of an account: "Google", "This server".
    fn server(&self, account: AccountId) -> &'static str {
        self.data
            .account(account)
            .map_or("", |one| server(one.kind))
    }
}

#[cfg(test)]
#[path = "calendars_view_tests.rs"]
mod tests;
