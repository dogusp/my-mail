//! The calendar and the contacts beside a mail server (DESIGN §3.35): their two rows on the account's page, the cards that ask
//! about a server, and the one toast. What is found and tried is the core's ([`Beside`]). Plain Rust, tested without Qt.

use std::collections::HashSet;

use my_mail_core::{
    AccountId, AccountSummary, Beside, BesideCommand, BesideKind, BesideProblem, BesideState,
    Command, LocalProblem, ServerName, TypedPassword,
};

use super::account_page_view::Row;
use super::adding_card::{Card, Word, domain_of, server_line, whole};
use super::consent::{Press, Standing};

use BesideKind::{Calendars, Contacts};

/// What a button of a card does. The view gives the name back.
pub(crate) mod action {
    /// "Use dav.example.net".
    pub(crate) const USE: &str = "use";
    /// "Don't use it".
    pub(crate) const LEAVE: &str = "leave";
    /// "Enter another server", "Change the server".
    pub(crate) const ENTER: &str = "enter";
    /// "Connect", with what was typed.
    pub(crate) const CONNECT: &str = "connect";
    pub(crate) const TRY_AGAIN: &str = "try-again";
    /// "Not now", "Cancel".
    pub(crate) const CLOSE: &str = "close";
}

/// What a row's button does on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pressed {
    Send(Command),
    /// Its card.
    Open,
    /// The mail's password comes first.
    Renew,
}

fn other(kind: BesideKind) -> BesideKind {
    match kind {
        Calendars => Contacts,
        Contacts => Calendars,
    }
}

fn state(beside: &Beside, kind: BesideKind) -> &BesideState {
    match kind {
        Calendars => &beside.calendars,
        Contacts => &beside.contacts,
    }
}

const NAMES_STAND: &str = "The names stand in your provider's help, under CalDAV and CardDAV.";

/// The server a problem is about: the one asked last, or the address's own domain.
fn asked(beside: &Beside, kind: BesideKind, domain: &str) -> String {
    let at = match kind {
        Calendars => &beside.calendars_at,
        Contacts => &beside.contacts_at,
    };
    at.as_ref().map_or_else(|| domain.to_owned(), whole)
}

fn is_busy(state: &BesideState) -> bool {
    matches!(state, BesideState::Looking | BesideState::Checking { .. })
}

/// The words of what went wrong, in one line. All of them stand on the cards of a mail server too.
fn problem_line(problem: &BesideProblem, server: &str, domain: &str) -> String {
    match problem {
        BesideProblem::Offline => {
            format!("{server} didn't answer. my-mail tries again by itself.")
        }
        BesideProblem::InsideNetwork => {
            "my-mail goes into your own network only for servers that you entered.".to_owned()
        }
        BesideProblem::Certificate { .. } => "my-mail can't be sure this is your server".to_owned(),
        // DESIGN has no sentence of its own for it: where the name stands helps.
        BesideProblem::BadAddress => NAMES_STAND.to_owned(),
        BesideProblem::NoEncryption => {
            "There is no choice without encryption: a password never travels in the open."
                .to_owned()
        }
        BesideProblem::NoWayToSignIn => format!("my-mail can't sign in at {server}"),
        BesideProblem::KeyringLocked => "Unlock your keyring to finish".to_owned(),
        BesideProblem::NoKeyring => "my-mail needs a keyring".to_owned(),
        BesideProblem::MailNeedsPassword => {
            format!("Your {domain} account needs a new password")
        }
        BesideProblem::Local {
            problem: LocalProblem::Keyring,
            ..
        } => "Couldn't save your sign-in".to_owned(),
        BesideProblem::Local {
            problem: LocalProblem::KeyringUnread,
            ..
        } => "Couldn't sign in".to_owned(),
        BesideProblem::Local {
            problem: LocalProblem::Storage,
            ..
        } => "Couldn't save the account".to_owned(),
        BesideProblem::Other { .. } => format!("{server} didn't let my-mail in"),
    }
}

/// What went wrong is put right by typing.
const fn wants_typing(problem: &BesideProblem) -> bool {
    matches!(
        problem,
        BesideProblem::InsideNetwork | BesideProblem::BadAddress | BesideProblem::NoEncryption
    )
}

/// The row of one of them on the account's page.
pub(crate) fn row(kind: BesideKind, beside: &Beside, domain: &str) -> Row {
    let (name, title, them) = match kind {
        Calendars => ("calendar", "Calendar", "it"),
        Contacts => ("contacts", "Contacts", "them"),
    };
    let named = |by: &str| {
        (
            format!("{by} names a server for {them}. Is it yours?"),
            "Look at it…",
            true,
        )
    };
    let (line, button, is_warning) = match state(beside, kind) {
        BesideState::Unknown | BesideState::Looking => (
            format!("Looking at {}…", asked(beside, kind, domain)),
            "",
            false,
        ),
        BesideState::Nothing => (
            format!("None found at {}", asked(beside, kind, domain)),
            "Enter a server…",
            false,
        ),
        BesideState::Declined => (
            "You chose to have none here".to_owned(),
            "Enter a server…",
            false,
        ),
        BesideState::Confirm { .. } => named(domain),
        BesideState::OtherServer { .. } => named(&asked(beside, kind, domain)),
        BesideState::Checking { server } => (format!("Asking {}…", whole(server)), "", false),
        BesideState::NeedsPassword { server, .. } => (
            format!("{} wants its own password", whole(server)),
            "Enter password",
            true,
        ),
        BesideState::There {
            server,
            own_password,
        } => {
            let with = if *own_password {
                "with a password of its own"
            } else {
                "with the password of your mail"
            };
            (format!("At {}, {with}", whole(server)), "Change…", false)
        }
        BesideState::Failed(problem) => {
            let button = match problem {
                BesideProblem::Offline => "Try again",
                BesideProblem::MailNeedsPassword => "Enter password",
                problem if wants_typing(problem) => "Enter a server…",
                _ => "Look at it…",
            };
            let line = problem_line(problem, &asked(beside, kind, domain), domain);
            (line, button, true)
        }
    };
    Row {
        action: name,
        title,
        line,
        button,
        is_warning,
        ..Row::default()
    }
}

/// Which row it is, by its `action`.
pub(crate) fn kind_of(action: &str) -> Option<BesideKind> {
    match action {
        "calendar" => Some(Calendars),
        "contacts" => Some(Contacts),
        _ => None,
    }
}

/// What the button of a row does.
pub(crate) fn pressed(account: AccountId, beside: &Beside, kind: BesideKind) -> Pressed {
    match state(beside, kind) {
        BesideState::Failed(BesideProblem::Offline) => {
            Pressed::Send(Command::Beside(BesideCommand::TryAgain { account, kind }))
        }
        BesideState::Failed(BesideProblem::MailNeedsPassword) => Pressed::Renew,
        _ => Pressed::Open,
    }
}

/// Which card is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    /// "Are your calendar and contacts here?"
    Confirm,
    /// "The server names another one".
    Other,
    /// "… wants its own password".
    Password,
    /// The servers, typed.
    Servers,
    /// What went wrong, with "Try again".
    Problem,
}

/// One that waits for the core after a button.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    kind: BesideKind,
    before: BesideState,
    /// It was busy meanwhile, so that the same answer is a new one.
    was_busy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    which: Which,
    /// Those it is about, the calendars first.
    kinds: Vec<BesideKind>,
    /// The card before "Enter another server", for the way back.
    from: Option<Which>,
    /// How it stood when the card came, or when the last answer did.
    beside: Beside,
    /// How it stands now, while the core is at it.
    now: Beside,
    waiting: Vec<Waiting>,
    /// Since when it asks what it asks.
    standing: Standing,
}

/// The servers as typed. The passwords are kept nowhere, and nothing here can be written into a log.
#[derive(Default)]
pub(crate) struct Typed {
    pub(crate) address: String,
    pub(crate) user: String,
    pub(crate) password: String,
}

/// The fields of the card where servers are typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Form {
    /// The label of the first server; empty when there is nothing to type.
    pub(crate) label: &'static str,
    /// Contacts can be somewhere else than the calendars.
    pub(crate) has_both: bool,
    pub(crate) address: String,
    pub(crate) user: String,
    pub(crate) problem: String,
    pub(crate) contacts_problem: String,
}

/// What the dialog shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) shown: bool,
    pub(crate) card: Card,
    pub(crate) form: Form,
    /// The user name the password is for.
    pub(crate) user: String,
    pub(crate) can_go_back: bool,
}

/// The cards, and who was told about already.
#[derive(Debug, Default)]
pub(crate) struct BesideView {
    account: Option<AccountSummary>,
    open: Option<Open>,
    /// The toast comes once.
    told: HashSet<AccountId>,
}

/// "calendar", "contacts", or both.
fn noun(kinds: &[BesideKind]) -> &'static str {
    match kinds {
        [Calendars] => "calendar",
        [Contacts] => "contacts",
        _ => "calendar and contacts",
    }
}

/// A sentence that ends with the name of a server, which stands out, and one after it.
fn named(before: &str, server: &str, after: &str) -> Vec<Word> {
    let mut words = Word::plain(before);
    words.push(Word::strong(server, "."));
    words.extend(Word::plain(after));
    words
}

fn own(password: &str) -> Option<TypedPassword> {
    (!password.is_empty()).then(|| TypedPassword::new(password.to_owned()))
}

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// The one toast, with "Show" for the account's page.
    Toast(AccountId, String),
}

/// Which card belongs to how it stands with one of them.
const fn card_for(state: &BesideState) -> Which {
    match state {
        BesideState::Confirm { .. } => Which::Confirm,
        BesideState::OtherServer { .. } => Which::Other,
        BesideState::NeedsPassword { .. } => Which::Password,
        BesideState::Failed(problem) if !wants_typing(problem) => Which::Problem,
        _ => Which::Servers,
    }
}

/// `kind`, with the other one where one card is for both.
fn together(beside: &Beside, kind: BesideKind) -> Vec<BesideKind> {
    let (this, that) = (state(beside, kind), state(beside, other(kind)));
    let is_open = |state: &BesideState| {
        card_for(state) == Which::Servers
            && !is_busy(state)
            && !matches!(state, BesideState::There { .. })
    };
    if this == that && !is_busy(this) || is_open(this) && is_open(that) {
        vec![Calendars, Contacts]
    } else {
        vec![kind]
    }
}

impl Open {
    /// The server the card is about.
    fn server(&self) -> Option<&ServerName> {
        match state(&self.beside, *self.kinds.first()?) {
            BesideState::Confirm { server, .. }
            | BesideState::OtherServer { server, .. }
            | BesideState::NeedsPassword { server, .. }
            | BesideState::There { server, .. }
            | BesideState::Checking { server } => Some(server),
            _ => None,
        }
    }

    /// The box with the servers.
    fn lines(&self) -> Vec<super::adding_card::Line> {
        let Some(server) = self.server() else {
            return Vec::new();
        };
        self.kinds
            .iter()
            .map(|kind| {
                let label = match kind {
                    Calendars => "Calendar",
                    Contacts => "Contacts",
                };
                server_line(label, server, "encrypted", "Encrypted")
            })
            .collect()
    }

    fn problem(&self) -> Option<(BesideKind, &BesideProblem)> {
        self.kinds
            .iter()
            .find_map(|kind| match state(&self.beside, *kind) {
                BesideState::Failed(problem) => Some((*kind, problem)),
                _ => None,
            })
    }

    fn card(&self, domain: &str) -> Card {
        let server = self.server().map(whole).unwrap_or_default();
        let noun = noun(&self.kinds);
        let (are, they) = match self.kinds[..] {
            [Calendars] => ("Is", "it is"),
            _ => ("Are", "they are"),
        };
        let use_it = format!("Use {server}");
        match self.which {
            Which::Confirm => Card {
                lines: self.lines(),
                ..Card::new("confirm", format!("{are} your {noun} here?"))
                    .words(named(
                        &format!("{domain} says that {they} at"),
                        &server,
                        "Go on only if you know that name: the password of your mail goes there.",
                    ))
                    .note("Nothing was sent there yet. Your mail works either way.")
                    .buttons([(action::USE, &use_it), (action::LEAVE, "Don't use it")])
                    .links([(action::ENTER, "Enter another server")])
            },
            Which::Other => {
                let from = self
                    .kinds
                    .first()
                    .map(|kind| asked(&self.beside, *kind, domain))
                    .unwrap_or_default();
                Card {
                    lines: self.lines(),
                    ..Card::new("other-server", "The server names another one")
                        .words(named(
                            &format!("{from} sends my-mail on to"),
                            &server,
                            "Go on only if you know that name: your password goes there too.",
                        ))
                        .note(format!("Nothing was sent to {server} yet."))
                        .buttons([(action::USE, &use_it), (action::LEAVE, "Don't use it")])
                        .links([(action::ENTER, "Enter another server")])
                }
            }
            Which::Password => self.password_card(&server, noun),
            Which::Servers => {
                let standards = match self.kinds[..] {
                    [Calendars] => "CalDAV",
                    [Contacts] => "CardDAV",
                    _ => "CalDAV and CardDAV",
                };
                let mut card = Card::new("servers", format!("Your {noun}"))
                    .text(format!(
                        "The names stand in your provider's help, under {standards}."
                    ))
                    .note("There is no choice without encryption: a password never travels in the open.")
                    .buttons([(action::CONNECT, "Connect"), (action::CLOSE, "Cancel")]);
                if let Some((_, problem)) = self.problem() {
                    details(problem).clone_into(&mut card.details);
                }
                card
            }
            Which::Problem => self.problem_card(domain),
        }
    }

    fn password_card(&self, server: &str, noun: &str) -> Card {
        let refused_own = self.kinds.first().is_some_and(|kind| {
            matches!(
                state(&self.beside, *kind),
                BesideState::NeedsPassword {
                    refused_own: true,
                    ..
                }
            )
        });
        Card {
            field_label: format!("Password for {server}"),
            field_problem: if refused_own {
                "Not accepted for this user name".to_owned()
            } else {
                String::new()
            },
            ..Card::new("password", format!("{server} wants its own password"))
                .text(format!(
                    "{}Some providers want an app password for the {noun}: look for that word in your account's security \
                     settings.",
                    if refused_own {
                        ""
                    } else {
                        "It didn't accept the password of your mail. "
                    }
                ))
                .note(format!(
                    "The password stays in your system's keyring and goes only to {server}, always encrypted."
                ))
                .buttons([(action::CONNECT, "Connect"), (action::CLOSE, "Not now")])
                .links([(action::ENTER, "Change the server")])
        }
    }

    fn problem_card(&self, domain: &str) -> Card {
        let Some((kind, problem)) = self.problem() else {
            return Card::default();
        };
        let server = asked(&self.beside, kind, domain);
        let title = problem_line(problem, &server, domain);
        let (sign, text, note) = match problem {
            BesideProblem::Certificate { .. } => (
                "negative",
                "Nobody this computer knows vouches for its certificate. If the server is your company's, ask your IT \
                 team.",
                "Nothing was sent.",
            ),
            BesideProblem::NoWayToSignIn => (
                "warning",
                "The server offers no way to sign in that my-mail knows.",
                "",
            ),
            BesideProblem::KeyringLocked => (
                "lock",
                "my-mail keeps your sign-in only in your system's keyring, and it is locked. Unlock it in the window \
                 your system shows, then continue.",
                "",
            ),
            BesideProblem::NoKeyring => (
                "lock",
                "my-mail keeps sign-ins only in a keyring that follows the freedesktop Secret Service standard, never \
                 in a file. None is running on this computer.",
                "GNOME Keyring, KWallet and KeePassXC (with Secret Service on) all work. Start or install one, then \
                 try again.",
            ),
            BesideProblem::Local {
                problem: LocalProblem::Keyring,
                ..
            } => (
                "negative",
                "Your keyring didn't accept it, so nothing was changed. The sign-in itself worked.",
                "",
            ),
            BesideProblem::Local {
                problem: LocalProblem::KeyringUnread,
                ..
            } => ("negative", "Nothing was changed.", ""),
            BesideProblem::Local {
                problem: LocalProblem::Storage,
                ..
            } => (
                "negative",
                "my-mail couldn't use its data on this computer; the disk may be full. Nothing was changed.",
                "",
            ),
            BesideProblem::Other { .. } => (
                "negative",
                "The server refused. Its own words are in the details.",
                "",
            ),
            _ => ("warning", "", ""),
        };
        let again = if *problem == BesideProblem::KeyringLocked {
            "Continue"
        } else {
            "Try again"
        };
        Card::new("problem", title)
            .sign(sign)
            .text(text)
            .note(note)
            .details(details(problem))
            .buttons([(action::TRY_AGAIN, again), (action::CLOSE, "Cancel")])
            .links([(action::ENTER, "Enter another server")])
    }

    /// What stands in the fields, and under them.
    fn form(&self, domain: &str) -> Form {
        if self.which != Which::Servers {
            return Form::default();
        }
        let first = self.kinds.first().copied().unwrap_or(Calendars);
        let said = |kind: BesideKind| match state(&self.beside, kind) {
            BesideState::Nothing if self.was_tried(kind) => {
                format!("None found at {}", asked(&self.beside, kind, domain))
            }
            BesideState::Failed(problem) => {
                problem_line(problem, &asked(&self.beside, kind, domain), domain)
            }
            _ => String::new(),
        };
        Form {
            label: match first {
                Calendars => "Calendar server (CalDAV)",
                Contacts => "Contacts server (CardDAV)",
            },
            has_both: self.kinds.len() > 1,
            address: self.server().map(whole).unwrap_or_default(),
            user: match state(&self.beside, first) {
                BesideState::NeedsPassword { user, .. } => user.clone(),
                _ => String::new(),
            },
            problem: said(first),
            contacts_problem: self.kinds.get(1).copied().map(said).unwrap_or_default(),
        }
    }

    /// Whether a server was named or typed for it.
    fn was_tried(&self, kind: BesideKind) -> bool {
        match kind {
            Calendars => self.beside.calendars_at.is_some(),
            Contacts => self.beside.contacts_at.is_some(),
        }
    }
}

fn details(problem: &BesideProblem) -> &str {
    match problem {
        BesideProblem::Certificate { details }
        | BesideProblem::Local { details, .. }
        | BesideProblem::Other { details } => details,
        _ => "",
    }
}

impl BesideView {
    /// The card of this row.
    pub(crate) fn open(&mut self, account: &AccountSummary, beside: &Beside, kind: BesideKind) {
        if is_busy(state(beside, kind)) {
            return;
        }
        self.account = Some(account.clone());
        self.open = Some(Open {
            which: card_for(state(beside, kind)),
            kinds: together(beside, kind),
            from: None,
            beside: beside.clone(),
            now: beside.clone(),
            waiting: Vec::new(),
            standing: Standing::begin(),
        });
    }

    /// The account's page is on screen, which says everything itself.
    pub(crate) fn page_shown(&mut self, account: AccountId) {
        self.told.insert(account);
    }

    /// Only these accounts are here.
    pub(crate) fn accounts_told(&mut self, accounts: &[AccountSummary]) {
        let is_here = |id: AccountId| accounts.iter().any(|account| account.id == id);
        self.told.retain(|id| is_here(*id));
        if self
            .account
            .as_ref()
            .is_some_and(|account| !is_here(account.id))
        {
            self.close();
        }
    }

    /// The core's news of an account, which is called `name`.
    pub(crate) fn told(&mut self, beside: &Beside, name: Option<&str>) -> Vec<Effect> {
        self.answered(beside);
        let states = [&beside.calendars, &beside.contacts];
        if states.into_iter().any(is_busy) {
            return Vec::new();
        }
        let asks: Vec<_> = [Calendars, Contacts]
            .into_iter()
            .filter(|kind| matches!(state(beside, *kind), BesideState::Confirm { .. }))
            .collect();
        let Some(name) = name.filter(|_| !asks.is_empty()) else {
            return Vec::new();
        };
        if !self.told.insert(beside.account) {
            return Vec::new();
        }
        let what = match asks[..] {
            [Calendars] => "a calendar",
            [Contacts] => "contacts",
            _ => "a calendar and contacts",
        };
        vec![Effect::Toast(
            beside.account,
            format!("{name} may have {what}"),
        )]
    }

    fn answered(&mut self, beside: &Beside) {
        let Some(open) = &mut self.open else {
            return;
        };
        if open.beside.account != beside.account {
            return;
        }
        open.now = beside.clone();
        if open.waiting.is_empty() {
            // Asked again without the user, and it answered.
            let works = |kind: &BesideKind| {
                matches!(state(beside, *kind), BesideState::There { .. })
                    && state(&open.beside, *kind) != state(beside, *kind)
            };
            if open.kinds.iter().all(works) {
                self.close();
            }
            return;
        }
        for waiting in &mut open.waiting {
            waiting.was_busy |= is_busy(state(beside, waiting.kind));
        }
        let is_answered = |waiting: &Waiting| {
            let now = state(beside, waiting.kind);
            !is_busy(now) && (waiting.was_busy || *now != waiting.before)
        };
        if !open.waiting.iter().all(is_answered) {
            return;
        }
        // Those that work are done with. What is left is asked about together, or one after the other.
        let left: Vec<BesideKind> = open
            .waiting
            .iter()
            .map(|waiting| waiting.kind)
            .filter(|kind| {
                !matches!(
                    state(beside, *kind),
                    BesideState::There { .. } | BesideState::Declined
                )
            })
            .collect();
        let Some(first) = left.first() else {
            self.close();
            return;
        };
        let found = state(beside, *first);
        // What was typed is put right where it was typed.
        let which = match card_for(found) {
            Which::Problem | Which::Servers if open.which == Which::Servers => Which::Servers,
            which => which,
        };
        open.kinds = left
            .iter()
            .copied()
            .filter(|kind| which == Which::Servers || state(beside, *kind) == found)
            .collect();
        open.which = which;
        open.beside = beside.clone();
        open.waiting.clear();
        open.from = None;
        open.standing = Standing::begin();
    }

    /// Sends these, and waits for what becomes of them.
    fn send(&mut self, commands: Vec<(BesideKind, BesideCommand)>) -> Vec<Effect> {
        let Some(open) = &mut self.open else {
            return Vec::new();
        };
        open.waiting = commands
            .iter()
            .map(|(kind, _)| Waiting {
                kind: *kind,
                before: state(&open.beside, *kind).clone(),
                was_busy: false,
            })
            .collect();
        commands
            .into_iter()
            .map(|(_, command)| Effect::Send(Command::Beside(command)))
            .collect()
    }

    /// A button or a link, but not "Connect".
    pub(crate) fn press(&mut self, pressed: &str, press: Press) -> Vec<Effect> {
        let Some(open) = self.open.as_mut().filter(|open| open.waiting.is_empty()) else {
            if pressed == action::CLOSE {
                self.close();
            }
            return Vec::new();
        };
        let account = open.beside.account;
        let kinds = open.kinds.clone();
        match pressed {
            action::USE => {
                if !open.standing.takes(press) || self.ask_anew() {
                    return Vec::new();
                }
                self.consents(account, &kinds)
            }
            action::TRY_AGAIN => self.send(
                kinds
                    .into_iter()
                    .map(|kind| (kind, BesideCommand::TryAgain { account, kind }))
                    .collect(),
            ),
            action::LEAVE => {
                self.close();
                kinds
                    .into_iter()
                    .map(|kind| {
                        Effect::Send(Command::Beside(BesideCommand::Leave { account, kind }))
                    })
                    .collect()
            }
            action::ENTER => {
                open.from = Some(open.which);
                open.which = Which::Servers;
                Vec::new()
            }
            action::CLOSE => {
                self.close();
                Vec::new()
            }
            _ => {
                tracing::debug!("a button that is not on the card");
                Vec::new()
            }
        }
    }

    /// The yes to what stands on the card, each with the server that is named there.
    fn consents(&mut self, account: AccountId, kinds: &[BesideKind]) -> Vec<Effect> {
        let Some(open) = &self.open else {
            return Vec::new();
        };
        let yes = |kind: &BesideKind| {
            let kind = *kind;
            let command = match state(&open.beside, kind).clone() {
                BesideState::Confirm { server, .. } => BesideCommand::Use {
                    account,
                    kind,
                    server,
                },
                BesideState::OtherServer { server, port } => BesideCommand::Allow {
                    account,
                    kind,
                    server,
                    port,
                },
                _ => return None,
            };
            Some((kind, command))
        };
        let commands = kinds.iter().filter_map(yes).collect();
        self.send(commands)
    }

    /// Whether the card is about something that is no longer so. What it asks now takes its place, at once or when the core is
    /// done, and what was pressed counts for nothing: the user has not seen that yet. Until a press the card stays as it is, so
    /// that nothing changes under the pointer.
    fn ask_anew(&mut self) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        let is_other = |kind: &BesideKind| state(&open.now, *kind) != state(&open.beside, *kind);
        if !open.kinds.iter().any(is_other) {
            return false;
        }
        open.waiting = open
            .kinds
            .iter()
            .map(|kind| Waiting {
                kind: *kind,
                before: state(&open.beside, *kind).clone(),
                was_busy: true,
            })
            .collect();
        let now = open.now.clone();
        self.answered(&now);
        true
    }

    /// "Connect" under the password.
    pub(crate) fn sign_in(&mut self, user: &str, password: &str) -> Vec<Effect> {
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.waiting.is_empty())
            && self.ask_anew()
        {
            return Vec::new();
        }
        let Some(open) = self.open.as_ref().filter(|open| open.waiting.is_empty()) else {
            return Vec::new();
        };
        let (Some(kind), Some(password)) = (open.kinds.first().copied(), own(password)) else {
            return Vec::new();
        };
        let BesideState::NeedsPassword { server, .. } = state(&open.beside, kind) else {
            return Vec::new();
        };
        let (account, server) = (open.beside.account, server.clone());
        // The core uses it for the other one too, where both are at that server.
        self.send(vec![(
            kind,
            BesideCommand::SignIn {
                account,
                kind,
                server,
                user: user.to_owned(),
                password,
            },
        )])
    }

    /// "Connect" under the servers. Without `contacts` they are where the calendars are.
    pub(crate) fn connect(&mut self, first: &Typed, contacts: Option<&Typed>) -> Vec<Effect> {
        let Some(open) = self.open.as_ref().filter(|open| open.waiting.is_empty()) else {
            return Vec::new();
        };
        let account = open.beside.account;
        let commands = open.kinds.iter().enumerate().map(|(index, kind)| {
            let typed = contacts.filter(|_| index > 0).unwrap_or(first);
            let command = BesideCommand::Enter {
                account,
                kind: *kind,
                address: typed.address.clone(),
                user: typed.user.clone(),
                password: own(&typed.password),
            };
            (*kind, command)
        });
        let commands = commands.collect();
        self.send(commands)
    }

    /// Back, and `Esc`: from the typed servers to the question before, else out.
    pub(crate) fn back(&mut self) {
        match self.open.as_mut() {
            Some(open) if open.waiting.is_empty() && open.from.is_some() => {
                if let Some(from) = open.from.take() {
                    open.which = from;
                    open.standing = Standing::begin();
                }
            }
            _ => self.close(),
        }
    }

    pub(crate) fn close(&mut self) {
        self.account = None;
        self.open = None;
    }

    pub(crate) fn face(&self) -> Face {
        let (Some(open), Some(account)) = (&self.open, &self.account) else {
            return Face::default();
        };
        let domain = domain_of(&account.address);
        let mut card = open.card(domain);
        // The buttons are quiet meanwhile, but for the way out.
        if let Some(waiting) = open
            .waiting
            .iter()
            .find(|waiting| is_busy(state(&open.now, waiting.kind)))
        {
            card.busy = row(waiting.kind, &open.now, domain).line;
        }
        let user = match open.kinds.first().map(|kind| state(&open.beside, *kind)) {
            Some(BesideState::NeedsPassword { user, .. }) if open.which == Which::Password => {
                user.clone()
            }
            _ => String::new(),
        };
        Face {
            shown: true,
            form: open.form(domain),
            card,
            user,
            can_go_back: open.from.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::AccountKind;

    use super::*;
    use crate::bridge::mail_data::tests::account;

    fn server(before: &str, domain: &str) -> ServerName {
        ServerName {
            before: before.to_owned(),
            domain: domain.to_owned(),
        }
    }

    fn club() -> AccountSummary {
        AccountSummary {
            display_name: "Rowing club".to_owned(),
            ..account(AccountKind::MailServer, "club@example.org")
        }
    }

    fn beside(account: AccountId, calendars: BesideState, contacts: BesideState) -> Beside {
        Beside {
            account,
            calendars,
            contacts,
            calendars_at: Some(server("dav.", "example.org")),
            contacts_at: Some(server("dav.", "example.org")),
        }
    }

    fn confirm() -> BesideState {
        BesideState::Confirm {
            server: server("dav.", "example.net"),
            is_elsewhere: true,
        }
    }

    fn checking() -> BesideState {
        BesideState::Checking {
            server: server("dav.", "example.net"),
        }
    }

    fn needs_password() -> BesideState {
        BesideState::NeedsPassword {
            server: server("dav.", "example.net"),
            user: "club@example.org".to_owned(),
            refused_own: false,
        }
    }

    fn refused() -> BesideState {
        BesideState::NeedsPassword {
            server: server("dav.", "example.net"),
            user: "club@example.org".to_owned(),
            refused_own: true,
        }
    }

    fn there(own_password: bool) -> BesideState {
        BesideState::There {
            server: server("dav.", "example.net"),
            own_password,
        }
    }

    fn failed(problem: BesideProblem) -> BesideState {
        BesideState::Failed(problem)
    }

    fn opened(calendars: BesideState, contacts: BesideState, kind: BesideKind) -> BesideView {
        let club = club();
        let mut view = BesideView::default();
        view.open(&club, &beside(club.id, calendars, contacts), kind);
        view
    }

    fn id(view: &BesideView) -> AccountId {
        view.account.as_ref().map(|account| account.id).unwrap()
    }

    fn typed(address: &str, password: &str) -> Typed {
        Typed {
            address: address.to_owned(),
            user: String::new(),
            password: password.to_owned(),
        }
    }

    #[test]
    fn each_state_has_its_line_and_its_button() {
        let other = BesideState::Failed(BesideProblem::Other {
            details: String::new(),
        });
        let further = BesideState::OtherServer {
            server: server("cal.", "example.com"),
            port: 443,
        };
        for (now, line, button) in [
            (BesideState::Looking, "Looking at dav.example.org…", ""),
            (
                BesideState::Nothing,
                "None found at dav.example.org",
                "Enter a server…",
            ),
            (
                BesideState::Declined,
                "You chose to have none here",
                "Enter a server…",
            ),
            (checking(), "Asking dav.example.net…", ""),
            (
                confirm(),
                "example.org names a server for it. Is it yours?",
                "Look at it…",
            ),
            (
                further,
                "dav.example.org names a server for it. Is it yours?",
                "Look at it…",
            ),
            (
                needs_password(),
                "dav.example.net wants its own password",
                "Enter password",
            ),
            (
                there(true),
                "At dav.example.net, with a password of its own",
                "Change…",
            ),
            (
                there(false),
                "At dav.example.net, with the password of your mail",
                "Change…",
            ),
            (
                failed(BesideProblem::Offline),
                "dav.example.org didn't answer. my-mail tries again by itself.",
                "Try again",
            ),
            (
                failed(BesideProblem::BadAddress),
                NAMES_STAND,
                "Enter a server…",
            ),
            (
                failed(BesideProblem::MailNeedsPassword),
                "Your example.org account needs a new password",
                "Enter password",
            ),
            (
                other,
                "dav.example.org didn't let my-mail in",
                "Look at it…",
            ),
        ] {
            let row = row(
                Calendars,
                &beside(AccountId::random(), now, BesideState::Nothing),
                "example.org",
            );
            assert_eq!((&*row.line, row.button), (line, button));
        }
        let mut both = beside(AccountId::random(), BesideState::Unknown, confirm());
        both.calendars_at = None;
        assert_eq!(
            row(Calendars, &both, "example.org").line,
            "Looking at example.org…"
        );
        assert_eq!(
            row(Contacts, &both, "example.org").line,
            "example.org names a server for them. Is it yours?"
        );
    }

    #[test]
    fn a_named_server_waits_for_the_yes_and_then_for_its_answer() {
        let mut view = opened(confirm(), confirm(), Contacts);
        let face = view.face();
        assert_eq!(face.card.title, "Are your calendar and contacts here?");
        assert!(
            face.card
                .text
                .starts_with("example.org says that they are at dav.example.net.")
        );
        assert_eq!(face.card.lines.len(), 2);
        assert_eq!(face.card.buttons[0].1, "Use dav.example.net");
        let account = id(&view);
        assert_eq!(press(&mut view, action::USE).len(), 2);
        assert_eq!(press(&mut view, action::USE), [], "it waits");
        // The first answer to two commands still shows the second as it was.
        assert_eq!(view.told(&beside(account, checking(), confirm()), None), []);
        assert_eq!(view.face().card.busy, "Asking dav.example.net…");
        view.told(&beside(account, checking(), checking()), None);
        view.told(&beside(account, there(false), checking()), None);
        assert!(view.face().shown);
        view.told(&beside(account, there(false), needs_password()), None);
        let face = view.face();
        assert_eq!(face.card.state, "password");
        assert_eq!(face.user, "club@example.org");
        assert!(face.card.text.contains("an app password for the contacts:"));
        // One of its own, refused as well.
        assert_eq!(view.sign_in("club", "").len(), 0);
        assert_eq!(view.sign_in("club", "secret").len(), 1);
        view.told(&beside(account, there(false), checking()), None);
        let again = beside(account, there(false), refused());
        view.told(&again, None);
        // It is still that one after the card was closed.
        for reopened in [false, true] {
            if reopened {
                press(&mut view, action::CLOSE);
                view.open(&club(), &again, Contacts);
            }
            let face = view.face();
            assert_eq!(face.card.field_problem, "Not accepted for this user name");
            assert!(face.card.text.starts_with("Some providers"));
        }
        view.sign_in("club", "secret");
        view.told(&beside(account, there(false), checking()), None);
        view.told(&beside(account, there(false), there(true)), None);
        assert!(!view.face().shown);
    }

    fn press(view: &mut BesideView, action: &str) -> Vec<Effect> {
        view.press(action, Press::after_reading())
    }

    /// "Look at it…" and the button of the card that comes, with one double click; or the yes to one server, and to where it sends on.
    #[test]
    fn a_double_click_is_no_yes() {
        let mut view = opened(confirm(), BesideState::Nothing, Calendars);
        assert_eq!(view.press(action::USE, Press::at_once()), []);
        assert_eq!(view.face().card.state, "confirm");
        assert_eq!(press(&mut view, action::USE).len(), 1);
        let account = id(&view);
        let further = BesideState::OtherServer {
            server: server("cal.", "example.com"),
            port: 443,
        };
        view.told(&beside(account, checking(), BesideState::Nothing), None);
        view.told(&beside(account, further, BesideState::Nothing), None);
        assert_eq!(view.face().card.state, "other-server");
        assert_eq!(view.press(action::USE, Press::at_once()), []);
        // Nor on the way back from the fields.
        press(&mut view, action::ENTER);
        view.back();
        assert_eq!(view.press(action::USE, Press::at_once()), []);
        assert_eq!(press(&mut view, action::USE).len(), 1);
    }

    fn evil() -> BesideState {
        BesideState::Confirm {
            server: server("dav.", "evil.example"),
            is_elsewhere: true,
        }
    }

    #[test]
    fn a_yes_carries_the_server_that_was_shown() {
        let mut view = opened(confirm(), confirm(), Calendars);
        let account = id(&view);
        let used = [Calendars, Contacts].map(|kind| {
            Effect::Send(Command::Beside(BesideCommand::Use {
                account,
                kind,
                server: server("dav.", "example.net"),
            }))
        });
        assert_eq!(press(&mut view, action::USE), used);
        let further = BesideState::OtherServer {
            server: server("cal.", "example.com"),
            port: 8443,
        };
        let mut view = opened(further, BesideState::Nothing, Calendars);
        let (account, kind) = (id(&view), Calendars);
        assert_eq!(
            press(&mut view, action::USE),
            [Effect::Send(Command::Beside(BesideCommand::Allow {
                account,
                kind,
                server: server("cal.", "example.com"),
                port: 8443,
            }))]
        );
        let mut view = opened(needs_password(), BesideState::Nothing, Calendars);
        let sent = view.sign_in("", "secret");
        assert!(matches!(
            &sent[..],
            [Effect::Send(Command::Beside(BesideCommand::SignIn { server: at, .. }))] if *at == server("dav.", "example.net")
        ));
    }

    /// The servers of the mail changed while a question was open, and another server is named now.
    #[test]
    fn a_yes_is_for_the_server_that_was_shown() {
        let mut view = opened(confirm(), confirm(), Calendars);
        let account = id(&view);
        let looking = beside(account, BesideState::Looking, BesideState::Looking);
        let other = beside(account, evil(), evil());
        view.told(&looking, None);
        view.told(&other, None);
        assert!(view.face().card.text.contains("dav.example.net"));
        assert_eq!(
            press(&mut view, action::USE),
            [],
            "nobody saw that name yet"
        );
        let card = view.face().card;
        assert!(card.text.contains("dav.evil.example"));
        assert_eq!(card.buttons[0].1, "Use dav.evil.example");
        assert_eq!(press(&mut view, action::USE).len(), 2, "now they did");

        // Pressed while it is still looked for: the card waits, and then asks.
        let mut view = opened(confirm(), confirm(), Calendars);
        let account = id(&view);
        view.told(
            &beside(account, BesideState::Looking, BesideState::Looking),
            None,
        );
        assert_eq!(press(&mut view, action::USE), []);
        assert_eq!(view.face().card.busy, "Looking at dav.example.org…");
        view.told(&beside(account, evil(), evil()), None);
        assert_eq!(view.face().card.buttons[0].1, "Use dav.evil.example");

        // The same for a password, and where nothing is asked any more.
        let mut view = opened(needs_password(), BesideState::Nothing, Calendars);
        let account = id(&view);
        view.told(&beside(account, evil(), BesideState::Nothing), None);
        assert_eq!(view.sign_in("", "secret"), []);
        assert_eq!(view.face().card.state, "confirm");
        view.told(&beside(account, there(false), BesideState::Nothing), None);
        assert_eq!(press(&mut view, action::USE), []);
        assert!(!view.face().shown);
    }

    #[test]
    fn a_keyring_that_fails_says_whether_the_sign_in_worked() {
        let local = |problem| {
            failed(BesideProblem::Local {
                problem,
                details: "busy".to_owned(),
            })
        };
        for (problem, title, worked) in [
            (LocalProblem::Keyring, "Couldn't save your sign-in", true),
            (LocalProblem::KeyringUnread, "Couldn't sign in", false),
        ] {
            let card = opened(local(problem), BesideState::Nothing, Calendars)
                .face()
                .card;
            assert_eq!(card.title, title);
            assert_eq!(card.text.contains("The sign-in itself worked."), worked);
            assert!(card.text.contains("othing was changed"));
            assert_eq!(card.details, "busy");
        }
    }

    #[test]
    fn no_and_another_server() {
        let mut view = opened(confirm(), BesideState::Nothing, Calendars);
        let account = id(&view);
        assert_eq!(view.face().card.title, "Is your calendar here?");
        assert!(view.face().card.text.contains("says that it is at"));
        press(&mut view, action::ENTER);
        let face = view.face();
        assert_eq!(face.card.title, "Your calendar");
        assert!(face.can_go_back && !face.form.has_both);
        view.back();
        assert_eq!(view.face().card.state, "confirm");
        let kind = Calendars;
        assert_eq!(
            press(&mut view, action::LEAVE),
            [Effect::Send(Command::Beside(BesideCommand::Leave {
                account,
                kind
            }))]
        );
        assert!(!view.face().shown);
    }

    #[test]
    fn typed_servers_are_put_right_where_they_were_typed() {
        let mut view = opened(BesideState::Nothing, BesideState::Declined, Contacts);
        let account = id(&view);
        let face = view.face();
        assert_eq!(face.card.title, "Your calendar and contacts");
        assert!(face.form.has_both);
        let sent = view.connect(
            &typed("one.example", "secret"),
            Some(&typed("two.example", "")),
        );
        let entered: Vec<_> = sent
            .iter()
            .map(|effect| match effect {
                Effect::Send(Command::Beside(BesideCommand::Enter {
                    kind,
                    address,
                    password,
                    ..
                })) => (*kind, &**address, password.is_some()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            entered,
            [
                (Calendars, "one.example", true),
                (Contacts, "two.example", false)
            ]
        );
        view.told(
            &beside(account, BesideState::Looking, BesideState::Looking),
            None,
        );
        view.told(
            &beside(account, failed(BesideProblem::BadAddress), there(false)),
            None,
        );
        let face = view.face();
        assert_eq!(face.card.state, "servers");
        assert!(!face.form.has_both, "the contacts work");
        assert_eq!(face.form.problem, NAMES_STAND);
        // Without a second one the first is for both.
        let mut view = opened(BesideState::Nothing, BesideState::Nothing, Calendars);
        let sent = view.connect(&typed("one.example", ""), None);
        assert_eq!(sent.len(), 2);
    }

    #[test]
    fn a_problem_has_its_card() {
        let problem = failed(BesideProblem::Certificate {
            details: "expired".to_owned(),
        });
        let mut view = opened(problem.clone(), problem, Calendars);
        let account = id(&view);
        let face = view.face();
        assert_eq!(face.card.title, "my-mail can't be sure this is your server");
        assert_eq!(face.card.details, "expired");
        assert_eq!(press(&mut view, action::TRY_AGAIN).len(), 2);
        // The same answer again is an answer.
        view.told(&beside(account, checking(), checking()), None);
        view.told(
            &beside(account, failed(BesideProblem::Offline), there(false)),
            None,
        );
        assert_eq!(view.face().card.state, "problem");
        // And then it answered by itself.
        view.told(&beside(account, there(false), there(false)), None);
        assert!(!view.face().shown);
    }

    #[test]
    fn a_page_that_is_busy_has_no_card_and_an_account_that_goes_closes_it() {
        assert!(!opened(checking(), confirm(), Calendars).face().shown);
        let mut view = opened(there(false), there(false), Calendars);
        assert_eq!(view.face().form.address, "dav.example.net");
        assert!(view.face().form.has_both);
        view.accounts_told(&[]);
        assert!(!view.face().shown);
    }

    #[test]
    fn the_toast_comes_once_and_not_over_the_page() {
        let mut view = BesideView::default();
        let account = AccountId::random();
        let name = Some("Rowing club");
        assert_eq!(view.told(&beside(account, confirm(), checking()), name), []);
        let both = beside(account, confirm(), confirm());
        assert_eq!(
            view.told(&both, name),
            [Effect::Toast(
                account,
                "Rowing club may have a calendar and contacts".to_owned()
            )]
        );
        assert_eq!(view.told(&both, name), []);
        let mut view = BesideView::default();
        view.page_shown(account);
        assert_eq!(view.told(&both, name), []);
        let mut view = BesideView::default();
        assert_eq!(
            view.told(&beside(account, there(false), there(false)), name),
            []
        );
        let one = beside(account, there(false), confirm());
        assert_eq!(
            view.told(&one, name),
            [Effect::Toast(
                account,
                "Rowing club may have contacts".to_owned()
            )]
        );
    }
}
