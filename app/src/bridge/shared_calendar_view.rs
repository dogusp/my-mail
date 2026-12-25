//! Opening a colleague's calendar (DESIGN §3.27, ARCHITECTURE §9.14): whose it is, the permission in the browser, and what the server says.
//! Plain Rust, tested without Qt.
//!
//! **What is typed goes nowhere by itself.** People are looked for on this computer; the company's directory is asked when its line is
//! chosen, and the calendar's server when "Open" is pressed.
//!
//! The sign-in that asks for a permission is this dialog's own: `SignIn` doesn't know its number, and shows no card for it. Whatever only
//! that card can say is handed over to it, and the dialog goes.

use std::collections::HashMap;

use my_mail_core::calendar::{
    CalendarCommand, CalendarEvent, OpenedCalendar, SharedAct, SharedAnswer, SharedCannot,
    SharingAccount,
};
use my_mail_core::contacts::{ContactsCommand, ContactsEvent, Directory, DirectoryPerson, Found};
use my_mail_core::writing::{
    RecipientEntry, RecipientList, Suggestion, WritingCommand, WritingEvent,
};
use my_mail_core::{
    AccountId, AccountPermissions, AccountSummary, CalendarId, Command, EmailAddress, Event,
    Permission, PermissionState, Recipient, SignInAttempt, SignInFailure, SignInState, Trouble,
    address_key, utf16_marks,
};

use super::mail_data::MailData;
use super::message_text::letters;
use super::reading_view::{Notice, Offer};
use super::shared_calendar_text::{self as words, Letter, Person};
use super::writing_text::{in_order, mailbox};

/// The questions of this object to those who answer others too: nobody else uses these numbers.
const FIRST_REQUEST: u64 = 9 << 32;

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// Asks for a permission in the browser.
    Allow(SignInAttempt, AccountId, Permission),
    /// "Open the page again".
    OpenPage,
    Tell(Notice),
    /// The calendar is in the list: its row is shown and has the keyboard.
    GoTo(CalendarId),
    Write(Letter),
    /// How the sign-in goes on is for the card of `SignIn` (DESIGN §3.3).
    HandOver(Box<Handed>),
    /// A screen reader hears it.
    Announce(String),
}

/// A sign-in that another card shows from now on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handed {
    pub(crate) attempt: SignInAttempt,
    pub(crate) account: AccountSummary,
    pub(crate) permission: Permission,
    pub(crate) state: SignInState,
}

/// A button of a step after the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Action {
    pub(crate) id: &'static str,
    pub(crate) text: String,
    pub(crate) kind: &'static str,
}

impl Action {
    fn new(id: &'static str, text: impl Into<String>, kind: &'static str) -> Self {
        Self {
            id,
            text: text.into(),
            kind,
        }
    }
}

/// What the object shows beside the rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) by_keyboard: bool,
    pub(crate) accounts: Vec<String>,
    pub(crate) account: i32,
    pub(crate) address: String,
    pub(crate) problem: String,
    pub(crate) can_open: bool,
    pub(crate) permission_text: &'static str,
    pub(crate) title: &'static str,
    pub(crate) words: String,
    pub(crate) person_name: String,
    pub(crate) person_initials: String,
    pub(crate) person_address: String,
    pub(crate) waiting_text: &'static str,
    pub(crate) actions: Vec<Action>,
}

/// A row under the field: somebody it could be, or what the directory has to say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) name_marks: String,
    pub(crate) address: String,
    pub(crate) address_marks: String,
    pub(crate) initials: String,
    pub(crate) trailing: &'static str,
}

/// Which card is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Form,
    /// The permission is asked for in the browser.
    Waiting,
    Busy,
    Refused,
}

/// The calendar that is to be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    account: AccountId,
    person: Person,
    only_busy: bool,
}

/// A permission that is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asking {
    attempt: SignInAttempt,
    account: AccountId,
    permission: Permission,
    /// The browser has it. Where it was given already no browser opens, and only the permissions are told.
    is_in_browser: bool,
}

/// Where a search in the company's directory stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Looking {
    #[default]
    Not,
    /// The permission is asked for in the browser first.
    Permission,
    Asked(u64),
    Found {
        people: Vec<Recipient>,
        is_cut: bool,
    },
    /// The permission was not given.
    NotAllowed,
    Closed,
    Offline,
    NoAnswer,
}

#[derive(Debug, Default)]
pub(crate) struct SharedCalendarView {
    data: MailData,
    offered: Vec<SharingAccount>,
    directories: HashMap<AccountId, Directory>,
    /// The dialog is there. What it says stays while it closes.
    is_open: bool,
    step: Step,
    by_keyboard: bool,
    account: Option<AccountId>,
    typed: String,
    /// Who was chosen under the field, whose address stands there since: "Ask Mara…" needs the name.
    chosen: Option<Recipient>,
    problem: String,
    wanted: Option<Wanted>,
    /// The question to the server that is not answered yet.
    asked: Option<u64>,
    asking: Option<Asking>,
    /// The people under the field are shown.
    suggests: bool,
    people: Vec<Suggestion>,
    people_asked: Option<u64>,
    looking: Looking,
    /// Those whose calendars a toast can take out again, by the number of that request.
    undone: HashMap<u64, Person>,
    last: u64,
    effects: Vec<Effect>,
}

/// The one recipient a text is.
fn recipient(text: &str) -> Option<Recipient> {
    let mut list = RecipientList::new();
    list.add_text(text);
    match list.entries() {
        [RecipientEntry::Valid(one)] => Some(one.clone()),
        _ => None,
    }
}

/// Somebody of the directory, by the first address one can write to.
fn of_directory(person: &DirectoryPerson) -> Option<Recipient> {
    let mut emails = person.card.emails.iter();
    let address = emails.find_map(|email| email.address.parse::<EmailAddress>().ok())?;
    Some(Recipient::new(&person.name, address))
}

impl SharedCalendarView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn number(&mut self) -> u64 {
        self.last += 1;
        FIRST_REQUEST + self.last
    }

    fn send(&mut self, command: Command) {
        self.effects.push(Effect::Send(command));
    }

    fn share(&mut self, act: SharedAct) -> u64 {
        let request = self.number();
        self.send(Command::Calendar(CalendarCommand::Shared { request, act }));
        request
    }

    // ----- What is told -----

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
                self.accounts_changed();
            }
            Event::Permissions(told) => self.permissions_told(told),
            Event::SignIn { attempt, state } => self.signed_in(*attempt, state),
            Event::Calendar(CalendarEvent::Shared { request, answer }) => {
                self.answered(*request, answer);
            }
            Event::Writing(WritingEvent::PeopleFound { request, people })
                if self.people_asked == Some(*request) =>
            {
                self.people_asked = None;
                self.people.clone_from(people);
            }
            Event::Contacts(ContactsEvent::Pane(pane)) => {
                let known = pane.accounts.iter();
                self.directories = known
                    .map(|one| (one.account, one.directory.clone()))
                    .collect();
            }
            Event::Contacts(ContactsEvent::Directory { request, found, .. })
                if self.looking == Looking::Asked(*request) =>
            {
                self.directory_told(found);
            }
            _ => {}
        }
    }

    /// The accounts a colleague's calendar can be opened at.
    fn accounts(&self) -> impl Iterator<Item = &AccountSummary> {
        let all = self.data.accounts().iter();
        all.filter(|account| account.kind.opens_shared_calendars())
    }

    fn accounts_changed(&mut self) {
        let Some(first) = self.accounts().next().map(|account| account.id) else {
            self.offered.clear();
            return self.close();
        };
        self.share(SharedAct::Offered);
        let is_there = self
            .account
            .is_some_and(|id| self.accounts().any(|account| account.id == id));
        if !is_there {
            // What was asked by an account that is gone is nobody's any more.
            self.stop();
            self.step = Step::Form;
            self.account = Some(first);
        }
    }

    // ----- Opening and closing the dialog -----

    /// "Open a shared calendar…", in the menu of an account's row or in the palette, which has none in mind.
    pub(crate) fn begin(&mut self, account: Option<AccountId>, by_keyboard: bool) {
        if self.is_open {
            return;
        }
        let account = account
            .filter(|id| self.accounts().any(|one| one.id == *id))
            .or_else(|| self.accounts().next().map(|one| one.id));
        let Some(account) = account else {
            return;
        };
        self.is_open = true;
        self.step = Step::Form;
        self.by_keyboard = by_keyboard;
        self.account = Some(account);
        self.typed.clear();
        self.chosen = None;
        self.problem.clear();
        self.wanted = None;
        self.no_people();
        self.share(SharedAct::Offered);
        self.send(Command::Contacts(ContactsCommand::Pane));
    }

    /// Esc, Cancel or ×: nothing goes on behind it.
    pub(crate) fn close(&mut self) {
        self.stop();
        self.no_people();
        self.is_open = false;
    }

    /// Nobody waits any more, for the browser or for the server.
    fn stop(&mut self) {
        self.stop_asking();
        if self.asked.take().is_some() {
            self.share(SharedAct::Stop);
        }
    }

    fn stop_asking(&mut self) {
        if let Some(asking) = self.asking.take() {
            let attempt = asking.attempt;
            self.send(Command::CancelSignIn { attempt });
            if self.looking == Looking::Permission {
                self.looking = Looking::Not;
            }
        }
    }

    // ----- Whose -----

    pub(crate) fn set_account(&mut self, index: i32) {
        let index = usize::try_from(index).ok();
        let id = index.and_then(|index| self.accounts().nth(index).map(|account| account.id));
        let Some(id) = id.filter(|id| Some(*id) != self.account) else {
            return;
        };
        self.stop();
        self.account = Some(id);
        self.problem.clear();
        self.looking = Looking::Not;
    }

    /// What stands in the field, as it is typed.
    pub(crate) fn set_address(&mut self, text: &str) {
        if self.typed == text {
            return;
        }
        // Another address: what is asked for the one before is not wanted. A permission for the directory is, whatever is looked for.
        if self.asked.is_some() {
            self.stop();
        }
        text.clone_into(&mut self.typed);
        self.chosen = None;
        self.problem.clear();
        if self.looking != Looking::Permission {
            self.looking = Looking::Not;
        }
        let text = text.trim();
        if text.is_empty() {
            return self.no_people();
        }
        self.suggests = true;
        let request = self.number();
        self.people_asked = Some(request);
        self.send(Command::Writing(WritingCommand::FindPeople {
            request,
            text: text.to_owned(),
            there: Vec::new(),
        }));
    }

    /// Puts the people under the field away.
    pub(crate) fn no_people(&mut self) {
        if self.looking == Looking::Permission {
            self.stop_asking();
        }
        self.suggests = false;
        self.people.clear();
        self.people_asked = None;
        self.looking = Looking::Not;
    }

    /// Those under the field, first who is known on this computer.
    fn suggested(&self) -> Vec<Suggestion> {
        let mut people = self.people.clone();
        if let Looking::Found { people: found, .. } = &self.looking {
            for person in found {
                if !people.iter().any(|one| one.person.key() == person.key()) {
                    people.push(Suggestion {
                        person: person.clone(),
                        name_marks: Vec::new(),
                        address_marks: Vec::new(),
                    });
                }
            }
        }
        // An address that stands there in full needs no suggestions: Enter opens that calendar, and nobody's with a similar one.
        let typed = address_key(self.typed.trim());
        if people
            .iter()
            .any(|one| address_key(one.person.address().as_str()) == typed)
        {
            people.clear();
        }
        people
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        if !self.is_open || !self.suggests {
            return Vec::new();
        }
        let person = |one: &Suggestion| {
            let (name, address) = (one.person.label(), one.person.address().as_str());
            Line {
                kind: "person",
                name: name.to_owned(),
                name_marks: if name == address {
                    String::new()
                } else {
                    utf16_marks(name, &in_order(&one.name_marks))
                },
                address: address.to_owned(),
                address_marks: utf16_marks(address, &in_order(&one.address_marks)),
                initials: letters(&mailbox(&one.person)),
                trailing: "",
            }
        };
        let mut lines: Vec<Line> = self.suggested().iter().map(person).collect();
        lines.extend(self.directory_line());
        lines
    }

    /// The company's directory by its name, and whether the permission is missing.
    fn directory(&self) -> Option<(&str, bool)> {
        match self.directories.get(&self.account?)? {
            Directory::Here {
                name,
                needs_permission,
            } => Some((name, *needs_permission)),
            Directory::None => None,
        }
    }

    /// What it says, at the end of the people.
    fn directory_line(&self) -> Option<Line> {
        const AGAIN: &str = "Try again";
        let (company, _) = self.directory()?;
        let (kind, name, trailing) = match &self.looking {
            Looking::Not => (
                "ask-directory",
                format!("Search {company} for “{}”", self.typed.trim()),
                "",
            ),
            Looking::Permission | Looking::Asked(_) => {
                ("searching", format!("Searching {company}…"), "")
            }
            Looking::Found { people, .. } if people.is_empty() => {
                ("nobody", format!("Nobody at {company} matches"), "")
            }
            Looking::Found { is_cut: true, .. } => (
                "nobody",
                "There are more. Type more of the name.".to_owned(),
                "",
            ),
            Looking::Found { .. } => return None,
            Looking::NotAllowed => (
                "ask-directory",
                format!("my-mail may not search {company} yet."),
                AGAIN,
            ),
            Looking::Closed => (
                "nobody",
                format!("{company} doesn't let its directory be searched."),
                "",
            ),
            Looking::Offline => ("ask-directory", "You're offline".to_owned(), AGAIN),
            Looking::NoAnswer => (
                "ask-directory",
                format!("{company}'s directory didn't answer."),
                AGAIN,
            ),
        };
        Some(Line {
            kind,
            name,
            trailing,
            ..Line::default()
        })
    }

    /// A row was chosen: that person's address goes into the field, or the directory is asked.
    pub(crate) fn accept(&mut self, row: i32) {
        let Ok(row) = usize::try_from(row) else {
            return;
        };
        let people = self.suggested();
        if let Some(one) = people.get(row) {
            one.person.address().as_str().clone_into(&mut self.typed);
            self.chosen = Some(one.person.clone());
            self.problem.clear();
            self.no_people();
        } else if self
            .lines()
            .get(row)
            .is_some_and(|line| line.kind == "ask-directory")
        {
            self.ask_directory();
        }
    }

    // ----- The company's directory -----

    fn ask_directory(&mut self) {
        let Some(account) = self.account else {
            return;
        };
        if self.directory().is_some_and(|(_, needs)| needs) {
            self.looking = Looking::Permission;
            self.ask_permission(account, Permission::Directory);
        } else {
            self.look();
        }
    }

    fn look(&mut self) {
        let words = self.typed.trim().to_owned();
        let Some(account) = self.account.filter(|_| !words.is_empty()) else {
            self.looking = Looking::Not;
            return;
        };
        let request = self.number();
        self.looking = Looking::Asked(request);
        self.send(Command::Contacts(ContactsCommand::AskDirectory {
            request,
            account,
            words,
        }));
    }

    fn directory_told(&mut self, found: &Found) {
        if *found == Found::NotAllowed
            && let Some(Directory::Here {
                needs_permission, ..
            }) = self.account.and_then(|id| self.directories.get_mut(&id))
        {
            // It was taken back: "Try again" asks for it.
            *needs_permission = true;
        }
        self.looking = match found {
            Found::People { people, is_cut } => Looking::Found {
                people: people.iter().filter_map(of_directory).collect(),
                is_cut: *is_cut,
            },
            Found::NotAllowed => Looking::NotAllowed,
            Found::Closed => Looking::Closed,
            Found::Trouble(Trouble::Offline) => Looking::Offline,
            Found::Trouble(_) => Looking::NoAnswer,
        };
        self.say_directory();
    }

    /// Whoever does not see the rows hears what came of it.
    fn say_directory(&mut self) {
        let heard = match &self.looking {
            Looking::Found { people, .. } if people.len() == 1 => "1 person found".to_owned(),
            Looking::Found { people, .. } if !people.is_empty() => {
                format!("{} people found", people.len())
            }
            _ => self
                .directory_line()
                .map_or_else(String::new, |line| line.name),
        };
        self.effects.push(Effect::Announce(heard));
    }

    // ----- Asking for the calendar -----

    /// Whether an answer is waited for.
    const fn waits(&self) -> bool {
        self.asked.is_some()
    }

    /// "Open", or Enter in the field.
    pub(crate) fn open(&mut self) {
        let typed = self.typed.trim();
        let Some(account) = self.account.filter(|_| !typed.is_empty() && !self.waits()) else {
            return;
        };
        self.problem.clear();
        let Some(one) = recipient(typed) else {
            return self.say_problem(words::NO_END.to_owned());
        };
        let known = self.known_name(&one);
        self.no_people();
        self.wanted = Some(Wanted {
            account,
            person: Person::new(&known, one.address().clone()),
            only_busy: false,
        });
        self.ask();
    }

    /// The name that was typed or chosen with the address, or that somebody under the field has with it.
    fn known_name(&self, one: &Recipient) -> String {
        if !one.name().is_empty() {
            return one.name().as_str().to_owned();
        }
        let found = match &self.looking {
            Looking::Found { people, .. } => people.as_slice(),
            _ => &[],
        };
        let suggested = self.people.iter().map(|one| &one.person);
        let mut known = self.chosen.iter().chain(suggested).chain(found);
        known
            .find(|known| known.key() == one.key() && !known.name().is_empty())
            .map_or_else(String::new, |known| known.name().as_str().to_owned())
    }

    fn ask(&mut self) {
        if let Some(wanted) = &self.wanted {
            let act = SharedAct::Open {
                account: wanted.account,
                who: wanted.person.who.clone(),
                name: wanted.person.name.as_str().to_owned(),
                only_busy: wanted.only_busy,
            };
            self.asked = Some(self.share(act));
        }
    }

    fn answered(&mut self, request: u64, answer: &SharedAnswer) {
        if let SharedAnswer::Accounts(offered) = answer {
            self.offered.clone_from(offered);
            return;
        }
        if let Some(person) = self.undone.remove(&request) {
            if let SharedAnswer::Cannot(why) = answer {
                let said = words::not_taken_back(*why, &person);
                self.effects.extend(said.map(Effect::Tell));
            }
            return;
        }
        if self.asked != Some(request) {
            return;
        }
        self.asked = None;
        match answer {
            SharedAnswer::NeedsPermission => {
                if let Some(account) = self.wanted.as_ref().map(|wanted| wanted.account) {
                    self.step = Step::Waiting;
                    self.ask_permission(account, Permission::SharedCalendars);
                }
            }
            SharedAnswer::InList(calendar) => {
                self.close();
                self.effects.push(Effect::GoTo(*calendar));
            }
            SharedAnswer::Opened(opened) => self.opened(opened),
            SharedAnswer::OnlyBusy => self.step = Step::Busy,
            SharedAnswer::NotShared => self.step = Step::Refused,
            SharedAnswer::Cannot(why) => self.cannot(*why),
            // Answers to other questions.
            SharedAnswer::Accounts(_) | SharedAnswer::TakenBack => {}
        }
    }

    fn opened(&mut self, opened: &OpenedCalendar) {
        self.close();
        let request = self.number();
        if let Some(wanted) = &self.wanted {
            let person = Person::new(&opened.name, wanted.person.who.clone());
            self.undone.insert(request, person);
        }
        let undo = Command::Calendar(CalendarCommand::Shared {
            request,
            act: SharedAct::TakeBack {
                calendar: opened.calendar,
            },
        });
        self.effects.push(Effect::Tell(Notice {
            text: words::opened(&opened.name, opened.can_change),
            offer: Some(("Undo", Offer::Send(undo))),
            error: false,
            undoable: true,
        }));
    }

    /// It stands under the field, and a screen reader hears it each time.
    fn say_problem(&mut self, problem: String) {
        self.problem.clone_from(&problem);
        self.effects.push(Effect::Announce(problem));
    }

    /// Back to the question, with what was typed and why it was not to be.
    fn cannot(&mut self, why: SharedCannot) {
        self.step = Step::Form;
        if let Some(wanted) = &self.wanted {
            let account = self.data.name(wanted.account);
            let problem = words::problem(why, account, &wanted.person);
            self.say_problem(problem);
        }
        if why == SharedCannot::Gone {
            self.share(SharedAct::Offered);
        }
    }

    /// A button of a step after the first.
    pub(crate) fn act(&mut self, id: &str) {
        if !self.is_open || self.waits() {
            return;
        }
        match (self.step, id) {
            (Step::Waiting, "cancel") => self.close(),
            (Step::Waiting, "again") => self.effects.push(Effect::OpenPage),
            (Step::Busy, "show") => {
                if let Some(wanted) = &mut self.wanted {
                    wanted.only_busy = true;
                }
                self.ask();
            }
            (Step::Busy | Step::Refused, "ask") => {
                self.close();
                let wanted = self.wanted.as_ref();
                let letter = wanted.map(|one| Letter::asking(one.account, &one.person));
                self.effects.extend(letter.map(Effect::Write));
            }
            (Step::Refused, "change") => self.step = Step::Form,
            _ => {}
        }
    }

    // ----- The permission -----

    fn ask_permission(&mut self, account: AccountId, permission: Permission) {
        let attempt = SignInAttempt::next();
        self.asking = Some(Asking {
            attempt,
            account,
            permission,
            is_in_browser: false,
        });
        self.effects
            .push(Effect::Allow(attempt, account, permission));
    }

    /// Something else is allowed than before, or, before any browser opened: it was allowed already.
    fn permissions_told(&mut self, told: &AccountPermissions) {
        if self.accounts().any(|account| account.id == told.account) {
            self.share(SharedAct::Offered);
        }
        let given = self.asking.filter(|asking| {
            asking.account == told.account
                && !asking.is_in_browser
                && told.state(asking.permission) != PermissionState::Needed
        });
        if let Some(asking) = given {
            self.allowed(asking.permission);
        }
    }

    /// The account allowed it: what waited for that goes on.
    fn allowed(&mut self, permission: Permission) {
        self.asking = None;
        if permission == Permission::Directory {
            self.look();
        } else {
            // The browser is done with. What the server says comes in a moment.
            self.step = Step::Form;
            self.ask();
        }
    }

    fn signed_in(&mut self, attempt: SignInAttempt, state: &SignInState) {
        let Some(asking) = self.asking.as_mut().filter(|one| one.attempt == attempt) else {
            return;
        };
        asking.is_in_browser = true;
        let (account, permission) = (asking.account, asking.permission);
        match state {
            SignInState::WaitingForBrowser { .. } | SignInState::Finishing => {}
            SignInState::SignedIn { .. } => self.allowed(permission),
            _ if permission == Permission::Directory => {
                self.stop_asking();
                self.looking = Looking::NotAllowed;
                self.say_directory();
            }
            // It was refused, or the browser's page was closed.
            SignInState::Idle | SignInState::Failed(SignInFailure::Cancelled) => {
                self.asking = None;
                self.step = Step::Form;
            }
            SignInState::Failed(SignInFailure::Offline { .. }) => {
                // The core would open the browser by itself when the connection is back, and nobody waits for it here.
                self.stop_asking();
                self.cannot(SharedCannot::Offline);
            }
            state => {
                self.asking = None;
                let account = self.data.account(account).cloned();
                let handed = account.map(|account| {
                    Effect::HandOver(Box::new(Handed {
                        attempt,
                        account,
                        permission,
                        state: state.clone(),
                    }))
                });
                self.close();
                self.effects.extend(handed);
            }
        }
    }

    // ----- What is shown -----

    /// "Work · alex@example.com".
    fn account_text(&self, account: &AccountSummary) -> String {
        let name = self.data.name(account.id);
        if name == account.address {
            account.address.clone()
        } else {
            format!("{name} · {}", account.address)
        }
    }

    fn needs_permission(&self) -> bool {
        let mut offered = self.offered.iter();
        offered.any(|one| Some(one.account) == self.account && one.needs_permission)
    }

    pub(crate) fn face(&self) -> Face {
        let at = self.accounts().position(|one| Some(one.id) == self.account);
        let mut face = Face {
            by_keyboard: self.by_keyboard,
            accounts: self.accounts().map(|one| self.account_text(one)).collect(),
            account: at.and_then(|at| i32::try_from(at).ok()).unwrap_or(0),
            address: self.typed.clone(),
            problem: self.problem.clone(),
            can_open: !self.typed.trim().is_empty(),
            permission_text: if self.needs_permission() {
                words::PERMISSION
            } else {
                ""
            },
            waiting_text: if self.waits() || self.step == Step::Waiting {
                words::WAITING
            } else {
                ""
            },
            ..Face::default()
        };
        let (state, title) = match self.step {
            Step::Form => ("form", ""),
            Step::Waiting => ("waiting", words::IN_BROWSER.0),
            Step::Busy => ("busy", words::ONLY_BUSY),
            Step::Refused => ("refused", words::NOT_OPENED),
        };
        face.state = if self.is_open { state } else { "" };
        face.title = title;
        match (self.step, &self.wanted) {
            (Step::Waiting, _) => {
                words::IN_BROWSER.1.clone_into(&mut face.words);
                face.actions = vec![
                    Action::new("cancel", "Cancel", "secondary"),
                    Action::new("again", "Open the page again", "secondary"),
                ];
            }
            (Step::Busy, Some(Wanted { person, .. })) => {
                let shown = Recipient::new(person.name.as_str(), person.who.clone());
                shown.label().clone_into(&mut face.person_name);
                face.person_initials = letters(&mailbox(&shown));
                if !person.name.is_empty() {
                    person.who.as_str().clone_into(&mut face.person_address);
                }
                face.words = words::only_busy(person);
                face.actions = vec![
                    Action::new("show", "Show that", "primary"),
                    Action::new("ask", words::ask_for_more(person), "secondary"),
                ];
            }
            (Step::Refused, Some(Wanted { person, .. })) => {
                face.words = words::refused(person);
                face.actions = vec![
                    Action::new("ask", words::ask(person), "primary"),
                    Action::new("change", "Change the address", "secondary"),
                ];
            }
            _ => {}
        }
        face
    }
}

#[cfg(test)]
#[path = "shared_calendar_view_tests.rs"]
mod tests;
