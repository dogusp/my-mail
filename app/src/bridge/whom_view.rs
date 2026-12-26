//! Whom to write to or to invite, under a field in which one types (DESIGN §3.2, §3.38): contacts and groups, people from mail, and the
//! directories of the user's organisations. A mail and an event each have a [`Search`] of their own. Plain Rust, tested without Qt.
//!
//! **What is typed goes nowhere by itself.** The core looks on this computer; a directory is asked when its line is chosen, after its
//! permission when that is missing. An answer to something that was typed before is not shown.

use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_core::contacts::{ContactsCommand, ContactsEvent, DirectoryPerson, Found};
use my_mail_core::writing::{Candidate, RecipientGroup, SuggestedGroup, Suggestion, Whom};
use my_mail_core::{
    AccountId, Command, EmailAddress, Event, Permission, PermissionState, Recipient, SignInAttempt,
    SignInFailure, SignInState, Trouble, address_key, utf16_marks,
};

use super::contacts_text::people;
use super::message_text::letters;
use super::writing_text::{in_order, mailbox};

/// A row under the field: somebody or a group it could be, or what a directory has to say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    /// Which row it is, however it changes.
    pub(crate) key: String,
    /// `person`, `group`, `directory-person`, `ask-directory`, `searching` or `nobody`.
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) name_marks: String,
    pub(crate) address: String,
    pub(crate) address_marks: String,
    pub(crate) initials: String,
    pub(crate) trailing: String,
    /// Whose directory the line is about, or somebody was found in.
    pub(crate) company: String,
}

impl Line {
    pub(crate) fn person(one: &Suggestion) -> Self {
        let (name, address) = (one.person.label(), one.person.address().as_str());
        Self {
            key: address_key(address),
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
            trailing: String::new(),
            company: String::new(),
        }
    }

    /// "Platform team", "Group · 11 people · Work".
    fn group(one: &SuggestedGroup, account: &str) -> Self {
        let name = one.group.name().as_str();
        let count = u32::try_from(one.group.people().len()).unwrap_or(u32::MAX);
        Self {
            key: format!("group {}", one.group.id().raw()),
            kind: "group",
            name: name.to_owned(),
            name_marks: utf16_marks(name, &in_order(&one.name_marks)),
            address: format!("Group · {} · {account}", people(count)),
            ..Self::default()
        }
    }

    fn of_directory(person: &Recipient, company: &str) -> Self {
        let one = Suggestion {
            person: person.clone(),
            name_marks: Vec::new(),
            address_marks: Vec::new(),
        };
        Self {
            kind: "directory-person",
            trailing: company.to_owned(),
            company: company.to_owned(),
            ..Self::person(&one)
        }
    }
}

/// Where a search in a directory stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Looking {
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

impl From<&Found> for Looking {
    fn from(found: &Found) -> Self {
        match found {
            Found::People { people, is_cut } => Self::Found {
                people: people.iter().filter_map(of_directory).collect(),
                is_cut: *is_cut,
            },
            Found::NotAllowed => Self::NotAllowed,
            Found::Closed => Self::Closed,
            Found::Trouble(Trouble::Offline) => Self::Offline,
            Found::Trouble(_) => Self::NoAnswer,
        }
    }
}

/// Somebody of the directory, by the first address one can write to.
fn of_directory(person: &DirectoryPerson) -> Option<Recipient> {
    let mut emails = person.card.emails.iter();
    let address = emails.find_map(|email| email.address.parse::<EmailAddress>().ok())?;
    Some(Recipient::new(&person.name, address))
}

/// What a directory says under those it found, or before it was asked. Nothing when all it found stands there.
pub(crate) fn directory_line(company: &str, looking: &Looking, typed: &str) -> Option<Line> {
    const AGAIN: &str = "Try again";
    let (kind, name, trailing) = match looking {
        Looking::Not => (
            "ask-directory",
            format!("Search {company} for “{}”", typed.trim()),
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
        key: format!("directory {company}"),
        kind,
        name,
        trailing: trailing.to_owned(),
        company: company.to_owned(),
        ..Line::default()
    })
}

/// What whoever doesn't see the rows hears of a search that is over.
pub(crate) fn heard(company: &str, looking: &Looking, typed: &str) -> String {
    match looking {
        Looking::Found { people, .. } if people.len() == 1 => "1 person found".to_owned(),
        Looking::Found { people, .. } if !people.is_empty() => {
            format!("{} people found", people.len())
        }
        _ => directory_line(company, looking, typed).map_or_else(String::new, |line| line.name),
    }
}

/// What follows from a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    Send(Command),
    /// Asks in the browser whether the directory may be searched.
    Allow(SignInAttempt, AccountId),
}

/// Who was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Picked {
    Person(Recipient),
    Group(RecipientGroup),
}

/// The directory of an organisation, whichever of its accounts is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Company {
    account: AccountId,
    name: String,
    needs_permission: bool,
    looking: Looking,
}

/// A permission that is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asking {
    attempt: SignInAttempt,
    account: AccountId,
    /// The browser has it. Where it was given already no browser opens, and only the permissions are told.
    is_in_browser: bool,
}

/// What was typed and what was found for it.
#[derive(Debug)]
pub(crate) struct Search {
    /// Whose questions to the directories these are: the upper half of their numbers. Nobody else has it.
    asker: u64,
    last: u64,
    typed: String,
    /// The addresses that are there already, by their keys.
    there: Vec<String>,
    candidates: Vec<Candidate>,
    companies: Vec<Company>,
    asking: Option<Asking>,
    /// What the directory is to be asked for once it may be: what its line said when it was chosen.
    agreed: String,
    acts: Vec<Act>,
}

impl Default for Search {
    fn default() -> Self {
        // The numbers below are of objects of which there is one only.
        static ASKERS: AtomicU64 = AtomicU64::new(256);
        Self {
            asker: ASKERS.fetch_add(1, Ordering::Relaxed),
            last: 0,
            typed: String::new(),
            there: Vec::new(),
            candidates: Vec::new(),
            companies: Vec::new(),
            asking: None,
            agreed: String::new(),
            acts: Vec::new(),
        }
    }
}

impl Search {
    pub(crate) fn take_acts(&mut self) -> Vec<Act> {
        std::mem::take(&mut self.acts)
    }

    /// Something else is typed. Those that were found last and fit it stay until the core says who does; what a directory said was about
    /// something else. A permission that is being asked for is wanted whatever is typed; what is looked for with it is not.
    pub(crate) fn look_for<'a>(&mut self, typed: &str, there: impl Iterator<Item = &'a str>) {
        if self.typed != typed {
            typed.clone_into(&mut self.typed);
            self.candidates.retain(|one| fits(one, typed));
            for company in &mut self.companies {
                if company.looking != Looking::Permission {
                    company.looking = Looking::Not;
                }
            }
        }
        self.there = there.map(address_key).collect();
    }

    /// The core says who fits what is typed.
    pub(crate) fn found(&mut self, whom: &Whom) {
        self.candidates.clone_from(&whom.candidates);
        let before = std::mem::take(&mut self.companies);
        for one in &whom.directories {
            let same = self
                .companies
                .iter_mut()
                .find(|known| known.name == one.name);
            if let Some(known) = same {
                // Two accounts at the same organisation: the one that may ask already does.
                if known.needs_permission && !one.needs_permission && known.looking == Looking::Not
                {
                    known.account = one.account;
                    known.needs_permission = false;
                }
                continue;
            }
            let known = before.iter().find(|known| known.name == one.name);
            self.companies.push(Company {
                // Whoever is being asked stays the one.
                account: known
                    .filter(|known| known.looking != Looking::Not)
                    .map_or(one.account, |known| known.account),
                name: one.name.clone(),
                needs_permission: one.needs_permission,
                looking: known.map_or(Looking::Not, |known| known.looking.clone()),
            });
        }
        let is_there = |account| self.companies.iter().any(|one| one.account == account);
        if self.asking.is_some_and(|asking| !is_there(asking.account)) {
            self.stop_asking();
        }
    }

    /// Nobody looks at it any more.
    pub(crate) fn clear(&mut self) {
        self.stop_asking();
        self.typed.clear();
        self.there.clear();
        self.candidates.clear();
        self.companies.clear();
    }

    fn stop_asking(&mut self) {
        if let Some(Asking { attempt, .. }) = self.asking.take() {
            self.acts.push(Act::Send(Command::CancelSignIn { attempt }));
        }
    }

    /// The same without those who are in the field already.
    fn still_to_add(&self, looking: &Looking) -> Looking {
        let mut looking = looking.clone();
        if let Looking::Found { people, .. } = &mut looking {
            people.retain(|one| !self.there.contains(&address_key(one.address().as_str())));
        }
        looking
    }

    /// Each row with what choosing it means. `name` is what the user calls an account.
    fn rows(&self, name: &dyn Fn(AccountId) -> String) -> Vec<(Line, Meant)> {
        let mut rows: Vec<(Line, Meant)> = Vec::new();
        for one in &self.candidates {
            rows.push(match one {
                Candidate::Person(one) => (
                    Line::person(one),
                    Meant::Pick(Picked::Person(one.person.clone())),
                ),
                Candidate::Group(one) => (
                    Line::group(one, &name(one.account)),
                    Meant::Pick(Picked::Group(one.group.clone())),
                ),
            });
        }
        let mut lines = Vec::new();
        for (at, company) in self.companies.iter().enumerate() {
            let looking = self.still_to_add(&company.looking);
            if let Looking::Found { people, .. } = &looking {
                for person in people {
                    let line = Line::of_directory(person, &company.name);
                    // Somebody of the contacts, or of two directories, stands there once.
                    if !rows.iter().any(|(one, _)| one.key == line.key) {
                        rows.push((line, Meant::Pick(Picked::Person(person.clone()))));
                    }
                }
            }
            let line = directory_line(&company.name, &looking, &self.typed);
            lines.extend(line.map(|line| {
                let asks = line.kind == "ask-directory";
                (line, if asks { Meant::Ask(at) } else { Meant::Nothing })
            }));
        }
        rows.extend(lines);
        rows
    }

    pub(crate) fn lines(&self, name: &dyn Fn(AccountId) -> String) -> Vec<Line> {
        let rows = self.rows(name).into_iter();
        rows.map(|(line, _)| line).collect()
    }

    /// A row was chosen: somebody, or a directory is asked.
    pub(crate) fn choose(&mut self, row: usize) -> Option<Picked> {
        match self.rows(&|_| String::new()).into_iter().nth(row)?.1 {
            Meant::Pick(picked) => Some(picked),
            Meant::Ask(at) => {
                self.ask(at);
                None
            }
            Meant::Nothing => None,
        }
    }

    // ----- The directories -----

    fn ask(&mut self, at: usize) {
        let Some(company) = self.companies.get(at) else {
            return;
        };
        if !company.needs_permission {
            return self.look(at);
        }
        // One browser at a time.
        self.stop_asking();
        for other in &mut self.companies {
            if other.looking == Looking::Permission {
                other.looking = Looking::Not;
            }
        }
        let attempt = SignInAttempt::next();
        let company = &mut self.companies[at];
        company.looking = Looking::Permission;
        let account = company.account;
        self.agreed.clone_from(&self.typed);
        self.asking = Some(Asking {
            attempt,
            account,
            is_in_browser: false,
        });
        self.acts.push(Act::Allow(attempt, account));
    }

    fn look(&mut self, at: usize) {
        self.last += 1;
        let request = (self.asker << 32) + self.last;
        let words = self.typed.trim().to_owned();
        if let Some(company) = self.companies.get_mut(at) {
            company.looking = Looking::Asked(request);
            self.acts.push(Act::Send(Command::Contacts(
                ContactsCommand::AskDirectory {
                    request,
                    account: company.account,
                    words,
                },
            )));
        }
    }

    /// What came of the search in one of them.
    fn told(&mut self, at: usize, looking: Looking) {
        let company = &mut self.companies[at];
        if looking == Looking::NotAllowed {
            // It was taken back, or never given: "Try again" asks for it.
            company.needs_permission = true;
        }
        company.looking = looking;
    }

    /// What of the core's news is about a directory. Whether anything here was.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Contacts(ContactsEvent::Directory { request, found, .. }) => {
                let mut companies = self.companies.iter();
                let asked = companies.position(|one| one.looking == Looking::Asked(*request));
                if let Some(at) = asked {
                    self.told(at, found.into());
                }
                asked.is_some()
            }
            // Before any browser opened: it was allowed already.
            Event::Permissions(told) => {
                let is_given = self.asking.is_some_and(|asking| {
                    asking.account == told.account
                        && !asking.is_in_browser
                        && told.state(Permission::Directory) != PermissionState::Needed
                });
                if is_given {
                    self.allowed();
                }
                is_given
            }
            Event::SignIn { attempt, state } => self.signed_in(*attempt, state),
            _ => false,
        }
    }

    fn waiting(&self) -> Option<usize> {
        let mut companies = self.companies.iter();
        companies.position(|one| one.looking == Looking::Permission)
    }

    /// The account allowed it. What was typed meanwhile was never meant for the directory: its line asks for that anew.
    fn allowed(&mut self) {
        self.asking = None;
        if let Some(at) = self.waiting() {
            self.companies[at].needs_permission = false;
            if self.typed == self.agreed {
                self.look(at);
            } else {
                self.companies[at].looking = Looking::Not;
            }
        }
    }

    fn signed_in(&mut self, attempt: SignInAttempt, state: &SignInState) -> bool {
        let Some(asking) = self.asking.as_mut().filter(|one| one.attempt == attempt) else {
            return false;
        };
        asking.is_in_browser = true;
        let looking = match state {
            SignInState::WaitingForBrowser { .. } | SignInState::Finishing => return true,
            SignInState::SignedIn { .. } => {
                self.allowed();
                return true;
            }
            SignInState::Failed(SignInFailure::Offline { .. }) => Looking::Offline,
            _ => Looking::NotAllowed,
        };
        // The core would open the browser by itself when the connection is back, and nobody waits for it here.
        self.stop_asking();
        if let Some(at) = self.waiting() {
            self.told(at, looking);
        }
        true
    }
}

/// What choosing a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Meant {
    Pick(Picked),
    /// The directory at this place is asked.
    Ask(usize),
    Nothing,
}

/// Whether every word that is typed stands in the name or the address.
fn fits(one: &Candidate, typed: &str) -> bool {
    let text = match one {
        Candidate::Person(one) => format!("{} {}", one.person.name(), one.person.address()),
        Candidate::Group(one) => one.group.name().to_string(),
    };
    let text = text.to_lowercase();
    let typed = typed.to_lowercase();
    typed.split_whitespace().all(|word| text.contains(word))
}

#[cfg(test)]
#[path = "whom_view_tests.rs"]
mod tests;
