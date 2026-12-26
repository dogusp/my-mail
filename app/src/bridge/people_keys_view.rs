//! "People's keys": the page inside Settings → Encryption, one person on it, and what is asked over it (DESIGN §3.41). Plain Rust,
//! tested without Qt. **Nothing here asks a server**: looking for a key is `KeySearch`, behind its own button.
//!
//! Every command has a number, and an answer changes only what waits for that number. A step over the page keeps **which key of whom** it
//! is about: "They match" is said of the key whose groups were on the screen, whatever came since.

use std::path::PathBuf;

use my_mail_core::keys::{
    CompanyId, CompanyRow, KeyKind, KeyOver, KeyRef, KeyStanding, KeyTrouble, KeyWord, KeysCommand,
    KeysDone, KeysEvent, KeysTask, OfferedCompany, PeoplePage, PersonRow, PersonState,
};
use my_mail_core::writing::key_name;
use my_mail_core::{
    Chosen, ClaimedAddress, Command, DisplayName, EmailAddress, Event, FileChoice, Mailbox,
    ParentWindow, SafeFileName, Timestamp, address_key, initials,
};

use super::keys_text::{
    Asked, Whose, groups, near_day, not_theirs, over_in_file, spoken_groups, trouble,
};
use super::message_text::first_name;
use super::protection_text::{SignedKey, about_key};
use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// The file chooser's requests of this object: no other uses these numbers.
const FIRST_REQUEST: u64 = 6 << 32;
/// How many reasons are shown of a file with many keys.
const REASONS: usize = 3;
/// The groups of a fingerprint of version 4.
const SHORT: usize = 40;

/// What a row says of a key, with its sign.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Said {
    pub(crate) text: String,
    /// "check", "key", "warning", "close" or nothing.
    pub(crate) icon: &'static str,
}

impl Said {
    fn new(icon: &'static str, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            icon,
        }
    }
}

/// A row of the page: a person, or a company that is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) initials: String,
    /// The address; empty for a company.
    pub(crate) address: String,
    pub(crate) said: Said,
    pub(crate) is_company: bool,
}

/// One key of the person who is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyLine {
    pub(crate) name: &'static str,
    pub(crate) text: String,
    pub(crate) icon: &'static str,
    pub(crate) action: &'static str,
}

/// A fingerprint, line by line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Groups(pub(crate) Vec<Vec<String>>);

/// Everything beside the rows.
#[allow(clippy::struct_excessive_bools)] // one flag per property
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) empty_text: String,
    pub(crate) can_search: bool,
    pub(crate) failure: String,
    pub(crate) adding: bool,
    pub(crate) file_problem: String,
    /// Whom "Find a key…" is for: the person who is shown, or an address nobody here has.
    pub(crate) wanted: String,
    pub(crate) person: String,
    pub(crate) person_initials: String,
    pub(crate) person_address: String,
    pub(crate) person_note: String,
    pub(crate) person_keys: Vec<KeyLine>,
    pub(crate) person_hint: String,
    pub(crate) always: bool,
    pub(crate) always_text: String,
    pub(crate) step: &'static str,
    /// Another number for each step that opens, of the same kind too; 0 with none.
    pub(crate) turn: i32,
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) notice: String,
    pub(crate) groups: Groups,
    pub(crate) spoken: Vec<String>,
    pub(crate) groups_note: &'static str,
    pub(crate) busy: bool,
    pub(crate) busy_text: &'static str,
    pub(crate) problem: String,
}

/// What the object does after a call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
    /// Why some keys of a file weren't taken, where no page is open that says it ([`reasons`]).
    TellReasons(Vec<(String, KeyTrouble)>),
}

/// What was pressed at a message (DESIGN §3.39).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyHelp {
    /// "Compare the key…".
    Compare(SignedKey),
    /// "Show the key".
    Show(SignedKey),
    /// "Add a key from a file…".
    AddFromFile,
    /// "Trust your company's certificate…": the same file as "Add from a file…" on the page takes, and the same question.
    TrustCompany,
}

/// What is over the page.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// "Is this Mateo's key?"
    Compare { address: String, key: KeyRef },
    /// The groups alone.
    Show { address: String, key: KeyRef },
    /// "Trust Example Ltd's certificate?", the first of these, to the question with this number.
    Trust {
        asked: KeysTask,
        companies: Vec<OfferedCompany>,
    },
}

/// What is over the page, with a number of its own. **An answer belongs to the dialog that asked**: one with another number is not for what
/// is open now, whatever that is, and what failed is then told in a toast that says what it was.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dialog {
    no: u64,
    step: Step,
}

/// What an answer is waited for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Work {
    /// From the page with this number, or at a message.
    AddFile(Option<u64>),
    /// For the dialog with this number, and what couldn't be saved if it fails.
    Dialog(u64, String),
    Always,
    Save,
    /// The words for the toast.
    Remove(String),
    Undo,
}

/// What the file chooser was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Wanted {
    /// Whether it was asked for at a message.
    KeysFile { for_message: bool },
    /// Where to save this one.
    Place(KeyRef),
}

#[derive(Debug, Default)]
pub(crate) struct PeopleKeysView {
    is_open: bool,
    /// It is open only for a step that was asked for at a message, and closes with it.
    is_visit: bool,
    /// The key that step is about, as the message has it: somebody else's isn't on the page.
    signed: Option<SignedKey>,
    page: Option<PeoplePage>,
    query: String,
    /// Whose page is open.
    shown: Option<String>,
    /// Whose page is to open once the people are here.
    wanted_person: Option<String>,
    dialog: Option<Dialog>,
    /// A question that came while a dialog was open. It is asked when that is closed.
    waiting: Option<Step>,
    /// Whose key is to be compared for a mail that is written, and what it is called, once the people are here.
    to_compare: Option<(String, String)>,
    /// Of the page as it was opened last, and the last number that was given to it or to a dialog.
    no: u64,
    numbers: u64,
    works: Vec<(KeysTask, Work)>,
    /// The switch as the user left it, until the page says so.
    always: Option<(KeysTask, String, bool)>,
    problem: Option<String>,
    file_problem: Option<String>,
    /// Whose keys of the last file couldn't be used, and why.
    reasons: Vec<(String, KeyTrouble)>,
    requests: u64,
    choosing: Option<(u64, Wanted)>,
    effects: Vec<Effect>,
}

fn seconds(time: Timestamp) -> i64 {
    time.unix_millis() / 1000
}

/// Whose key it is, as the words name them.
fn whose(person: &PersonRow) -> Whose {
    named(&person.name, &person.address)
}

fn named(name: &DisplayName, address: &str) -> Whose {
    let who = Mailbox {
        name: name.clone(),
        address: ClaimedAddress::new(address),
    };
    let domain = address.rsplit_once('@').map_or("", |(_, domain)| domain);
    Whose {
        name: who.label().to_owned(),
        first: if name.is_empty() {
            who.label().to_owned()
        } else {
            first_name(&who).to_owned()
        },
        domain: ClaimedAddress::new(domain).as_str().to_owned(),
    }
}

/// "Ended on 1 December".
fn over(why: &KeyOver, calendar: &Calendar) -> String {
    match why {
        KeyOver::Ended(at) => format!("Ended on {}", near_day(calendar, *at)),
        KeyOver::Withdrawn {
            is_unchecked: true, ..
        } => "May have been withdrawn".to_owned(),
        KeyOver::Withdrawn { when: Some(at), .. } => {
            format!("Withdrawn on {}", near_day(calendar, *at))
        }
        KeyOver::Withdrawn { .. } => "Withdrawn".to_owned(),
        KeyOver::NotForMail => "Can't be used for encrypted mail".to_owned(),
    }
}

fn vouched(by: &DisplayName) -> String {
    match by.as_str() {
        "" => "Vouched for".to_owned(),
        by => format!("Vouched for by {by}"),
    }
}

fn state(person: &PersonRow, calendar: &Calendar) -> Said {
    match &person.state {
        PersonState::NotYet => Said::default(),
        PersonState::Compared(at) => Said::new("check", compared(*at, calendar)),
        PersonState::VouchedFor(by) => Said::new("check", vouched(by)),
        PersonState::NotCompared => Said::new("key", "Not compared"),
        PersonState::New => Said::new("warning", "New key, not compared"),
        PersonState::Over(why) => Said::new("warning", over(why, calendar)),
        PersonState::NotTheirs => Said::new("close", format!("Not {}'s key", whose(person).first)),
    }
}

fn compared(at: Timestamp, calendar: &Calendar) -> String {
    format!("Compared on {}", near_day(calendar, seconds(at)))
}

fn company(row: &CompanyRow, calendar: &Calendar) -> Said {
    match row.ended {
        Some(at) => Said::new("warning", format!("Ended on {}", near_day(calendar, at))),
        None => Said::new(
            "check",
            format!(
                "Trusted by you on {}",
                near_day(calendar, seconds(row.since))
            ),
        ),
    }
}

/// "today at 09:41", "on 3 December".
fn first_seen(at: Timestamp, calendar: &Calendar) -> String {
    let is_today = calendar.day_of(at) == calendar.today();
    if is_today {
        format!("First seen today at {}", calendar.time_of_day(at))
    } else {
        format!("First seen on {}", near_day(calendar, seconds(at)))
    }
}

fn line(person: &PersonRow, at: usize, calendar: &Calendar) -> KeyLine {
    let one = &person.keys[at];
    let newest = person.keys.iter().map(|key| key.first_seen).max();
    let is_new = Some(one.first_seen) == newest;
    let is_certificate = one.key.kind() == KeyKind::Smime;
    let name = match (person.keys.len(), is_certificate, is_new) {
        (1, false, _) => "Key",
        (1, true, _) => "Certificate",
        (_, false, true) => "New key",
        (_, false, false) => "Older key",
        (_, true, true) => "New certificate",
        (_, true, false) => "Older certificate",
    };
    let (mut text, icon, mut action) = match &one.standing {
        KeyStanding::Compared(when) => {
            let compared = compared(*when, calendar);
            let used = near_day(calendar, seconds(one.last_seen));
            let text = if is_new {
                compared
            } else {
                format!("{compared}, used until {used}")
            };
            (text, "check", "Show")
        }
        KeyStanding::Vouched(by) => (vouched(by), "check", "Show"),
        KeyStanding::Seen | KeyStanding::NotYet => {
            let text = first_seen(one.first_seen, calendar);
            (text, "key", "Compare…")
        }
        KeyStanding::NotTheirs => {
            let text = format!("Not {}'s key", whose(person).first);
            (text, "close", "Compare again…")
        }
    };
    if let Some(why) = &one.over {
        text = format!("{text} · {}", over(why, calendar));
        if matches!(why, KeyOver::Withdrawn { .. }) && one.standing == KeyStanding::Seen {
            // That it is theirs would change nothing any more.
            action = "Show";
        }
    }
    KeyLine {
        name,
        text,
        icon,
        action,
    }
}

impl PeopleKeysView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn send(&mut self, work: Option<Work>, command: KeysCommand) -> KeysTask {
        let task = KeysTask::next();
        self.works.extend(work.map(|work| (task, work)));
        self.effects
            .push(Effect::Send(Command::Keys(task, command)));
        task
    }

    fn tell(&mut self, text: String) {
        self.effects.push(Effect::Tell(Notice {
            text,
            offer: None,
            error: false,
            undoable: false,
        }));
    }

    /// Another one for each page and dialog.
    fn number(&mut self) -> u64 {
        self.numbers += 1;
        self.numbers
    }

    // --- The page -------------------------------------------------------------------------------

    /// It was opened, or "Try again" pressed.
    pub(crate) fn open(&mut self) {
        if !self.is_open {
            self.no = self.number();
        }
        self.is_open = true;
        self.is_visit = false;
        self.send(None, KeysCommand::OpenPeople);
    }

    /// It was closed. What is under way goes on, and what fails is told in a toast.
    pub(crate) fn leave(&mut self) {
        self.send(None, KeysCommand::ClosePeople);
        *self = Self {
            requests: self.requests,
            numbers: self.numbers,
            effects: std::mem::take(&mut self.effects),
            works: std::mem::take(&mut self.works),
            // The file is still wanted, if the user is choosing where it goes.
            choosing: self.choosing.take(),
            ..Self::default()
        };
    }

    pub(crate) fn search(&mut self, text: &str) {
        text.trim().clone_into(&mut self.query);
    }

    fn people(&self) -> &[PersonRow] {
        self.page.as_ref().map_or(&[], |page| &page.people)
    }

    fn found(&self) -> (Vec<&PersonRow>, Vec<&CompanyRow>) {
        let query = self.query.to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        let people = self.people().iter();
        let people = people.filter(|one| has(one.name.as_str()) || has(&one.address));
        let companies = self.page.iter().flat_map(|page| &page.companies);
        let companies = companies.filter(|one| has(one.name.as_str()));
        (people.collect(), companies.collect())
    }

    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<Row> {
        let (people, companies) = self.found();
        let people = people.into_iter().map(|person| {
            let who = whose(person);
            Row {
                initials: initials(person.name.as_str(), &person.address),
                // A key without a name has only its address, which stands once.
                address: if person.name.is_empty() {
                    String::new()
                } else {
                    person.address.clone()
                },
                name: who.name,
                said: state(person, calendar),
                is_company: false,
            }
        });
        let companies = companies.into_iter().map(|row| Row {
            name: row.name.as_str().to_owned(),
            initials: initials(row.name.as_str(), ""),
            address: String::new(),
            said: company(row, calendar),
            is_company: true,
        });
        people.chain(companies).collect()
    }

    /// Opens the person in this row.
    pub(crate) fn open_row(&mut self, row: usize) -> bool {
        let (people, _) = self.found();
        let address = people.get(row).map(|person| person.address.clone());
        let is_one = address.is_some();
        if is_one {
            self.shown = address;
        }
        is_one
    }

    /// "Remove" on the company in this row.
    pub(crate) fn remove_row(&mut self, row: usize) {
        let (people, companies) = self.found();
        let one = row.checked_sub(people.len());
        let Some(one) = one.and_then(|at| companies.get(at)) else {
            return;
        };
        let (company, name) = (one.id, one.name.as_str().to_owned());
        let words = format!("{name} is no longer trusted");
        self.send(
            Some(Work::Remove(words)),
            KeysCommand::RemoveCompany { company },
        );
        self.forget_company(company);
    }

    /// At once: the row isn't to wait for the answer.
    fn forget_company(&mut self, company: CompanyId) {
        if let Some(page) = &mut self.page {
            page.companies.retain(|one| one.id != company);
        }
    }

    /// "Add from a file…".
    pub(crate) fn choose_file(&mut self, window: ParentWindow) {
        self.choose_keys(false, window);
    }

    fn choose_keys(&mut self, for_message: bool, window: ParentWindow) {
        if !self.is_adding() {
            let wanted = Wanted::KeysFile { for_message };
            self.choose(wanted, FileChoice::Key { own: false }, window);
        }
    }

    fn is_adding(&self) -> bool {
        self.works
            .iter()
            .any(|(_, work)| matches!(work, Work::AddFile(_)))
    }

    fn choose(&mut self, wanted: Wanted, choice: FileChoice, window: ParentWindow) {
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing = Some((request, wanted));
        self.effects.push(Effect::Send(Command::ChooseFile {
            request,
            choice,
            window,
        }));
    }

    // --- For a message --------------------------------------------------------------------------

    /// A button at a message was pressed. The step stands over whatever is open.
    pub(crate) fn help(&mut self, help: KeyHelp, window: ParentWindow) {
        if self.is_busy() {
            return;
        }
        let (signed, is_compared) = match help {
            KeyHelp::AddFromFile | KeyHelp::TrustCompany => return self.choose_keys(true, window),
            KeyHelp::Compare(signed) => (signed, true),
            KeyHelp::Show(signed) => (signed, false),
        };
        let (address, key) = (signed.address.clone(), signed.signer.key.clone());
        self.signed = Some(signed);
        self.show(if is_compared {
            Step::Compare { address, key }
        } else {
            Step::Show { address, key }
        });
        if self.is_open {
            self.leave_what_is_gone();
        } else {
            self.visit();
        }
    }

    /// "Compare the key…" where a mail is written: the same dialog, without the page. `key` is what the key is called
    /// ([`my_mail_core::writing::key_name`]) that is asked about there: whoever compared another one would agree to one unseen.
    pub(crate) fn compare(&mut self, address: String, key: String) {
        self.to_compare = Some((address, key));
        if self.is_open {
            self.compare_wanted();
        } else {
            self.visit();
        }
    }

    fn compare_wanted(&mut self) {
        let Some(page) = &self.page else {
            return;
        };
        let Some((address, wanted)) = self.to_compare.take() else {
            return;
        };
        let problem = page.problem.as_ref().map(|why| trouble(why, Asked::File));
        let step = self.person_at(&address).and_then(|one| {
            let mut keys = one.keys.iter();
            let found = keys.find(|one| key_name(&one.key) == wanted)?;
            Some(Step::Compare {
                address: one.address.clone(),
                key: found.key.clone(),
            })
        });
        match (step, problem) {
            (Some(step), _) => self.show_next(step),
            // It couldn't be read.
            (None, Some(problem)) => self.tell(problem),
            // It is gone meanwhile, or another one is there. The bar says what is so now.
            (None, None) => {}
        }
    }

    /// Opens the page only for the step over it.
    fn visit(&mut self) {
        self.is_open = true;
        self.is_visit = true;
        self.send(None, KeysCommand::OpenPeople);
    }

    /// The step is over, and with it what the page was open for.
    fn end_visit(&mut self) {
        if self.is_visit && self.dialog.is_none() && self.to_compare.is_none() {
            self.leave();
        }
    }

    /// "Show both keys".
    pub(crate) fn show_person_at(&mut self, address: String) {
        self.wanted_person = Some(address);
        self.find_wanted_person();
    }

    fn find_wanted_person(&mut self) {
        if self.page.is_some()
            && let Some(address) = self.wanted_person.take()
        {
            let person = self.person_at(&address);
            self.shown = person.map(|person| person.address.clone());
        }
    }

    // --- One person -----------------------------------------------------------------------------

    fn person(&self) -> Option<&PersonRow> {
        let shown = self.shown.as_ref()?;
        self.person_at(shown)
    }

    fn person_at(&self, address: &str) -> Option<&PersonRow> {
        let key = address_key(address);
        let is_it = |one: &&PersonRow| address_key(&one.address) == key;
        self.people().iter().find(is_it)
    }

    /// Back to the list.
    pub(crate) fn leave_person(&mut self) {
        self.shown = None;
    }

    /// The button of a key: "Compare…", "Show".
    pub(crate) fn press(&mut self, at: usize, calendar: &Calendar) {
        let Some(person) = self.person().filter(|person| at < person.keys.len()) else {
            return;
        };
        let (address, key) = (person.address.clone(), person.keys[at].key.clone());
        let is_shown = line(person, at, calendar).action == "Show";
        self.signed = None;
        self.show(if is_shown {
            Step::Show { address, key }
        } else {
            Step::Compare { address, key }
        });
    }

    /// "Always encrypt to Mateo".
    pub(crate) fn set_always(&mut self, is_on: bool) {
        let Some(address) = self.person().map(|person| person.address.clone()) else {
            return;
        };
        if self.is_always(&address) == is_on {
            return;
        }
        let command = KeysCommand::AlwaysEncrypt {
            address: address.clone(),
            is_on,
        };
        let task = self.send(Some(Work::Always), command);
        self.always = Some((task, address, is_on));
    }

    fn is_always(&self, address: &str) -> bool {
        match &self.always {
            Some((_, whose, is_on)) if whose == address => *is_on,
            _ => self.person_at(address).is_some_and(|one| one.is_always),
        }
    }

    /// "Save as a file…": the key that is used, which is the first.
    pub(crate) fn save(&mut self, window: ParentWindow) {
        let Some(person) = self.person() else {
            return;
        };
        let key = person.keys[0].key.clone();
        let shown = match person.name.as_str() {
            "" => person.address.split('@').next().unwrap_or_default(),
            name => name,
        };
        let parts: Vec<String> = shown
            .split(|letter: char| !letter.is_alphanumeric())
            .filter(|part| !part.is_empty())
            .map(str::to_lowercase)
            .collect();
        let ending = match key.kind() {
            KeyKind::OpenPgp => "asc",
            KeyKind::Smime => "crt",
        };
        let name = SafeFileName::new(&format!("{}-key.{ending}", parts.join("-")));
        self.choose(Wanted::Place(key), FileChoice::SaveAs(name), window);
    }

    /// "Remove": every key of this person. It can be undone.
    pub(crate) fn remove_person(&mut self) {
        let Some(person) = self.person() else {
            return;
        };
        let (address, name) = (person.address.clone(), whose(person).name);
        let words = match person.keys.len() {
            1 => format!("The key of {name} was removed"),
            _ => format!("The keys of {name} were removed"),
        };
        let command = KeysCommand::RemovePerson {
            address: address.clone(),
        };
        self.send(Some(Work::Remove(words)), command);
        if let Some(page) = &mut self.page {
            page.people.retain(|one| one.address != address);
        }
        self.shown = None;
    }

    // --- The step over the page -----------------------------------------------------------------

    fn step(&self) -> Option<&Step> {
        self.dialog.as_ref().map(|dialog| &dialog.step)
    }

    fn show(&mut self, step: Step) {
        self.problem = None;
        let no = self.number();
        self.dialog = Some(Dialog { no, step });
    }

    /// Shows it as soon as no other dialog is open.
    fn show_next(&mut self, step: Step) {
        if self.dialog.is_none() {
            self.show(step);
        } else {
            self.waiting = Some(step);
        }
    }

    /// Closes the dialog. What waited until nothing is open comes now.
    fn close(&mut self) {
        self.problem = None;
        self.dialog = None;
        if let Some(step) = self.waiting.take() {
            self.show(step);
        }
    }

    fn is_open_now(&self, no: u64) -> bool {
        self.dialog.as_ref().is_some_and(|dialog| dialog.no == no)
    }

    /// Whether the dialog that is open waits for its own answer.
    fn is_busy(&self) -> bool {
        let is_for_it = |work: &Work| matches!(work, Work::Dialog(no, _) if self.is_open_now(*no));
        self.works.iter().any(|(_, work)| is_for_it(work))
    }

    /// "They match", or "They don't".
    pub(crate) fn say(&mut self, they_match: bool) {
        if self.is_busy() {
            return;
        }
        let Some(Dialog {
            no,
            step: Step::Compare { address, key },
        }) = self.dialog.clone()
        else {
            return;
        };
        let person = self.person_at(&address).map(whose);
        let first = person.map_or_else(|| address.clone(), |whose| whose.first);
        let (word, is_it) = if they_match {
            (KeyWord::Same, "is")
        } else {
            (KeyWord::Other, "isn't")
        };
        self.problem = None;
        self.send(
            Some(Work::Dialog(no, format!("this {is_it} {first}'s key"))),
            KeysCommand::SayOfKey { address, key, word },
        );
    }

    /// "Trust it".
    pub(crate) fn trust(&mut self) {
        if self.is_busy() {
            return;
        }
        if let Some(Dialog {
            no,
            step: Step::Trust { asked, companies },
        }) = &self.dialog
            && let Some(one) = companies.first()
        {
            let what = format!("you trust {}'s certificate", one.name.as_str());
            let (work, asked, company) = (Work::Dialog(*no, what), *asked, one.id);
            self.problem = None;
            self.send(Some(work), KeysCommand::TrustCompany { asked, company });
        }
    }

    /// "Later", "Close", "Don't trust it" or Esc. What is under way for it goes on.
    pub(crate) fn close_step(&mut self) {
        let next = match self.step() {
            Some(Step::Trust { asked, companies }) if companies.len() > 1 => Some(Step::Trust {
                asked: *asked,
                companies: companies[1..].to_vec(),
            }),
            _ => None,
        };
        // Each company is a question of its own.
        match next {
            Some(next) => self.show(next),
            None => self.close(),
        }
        self.end_visit();
    }

    // --- What the core says ---------------------------------------------------------------------

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Keys(KeysEvent::People(page)) if self.is_open => {
                self.page = Some(page.clone());
                self.find_wanted_person();
                self.leave_what_is_gone();
                self.compare_wanted();
            }
            Event::Keys(KeysEvent::Done { task, done }) => {
                if let Some(work) = self.take(*task) {
                    self.done(*task, work, done);
                }
            }
            Event::Keys(KeysEvent::NotDone { task, why, .. }) => {
                if let Some(work) = self.take(*task) {
                    self.not_done(*task, &work, why);
                }
            }
            Event::FileChosen { request, chosen } => self.chosen(*request, chosen),
            _ => {}
        }
        self.settle_switch();
        self.end_visit();
    }

    /// What was asked for with this number, if it was asked for here.
    fn take(&mut self, task: KeysTask) -> Option<Work> {
        let at = self.works.iter().position(|(number, _)| *number == task)?;
        Some(self.works.remove(at).1)
    }

    /// Another my-mail removed the person who is shown, or the key that is compared.
    fn leave_what_is_gone(&mut self) {
        let is_here = |address: &String, key: &KeyRef| {
            let person = self.person_at(address);
            person.is_some_and(|one| one.keys.iter().any(|known| known.key == *key))
        };
        if let Some(Step::Compare { address, key } | Step::Show { address, key }) = self.step()
            && !is_here(address, key)
        {
            // It can't be compared, but a message has it, and it can be looked at.
            let signed = self.signed.as_ref();
            let is_signed = signed.is_some_and(|signed| signed.signer.key == *key);
            if !is_signed || self.page.is_none() {
                self.close();
            } else if matches!(self.step(), Some(Step::Compare { .. })) {
                let (address, key) = (address.clone(), key.clone());
                self.show(Step::Show { address, key });
            }
        }
        if self.person().is_none() {
            self.shown = None;
        }
    }

    fn done(&mut self, task: KeysTask, work: Work, done: &KeysDone) {
        match (work, done) {
            (Work::AddFile(_), KeysDone::PeopleAdded { kept, not_kept }) => {
                self.added(kept, not_kept);
            }
            (Work::AddFile(page), KeysDone::CompanyFound(companies)) if self.is_from(page) => {
                if !self.is_open {
                    self.visit();
                }
                let step = Step::Trust {
                    asked: task,
                    companies: companies.clone(),
                };
                self.show_next(step);
            }
            (Work::AddFile(_), KeysDone::CompanyTrusted(_)) => {
                self.tell("This certificate is trusted already.".to_owned());
            }
            (Work::Dialog(no, _), _) if self.is_open_now(no) => self.close_step(),
            (Work::Remove(text), _) => {
                let undo = KeysTask::next();
                self.works.push((undo, Work::Undo));
                let command = KeysCommand::UndoRemoval { removal: task };
                self.effects.push(Effect::Tell(Notice {
                    text,
                    offer: Some(("Undo", Offer::Send(Command::Keys(undo, command)))),
                    error: false,
                    undoable: true,
                }));
            }
            (Work::Save, _) => self.tell("The key was saved".to_owned()),
            // The page that comes shows the switch, and what is back.
            _ => {}
        }
    }

    fn not_done(&mut self, task: KeysTask, work: &Work, why: &KeyTrouble) {
        let text = trouble(why, Asked::File);
        match work {
            Work::AddFile(page) if self.is_open && self.is_from(*page) => {
                self.file_problem = Some(text);
            }
            Work::Dialog(no, _) if self.is_open_now(*no) => self.problem = Some(text),
            Work::Dialog(_, what) => {
                let text = format!("It couldn't be saved that {what}. {text}");
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Work::Always => {
                if matches!(&self.always, Some((number, ..)) if *number == task) {
                    self.always = None;
                }
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Work::Save => {
                let text = match why {
                    KeyTrouble::File(_) => "The key couldn't be saved.".to_owned(),
                    KeyTrouble::DiskFull => {
                        "The key couldn't be saved: the disk is full.".to_owned()
                    }
                    _ => text,
                };
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            Work::Remove(_) => {
                self.effects.push(Effect::Tell(Notice::error(text)));
                // What was taken off the screen is still there.
                if self.is_open {
                    self.send(None, KeysCommand::OpenPeople);
                }
            }
            _ => self.effects.push(Effect::Tell(Notice::error(text))),
        }
    }

    /// The switch is as the page says once that is what the user chose.
    fn settle_switch(&mut self) {
        let is_so = match &self.always {
            Some((task, address, is_on)) => {
                let is_waited_for = self.works.iter().any(|(number, _)| number == task);
                let person = self.person_at(address);
                !is_waited_for && person.is_none_or(|person| person.is_always == *is_on)
            }
            None => false,
        };
        if is_so {
            self.always = None;
        }
    }

    /// Whether what a file brought is still for what is open: for the page it was chosen on, or for a message, which needs none.
    fn is_from(&self, page: Option<u64>) -> bool {
        page.is_none_or(|no| self.is_open && self.no == no)
    }

    fn added(&mut self, kept: &[String], not_kept: &[(String, KeyTrouble)]) {
        match kept {
            [] => {}
            [one] => self.tell(format!(
                "The key of {one} is here. Nobody has compared it yet."
            )),
            all => self.tell(format!(
                "{} keys are here. Nobody has compared them yet.",
                all.len()
            )),
        }
        // They name whose keys they are about, so they stand under the field also when the page was opened anew.
        if self.is_open {
            self.reasons = not_kept.to_vec();
        } else if !not_kept.is_empty() {
            self.effects.push(Effect::TellReasons(not_kept.to_vec()));
        }
    }

    fn chosen(&mut self, request: u64, chosen: &Chosen) {
        let Some((_, wanted)) = self.choosing.take_if(|(number, _)| *number == request) else {
            return;
        };
        let file: PathBuf = match chosen {
            Chosen::Path(file) => file.clone(),
            Chosen::Files(files) if !files.is_empty() => files[0].clone(),
            Chosen::Files(_) | Chosen::Cancelled => return,
            Chosen::Failed => {
                let text = "Couldn't open the file chooser.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
                return;
            }
        };
        match wanted {
            Wanted::KeysFile { for_message } => {
                self.file_problem = None;
                self.reasons.clear();
                let page = (!for_message).then_some(self.no);
                self.send(Some(Work::AddFile(page)), KeysCommand::AddPeople { file });
            }
            Wanted::Place(key) => {
                self.send(Some(Work::Save), KeysCommand::SavePublic { key, to: file });
            }
        }
    }
}

impl PeopleKeysView {
    /// Why nobody's key, or not everybody's, was taken out of the last file.
    fn file_problem(&self, calendar: &Calendar) -> String {
        if let Some(why) = &self.file_problem {
            return why.clone();
        }
        reasons_text(&self.reasons, calendar)
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let (people, companies) = self.found();
        let all = self.page.as_ref();
        let count = all.map_or(0, |page| page.people.len() + page.companies.len());
        let is_found = !people.is_empty() || !companies.is_empty();
        let problem = all.and_then(|page| page.problem.as_ref());
        let state = match (all, count, is_found) {
            (None, ..) => "loading",
            // Nobody is there for certain only when nothing went wrong.
            (_, 0, _) if problem.is_some() => "failed",
            (_, 0, _) => "none",
            (_, _, true) => "rows",
            _ => "not-found",
        };
        let typed = self.query.parse::<EmailAddress>().ok();
        let typed = typed.filter(|_| state == "not-found");
        let mut face = Face {
            state,
            wanted: match (self.person(), typed) {
                (Some(person), _) => person.address.clone(),
                (None, Some(address)) => address.as_str().to_owned(),
                (None, None) => String::new(),
            },
            empty_text: if state == "not-found" {
                format!("Nobody matches “{}”.", self.query)
            } else {
                String::new()
            },
            can_search: count > 0,
            failure: problem.map_or_else(String::new, |why| trouble(why, Asked::File)),
            adding: self.is_adding(),
            file_problem: self.file_problem(calendar),
            busy: self.is_busy(),
            problem: self.problem.clone().unwrap_or_default(),
            ..Face::default()
        };
        if let Some(person) = self.person() {
            self.show_person(&mut face, person, calendar);
        }
        self.show_step(&mut face, calendar);
        face
    }

    fn show_person(&self, face: &mut Face, person: &PersonRow, calendar: &Calendar) {
        let whose = whose(person);
        face.person_initials = initials(person.name.as_str(), &person.address);
        if !person.name.is_empty() {
            face.person_address.clone_from(&person.address);
        }
        face.person_note = match person.keys.len() {
            1 => "1 key".to_owned(),
            count => format!("{count} keys"),
        };
        let lines = (0..person.keys.len()).map(|at| line(person, at, calendar));
        face.person_keys = lines.collect();
        face.always = self.is_always(&person.address);
        face.always_text = format!("Always encrypt to {}", whose.first);
        if person.state == PersonState::New {
            face.person_hint = format!(
                "Until you compare the new key, my-mail asks before it encrypts to {}.",
                whose.first
            );
        }
        face.person = whose.name;
    }

    fn show_step(&self, face: &mut Face, calendar: &Calendar) {
        if let Some(dialog) = &self.dialog {
            face.turn = i32::try_from(dialog.no).unwrap_or(i32::MAX);
        }
        let digits = match self.step() {
            None => return,
            Some(Step::Trust { companies, .. }) => {
                let Some(one) = companies.first() else {
                    return;
                };
                let name = one.name.as_str();
                face.step = "trust";
                face.title = format!("Trust {name}'s certificate?");
                face.message = format!(
                    "my-mail then trusts every certificate {name} has issued: who signed, and who can read what you encrypt. Do this \
                     only if your company gave you this file, and compare the groups with the ones it tells you."
                );
                one.groups.clone()
            }
            Some(Step::Compare { address, key } | Step::Show { address, key }) => {
                let person = self.person_at(address);
                let place = person.and_then(|person| {
                    let at = person.keys.iter().position(|one| one.key == *key)?;
                    Some((person, at))
                });
                let Some((person, at)) = place else {
                    let Some(signed) = self.signed.as_ref().filter(|_| self.page.is_some()) else {
                        return;
                    };
                    face.step = "show";
                    face.title.clone_from(&signed.title);
                    face.message = about_key(key.kind(), Some(&signed.signer), calendar);
                    return show_groups(face, &signed.signer.fingerprint);
                };
                let digits = person.keys[at].groups.clone();
                let first = whose(person).first;
                if matches!(self.step(), Some(Step::Show { .. })) {
                    face.step = "show";
                    face.title = match key.kind() {
                        KeyKind::OpenPgp => format!("{first}'s key"),
                        KeyKind::Smime => format!("{first}'s certificate"),
                    };
                    face.message = line(person, at, calendar).text;
                } else {
                    let count = if digits.len() > SHORT {
                        "sixteen"
                    } else {
                        "ten"
                    };
                    face.step = "compare";
                    face.title = format!("Is this {first}'s key?");
                    face.message = format!(
                        "Call {first} and read the {count} groups to each other. They see the same in their program, under \
                         “fingerprint”."
                    );
                    "Don't ask by mail: whoever sent a wrong key would answer that too."
                        .clone_into(&mut face.notice);
                }
                digits
            }
        };
        show_groups(face, &digits);
        if face.busy {
            face.busy_text = "One moment…";
        }
    }
}

/// Whose keys of a file couldn't be used, and why.
pub(crate) fn reasons_text(reasons_of: &[(String, KeyTrouble)], calendar: &Calendar) -> String {
    let reason = |(who, why): &(String, KeyTrouble)| {
        // An address, or a company's name out of its certificate.
        let whose = named(&DisplayName::new(""), who);
        match why {
            KeyTrouble::Over(over) => over_in_file(over, &whose, calendar),
            KeyTrouble::NotTheirs => not_theirs(&whose),
            why => trouble(why, Asked::File),
        }
    };
    let mut reasons: Vec<String> = reasons_of.iter().take(REASONS).map(reason).collect();
    if reasons_of.len() > REASONS {
        reasons.push(format!("And {} more.", reasons_of.len() - REASONS));
    }
    reasons.join("\n")
}

fn show_groups(face: &mut Face, digits: &str) {
    if digits.len() > SHORT {
        face.groups_note =
            "Another program may group them differently. The letters and digits are the same.";
    }
    let lines = groups(digits);
    face.spoken = spoken_groups(&lines);
    face.groups = Groups(lines);
}

#[cfg(test)]
#[path = "people_keys_view_tests.rs"]
mod tests;
