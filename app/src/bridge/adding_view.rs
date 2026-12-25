//! What the `AddAccount` object shows and sends: which card is on screen, and what each button does (DESIGN §3.32 to §3.35).
//! The cards themselves are written in [`super::adding_card`]. Plain Rust, tested without Qt.

use my_mail_core::{
    AccountId, AccountSummary, AddingCommand, AddingState, AddressProblem, CheckFailure, Chosen,
    Command, FieldProblems, FileChoice, Leaving, LeftOut, MailServerNames, ParentWindow,
    ServerProblem, ServerTrouble, SignInAttempt, SignInState, Timestamp, TypedPassword,
    TypedServers,
};

use super::accounts_view::name_of;
use super::adding_card::{self as cards, Around, Card, action};
use super::consent::{Press, Standing};
use super::sign_in_view::Start;

/// The numbers of this object's file choosers; other objects have their own.
const FIRST_REQUEST: u64 = 4 << 32;

/// The kinds of the first card: their names here, their words, and the line under them.
pub(crate) const KINDS: [(&str, &str, &str); 6] = [
    ("microsoft", "Microsoft", "365, Outlook.com"),
    ("google", "Google", "Gmail, Workspace"),
    ("yahoo", "Yahoo", "and AOL"),
    ("icloud", "iCloud", "Apple"),
    ("fastmail", "Fastmail", ""),
    ("other", "Another server", "IMAP"),
];

/// What the object does after a call, in this order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// A sign-in begins, with this number: "Try again" on Microsoft's cards starts it once more.
    Started(SignInAttempt, Start),
    /// Stop the sign-in that was started last, here or by "Try again" of the other object.
    CancelSignIn,
    /// Show this page in the browser.
    Open(String),
    /// Put this on the clipboard.
    Copy(String),
    /// Screen readers say this.
    Announce(String),
    /// The server doesn't say which folder is for what.
    AskFolders(AccountId),
    /// The card is done with, with this account to show or without one.
    Finished(Option<AccountId>),
    /// Something to say beside the card.
    Tell(String),
}

/// What the card was opened for, to begin again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    /// The address that was typed.
    Add(String),
    /// "Enter password", "Sign in again".
    Again(AccountSummary),
    /// "Servers and password", "Change…".
    Servers(AccountSummary),
    /// "Set it up…", for an account with an app password at Gmail.
    OwnClient(AccountSummary, Leaving),
}

/// The cards of adding an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AddingView {
    card: Card,
    purpose: Purpose,
    around: Around,
    address_problem: String,
    /// The kind that was pressed before there was an address.
    kind: &'static str,
    /// "Another server" was chosen: the fields come as soon as the core takes them.
    wants_fields: bool,
    /// How many of the core's "nothing is being added" are still to come. What it said before those is about a card that was
    /// left.
    leaving: u32,
    /// The choice on the card that has some.
    choice: usize,
    /// Whose servers the card shows. What the user types or says yes to is for them alone.
    servers: Option<MailServerNames>,
    /// What was wrong with them.
    failure: Option<Box<CheckFailure>>,
    /// Since when the core's last question is there.
    standing: Standing,
    /// The core goes back to the password field and on again: that field is not shown.
    resending: bool,
    /// What to say under the ports of incoming and outgoing mail, once the fields are there.
    ports: [Option<String>; 2],
    /// The account the last card is about.
    account: Option<AccountId>,
    requests: u64,
    choosing: Option<u64>,
}

impl Default for AddingView {
    fn default() -> Self {
        Self {
            card: cards::address(),
            purpose: Purpose::Add(String::new()),
            around: Around::default(),
            address_problem: String::new(),
            kind: "",
            wants_fields: false,
            leaving: 0,
            choice: 0,
            servers: None,
            failure: None,
            standing: Standing::begin(),
            resending: false,
            ports: [None, None],
            account: None,
            requests: 0,
            choosing: None,
        }
    }
}

/// The line under an address that can't be one.
fn address_problem(problem: AddressProblem) -> &'static str {
    match problem {
        AddressProblem::NoEnding => "The end is missing: it looks like name@example.com.",
        _ => "This doesn't look like an email address: it looks like name@example.com.",
    }
}

fn adding(command: AddingCommand) -> Effect {
    Effect::Send(Command::Adding(command))
}

impl AddingView {
    pub(crate) fn card(&self) -> &Card {
        &self.card
    }

    pub(crate) fn address_problem(&self) -> &str {
        &self.address_problem
    }

    /// "Your email address", or "Your Yahoo address" after that kind was pressed.
    pub(crate) fn address_label(&self) -> String {
        let kind = KINDS.iter().find(|(id, ..)| *id == self.kind);
        match kind {
            Some((_, name, _)) if self.kind != "other" => format!("Your {name} address"),
            _ => "Your email address".to_owned(),
        }
    }

    pub(crate) fn address(&self) -> &str {
        &self.around.address
    }

    pub(crate) fn choice(&self) -> usize {
        self.choice
    }

    /// Whether "Back" is there. Not once the account is being saved: there is no way back from that.
    pub(crate) fn can_go_back(&self) -> bool {
        !matches!(self.card.state, "address" | "saving" | "added" | "left-out")
    }

    /// The first card, empty.
    pub(crate) fn open(&mut self) -> Vec<Effect> {
        let effects = self.leave();
        self.purpose = Purpose::Add(String::new());
        self.around = Around::default();
        self.kind = "";
        effects
    }

    /// Leaves whatever is shown for the first card. The address stays in its field.
    fn leave(&mut self) -> Vec<Effect> {
        let state = self.card.state;
        self.card = cards::address();
        self.address_problem.clear();
        self.wants_fields = false;
        self.resending = false;
        self.around.forget_refusal();
        self.around.from_form = false;
        self.ports = [None, None];
        self.choice = 0;
        self.choosing = None;
        match state {
            // Nothing of it is at the core any more.
            "address" | "added" | "left-out" => Vec::new(),
            // It goes on as a sign-in, and `SignIn` hears of its end.
            "microsoft" => vec![Effect::CancelSignIn],
            _ => {
                self.leaving += 1;
                vec![adding(AddingCommand::Cancel)]
            }
        }
    }

    /// "Back": to the card before, or to the end for an account that is here.
    pub(crate) fn back(&mut self) -> Vec<Effect> {
        match self.card.state {
            "paste-client" | "wrong-file" => {
                self.card = cards::own_client_steps(!matches!(self.purpose, Purpose::Add(_)));
                Vec::new()
            }
            _ if matches!(self.purpose, Purpose::Add(_)) => self.leave(),
            _ => self.cancel(),
        }
    }

    pub(crate) fn cancel(&mut self) -> Vec<Effect> {
        let mut effects = self.leave();
        effects.push(Effect::Finished(None));
        effects
    }

    /// A kind of the first card. Without an address only the field changes: every kind needs one, but for Microsoft, which
    /// asks for it in the browser.
    pub(crate) fn choose_kind(
        &mut self,
        kind: &str,
        address: &str,
        window: ParentWindow,
    ) -> Vec<Effect> {
        let Some((kind, ..)) = KINDS.iter().find(|(id, ..)| *id == kind) else {
            return Vec::new();
        };
        self.kind = kind;
        self.address_problem.clear();
        if *kind == "microsoft" && address.trim().is_empty() {
            self.card = cards::microsoft();
            let attempt = SignInAttempt::next();
            return vec![
                Effect::Started(attempt, Start::Ours),
                Effect::Send(Start::Ours.command(attempt, window)),
            ];
        }
        if address.trim().is_empty() {
            return Vec::new();
        }
        let mut effects = self.start(address, window);
        self.wants_fields = *kind == "other";
        effects.retain(|effect| !matches!(effect, Effect::Finished(_)));
        effects
    }

    /// "Continue" under the address.
    pub(crate) fn start(&mut self, address: &str, window: ParentWindow) -> Vec<Effect> {
        let address = address.trim();
        address.clone_into(&mut self.around.address);
        self.around.place.clear();
        self.around.forget_refusal();
        self.around.from_form = false;
        self.address_problem.clear();
        self.card.wrong_field = "";
        self.wants_fields = self.kind == "other";
        self.purpose = Purpose::Add(address.to_owned());
        self.account = None;
        let attempt = SignInAttempt::next();
        vec![
            Effect::Started(attempt, Start::Address(address.to_owned())),
            adding(AddingCommand::Start {
                attempt,
                address: address.to_owned(),
                window,
            }),
        ]
    }

    /// "Enter password" and "Sign in again" of an account that has no sign-in at Microsoft.
    pub(crate) fn renew(&mut self, account: &AccountSummary, window: ParentWindow) -> Vec<Effect> {
        self.about(account);
        self.purpose = Purpose::Again(account.clone());
        let attempt = SignInAttempt::next();
        vec![
            Effect::Started(attempt, Start::Again(account.clone())),
            Effect::Send(Command::SignInAgain {
                attempt,
                account: account.id,
                window,
            }),
        ]
    }

    /// "Servers and password", "Change…", and "Server settings".
    pub(crate) fn change_servers(&mut self, account: &AccountSummary) -> Vec<Effect> {
        self.about(account);
        self.purpose = Purpose::Servers(account.clone());
        vec![adding(AddingCommand::ChangeServers {
            account: account.id,
        })]
    }

    /// "Set it up…" on the page of an account with an app password at Gmail.
    /// `agreed` are the servers the page has asked about.
    pub(crate) fn set_up_own_client(
        &mut self,
        account: &AccountSummary,
        agreed: Leaving,
    ) -> Vec<Effect> {
        self.about(account);
        self.purpose = Purpose::OwnClient(account.clone(), agreed.clone());
        vec![adding(AddingCommand::SetUpOwnClient {
            account: account.id,
            agreed,
        })]
    }

    fn about(&mut self, account: &AccountSummary) {
        // The core ends what ran by itself, and says nothing of it: only the answers to earlier commands are still to come.
        let leaving = self.leaving;
        let _ = self.leave();
        self.leaving = leaving;
        self.around = Around {
            address: account.address.clone(),
            ..Around::default()
        };
        self.account = Some(account.id);
        self.card = cards::opening();
    }

    fn restart(&mut self, window: ParentWindow) -> Vec<Effect> {
        match self.purpose.clone() {
            Purpose::Add(address) => self.start(&address, window),
            Purpose::Again(account) => self.renew(&account, window),
            Purpose::Servers(account) => self.change_servers(&account),
            Purpose::OwnClient(account, agreed) => self.set_up_own_client(&account, agreed),
        }
    }

    pub(crate) fn choose(&mut self, choice: usize) {
        if choice < self.card.choices.len() {
            self.choice = choice;
        }
    }

    /// A button was pressed. `password` is what stands in the card's field; most buttons don't look at it.
    pub(crate) fn press(
        &mut self,
        action: &str,
        password: TypedPassword,
        window: ParentWindow,
        press: Press,
    ) -> Vec<Effect> {
        let has = |(known, _): &&(&str, String)| *known == action;
        let Some((action, _)) = self.card.buttons.iter().chain(&self.card.links).find(has) else {
            tracing::debug!("a button that is not on the card");
            return Vec::new();
        };
        // A yes that can't be taken back is for what somebody has read.
        let is_consent = matches!(
            *action,
            action::TRUST
                | action::USE_NAME
                | action::ASK_THUNDERBIRD
                | action::CHANGE_ANYWAY
                | action::SET_UP_ANYWAY
        );
        if is_consent && !self.standing.takes(press) {
            return Vec::new();
        }
        let one = |command| vec![adding(command)];
        match *action {
            action::CANCEL => self.cancel(),
            action::TRY_AGAIN => one(AddingCommand::TryAgain),
            action::HOW => {
                // The steps are what the user asked for, not one more reproach.
                self.around.forget_refusal();
                one(AddingCommand::TryAgain)
            }
            action::RESTART => self.restart(window),
            action::SIGN_IN => self.servers.clone().map_or_else(Vec::new, |servers| {
                one(AddingCommand::SignIn { servers, password })
            }),
            action::SIGN_IN_AGAIN => {
                let Some(servers) = self.servers.clone().filter(|_| !password.is_empty()) else {
                    return Vec::new();
                };
                self.resending = true;
                vec![
                    adding(AddingCommand::TryAgain),
                    adding(AddingCommand::SignIn { servers, password }),
                ]
            }
            action::ENTER_SERVERS => one(AddingCommand::EnterServers),
            action::ASK_THUNDERBIRD => one(AddingCommand::AskThunderbird),
            action::USE_NAME => match self.problem() {
                Some(ServerProblem::OtherName {
                    offer: Some(name), ..
                }) => one(AddingCommand::UseOfferedName(name.clone())),
                _ => Vec::new(),
            },
            action::TRUST => match self.problem() {
                Some(
                    ServerProblem::LocalProgram { fingerprint }
                    | ServerProblem::CertificateChanged { fingerprint },
                ) => one(AddingCommand::TrustProgram(*fingerprint)),
                _ => Vec::new(),
            },
            action::APP_PASSWORD => one(AddingCommand::UseAppPassword),
            action::OWN_CLIENT => one(AddingCommand::UseOwnClient),
            action::CHOOSE_FILE => self.choose_file(window),
            action::PASTE => {
                self.card = cards::paste();
                Vec::new()
            }
            action::GOOGLE => one(AddingCommand::SignInWithGoogle { window }),
            action::GOOGLE_PAGE => one(AddingCommand::OpenGooglePage { window }),
            action::ASK_GOOGLE_AGAIN => self.account.map_or_else(Vec::new, |account| {
                one(AddingCommand::AskGoogleAgain { account, window })
            }),
            action::COPY => vec![Effect::Copy(self.card.copy_text.clone())],
            action::CONTINUE if self.card.state == "how-gmail" => one(if self.choice == 0 {
                AddingCommand::UseAppPassword
            } else {
                AddingCommand::UseOwnClient
            }),
            action::CONTINUE => one(AddingCommand::Continue),
            action::CHANGE_ANYWAY => one(AddingCommand::ChangeAnyway),
            action::SET_UP_ANYWAY => one(AddingCommand::SetUpAnyway),
            action::GO_TO_ACCOUNT => {
                let mut effects = self.leave();
                effects.push(Effect::Finished(self.account));
                effects
            }
            action::ANOTHER => {
                let effects = self.leave();
                self.around.address.clear();
                effects
            }
            action::ADD_AGAIN => {
                let address = self.around.address.clone();
                self.start(&address, window)
            }
            action::OPEN_PAGE => vec![Effect::Open(self.card.page.clone())],
            // The view gives these what stands in more than one field.
            _ => Vec::new(),
        }
    }

    /// The one the card is about.
    fn problem(&self) -> Option<&ServerProblem> {
        let (trouble, _) = cards::first(self.failure.as_deref()?)?;
        Some(&trouble.problem)
    }

    /// "Open" beside a step.
    pub(crate) fn open_step(&self, step: usize) -> Vec<Effect> {
        let page = self.card.steps.get(step).map(|step| step.page);
        page.filter(|page| !page.is_empty())
            .map(|page| Effect::Open(page.to_owned()))
            .into_iter()
            .collect()
    }

    pub(crate) fn copy(&self) -> Vec<Effect> {
        let text = &self.card.copy_text;
        (!text.is_empty())
            .then(|| Effect::Copy(text.clone()))
            .into_iter()
            .collect()
    }

    pub(crate) fn copy_details(&self) -> Vec<Effect> {
        let text = &self.card.details;
        (!text.is_empty())
            .then(|| Effect::Copy(text.clone()))
            .into_iter()
            .collect()
    }

    /// "Add account" under the servers.
    pub(crate) fn use_servers(&mut self, typed: TypedServers) -> Vec<Effect> {
        if self.card.state != "by-hand" {
            return Vec::new();
        }
        // What was wrong is looked at anew, so that the same mistake is said again.
        self.mark(FieldProblems::default(), FieldProblems::default());
        vec![adding(AddingCommand::UseServers(Box::new(typed)))]
    }

    pub(crate) fn use_client(&mut self, id: &str, secret: TypedPassword) -> Vec<Effect> {
        if self.card.state != "paste-client" {
            return Vec::new();
        }
        self.card.wrong_field = "";
        self.card.field_problem.clear();
        vec![adding(AddingCommand::PasteClient {
            id: id.trim().to_owned(),
            secret,
        })]
    }

    /// A file was dropped on the card.
    pub(crate) fn use_file(&mut self, path: std::path::PathBuf) -> Vec<Effect> {
        if !matches!(self.card.state, "own-client" | "wrong-file") {
            return Vec::new();
        }
        vec![adding(AddingCommand::ReadClientFile(path))]
    }

    fn choose_file(&mut self, window: ParentWindow) -> Vec<Effect> {
        if self.choosing.is_some() {
            return Vec::new();
        }
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing = Some(request);
        vec![Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::GoogleClient,
            window,
        })]
    }

    pub(crate) fn file_chosen(&mut self, request: u64, chosen: &Chosen) -> Vec<Effect> {
        if self.choosing != Some(request) {
            return Vec::new();
        }
        self.choosing = None;
        match chosen {
            Chosen::Files(files) => files
                .first()
                .map_or_else(Vec::new, |file| self.use_file(file.clone())),
            Chosen::Path(file) => self.use_file(file.clone()),
            Chosen::Cancelled => Vec::new(),
            Chosen::Failed => vec![Effect::Tell(
                "Couldn't open the file chooser. Drop the file on the card, or paste the id and the secret.".to_owned(),
            )],
        }
    }

    /// Microsoft's sign-in, which began here, goes on.
    pub(crate) fn sign_in_told(&mut self, state: &SignInState) {
        if self.card.state != "microsoft" {
            return;
        }
        // `SignIn` tells the window of the end.
        if matches!(state, SignInState::Idle | SignInState::SignedIn { .. }) {
            self.card = cards::address();
        }
    }

    /// The core says how it goes.
    pub(crate) fn told(
        &mut self,
        state: &AddingState,
        clock: &dyn Fn(Timestamp) -> String,
    ) -> Vec<Effect> {
        if self.leaving > 0 {
            if *state == AddingState::Idle {
                self.leaving -= 1;
            }
            return Vec::new();
        }
        self.standing = Standing::begin();
        let before = self.card.clone();
        let mut effects = Vec::new();
        match state {
            AddingState::Idle => {
                if !matches!(self.card.state, "address" | "added") {
                    self.card = cards::address();
                    effects.push(Effect::Finished(None));
                }
            }
            AddingState::BadAddress(problem) => {
                self.card = cards::address();
                self.card.wrong_field = "address";
                address_problem(*problem).clone_into(&mut self.address_problem);
                effects.push(Effect::Announce(self.address_problem.clone()));
            }
            AddingState::BadServers { incoming, outgoing } => {
                self.mark(*incoming, *outgoing);
            }
            // Another card than the one that is on screen is shown: what was typed was not for those servers.
            AddingState::Password(card)
                if self.resending && self.servers.as_ref() == Some(&card.servers) => {}
            AddingState::Added {
                account,
                asks_folders,
                left_out,
            } => {
                self.account = Some(account.id);
                if *asks_folders {
                    effects.push(Effect::AskFolders(account.id));
                }
                self.signed_in(account, *left_out, &mut effects);
            }
            AddingState::Renewed { account, left_out } => {
                self.account = Some(account.id);
                self.signed_in(account, *left_out, &mut effects);
            }
            AddingState::ServersChanged { account, .. } => {
                self.card = cards::address();
                effects.push(Effect::Finished(Some(account.id)));
            }
            AddingState::AccountGone => {
                let name = match &self.purpose {
                    Purpose::Again(account)
                    | Purpose::Servers(account)
                    | Purpose::OwnClient(account, _) => name_of(account),
                    Purpose::Add(_) => "",
                };
                self.card = cards::account_gone(name, !self.around.address.is_empty());
            }
            state => self.show(state, clock, &mut effects),
        }
        self.say(&before, &mut effects);
        effects
    }

    fn signed_in(&mut self, account: &AccountSummary, left: LeftOut, effects: &mut Vec<Effect>) {
        if left.is_nothing() {
            self.card = cards::added(account);
            effects.push(Effect::Finished(Some(account.id)));
        } else {
            // The account is there; the window shows it when the user has read this.
            self.card = cards::left_out(left);
        }
    }

    fn show(
        &mut self,
        state: &AddingState,
        clock: &dyn Fn(Timestamp) -> String,
        effects: &mut Vec<Effect>,
    ) {
        self.resending = false;
        match state {
            AddingState::Password(card) => self.servers = Some(card.servers.clone()),
            AddingState::Checking { place, .. } => {
                match self.card.state {
                    "by-hand" => self.around.from_form = true,
                    "password" | "new-password" | "confirm" => self.around.from_form = false,
                    // It goes on, or begins again with what was typed before.
                    _ => {}
                }
                self.around.place.clone_from(place);
                self.around.forget_refusal();
            }
            AddingState::Failed(failure) => {
                self.servers = Some(failure.servers.clone());
                self.failure = Some(failure.clone());
                let is_refused = |trouble: &Option<ServerTrouble>| {
                    trouble
                        .as_ref()
                        .is_some_and(|trouble| cards::is_about_the_password(&trouble.problem))
                };
                self.around.refused = is_refused(&failure.incoming);
                self.around.outgoing_refused = is_refused(&failure.outgoing);
                // Another port answers: that is said under the port, where it can be changed.
                let words = |trouble: &Option<ServerTrouble>| {
                    trouble
                        .as_ref()
                        .and_then(|trouble| cards::other_port(&trouble.problem))
                };
                self.ports = [words(&failure.incoming), words(&failure.outgoing)];
                if self.around.from_form && self.ports.iter().any(Option::is_some) {
                    effects.push(adding(AddingCommand::EnterServers));
                    return;
                }
            }
            AddingState::AlreadyAdded { existing } => self.account = Some(existing.id),
            _ => {}
        }
        self.around.is_here = self.account.is_some();
        let Some(card) = cards::card(state, &self.around, clock) else {
            return;
        };
        if card.state != self.card.state {
            self.choice = 0;
        }
        self.card = card;
        if self.card.state == "by-hand" {
            self.mark_ports();
        }
        if self.wants_fields {
            match self.card.state {
                "looking" | "password" | "confirm" => {
                    self.wants_fields = false;
                    effects.push(adding(AddingCommand::EnterServers));
                }
                "microsoft" | "how-gmail" | "already-here" => self.wants_fields = false,
                _ => {}
            }
        }
    }

    fn mark_ports(&mut self) {
        let [incoming, outgoing] = std::mem::take(&mut self.ports);
        let form = &mut self.card.form;
        let (first, second) = (incoming.is_some(), outgoing.is_some());
        form.incoming.port_problem = incoming.unwrap_or_default();
        form.outgoing.port_problem = outgoing.unwrap_or_default();
        if first {
            self.card.wrong_field = "incoming.port";
        } else if second {
            self.card.wrong_field = "outgoing.port";
        }
    }

    /// Marks the fields that can't be right. The first of them takes the focus.
    fn mark(&mut self, incoming: FieldProblems, outgoing: FieldProblems) {
        if self.card.state != "by-hand" {
            return;
        }
        let form = &mut self.card.form;
        form.incoming.mark(incoming);
        form.outgoing.mark(outgoing);
        let fields = [
            (incoming.host, "incoming.host"),
            (incoming.port, "incoming.port"),
            (incoming.user, "incoming.user"),
            (incoming.password, "incoming.password"),
            (outgoing.host, "outgoing.host"),
            (outgoing.port, "outgoing.port"),
            (outgoing.user, "outgoing.user"),
            (outgoing.password, "outgoing.password"),
        ];
        let wrong = fields.into_iter().find(|(is_wrong, _)| *is_wrong);
        self.card.wrong_field = wrong.map_or("", |(_, field)| field);
    }

    /// What a screen reader hears: a line of the check that is done, or the title of another card.
    fn say(&self, before: &Card, effects: &mut Vec<Effect>) {
        let card = &self.card;
        if card.state == "checking" && before.state == "checking" {
            for (line, old) in card.lines.iter().zip(&before.lines) {
                if line.state == "done" && old.state != "done" {
                    effects.push(Effect::Announce(format!("{}, {}", line.label, line.word)));
                }
            }
            return;
        }
        let is_other = card.state != before.state || card.title != before.title;
        // The first card is said when it gets the focus.
        if is_other && card.state != "address" {
            let words = if card.busy.is_empty() {
                &card.title
            } else {
                &card.busy
            };
            effects.push(Effect::Announce(words.clone()));
        }
    }
}

#[cfg(test)]
#[path = "adding_view_tests.rs"]
mod tests;
