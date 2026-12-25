//! Adding an account by its address (`docs/DESIGN.md` §3.32 to 3.34): from the address to its servers, a password that both
//! of them take, and the account in the database.
//!
//! One card is shown at a time ([`Card`]); a command that belongs to another one is ignored. Looking and checking run as
//! one task at a time, and what a task that was given up still says is told by its generation.
//!
//! **Nothing is written until both servers let the user in** and list their folders. **A password goes only to servers
//! that my-mail knows, that the user typed, or that the user confirmed**: the types of `crates/discover` say so, and
//! the one place that confirms is [`Manager::password_typed`], for a card that asked. A password stays in memory as long as
//! "Try again" can use it, and no longer when it was wrong.

use std::sync::Arc;

use my_mail_auth::{AccountSecret, CredentialStoreError, SignInRegistration, SignInRequest};
use my_mail_discover::{
    Address, Discoverer, Failure, Network, NotFound, NotReady, Obstacle, Origin, Outcome, Problem,
    Progress, Provider, Ready, Secret, Server, Settings, Side, SignIn, Trouble, Way as Port,
    split_host,
};
use my_mail_gmail::sign_in::GoogleClient;
use my_mail_model::{
    Account, AccountId, AppRegistration, ConfirmedFolders, DavServers, DisplayName, MailServers,
    NewAccess, NewAccount, Permissions,
};
use my_mail_net::{Host, Trust};
use my_mail_sync::Connectivity;
use secrecy::{ExposeSecret as _, SecretString};
use tokio::task::AbortHandle;

use super::super::adding::{
    AddingCommand, AddingState, CheckFailure, CheckStep, CheckSteps, ClientProblem, ConfirmServers,
    FieldProblems, MailServerNames, PasswordCard, ServerFields, ServerName, ServerTrouble,
    TypedPassword, TypedServers,
};
use super::super::failure::error_details;
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::Seen;
use super::super::view::{AccountSummary, LocalProblem, ParentWindow};
use super::google::{GoogleEnd, Own, OwnClient};
use super::own_client::{Prepared, Unprepared};
use super::{Flow, Fresh, Input, Mailbox, Manager, Plan, Purpose, Way};
use crate::Command;

/// What a task has to say.
#[derive(Debug)]
pub(crate) enum Step {
    /// The address was looked up.
    Looked(Result<Outcome, NotReady>),
    /// The check got this far.
    Reached(Progress),
    /// The check ended.
    Checked(Result<Box<Checked>, Refused>),
    /// The user was asked to open the keyring, for the card of an account that is here.
    Unlocked(Result<(), CredentialStoreError>),
    /// The file of the user's Google client was read.
    Client(Result<GoogleClient, ClientProblem>),
    /// What the keyring has for an account that signs in again.
    Kept(Box<Result<Option<AccountSecret>, CredentialStoreError>>),
    /// The browser may open this page of Google's.
    Page(String),
    /// The sign-in at Google ended.
    Google(GoogleEnd),
    /// Gmail said what the mail of an account with an app password is called with the user's own client.
    Prepared(Box<OwnClient>, Result<Prepared, Unprepared>),
}

/// Both servers let the user in.
#[derive(Debug)]
pub(crate) struct Checked {
    /// With the user names that worked.
    settings: Ready,
    asks_folders: bool,
}

#[derive(Debug)]
pub(crate) enum Refused {
    NotReady(NotReady),
    Servers(Box<Failure>),
}

/// The account that is being added.
pub(super) struct Adding {
    pub(super) generation: u64,
    pub(super) address: Address,
    pub(super) window: ParentWindow,
    pub(super) card: Card,
    /// The servers as they were found or typed. Those the password went to are ready.
    servers: Option<Servers>,
    /// What was found of them when it was not enough.
    left: NotFound,
    asked_thunderbird: bool,
    /// The check found one of them inside the user's own network.
    is_inside_network: bool,
    /// The passwords, while they can still be right.
    passwords: Option<Passwords>,
    /// The account they are for, when it is here already.
    known: Option<Box<Known>>,
    /// The user's own client at Google.
    pub(super) own: Own,
    steps: CheckSteps,
    /// What the last check found, for the buttons that do something about it.
    problems: Vec<(Side, Problem)>,
    /// What "Try again" and the network's return start again.
    pub(super) again: Again,
    /// Whether it may start again by itself; it does so once.
    may_retry: bool,
    task: Option<AbortHandle>,
}

/// An account that is here and gets a new password or other servers.
struct Known {
    account: AccountSummary,
    /// Its servers as they are kept.
    kept: MailServers,
    /// The same, to compare what is typed with.
    before: Ready,
    /// What it signs in with. `None` when the keyring has nothing of use.
    secret: Option<AccountSecret>,
    wants: Wants,
}

/// What is wanted of an account that is here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wants {
    /// A new password.
    Password,
    /// Other servers.
    Servers,
}

/// Why the card of an account that is here can't open.
enum Unknown {
    /// The keyring has to be opened first.
    Locked,
    NoKeyring,
    Failed(LocalProblem, String),
}

impl Unknown {
    const fn storage(details: String) -> Self {
        Self::Failed(LocalProblem::Storage, details)
    }
}

impl Known {
    /// Outgoing mail's own password, which a new one for incoming mail doesn't change: whether it still works, the check
    /// says. One that was typed twice is not its own.
    fn outgoing(&self) -> Option<SecretString> {
        let secret = self.secret.as_ref()?;
        let own = secret.for_outgoing(self.kept.outgoing())?;
        let incoming = secret.for_incoming(self.kept.incoming());
        let same = incoming.is_some_and(|one| one.expose_secret() == own.expose_secret());
        (!same).then(|| own.clone())
    }

    /// The password the account has for one of its servers, for an empty field: only while the server stays in its domain, so
    /// that a name typed wrong doesn't get it.
    fn password(&self, side: Side, host: &str) -> Option<SecretString> {
        let secret = self.secret.as_ref()?;
        let host = Host::new(host.trim()).ok()?;
        let before = &self.before.server(side).host;
        if split_host(&host).1 != split_host(before).1 {
            return None;
        }
        let kept = match side {
            Side::Incoming => secret.for_incoming(self.kept.incoming()),
            Side::Outgoing => secret.for_outgoing(self.kept.outgoing()),
        };
        kept.cloned()
    }
}

/// The card that is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Card {
    Looking,
    HowGmail,
    OwnClient,
    ClientReady,
    ReadingClient,
    LockedClient,
    OthersLeave,
    AtGoogle,
    LookingAtGmail,
    GoogleFailed,
    Password,
    NotFound,
    InsideNetwork,
    ByHand,
    Checking,
    Failed,
    NetworkSignIn,
    /// `waits` is whether the network's return starts it again.
    Offline {
        waits: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Again {
    Looking,
    Thunderbird,
    Checking,
    Google,
}

enum Servers {
    Found(Box<Settings>),
    Ready(Box<Ready>),
}

impl Servers {
    fn settings(&self) -> &Settings {
        match self {
            Self::Found(settings) => settings,
            Self::Ready(ready) => ready,
        }
    }
}

struct Passwords {
    incoming: SecretString,
    outgoing: Option<SecretString>,
}

impl Adding {
    pub(super) fn new(address: Address, window: ParentWindow, may_retry: bool) -> Self {
        Self {
            generation: 0,
            address,
            window,
            card: Card::Looking,
            servers: None,
            left: NotFound::default(),
            asked_thunderbird: false,
            is_inside_network: false,
            passwords: None,
            known: None,
            own: Own::default(),
            steps: CheckSteps::default(),
            problems: Vec::new(),
            again: Again::Looking,
            may_retry,
            task: None,
        }
    }

    /// Ends the task that runs, if one does.
    pub(super) fn stop(&self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }

    /// The account it is for, when that is here already.
    pub(super) fn account(&self) -> Option<AccountId> {
        let known = self.known.as_ref().map(|known| known.account.id);
        known.or(self.own.account())
    }

    /// Whether the task of `generation` is its own.
    pub(super) const fn is_at(&self, generation: u64) -> bool {
        self.generation == generation
    }

    /// Whether its mail is at Google, so that the user's own client is of use.
    fn is_at_google(&self) -> bool {
        let provider = self.servers.as_ref().map(|one| one.settings().provider());
        self.known.is_none()
            && (self.own.account().is_some() || provider == Some(Some(Provider::Google)))
    }

    fn domain(&self) -> String {
        self.address.domain().as_str().to_owned()
    }

    fn password_card(&self, settings: &Settings) -> AddingState {
        let confirm = settings
            .to_confirm(self.address.domain())
            .map(|confirm| ConfirmServers {
                incoming: ServerName::of(settings.incoming()),
                outgoing: ServerName::of(settings.outgoing()),
                is_elsewhere: confirm.is_elsewhere,
            });
        AddingState::Password(PasswordCard {
            address: self.address.email().as_str().to_owned(),
            renews: self.known.as_ref().map(|known| known.account.clone()),
            place: place(settings),
            servers: names(settings),
            help: settings.provider().and_then(Provider::help),
            turn_on: settings.turn_on(),
            confirm,
        })
    }

    /// The fields, with everything that is known.
    fn fields(&self) -> AddingState {
        let settings = self.servers.as_ref().map(Servers::settings);
        let private = &self.left.private;
        let known = |side| {
            let server: Option<&Server> = settings.map(|settings| settings.server(side));
            let (inside, half) = match side {
                Side::Incoming => (&private.incoming, &self.left.incoming),
                Side::Outgoing => (&private.outgoing, &self.left.outgoing),
            };
            let server = server.or(inside.as_ref()).or(half.as_ref());
            ServerFields::of(server, side, &self.address)
        };
        AddingState::ByHand {
            incoming: known(Side::Incoming),
            outgoing: known(Side::Outgoing),
            changes: self.known.as_ref().map(|known| known.account.clone()),
            outgoing_is_own: self.outgoing_is_own(),
            is_inside_network: settings.is_none() && !private.is_empty() || self.is_inside_network,
        }
    }
}

impl Adding {
    /// Whether outgoing mail has a user name or a password of its own, as far as that is known.
    fn outgoing_is_own(&self) -> bool {
        let typed = self
            .passwords
            .as_ref()
            .map(|typed| typed.outgoing.is_some());
        let kept = self.known.as_ref().and_then(|known| {
            let secret = known.secret.as_ref()?;
            Some(secret.has_outgoing())
        });
        let other_user = self.servers.as_ref().is_some_and(|servers| {
            let settings = servers.settings();
            settings.incoming().user != settings.outgoing().user
        });
        typed.or(kept) == Some(true) || other_user
    }
}

fn names(settings: &Settings) -> MailServerNames {
    MailServerNames {
        incoming: ServerName::of(settings.incoming()),
        outgoing: ServerName::of(settings.outgoing()),
    }
}

/// Whose servers they are: the provider's name, or the domain the mail is read at.
fn place(settings: &Settings) -> String {
    let provider = settings.provider().map(Provider::name);
    match provider.or_else(|| settings.name()) {
        Some(name) => name.to_owned(),
        None => split_host(&settings.incoming().host).1.to_owned(),
    }
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    pub(super) async fn adding(&mut self, command: AddingCommand) {
        match command {
            AddingCommand::Start {
                attempt,
                address,
                window,
            } => {
                self.attempt = attempt;
                self.start_adding(&address, window, true);
            }
            AddingCommand::NewPassword { account } => {
                self.open_known(account, Wants::Password).await;
            }
            AddingCommand::ChangeServers { account } => {
                self.open_known(account, Wants::Servers).await;
            }
            AddingCommand::SetUpOwnClient { account, agreed } => {
                self.set_up_own_client(account, agreed).await;
            }
            AddingCommand::ChangeAnyway => self.change_anyway(),
            AddingCommand::AskGoogleAgain { account, window } => {
                self.open_google(account, Some(window), None);
            }
            AddingCommand::Continue if !matches!(self.flow, Flow::Adding(_)) => match self.flow {
                Flow::Unlocking { account, wants, .. } => self.unlock_for(account, wants),
                _ => self.continue_sign_in(Way::Address),
            },
            AddingCommand::Cancel => {
                self.stop_flow();
                self.adding_state(AddingState::Idle);
            }
            other => {
                // Taken out, so that its cards and the manager's events can be used together.
                let flow = std::mem::replace(&mut self.flow, Flow::Idle);
                if let Flow::Adding(mut adding) = flow {
                    self.pressed(&mut adding, other);
                    self.flow = Flow::Adding(adding);
                } else {
                    self.flow = flow;
                }
            }
        }
    }

    /// Opens the card of an account that is here: the field for its new password, or its servers.
    pub(super) async fn open_known(&mut self, id: AccountId, wants: Wants) {
        self.stop_flow();
        let Some(account) = self.visible(id).cloned() else {
            self.adding_state(AddingState::AccountGone);
            return;
        };
        if let Some(generation) = self.changing.get(&id).copied() {
            // Its card was closed while that was being saved: it shows again how it goes.
            self.finishing(generation, Way::Address);
            return;
        }
        let known = match self.known(&account, wants).await {
            Ok(known) => known,
            Err(Unknown::Locked) => {
                self.unlock_for(id, wants);
                return;
            }
            Err(Unknown::NoKeyring) => {
                self.adding_state(AddingState::NoKeyring);
                return;
            }
            Err(Unknown::Failed(problem, details)) => {
                self.adding_state(AddingState::Local { problem, details });
                return;
            }
        };
        let Ok(address) = Address::new(account.address.as_str()) else {
            tracing::warn!("an account at a mail server has an address that can't be one");
            self.adding_state(AddingState::AccountGone);
            return;
        };
        let mut adding = Box::new(Adding::new(address, ParentWindow::none(), true));
        adding.again = Again::Checking;
        adding.servers = Some(Servers::Ready(Box::new(known.before.clone())));
        adding.known = Some(Box::new(known));
        self.ask_password(&mut adding);
        self.flow = Flow::Adding(adding);
    }

    async fn known(&self, account: &Account, wants: Wants) -> Result<Known, Unknown> {
        let kept = self.records.mail_servers(account.id).await;
        let kept = kept
            .map_err(|error| Unknown::storage(error_details(&error)))?
            .ok_or_else(|| Unknown::storage("The account has no mail server.".to_owned()))?;
        let before = Ready::of_kept(&kept);
        let before = before.map_err(|error| Unknown::storage(error_details(&error)))?;
        // Outgoing mail may have a password of its own, which would be lost if nobody knew of it.
        let secret = match self.shared.vault.load_secret(&account.identity).await {
            Ok(secret) => secret.map(|secret| secret.settled(&kept)),
            // The fields have to be filled in, and what is saved takes its place.
            Err(CredentialStoreError::Corrupt) => None,
            Err(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => {
                return Err(Unknown::Locked);
            }
            Err(CredentialStoreError::Unavailable(_)) => return Err(Unknown::NoKeyring),
            Err(error) => {
                return Err(Unknown::Failed(
                    LocalProblem::KeyringUnread,
                    error_details(&error),
                ));
            }
        };
        Ok(Known {
            account: self.summary(account),
            kept,
            before,
            secret,
            wants,
        })
    }

    /// Asks the user to open the keyring, and opens the card after that.
    fn unlock_for(&mut self, account: AccountId, wants: Wants) {
        self.stop_flow();
        let generation = self.generation;
        self.flow = Flow::Unlocking {
            generation,
            account,
            wants,
        };
        let (shared, inputs) = (Arc::clone(&self.shared), self.inputs.clone());
        self.incidental.spawn(async move {
            let step = Step::Unlocked(shared.vault.unlock().await);
            let _ = inputs.send(Input::Adding { generation, step });
        });
    }

    async fn unlocked(
        &mut self,
        account: AccountId,
        wants: Wants,
        result: Result<(), CredentialStoreError>,
    ) {
        match result {
            Ok(()) => {
                self.keyring_seen(Seen::Open).await;
                self.open_known(account, wants).await;
            }
            Err(CredentialStoreError::Unavailable(_)) => {
                self.stop_flow();
                self.adding_state(AddingState::NoKeyring);
            }
            // The user closed its window: "Continue" asks once more.
            Err(_) => self.adding_state(AddingState::KeyringLocked),
        }
    }

    pub(super) fn start_adding(&mut self, text: &str, window: ParentWindow, may_retry: bool) {
        self.stop_flow();
        let address = match Address::new(text) {
            Ok(address) => address,
            Err(problem) => {
                self.adding_state(AddingState::BadAddress(problem));
                return;
            }
        };
        // Microsoft says itself who somebody is: there the sign-in decides whether it is the same account.
        let existing = self
            .visible_at(address.email())
            .find(|account| !account.kind().is_microsoft());
        if let Some(existing) = existing {
            let existing = self.summary(existing);
            self.adding_state(AddingState::AlreadyAdded { existing });
            return;
        }
        let mut adding = Box::new(Adding::new(address, window, may_retry));
        self.look(&mut adding, Again::Looking);
        self.flow = Flow::Adding(adding);
    }

    /// A button of the card that is shown.
    fn pressed(&mut self, adding: &mut Adding, command: AddingCommand) {
        match (command, adding.card) {
            (
                AddingCommand::UseAppPassword,
                Card::HowGmail | Card::OwnClient | Card::ClientReady | Card::GoogleFailed,
            ) if adding.servers.is_some() => self.ask_password(adding),
            (
                AddingCommand::UseOwnClient,
                Card::HowGmail
                | Card::Password
                | Card::Failed
                | Card::ClientReady
                | Card::GoogleFailed,
            ) if adding.is_at_google() => self.ask_client(adding, None),
            (AddingCommand::ReadClientFile(path), Card::OwnClient) => {
                self.read_client(adding, path);
            }
            (AddingCommand::PasteClient { id, secret }, Card::OwnClient) => {
                self.paste_client(adding, &id, &secret);
            }
            (
                AddingCommand::SignInWithGoogle { window },
                Card::ClientReady | Card::GoogleFailed,
            ) => self.sign_in_at_google(adding, window),
            (AddingCommand::OpenGooglePage { window }, Card::AtGoogle) => {
                self.open_google_page(adding, window);
            }
            (AddingCommand::Continue, Card::LockedClient) => self.keyring_open(adding),
            (AddingCommand::SetUpAnyway, Card::OthersLeave) => self.others_may_leave(adding),
            (AddingCommand::AskThunderbird, Card::NotFound) => {
                self.look(adding, Again::Thunderbird);
            }
            (AddingCommand::EnterServers, card) if card != Card::Checking => {
                if let Some(known) = &mut adding.known {
                    known.wants = Wants::Servers;
                }
                adding.stop();
                // What the task has said already is given up too.
                self.generation += 1;
                adding.generation = self.generation;
                let fields = adding.fields();
                adding.card = Card::ByHand;
                self.adding_state(fields);
            }
            (AddingCommand::UseServers(typed), Card::ByHand) => self.servers_typed(adding, *typed),
            (AddingCommand::SignIn { servers, password }, Card::Password) => {
                self.password_typed(adding, &servers, password);
            }
            (AddingCommand::UseOfferedName(shown), Card::Failed) => {
                self.change_servers(adding, |ready, side, problem| match problem {
                    Problem::OtherName {
                        offer: Some(name), ..
                    } if *name == shown => ready.with_offered(side, name.clone()),
                    _ => ready,
                });
            }
            (AddingCommand::TrustProgram(shown), Card::Failed) => {
                self.change_servers(adding, |ready, side, problem| match problem {
                    Problem::LocalProgram { fingerprint }
                    | Problem::CertificateChanged { fingerprint }
                        if *fingerprint == shown =>
                    {
                        ready.with_trust(side, Trust::Pinned(*fingerprint))
                    }
                    _ => ready,
                });
            }
            (AddingCommand::TryAgain, Card::NotFound | Card::InsideNetwork) => {
                self.look(adding, Again::Looking);
            }
            (
                AddingCommand::TryAgain,
                Card::Failed | Card::GoogleFailed | Card::NetworkSignIn | Card::Offline { .. },
            ) => self.again(adding),
            (command, card) => tracing::debug!(?command, ?card, "a button of another card"),
        }
    }

    /// Starts `work` in place of what ran for this account.
    pub(super) fn start_task<F>(&mut self, adding: &mut Adding, work: F)
    where
        F: Future<Output = Step> + Send + 'static,
    {
        adding.stop();
        self.generation += 1;
        let generation = self.generation;
        adding.generation = generation;
        let inputs = self.inputs.clone();
        adding.task = Some(self.incidental.spawn(async move {
            let step = work.await;
            let _ = inputs.send(Input::Adding { generation, step });
        }));
    }

    fn look(&mut self, adding: &mut Adding, how: Again) {
        adding.card = Card::Looking;
        adding.again = how;
        adding.servers = None;
        adding.left = NotFound::default();
        adding.asked_thunderbird = how == Again::Thunderbird;
        self.adding_state(AddingState::Looking {
            domain: adding.domain(),
        });
        let (shared, network) = (Arc::clone(&self.shared), self.network_now());
        let address = adding.address.clone();
        self.start_task(adding, async move {
            let discoverer = shared.discoverer.get_or_try_init(Discoverer::load).await;
            Step::Looked(match discoverer {
                Ok(discoverer) if how == Again::Thunderbird => {
                    Ok(discoverer.ask_thunderbird(&address, network).await)
                }
                Ok(discoverer) => Ok(discoverer.look_up(&address, network).await),
                Err(error) => Err(error),
            })
        });
    }

    fn network_now(&self) -> Network {
        match *self.network.borrow() {
            Connectivity::Unknown => Network::Unknown,
            Connectivity::Online => Network::Online,
            Connectivity::Offline => Network::Offline,
        }
    }

    fn again(&mut self, adding: &mut Adding) {
        match adding.again {
            how @ (Again::Looking | Again::Thunderbird) => self.look(adding, how),
            Again::Checking if adding.passwords.is_some() => self.check(adding),
            Again::Checking => self.ask_password(adding),
            Again::Google => self.at_google(adding),
        }
    }

    /// The card with the password for the servers there are; the fields for those the user typed, and where only the user
    /// knows the name to sign in with.
    fn ask_password(&mut self, adding: &mut Adding) {
        let by_hand = adding.servers.as_ref().is_none_or(|servers| {
            let settings = servers.settings();
            if let Some(known) = &adding.known {
                return known.wants == Wants::Servers;
            }
            let is_typed = settings.origin() == Origin::Typed;
            is_typed || settings.incoming().user.is_none() || settings.outgoing().user.is_none()
        });
        let state = match &adding.servers {
            Some(servers) if !by_hand => adding.password_card(servers.settings()),
            _ => adding.fields(),
        };
        adding.card = if by_hand {
            Card::ByHand
        } else {
            Card::Password
        };
        self.adding_state(state);
    }

    /// "Add account" under the password. The card showed whose servers they are, so this is also the user's word that they
    /// are theirs: for the servers in `shown`, and for no others.
    fn password_typed(
        &mut self,
        adding: &mut Adding,
        shown: &MailServerNames,
        password: TypedPassword,
    ) {
        let are_shown = |servers: &Servers| names(servers.settings()) == *shown;
        if !adding.servers.as_ref().is_some_and(are_shown) {
            tracing::debug!("a password for servers that are no longer asked about");
            self.ask_password(adding);
            return;
        }
        let own = adding.address.domain();
        let ready = match adding.servers.take() {
            // An empty field says nothing.
            servers if password.is_empty() => {
                adding.servers = servers;
                return;
            }
            Some(Servers::Found(settings)) => match settings.ready(own) {
                Ok(ready) => ready,
                Err(asked) => asked.confirmed(),
            },
            Some(Servers::Ready(ready)) => *ready,
            None => return,
        };
        let password = tidy(&ready, password.into_secret());
        adding.servers = Some(Servers::Ready(Box::new(ready)));
        adding.passwords = Some(Passwords {
            incoming: password,
            outgoing: adding.known.as_ref().and_then(|known| known.outgoing()),
        });
        self.check(adding);
    }

    fn servers_typed(&mut self, adding: &mut Adding, mut typed: TypedServers) {
        if let Some(known) = &adding.known {
            let fill = |password: &mut TypedPassword, side, host: &str| {
                if password.is_empty()
                    && let Some(kept) = known.password(side, host)
                {
                    *password = TypedPassword::from(kept);
                }
            };
            fill(&mut typed.password, Side::Incoming, &typed.incoming.host);
            if let Some(password) = &mut typed.outgoing_password {
                fill(password, Side::Outgoing, &typed.outgoing.host);
            }
        }
        let incoming = read_fields(&typed.incoming, None, typed.password.is_empty());
        let same_user = typed
            .outgoing_password
            .is_none()
            .then_some(typed.incoming.user.as_str());
        let no_password = typed
            .outgoing_password
            .as_ref()
            .is_some_and(TypedPassword::is_empty);
        let outgoing = read_fields(&typed.outgoing, same_user, no_password);
        let (mut incoming, mut outgoing) = match (incoming, outgoing) {
            (Ok(incoming), Ok(outgoing)) => (incoming, outgoing),
            (incoming, outgoing) => {
                self.adding_state(AddingState::BadServers {
                    incoming: incoming.err().unwrap_or_default(),
                    outgoing: outgoing.err().unwrap_or_default(),
                });
                return;
            }
        };
        // A certificate the user has said yes to is not asked about again because of a mistyped password. It is that one
        // certificate, so another at the same place still stops everything.
        if let Some(servers) = &adding.servers {
            let before = servers.settings();
            for (typed, before) in [
                (&mut incoming, before.incoming()),
                (&mut outgoing, before.outgoing()),
            ] {
                if (&typed.host, typed.way.port) == (&before.host, before.way.port) {
                    typed.trust = before.trust;
                }
            }
        }
        // What the user typed needs nobody's word.
        let ready = Ready::of_account(incoming, outgoing, Origin::Typed);
        adding.passwords = Some(Passwords {
            incoming: tidy(&ready, typed.password.into_secret()),
            outgoing: typed
                .outgoing_password
                .map(|password| tidy(&ready, password.into_secret())),
        });
        adding.servers = Some(Servers::Ready(Box::new(ready)));
        self.check(adding);
    }

    /// Does something about what the last check found, and checks again.
    fn change_servers(
        &mut self,
        adding: &mut Adding,
        change: impl Fn(Ready, Side, &Problem) -> Ready,
    ) {
        let Some(Servers::Ready(before)) = &adding.servers else {
            return;
        };
        let mut ready = (**before).clone();
        for (side, problem) in &adding.problems {
            ready = change(ready, *side, problem);
        }
        if ready == **before {
            tracing::debug!("a button for another problem");
            return;
        }
        adding.servers = Some(Servers::Ready(Box::new(ready)));
        self.again(adding);
    }

    fn check(&mut self, adding: &mut Adding) {
        let (Some(Servers::Ready(ready)), Some(passwords)) = (&adding.servers, &adding.passwords)
        else {
            return;
        };
        let (ready, place) = ((**ready).clone(), place(ready));
        let incoming = Secret::Password(passwords.incoming.clone());
        let outgoing = passwords.outgoing.clone().map(Secret::Password);
        adding.card = Card::Checking;
        adding.again = Again::Checking;
        adding.problems.clear();
        adding.is_inside_network = false;
        adding.steps = CheckSteps {
            encrypted: CheckStep::Running,
            ..CheckSteps::default()
        };
        self.adding_state(AddingState::Checking {
            place,
            steps: adding.steps,
        });
        let (shared, network) = (Arc::clone(&self.shared), self.network_now());
        let inputs = self.inputs.clone();
        // The number `start_task` gives this task.
        let generation = self.generation + 1;
        self.start_task(adding, async move {
            let discoverer = match shared.discoverer.get_or_try_init(Discoverer::load).await {
                Ok(discoverer) => discoverer,
                Err(error) => return Step::Checked(Err(Refused::NotReady(error))),
            };
            let told = |progress| {
                let step = Step::Reached(progress);
                let _ = inputs.send(Input::Adding { generation, step });
            };
            let signed_in = discoverer
                .sign_in(&ready, &incoming, outgoing.as_ref(), network, told)
                .await;
            let signed_in = match signed_in {
                Ok(signed_in) => signed_in,
                Err(failure) => return Step::Checked(Err(Refused::Servers(failure))),
            };
            let settings = ready
                .with_user(Side::Incoming, signed_in.incoming_user.clone())
                .with_user(Side::Outgoing, signed_in.outgoing_user.clone());
            Step::Checked(match discoverer.folders(signed_in).await {
                Ok(named) => Ok(Box::new(Checked {
                    settings,
                    asks_folders: !named,
                })),
                Err(failure) => Err(Refused::Servers(failure)),
            })
        });
    }

    pub(super) async fn adding_step(&mut self, generation: u64, step: Step) {
        let flow = std::mem::replace(&mut self.flow, Flow::Idle);
        let mut adding = match flow {
            Flow::Adding(adding) if adding.generation == generation => adding,
            Flow::Unlocking {
                generation: asked,
                account,
                wants,
            } if asked == generation => {
                self.flow = Flow::Unlocking {
                    generation,
                    account,
                    wants,
                };
                if let Step::Unlocked(result) = step {
                    self.unlocked(account, wants, result).await;
                }
                return;
            }
            // A step that was given up.
            other => {
                self.flow = other;
                return;
            }
        };
        match step {
            Step::Looked(Ok(Outcome::Microsoft)) => self.at_microsoft(*adding).await,
            Step::Looked(Ok(outcome)) => {
                self.looked(&mut adding, outcome);
                self.flow = Flow::Adding(adding);
            }
            Step::Reached(progress) => {
                self.reached(&mut adding, progress);
                self.flow = Flow::Adding(adding);
            }
            // Only while the keyring was waited for.
            Step::Unlocked(_) => self.flow = Flow::Adding(adding),
            Step::Client(client) => {
                self.client_read(&mut adding, client);
                self.flow = Flow::Adding(adding);
            }
            Step::Kept(kept) => {
                self.client_kept(&mut adding, *kept);
                self.flow = Flow::Adding(adding);
            }
            Step::Page(url) => {
                self.google_page(&mut adding, url);
                self.flow = Flow::Adding(adding);
            }
            Step::Google(GoogleEnd::Done(signed_in, address)) => {
                self.google_done(*adding, *signed_in, address);
            }
            Step::Google(end) => {
                self.google_failed(&mut adding, end);
                self.flow = Flow::Adding(adding);
            }
            Step::Prepared(own, result) => self.prepared(adding, *own, result),
            Step::Checked(Ok(checked)) => self.checked(*adding, *checked).await,
            Step::Checked(Err(Refused::Servers(failure))) => {
                self.refused(&mut adding, *failure);
                self.flow = Flow::Adding(adding);
            }
            Step::Looked(Err(error)) | Step::Checked(Err(Refused::NotReady(error))) => {
                tracing::warn!(%error, "servers cannot be asked");
                self.adding_state(AddingState::NoCertificates {
                    details: error_details(&error),
                });
            }
        }
    }

    /// The address is one of Microsoft's: its sign-in goes on in the browser, and tells how it goes as always.
    async fn at_microsoft(&mut self, adding: Adding) {
        self.adding_state(AddingState::Microsoft {
            domain: adding.domain(),
        });
        let address = adding.address.email().as_str();
        let request = SignInRequest::new(SignInRegistration::ours()).with_login_hint(address);
        let window = adding.window;
        let attempt = self.attempt;
        let retry = adding.may_retry.then(|| {
            Command::Adding(AddingCommand::Start {
                attempt,
                address: address.to_owned(),
                window: window.clone(),
            })
        });
        self.begin(request, Purpose::Add, window, retry).await;
    }

    fn looked(&mut self, adding: &mut Adding, outcome: Outcome) {
        match outcome {
            // Handled before.
            Outcome::Microsoft => {}
            Outcome::Found(settings) => {
                let is_google = settings.provider().map(Provider::sign_in)
                    == Some(SignIn::AppPasswordOrOwnClient);
                adding.servers = Some(Servers::Found(settings));
                if is_google {
                    adding.card = Card::HowGmail;
                    self.adding_state(AddingState::HowGmail);
                } else {
                    self.ask_password(adding);
                }
            }
            Outcome::NotFound(left) => match left.obstacle {
                Some(Obstacle::Offline) => self.no_network(adding),
                Some(Obstacle::NetworkSignIn) => self.network_sign_in(adding),
                None => {
                    adding.left = *left;
                    let private = &adding.left.private;
                    if private.is_empty() {
                        adding.card = Card::NotFound;
                        self.adding_state(AddingState::NotFound {
                            domain: adding.domain(),
                            asked_thunderbird: adding.asked_thunderbird,
                        });
                    } else {
                        let state = AddingState::InsideNetwork {
                            domain: adding.domain(),
                            incoming: private.incoming.as_ref().map(ServerName::of),
                            outgoing: private.outgoing.as_ref().map(ServerName::of),
                        };
                        adding.card = Card::InsideNetwork;
                        self.adding_state(state);
                    }
                }
            },
        }
    }

    fn network_sign_in(&mut self, adding: &mut Adding) {
        adding.card = Card::NetworkSignIn;
        self.adding_state(AddingState::NetworkSignIn);
    }

    /// As a sign-in in the browser does it: once more by itself, at once if the network is back already, and only where
    /// the desktop tells when it is.
    pub(super) fn no_network(&mut self, adding: &mut Adding) {
        let connectivity = *self.network.borrow_and_update();
        let may_retry = std::mem::take(&mut adding.may_retry);
        if may_retry && connectivity == Connectivity::Online {
            self.again(adding);
            return;
        }
        let waits = may_retry && connectivity == Connectivity::Offline;
        adding.card = Card::Offline { waits };
        self.adding_state(AddingState::Offline {
            retries_when_online: waits,
        });
    }

    pub(super) fn adding_network_changed(&mut self, connectivity: Connectivity) {
        let flow = std::mem::replace(&mut self.flow, Flow::Idle);
        let Flow::Adding(mut adding) = flow else {
            self.flow = flow;
            return;
        };
        if adding.card == (Card::Offline { waits: true }) {
            match connectivity {
                Connectivity::Online => self.again(&mut adding),
                Connectivity::Unknown => {
                    adding.card = Card::Offline { waits: false };
                    self.adding_state(AddingState::Offline {
                        retries_when_online: false,
                    });
                }
                Connectivity::Offline => {}
            }
        }
        self.flow = Flow::Adding(adding);
    }

    fn reached(&mut self, adding: &mut Adding, progress: Progress) {
        let steps = &mut adding.steps;
        match progress {
            // The incoming one is told first, so with this one both are.
            Progress::Encrypted(Side::Outgoing) => {
                steps.encrypted = CheckStep::Done;
                steps.incoming = CheckStep::Running;
            }
            Progress::Encrypted(Side::Incoming) => return,
            Progress::SignedIn(Side::Incoming) => {
                steps.incoming = CheckStep::Done;
                steps.outgoing = CheckStep::Running;
            }
            Progress::SignedIn(Side::Outgoing) => {
                steps.outgoing = CheckStep::Done;
                steps.folders = CheckStep::Running;
            }
        }
        if let Some(servers) = &adding.servers {
            self.adding_state(AddingState::Checking {
                place: place(servers.settings()),
                steps: adding.steps,
            });
        }
    }

    fn refused(&mut self, adding: &mut Adding, failure: Failure) {
        let Some(servers) = &adding.servers else {
            return;
        };
        let Failure {
            incoming,
            outgoing,
            can_read,
        } = failure;
        let troubles = [(Side::Incoming, &incoming), (Side::Outgoing, &outgoing)];
        adding.problems = troubles
            .into_iter()
            .filter_map(|(side, trouble)| Some((side, trouble.as_ref()?.problem.clone())))
            .collect();
        let has = |wanted: fn(&Problem) -> bool| {
            adding.problems.iter().any(|(_, problem)| wanted(problem))
        };
        // The network is said before anything it causes.
        if has(|problem| *problem == Problem::NetworkSignIn) {
            self.network_sign_in(adding);
            return;
        }
        if has(|problem| *problem == Problem::Offline) {
            self.no_network(adding);
            return;
        }
        adding.is_inside_network = has(|problem| *problem == Problem::PrivateServer);
        if has(is_about_the_password) {
            adding.passwords = None;
        }
        let shown = |side, trouble: Option<Trouble>| {
            trouble.map(|trouble| ServerTrouble::of(servers.settings().server(side), trouble))
        };
        let failure = CheckFailure {
            servers: names(servers.settings()),
            incoming: shown(Side::Incoming, incoming),
            outgoing: shown(Side::Outgoing, outgoing),
            can_read,
            keeps_password: adding.passwords.is_some(),
        };
        adding.card = Card::Failed;
        self.adding_state(AddingState::Failed(Box::new(failure)));
    }

    /// Both servers let the user in: the account is saved.
    async fn checked(&mut self, adding: Adding, checked: Checked) {
        let Some(passwords) = adding.passwords else {
            return;
        };
        let generation = adding.generation;
        let servers = match checked.settings.to_keep() {
            Ok(servers) => servers,
            Err(error) => {
                tracing::warn!(%error, "servers that work cannot be kept");
                self.adding_state(AddingState::Local {
                    problem: LocalProblem::Storage,
                    details: error_details(&error),
                });
                return;
            }
        };
        if let Some(known) = adding.known {
            self.checked_known(
                generation,
                &known,
                &servers,
                passwords,
                checked.asks_folders,
            );
            return;
        }
        let identity = servers.mailbox().into();
        let same = self.accounts.iter().find(|has| has.identity == identity);
        let kept = match same {
            Some(existing) => self.records.mail_servers(existing.id).await,
            None => Ok(None),
        };
        let is_the_same = matches!(&kept, Ok(Some(kept)) if *kept == servers);
        let is_taken = |existing: &&Account| {
            // Its servers are being changed, one change at a time; or it is reached in another way than this. Either way these
            // passwords need not be for the servers it has.
            let is_other = self.changing.contains_key(&existing.id) || !is_the_same;
            !existing.removal_pending && is_other
        };
        if let Some(existing) = same.filter(is_taken) {
            let existing = self.summary(existing);
            self.adding_state(AddingState::AlreadyAdded { existing });
            return;
        }
        let secret = AccountSecret::of_mail(&servers, passwords.incoming, passwords.outgoing);
        let plan = self.mailbox_plan(&adding.address, servers, is_the_same);
        self.finishing(generation, Way::Address);
        let mailbox = Mailbox {
            identity,
            secret,
            asks_folders: checked.asks_folders,
        };
        self.save(generation, plan, Fresh::Mailbox(Box::new(mailbox)));
    }

    /// The same for an account that is here.
    fn checked_known(
        &mut self,
        generation: u64,
        known: &Known,
        servers: &MailServers,
        passwords: Passwords,
        asks_folders: bool,
    ) {
        let id = known.account.id;
        if self.visible(id).is_none() {
            self.adding_state(AddingState::AccountGone);
            return;
        }
        let plan = if *servers == known.kept {
            Plan::Renew {
                id,
                restore: false,
                already_added: false,
            }
        } else {
            Plan::Servers {
                id,
                servers: Box::new(servers.clone()),
                anyway: false,
            }
        };
        let secret = AccountSecret::of_mail(servers, passwords.incoming, passwords.outgoing);
        self.finishing(generation, Way::Address);
        let mailbox = Mailbox {
            identity: servers.mailbox().into(),
            secret,
            asks_folders,
        };
        self.save(generation, plan, Fresh::Mailbox(Box::new(mailbox)));
    }

    /// Decides what the servers that let the user in do to the accounts.
    fn mailbox_plan(&self, address: &Address, servers: MailServers, is_the_same: bool) -> Plan {
        let new = NewAccount {
            identity: servers.mailbox().into(),
            address: address.email().clone(),
            display_name: DisplayName::default(),
            registration: AppRegistration::MyMail,
            access: NewAccess::Imap {
                mail: Box::new(servers),
                dav: Box::new(DavServers::default()),
            },
            // The first look at the mailbox finds out.
            capabilities: None,
            permissions: Permissions::default(),
            folders: ConfirmedFolders::default(),
        };
        let mut replace = None;
        if let Some(existing) = self.same_mailbox(&new) {
            if !existing.removal_pending {
                return Plan::Renew {
                    id: existing.id,
                    restore: false,
                    already_added: true,
                };
            }
            if !self.committing.contains(&existing.id) {
                if is_the_same && existing.address == new.address {
                    return Plan::Renew {
                        id: existing.id,
                        restore: true,
                        already_added: false,
                    };
                }
                replace = Some(Box::new(existing.clone()));
            }
        }
        Plan::Add {
            new: Box::new(new),
            replace,
        }
    }

    fn same_mailbox(&self, new: &NewAccount) -> Option<&Account> {
        let mut accounts = self.accounts.iter();
        accounts.find(|account| account.identity == new.identity)
    }
}

/// An app password without the spaces it is shown with; every other one as it was typed.
pub(super) fn tidy(ready: &Ready, password: SecretString) -> SecretString {
    match ready.provider() {
        Some(provider) => provider.tidy_password(password),
        None => password,
    }
}

/// Whether what was typed was wrong, or may have been, so that it is not kept.
const fn is_about_the_password(problem: &Problem) -> bool {
    matches!(
        problem,
        Problem::WrongPassword
            | Problem::AppPasswordNeeded
            | Problem::UnusableSignIn
            | Problem::MailAppsOff { is_certain: false }
    )
}

/// Reads the fields of one server. `same_user` is the incoming server's user, where it counts for this one too.
fn read_fields(
    fields: &ServerFields,
    same_user: Option<&str>,
    no_password: bool,
) -> Result<Server, FieldProblems> {
    let host = Host::new(fields.host.trim()).ok();
    let port = fields.port.trim().parse().ok().filter(|port| *port != 0);
    let user = same_user.unwrap_or(&fields.user).trim();
    let problems = FieldProblems {
        host: host.is_none(),
        port: port.is_none(),
        // The incoming server's line says it already.
        user: user.is_empty() && same_user.is_none(),
        password: no_password,
    };
    match (host, port) {
        (Some(host), Some(port)) if problems.is_empty() => {
            let way = Port {
                port,
                encryption: fields.encryption,
            };
            Ok(Server::new(host, way, Some(user.to_owned())))
        }
        _ => Err(problems),
    }
}
