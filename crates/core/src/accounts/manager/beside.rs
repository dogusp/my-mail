//! The calendars and contacts beside an account's mail server: found by the address, or typed, and kept once the server let
//! the user in.
//!
//! - After an account was added both are looked for, and by themselves they come as far as nobody has to be asked: a server
//!   my-mail knows, or the mail server itself, which the user confirmed, gets the mail's password.
//! - **To every other server a password goes only after the user said so**, for its first address and for each further one it
//!   leads to. The types of `crates/dav` say so.
//! - The two have a task each, but sign in one after the other, and a password one server refused is not shown to it a second
//!   time: servers close an account after a few.
//! - **A password is bound to its server** by the type of `beside/key.rs`, and the mail's to the mail server it is for: when the
//!   account gets another one, what was agreed for the old password says nothing about the new one.
//! - The secret is written first, then the server. A secret for a server the account doesn't have is of no use to anybody.

mod key;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_auth::{AccountSecret, CredentialStoreError};
use my_mail_dav::{DavError, Found, Kind, Limits, NotFound, OtherHost, Service, Unconfirmed};
use my_mail_discover::{Domain, Provider, Ready};
use my_mail_model::{AccountId, DavOrigin, DavServer, DavServers, MailServers, Origin};
use my_mail_net::{Credential, Host};
use my_mail_store::{DavDeclined, StoreError};
use secrecy::{ExposeSecret as _, SecretString};
use tokio::task::AbortHandle;

use super::super::adding::{ServerName, TypedPassword};
use super::super::beside::{Beside, BesideCommand, BesideKind, BesideProblem, BesideState};
use super::super::failure::error_details;
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::{Davs, Shared};
use super::super::view::LocalProblem;
use super::{CommitError, Input, Manager, WORK_ENDS_WITHIN, adding::tidy, opened, settle_change};
use crate::Event;
use key::{Key, Shown};

/// The two of one account.
#[derive(Default)]
pub(super) struct Places {
    turn: Arc<Turn>,
    calendars: Place,
    contacts: Place,
}

/// One of them.
#[derive(Default)]
struct Place {
    generation: u64,
    state: BesideState,
    /// What was tried last, for the buttons that go on from there.
    attempt: Option<Attempt>,
    /// The server that waits for the user's yes.
    named: Option<Unconfirmed>,
    /// The further server that does.
    other: Option<OtherHost>,
    task: Option<AbortHandle>,
    /// How often nobody answered, one after the other.
    unanswered: u32,
    /// What "Try again" does where that is not `attempt` once more.
    again: Option<Again>,
}

/// What failed before anything was tried at a server.
#[derive(Clone)]
enum Again {
    /// This could not begin: whose mail it is could not be read.
    Begin(Attempt),
    /// The account is to have none, and that could not be written.
    Leave,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Place {
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// Who signs in now, and where the mail's password was refused.
#[derive(Default)]
struct Turn {
    now: tokio::sync::Mutex<()>,
    refused: Mutex<HashSet<String>>,
}

impl Turn {
    fn refused(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        // Every change of it is one call.
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One try to have them.
#[derive(Clone)]
struct Attempt {
    from: Start,
    user: String,
    /// What signs in, bound to its server. `None` until the user types it.
    key: Option<Key>,
    /// Whether the user is there, who may be asked to open the keyring.
    asks: bool,
}

/// Where it begins.
#[derive(Clone)]
enum Start {
    /// With the address of the account.
    Address,
    /// With what the user typed.
    Typed(String),
    /// At a server whose name is settled.
    Server(Box<Service>, DavOrigin),
}

/// What the task of one of them tells.
#[derive(Debug)]
pub(crate) struct Told {
    account: AccountId,
    kind: BesideKind,
    generation: u64,
    step: Step,
}

enum Step {
    /// The server is asked with the password now.
    Checking(ServerName),
    Ended(Box<Attempt>, End),
    /// It is written; whether the account has one now.
    Written(Result<bool, Unwritten>),
    /// Nobody answered, and the pause after that is over.
    Again,
}

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Checking(_) => "Checking",
            Self::Ended(..) => "Ended",
            Self::Written(_) => "Written",
            Self::Again => "Again",
        })
    }
}

/// How an attempt ended.
enum End {
    Nothing,
    /// Somebody else named this server.
    Named(Box<Unconfirmed>),
    /// The server leads to another.
    Other(OtherHost),
    /// The password was refused.
    Refused,
    /// The server let the user in.
    Works(Box<Now>),
    Problem(BesideProblem),
}

/// Where they are now, and what signs in there.
struct Now {
    server: DavServer,
    /// A password of its own; `None` for the mail's.
    own: Option<SecretString>,
    /// The mail's, where that is what the server took.
    of_mail: Option<MailPassword>,
}

/// The mail's password as it was used, and whose it is.
struct MailPassword {
    servers: MailServers,
    password: SecretString,
}

/// Why it could not be written.
enum Unwritten {
    /// The account is gone.
    Gone,
    Problem(BesideProblem),
}

const fn kind_of(kind: BesideKind) -> Kind {
    match kind {
        BesideKind::Calendars => Kind::Calendars,
        BesideKind::Contacts => Kind::Contacts,
    }
}

const fn place_in(servers: &mut DavServers, kind: BesideKind) -> &mut Option<DavServer> {
    match kind {
        BesideKind::Calendars => &mut servers.calendars,
        BesideKind::Contacts => &mut servers.contacts,
    }
}

const fn declined_of(declined: &mut DavDeclined, kind: BesideKind) -> &mut bool {
    match kind {
        BesideKind::Calendars => &mut declined.calendars,
        BesideKind::Contacts => &mut declined.contacts,
    }
}

/// The longest pause between two tries.
const LONGEST_PAUSE: Duration = Duration::from_secs(3600);

/// How long to wait after nobody answered for the `unanswered`th time.
fn pause(first: Duration, unanswered: u32) -> Duration {
    let longer = 4_u32.saturating_pow(unanswered.saturating_sub(1));
    first.saturating_mul(longer).min(LONGEST_PAUSE)
}

const BOTH: [BesideKind; 2] = [BesideKind::Calendars, BesideKind::Contacts];

/// Somebody waits for the answer.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.silence = Duration::from_secs(20);
    limits.request = Duration::from_secs(40);
    limits.patience = Duration::from_secs(10);
    limits
}

fn storage(error: &StoreError) -> BesideProblem {
    BesideProblem::Local {
        problem: LocalProblem::Storage,
        details: error_details(error),
    }
}

/// `failed` is what it is called when the keyring is neither locked nor missing.
fn keyring(error: &CredentialStoreError, failed: LocalProblem) -> BesideProblem {
    match error {
        CredentialStoreError::Locked | CredentialStoreError::Dismissed => {
            BesideProblem::KeyringLocked
        }
        CredentialStoreError::Unavailable(_) => BesideProblem::NoKeyring,
        error => BesideProblem::Local {
            problem: failed,
            details: error_details(error),
        },
    }
}

/// The server of a stored one, for the client.
pub(in crate::accounts) fn service_of(kind: BesideKind, server: &DavServer) -> Option<Service> {
    let others = server.others().iter();
    let others: Option<Vec<_>> = others
        .map(|(host, port)| Some((Host::new(host).ok()?, port.get())))
        .collect();
    let (kind, only_public) = (kind_of(kind), server.only_public());
    Service::of_account(kind, server.address(), only_public, others?).ok()
}

/// The other way round, to be stored.
fn server_of(service: &Service, origin: DavOrigin, user: &str) -> Option<DavServer> {
    let others = service.others().iter();
    let others = others.filter_map(|(host, port)| {
        Some((host.as_str().to_owned(), std::num::NonZeroU16::new(*port)?))
    });
    DavServer::new(service.base(), user, origin)
        .and_then(|server| {
            server
                .with_only_public(service.only_public())
                .with_others(others)
        })
        .ok()
}

/// The host and port of a service.
fn place(service: &Service) -> Option<(Host, u16)> {
    let url = url::Url::parse(service.base()).ok()?;
    Some((Host::new(url.host_str()?).ok()?, url.port().unwrap_or(443)))
}

fn name(service: &Service) -> ServerName {
    match place(service) {
        Some((host, _)) => ServerName::of_host(&host),
        // Every service has a host.
        None => ServerName {
            before: String::new(),
            domain: service.base().to_owned(),
        },
    }
}

/// Where a password was refused: the same one is not shown there again.
fn refusal(service: &Service, user: &str) -> String {
    let (host, port) = place(service).map_or_else(Default::default, |(host, port)| {
        (host.as_str().to_owned(), port)
    });
    format!("{host}:{port} {user}")
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    /// Looks for both, right after the account was added.
    pub(super) async fn look_beside(&mut self, id: AccountId) {
        self.begin_beside(id, &BOTH, Attempt::by_address(false))
            .await;
        self.tell_beside(id);
    }

    /// The mail of this account is at another server now. What was found, asked or typed beside the old one is over; what the
    /// account has is read again.
    pub(super) async fn mailbox_changed(&mut self, id: AccountId) {
        if self.beside.remove(&id).is_some() {
            self.know_places(id).await;
            self.tell_beside(id);
        }
    }

    /// Starts `attempt` for `kinds` with the mail's password as it is now. Where that can't be, they say why, and "Try again"
    /// begins once more.
    async fn begin_beside(&mut self, id: AccountId, kinds: &[BesideKind], attempt: Attempt) {
        let (state, again) = match self.records.mail_servers(id).await {
            Ok(Some(servers)) => {
                let key = Key::mails(servers.incoming());
                for kind in kinds {
                    let attempt = Attempt {
                        key: Some(key.clone()),
                        ..attempt.clone()
                    };
                    self.attempt(id, *kind, attempt);
                }
                return;
            }
            // An account behind an API of its provider has its calendars there.
            Ok(None) => (BesideState::Nothing, None),
            Err(error) => {
                let again = Attempt {
                    asks: true,
                    ..attempt
                };
                let problem = BesideState::Failed(storage(&error));
                (problem, Some(Again::Begin(again)))
            }
        };
        self.generation += 1;
        let generation = self.generation;
        let places = self.beside.entry(id).or_default();
        for kind in kinds {
            let place = places.of(*kind);
            place.stop();
            place.generation = generation;
            place.state = state.clone();
            place.attempt = None;
            place.again.clone_from(&again);
        }
    }

    pub(super) async fn beside(&mut self, command: BesideCommand) {
        let (id, kind) = match &command {
            BesideCommand::Show { account } | BesideCommand::Look { account } => (*account, None),
            BesideCommand::Use { account, kind, .. }
            | BesideCommand::Enter { account, kind, .. }
            | BesideCommand::SignIn { account, kind, .. }
            | BesideCommand::Allow { account, kind, .. }
            | BesideCommand::TryAgain { account, kind }
            | BesideCommand::Leave { account, kind } => (*account, Some(*kind)),
        };
        if self.visible(id).is_none() {
            tracing::debug!("calendars and contacts of an account that is not here");
            return;
        }
        self.know_places(id).await;
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        if !matches!(command, BesideCommand::Show { .. }) {
            // The user is there, and the password may be another by now.
            places.turn.refused().clear();
        }
        let leaves = match (&command, kind) {
            (BesideCommand::Leave { .. }, _) => true,
            (BesideCommand::TryAgain { .. }, Some(kind)) => {
                let place = places.of(kind);
                matches!(place.state, BesideState::Failed(_))
                    && matches!(place.again, Some(Again::Leave))
            }
            _ => false,
        };
        match (command, kind) {
            // Told when it is done.
            (_, Some(kind)) if leaves => {
                self.leave_beside(id, kind);
                return;
            }
            (BesideCommand::Look { .. }, _) => self.look_again(id).await,
            (command, Some(kind)) => self.press_beside(id, kind, command).await,
            _ => {}
        }
        self.tell_beside(id);
    }

    /// Those that are kept, where nothing happened in this run yet.
    async fn know_places(&mut self, id: AccountId) {
        let stored = self.records.dav_servers(id).await;
        let declined = self.records.dav_declined(id).await.unwrap_or_else(|error| {
            tracing::warn!(%error, "whether an account is to have calendars and contacts cannot be read");
            DavDeclined::default()
        });
        let places = self.beside.entry(id).or_default();
        for kind in BOTH {
            let place = places.of(kind);
            if place.state != BesideState::Unknown {
                continue;
            }
            match &stored {
                Ok(stored) => {
                    let mut stored = stored.clone();
                    if let Some(server) = place_in(&mut stored, kind).take()
                        && let Some(service) = service_of(kind, &server)
                    {
                        place.state = BesideState::There {
                            server: name(&service),
                            own_password: server.own_password(),
                        };
                        place.attempt = Some(Attempt {
                            from: Start::Server(Box::new(service), server.origin()),
                            user: server.login().to_owned(),
                            key: None,
                            asks: true,
                        });
                    } else if *declined_of(&mut declined.clone(), kind) {
                        place.state = BesideState::Declined;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "where an account's calendars and contacts are cannot be read");
                    place.state = BesideState::Failed(storage(error));
                }
            }
        }
    }

    async fn look_again(&mut self, id: AccountId) {
        for kind in BOTH {
            let Some(places) = self.beside.get_mut(&id) else {
                return;
            };
            // What is here stays, and what is on its way or waits for an answer goes on.
            let is_open = matches!(
                places.of(kind).state,
                BesideState::Unknown
                    | BesideState::Nothing
                    | BesideState::NeedsPassword { .. }
                    | BesideState::Failed(_)
            );
            if is_open {
                self.begin_beside(id, &[kind], Attempt::by_address(true))
                    .await;
            }
        }
    }

    /// The computer is online again: whoever didn't answer is asked at once.
    pub(super) fn beside_online(&mut self) {
        let waiting: Vec<(AccountId, BesideKind)> = self
            .beside
            .iter_mut()
            .flat_map(|(id, places)| {
                let is_waiting = |kind: &BesideKind| {
                    places.of(*kind).state == BesideState::Failed(BesideProblem::Offline)
                };
                BOTH.into_iter()
                    .filter(is_waiting)
                    .map(|kind| (*id, kind))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (id, kind) in waiting {
            self.ask_again(id, kind);
        }
    }

    /// The same once more, without the user.
    fn ask_again(&mut self, id: AccountId, kind: BesideKind) {
        let Some(place) = self.beside.get_mut(&id).map(|places| places.of(kind)) else {
            return;
        };
        let Some(before) = place.attempt.clone() else {
            return;
        };
        let unanswered = place.unanswered;
        let attempt = Attempt {
            asks: false,
            ..before
        };
        self.attempt(id, kind, attempt);
        if let Some(places) = self.beside.get_mut(&id) {
            places.of(kind).unanswered = unanswered;
        }
        self.tell_beside(id);
    }

    /// Asks again after a while, unless something else happened meanwhile.
    fn wait_and_ask(&mut self, id: AccountId, kind: BesideKind) {
        let Some(first) = self.shared.davs.get().map(|davs| davs.first_pause) else {
            return;
        };
        let Some(place) = self.beside.get_mut(&id).map(|places| places.of(kind)) else {
            return;
        };
        place.unanswered = place.unanswered.saturating_add(1);
        let (generation, pause) = (place.generation, pause(first, place.unanswered));
        let inputs = self.inputs.clone();
        let task = self.incidental.spawn(async move {
            tokio::time::sleep(pause).await;
            let _ = inputs.send(Input::Beside(Told {
                account: id,
                kind,
                generation,
                step: Step::Again,
            }));
        });
        if let Some(places) = self.beside.get_mut(&id) {
            places.of(kind).task = Some(task);
        }
    }

    async fn press_beside(&mut self, id: AccountId, kind: BesideKind, command: BesideCommand) {
        let command = match command {
            BesideCommand::Enter {
                address,
                user,
                password,
                ..
            } => {
                let attempt = Attempt {
                    from: Start::Typed(address),
                    user: user.trim().to_owned(),
                    key: own(password).map(Key::typed),
                    asks: true,
                };
                if attempt.key.is_some() {
                    self.attempt(id, kind, attempt);
                } else {
                    self.begin_beside(id, &[kind], attempt).await;
                }
                return;
            }
            BesideCommand::TryAgain { .. } => {
                self.try_again(id, kind).await;
                return;
            }
            command => command,
        };
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        let place = places.of(kind);
        let before = place.attempt.clone();
        let attempt = match command {
            BesideCommand::Use { server, .. } => {
                let is_shown =
                    |named: &mut Unconfirmed| ServerName::of_host(named.host()) == server;
                let (Some(named), Some(before)) = (place.named.take_if(is_shown), before) else {
                    return;
                };
                let origin = origin_of(named.origin());
                Attempt {
                    from: Start::Server(Box::new(named.confirmed()), origin),
                    asks: true,
                    ..before
                }
            }
            BesideCommand::Allow { server, port, .. } => {
                let is_shown = |other: &mut OtherHost| {
                    ServerName::of_host(other.host()) == server && other.port() == port
                };
                let Some(before) = before else { return };
                let (Some(other), Start::Server(service, origin)) =
                    (place.other.take_if(is_shown), before.from)
                else {
                    return;
                };
                Attempt {
                    from: Start::Server(Box::new(service.allowing(other)), origin),
                    asks: true,
                    ..before
                }
            }
            BesideCommand::SignIn {
                server,
                user,
                password,
                ..
            } => {
                let (Some(before), Some(password)) = (before, own(Some(password))) else {
                    return;
                };
                // Whose server it is has to be settled first.
                let Start::Server(service, _) = &before.from else {
                    return;
                };
                if place.other.is_some() || name(service) != server {
                    return;
                }
                let key = Some(Key::for_server(service, password));
                let user = match user.trim() {
                    "" => before.user,
                    user => user.to_owned(),
                };
                Attempt {
                    from: before.from,
                    user,
                    key,
                    asks: true,
                }
            }
            BesideCommand::TryAgain { .. }
            | BesideCommand::Enter { .. }
            | BesideCommand::Leave { .. }
            | BesideCommand::Show { .. }
            | BesideCommand::Look { .. } => return,
        };
        self.attempt(id, kind, attempt);
    }

    /// Once more what did not work. Whatever that was, something happens.
    async fn try_again(&mut self, id: AccountId, kind: BesideKind) {
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        let place = places.of(kind);
        if !matches!(place.state, BesideState::Failed(_)) {
            return;
        }
        match (place.again.clone(), place.attempt.clone()) {
            (Some(Again::Begin(attempt)), _) => self.begin_beside(id, &[kind], attempt).await,
            // It went the way of `Leave` already.
            (Some(Again::Leave), _) => {}
            (None, Some(before)) => {
                let attempt = Attempt {
                    asks: true,
                    ..before
                };
                self.attempt(id, kind, attempt);
            }
            // What the account has could not be read.
            (None, None) => {
                place.state = BesideState::Unknown;
                self.know_places(id).await;
            }
        }
    }

    /// Starts an attempt in place of the one before.
    fn attempt(&mut self, id: AccountId, kind: BesideKind, mut attempt: Attempt) {
        let Some(account) = self.visible(id) else {
            return;
        };
        let address = account.address.as_str().to_owned();
        self.generation += 1;
        let generation = self.generation;
        let places = self.beside.entry(id).or_default();
        let turn = Arc::clone(&places.turn);
        let place = places.of(kind);
        place.stop();
        place.generation = generation;
        place.unanswered = 0;
        place.named = None;
        place.other = None;
        place.again = None;
        place.state = match &attempt.from {
            Start::Address | Start::Typed(_) => BesideState::Looking,
            Start::Server(service, _) => BesideState::Checking {
                server: name(service),
            },
        };
        place.attempt = Some(attempt.clone());
        let (records, shared) = (self.records.clone(), Arc::clone(&self.shared));
        let inputs = self.inputs.clone();
        let task = self.incidental.spawn(async move {
            let tell = |step| {
                let _ = inputs.send(Input::Beside(Told {
                    account: id,
                    kind,
                    generation,
                    step,
                }));
            };
            let trying = Trying {
                records: &records,
                shared: &shared,
                turn: &turn,
                account: id,
                kind,
                address: &address,
            };
            let end = trying.run(&mut attempt, |server| tell(Step::Checking(server)));
            let end = end.await.unwrap_or_else(|end| end);
            tell(Step::Ended(Box::new(attempt), end));
        });
        if let Some(places) = self.beside.get_mut(&id) {
            places.of(kind).task = Some(task);
        }
    }

    pub(super) fn beside_told(&mut self, told: Told) {
        let Told {
            account: id,
            kind,
            generation,
            step,
        } = told;
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        let place = places.of(kind);
        if place.generation != generation {
            return;
        }
        let is_unanswered = matches!(step, Step::Ended(_, End::Problem(BesideProblem::Offline)));
        match step {
            Step::Again => {
                self.ask_again(id, kind);
                return;
            }
            Step::Checking(server) => place.state = BesideState::Checking { server },
            Step::Ended(attempt, end) => {
                let server = match &attempt.from {
                    Start::Server(service, _) => Some(name(service)),
                    Start::Address | Start::Typed(_) => None,
                };
                let user = attempt.user.clone();
                place.attempt = Some(*attempt);
                place.state = match (end, server) {
                    // Only a server refuses.
                    (End::Nothing, _) | (End::Refused, None) => BesideState::Nothing,
                    (End::Named(named), _) => {
                        let state = BesideState::Confirm {
                            server: ServerName::of_host(named.host()),
                            is_elsewhere: named.is_elsewhere(),
                        };
                        place.named = Some(*named);
                        state
                    }
                    (End::Other(other), _) => {
                        let state = BesideState::OtherServer {
                            server: ServerName::of_host(other.host()),
                            port: other.port(),
                        };
                        place.other = Some(other);
                        state
                    }
                    (End::Refused, Some(server)) => {
                        // It was wrong, so it isn't kept.
                        let key = place.attempt.as_mut().and_then(|tried| tried.key.take());
                        BesideState::NeedsPassword {
                            server,
                            user,
                            refused_own: key.is_some_and(|key| key.is_own()),
                        }
                    }
                    (End::Works(now), _) => {
                        self.write_beside(id, kind, generation, Some(*now));
                        return;
                    }
                    (End::Problem(problem), _) => BesideState::Failed(problem),
                };
            }
            Step::Written(Ok(false)) => {
                place.state = BesideState::Declined;
                place.attempt = None;
                place.again = None;
            }
            Step::Written(Ok(true)) => {
                let service = match place.attempt.as_ref().map(|attempt| &attempt.from) {
                    Some(Start::Server(service, _)) => name(service),
                    _ => return,
                };
                let own_password = place
                    .attempt
                    .as_ref()
                    .and_then(|has| has.key.as_ref())
                    .is_some_and(Key::is_own);
                place.state = BesideState::There {
                    server: service,
                    own_password,
                };
                self.same_password(id, kind);
            }
            Step::Written(Err(Unwritten::Gone)) => {
                self.beside.remove(&id);
                return;
            }
            Step::Written(Err(Unwritten::Problem(problem))) => {
                place.state = BesideState::Failed(problem);
            }
        }
        if is_unanswered {
            self.wait_and_ask(id, kind);
        }
        self.tell_beside(id);
    }

    /// A password that was typed for one of the two is that of the other as well, where both are at one server.
    fn same_password(&mut self, id: AccountId, kind: BesideKind) {
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        // From here on nothing is typed any more, and "Try again" reads the keyring.
        let done = places.of(kind).attempt.as_mut();
        let Some((key, at)) = done.and_then(|attempt| Some((attempt.key.take()?, attempt.at()?)))
        else {
            return;
        };
        if !key.is_own() {
            return;
        }
        let other = match kind {
            BesideKind::Calendars => BesideKind::Contacts,
            BesideKind::Contacts => BesideKind::Calendars,
        };
        let place = places.of(other);
        if !matches!(place.state, BesideState::NeedsPassword { .. }) {
            return;
        }
        if let Some(attempt) = place.attempt.clone().filter(|has| has.at() == Some(at)) {
            let attempt = Attempt {
                key: Some(key),
                ..attempt
            };
            self.attempt(id, other, attempt);
        }
    }

    /// The account is to have none of these.
    fn leave_beside(&mut self, id: AccountId, kind: BesideKind) {
        self.generation += 1;
        let generation = self.generation;
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        let place = places.of(kind);
        place.stop();
        place.generation = generation;
        place.named = None;
        place.other = None;
        place.again = Some(Again::Leave);
        self.write_beside(id, kind, generation, None);
    }

    /// Writes where they are now. It ends also when nobody waits for it any more.
    fn write_beside(&mut self, id: AccountId, kind: BesideKind, generation: u64, now: Option<Now>) {
        let (records, shared) = (self.records.clone(), Arc::clone(&self.shared));
        let inputs = self.inputs.clone();
        self.essential.spawn(async move {
            let written = write(&records, &shared, id, kind, now).await;
            let _ = inputs.send(Input::Beside(Told {
                account: id,
                kind,
                generation,
                step: Step::Written(written),
            }));
        });
    }

    fn tell_beside(&self, id: AccountId) {
        if let Some(places) = self.beside.get(&id) {
            self.events.emit(Event::Beside(Beside {
                account: id,
                calendars: places.calendars.state.clone(),
                contacts: places.contacts.state.clone(),
                calendars_at: places.calendars.asked(),
                contacts_at: places.contacts.asked(),
            }));
        }
    }
}

impl Places {
    const fn of(&mut self, kind: BesideKind) -> &mut Place {
        match kind {
            BesideKind::Calendars => &mut self.calendars,
            BesideKind::Contacts => &mut self.contacts,
        }
    }
}

impl Place {
    /// The server that was asked last.
    fn asked(&self) -> Option<ServerName> {
        match &self.attempt.as_ref()?.from {
            Start::Address => None,
            Start::Server(service, _) => Some(name(service)),
            Start::Typed(typed) => typed_host(typed),
        }
    }
}

/// The server in what was typed, a name or an address with one.
fn typed_host(typed: &str) -> Option<ServerName> {
    let typed = typed.trim();
    let after = typed.split_once("://").map_or(typed, |(_, after)| after);
    let host = after.split(['/', ':', '?', '#']).next()?;
    Host::new(host).ok().map(|host| ServerName::of_host(&host))
}

impl Attempt {
    /// Looks where the address leads.
    const fn by_address(asks: bool) -> Self {
        Self {
            from: Start::Address,
            user: String::new(),
            key: None,
            asks,
        }
    }

    /// The server and the user it is for, whatever is asked there.
    fn at(&self) -> Option<(Host, u16, String)> {
        let Start::Server(service, _) = &self.from else {
            return None;
        };
        let (host, port) = place(service)?;
        Some((host, port, self.user.clone()))
    }
}

/// An empty field says nothing.
fn own(password: Option<TypedPassword>) -> Option<SecretString> {
    let password = password.filter(|password| !password.is_empty())?;
    Some(password.into_secret())
}

const fn origin_of(origin: my_mail_dav::Origin) -> DavOrigin {
    match origin {
        my_mail_dav::Origin::Known => DavOrigin::Known,
        my_mail_dav::Origin::Typed => DavOrigin::Typed,
        my_mail_dav::Origin::MailServer => DavOrigin::MailServer,
        my_mail_dav::Origin::Dns => DavOrigin::Dns,
        my_mail_dav::Origin::Website => DavOrigin::Website,
    }
}

/// Whether a mail server is a program on this computer.
fn is_here(host: &Host) -> bool {
    host.as_str() == "localhost" || host.address().is_some_and(|ip| ip.is_loopback())
}

/// Whether the mail server belongs to whom the service belongs to: the same registered name, or the other name of its provider.
pub(in crate::accounts) fn is_the_mails(
    service: &Service,
    mail: &str,
    provider: Option<Provider>,
) -> bool {
    let Some(at) = place(service).and_then(|(host, _)| Domain::new(host.as_str())) else {
        return false;
    };
    let at = at.registrable();
    match provider {
        Some(Provider::ICloud) if at == "icloud.com" => true,
        Some(Provider::Gmx) if matches!(at, "gmx.de" | "gmx.net") => true,
        _ => Domain::new(mail).is_some_and(|mail| mail.registrable() == at),
    }
}

/// What a task works with.
struct Trying<'a, R, V> {
    records: &'a R,
    shared: &'a Arc<Shared<V>>,
    turn: &'a Turn,
    account: AccountId,
    kind: BesideKind,
    address: &'a str,
}

impl<R: Records, V: Vault> Trying<'_, R, V> {
    /// Finds the server and signs in there. What it learns of it is noted in `attempt`. An early end is an `Err`.
    async fn run(&self, attempt: &mut Attempt, checking: impl Fn(ServerName)) -> Result<End, End> {
        let servers = self.records.mail_servers(self.account).await;
        let servers = servers
            .map_err(|error| End::Problem(storage(&error)))?
            // An account behind an API of its provider has its calendars there.
            .ok_or(End::Nothing)?;
        let ready = Ready::of_kept(&servers);
        let ready = ready.map_err(|error| {
            End::Problem(BesideProblem::Local {
                problem: LocalProblem::Storage,
                details: error_details(&error),
            })
        })?;
        let davs = self.shared.davs.get_or_try_init(Davs::load).await;
        let davs = davs.map_err(|error| failed(&error))?;
        let (service, origin) = self.server(davs, &attempt.from, &servers, &ready).await?;
        if attempt.user.is_empty() {
            attempt.user = self.usual_user(origin, &servers);
        }
        if origin == DavOrigin::Known {
            let key = attempt.key.take();
            attempt.key = key.map(|key| key.written(|password| tidy(&ready, password)));
        }
        attempt.from = Start::Server(Box::new(service.clone()), origin);
        // Its name is known to the user or to my-mail, or it is the mail server's own: the types of `crates/dav` see to it.
        if let Some(key) = &mut attempt.key {
            key.settle(&service);
        }
        let shown = attempt.key.as_ref();
        let shown = shown.and_then(|key| key.show(&service, servers.incoming()));
        let own = match shown.ok_or(End::Refused)? {
            Shown::Own(password) => Some(password.clone()),
            Shown::Mails => None,
        };
        checking(name(&service));

        // One after the other: a password that is wrong would be shown twice.
        let _turn = self.turn.now.lock().await;
        let refusal = refusal(&service, &attempt.user);
        let (password, of_mail) = if let Some(own) = &own {
            (own.clone(), None)
        } else {
            if self.turn.refused().contains(&refusal) {
                return Err(End::Refused);
            }
            let password = self.mails_password(&servers, attempt.asks).await?;
            let of_mail = MailPassword {
                servers,
                password: password.clone(),
            };
            (password, Some(of_mail))
        };
        let server = server_of(&service, origin, &attempt.user).ok_or(End::Refused)?;
        let credential = Credential::password(&attempt.user, password);
        let credential = credential.map_err(|_| End::Refused)?;
        let looked = async {
            let client = davs.client(service, credential, limits()).await?;
            let homes = client.homes().await?;
            // Only what can be listed is of use, and the list may lead elsewhere too.
            client.collections(&homes, &[]).await.map(|_| ())
        };
        match looked.await {
            Ok(()) => Ok(End::Works(Box::new(Now {
                server: server.with_own_password(own.is_some()),
                own,
                of_mail,
            }))),
            Err(DavError::SignInRefused) => {
                if own.is_none() {
                    self.turn.refused().insert(refusal);
                }
                Err(End::Refused)
            }
            Err(DavError::OtherHost(other)) => Err(End::Other(other)),
            Err(DavError::NoHome) => Err(End::Nothing),
            Err(error) => Err(failed(&error)),
        }
    }

    /// The server whose name is settled.
    async fn server(
        &self,
        davs: &Davs,
        from: &Start,
        servers: &MailServers,
        ready: &Ready,
    ) -> Result<(Service, DavOrigin), End> {
        let kind = kind_of(self.kind);
        let mail_host = Host::new(servers.incoming().host()).ok();
        let only_public = servers.origin().is_outside();
        let found = match from {
            Start::Server(service, origin) => return Ok(((**service).clone(), *origin)),
            Start::Typed(text) => davs.finder.typed(kind, text).await,
            // It takes no app password for them, only a sign-in in the browser.
            Start::Address if ready.provider() == Some(Provider::Google) => {
                return Err(End::Nothing);
            }
            Start::Address => {
                let domain = self.address.rsplit('@').next().unwrap_or_default();
                // A mail program on this computer has none, and its password is nobody else's.
                if mail_host.as_ref().is_some_and(is_here) {
                    return Err(End::Nothing);
                }
                let mail = mail_host.as_ref().map(|host| (host, only_public));
                davs.finder.find(kind, domain, mail).await
            }
        };
        match found {
            Ok(Found::Confirm(named)) => Err(End::Named(Box::new(named))),
            // The address alone names the provider here. Whoever typed a mail server of somebody else has a password for that one.
            Ok(Found::Ready(service))
                if matches!(from, Start::Address)
                    && servers.origin() == Origin::Typed
                    && !is_the_mails(&service, servers.incoming().host(), ready.provider()) =>
            {
                Err(End::Nothing)
            }
            Ok(Found::Ready(service)) => {
                let is_mails = place(&service).map(|(host, _)| host) == mail_host;
                let origin = match from {
                    Start::Typed(_) => DavOrigin::Typed,
                    _ if is_mails => DavOrigin::MailServer,
                    _ => DavOrigin::Known,
                };
                Ok((service, origin))
            }
            Err(error) => Err(not_found(&error)),
        }
    }

    /// The name one signs in with there when nobody said it: the mail's. Where only a part of the address is the mail's, a
    /// provider my-mail knows wants the whole.
    fn usual_user(&self, origin: DavOrigin, servers: &MailServers) -> String {
        let login = servers.incoming().login();
        if origin == DavOrigin::Known && !login.contains('@') {
            self.address.to_owned()
        } else {
            login.to_owned()
        }
    }

    async fn mails_password(&self, servers: &MailServers, asks: bool) -> Result<SecretString, End> {
        let identity = servers.mailbox().into();
        let secret = if asks {
            opened(self.shared, &identity).await
        } else {
            self.shared.vault.load_secret(&identity).await
        };
        let secret = match secret {
            Ok(secret) => secret,
            Err(CredentialStoreError::Corrupt) => None,
            Err(error) => return Err(End::Problem(keyring(&error, LocalProblem::KeyringUnread))),
        };
        let password = secret.and_then(|secret| secret.for_incoming(servers.incoming()).cloned());
        password.ok_or(End::Problem(BesideProblem::MailNeedsPassword))
    }
}

/// Writes where the calendars or contacts of an account are, or that it has none, with what signs in there. Under the keyring
/// lock: nobody removes the account or changes its servers meanwhile.
async fn write<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    kind: BesideKind,
    now: Option<Now>,
) -> Result<bool, Unwritten> {
    let unread = |error: &StoreError| Unwritten::Problem(storage(error));
    // To have none takes no sign-in, so none worked.
    let failed = match now {
        Some(_) => LocalProblem::Keyring,
        None => LocalProblem::KeyringUnread,
    };
    let unkept = |error: &CredentialStoreError| Unwritten::Problem(keyring(error, failed));
    // What an older change left has one entry too many: only then it is clear what belongs to the account.
    match settle_change(records, shared, id).await {
        Ok(()) => {}
        Err(CommitError::Keyring(error)) => return Err(unkept(&error)),
        Err(CommitError::Store(error)) => return Err(unread(&error)),
    }
    // First, as saving a new token takes the keyring's lock too. Whoever works with the calendars begins anew afterwards, with the
    // server and the password there are then.
    let _changing = match kind {
        BesideKind::Calendars => {
            let limit = shared.work_ends_within.get().copied();
            let changing = shared.places.change(id, limit.unwrap_or(WORK_ENDS_WITHIN));
            Some(changing.await.ok_or_else(|| {
                Unwritten::Problem(BesideProblem::Other {
                    details: error_details(&StillAtWork),
                })
            })?)
        }
        BesideKind::Contacts => None,
    };
    let _writes = shared.writes.lock().await;
    let account = records.account(id).await.map_err(|error| unread(&error))?;
    let account = account.filter(|account| !account.removal_pending);
    let identity = account.ok_or(Unwritten::Gone)?.identity;
    let servers = records.mail_servers(id).await;
    let servers = servers.map_err(|error| unread(&error))?;
    let before = records.dav_servers(id).await;
    let before = before.map_err(|error| unread(&error))?;
    let mut after = before.clone();
    *place_in(&mut after, kind) = now.as_ref().map(|now| now.server.clone());
    let kept = match &now {
        Some(_) => opened(shared, &identity)
            .await
            .map_err(|error| unkept(&error))?,
        None => None,
    };
    if let Some(Now {
        server,
        own,
        of_mail,
    }) = &now
    {
        let kept = kept.clone().unwrap_or_default();
        if let Some(used) = of_mail {
            let is_same = servers.is_some_and(|servers| {
                servers.incoming() == used.servers.incoming()
                    && kept.for_incoming(servers.incoming()).map(shown)
                        == Some(shown(&used.password))
            });
            if !is_same {
                return Err(Unwritten::Problem(BesideProblem::Other {
                    details: error_details(&PasswordChangedMeanwhile),
                }));
            }
        }
        // Those of the servers there were stay until the account has the new one.
        let secret = kept.with_dav(&before, server, own.clone());
        let saved = shared.vault.save_secret(&identity, &secret).await;
        saved.map_err(|error| unkept(&error))?;
        if let Err(error) = records.set_dav_servers(id, after.clone()).await {
            return Err(match error {
                StoreError::NotFound { .. } => Unwritten::Gone,
                error => unread(&error),
            });
        }
        tidy_up(shared, &identity, &secret, &after).await;
    } else {
        let declined = records.dav_declined(id).await;
        let mut declined = declined.map_err(|error| unread(&error))?;
        *declined_of(&mut declined, kind) = true;
        if before != after {
            let set = records.set_dav_servers(id, after.clone()).await;
            set.map_err(|error| unread(&error))?;
            match shared.vault.load_secret(&identity).await {
                Ok(Some(secret)) => tidy_up(shared, &identity, &secret, &after).await,
                Ok(None) => {}
                Err(error) => {
                    tracing::debug!(%error, "the password of a server the account has no longer stays for now");
                }
            }
        }
        let set = records.set_dav_declined(id, declined).await;
        set.map_err(|error| match error {
            StoreError::NotFound { .. } => Unwritten::Gone,
            error => unread(&error),
        })?;
    }
    Ok(now.is_some())
}

/// Takes out of the keyring what no server of the account needs any more. What stays is taken out with the next change.
async fn tidy_up<V: Vault>(
    shared: &Shared<V>,
    identity: &my_mail_model::Identity,
    secret: &AccountSecret,
    servers: &DavServers,
) {
    let tidied = secret.clone().with_dav_of(servers);
    if tidied.dav_count() == secret.dav_count() {
        return;
    }
    if let Err(error) = shared.vault.save_secret_quietly(identity, &tidied).await {
        tracing::warn!(%error, "the password of a server the account has no longer stays in the keyring for now");
    }
}

fn shown(secret: &SecretString) -> &str {
    secret.expose_secret()
}

#[derive(Debug, thiserror::Error)]
#[error("the calendars are still being read or written")]
struct StillAtWork;

#[derive(Debug, thiserror::Error)]
#[error("the account's password was changed meanwhile")]
struct PasswordChangedMeanwhile;

/// What a failed look is for the user.
fn not_found(error: &NotFound) -> End {
    End::Problem(match error {
        NotFound::Nothing => return End::Nothing,
        NotFound::Offline => BesideProblem::Offline,
        NotFound::Private(_) => BesideProblem::InsideNetwork,
        NotFound::NoAddress => BesideProblem::BadAddress,
        NotFound::NoEncryption => BesideProblem::NoEncryption,
        NotFound::Certificate(_) => BesideProblem::Certificate {
            details: error_details(error),
        },
        _ => BesideProblem::Other {
            details: error_details(error),
        },
    })
}

/// The same for a server that was asked.
fn failed(error: &DavError) -> End {
    End::Problem(match error {
        DavError::Offline(_) => BesideProblem::Offline,
        DavError::NotPublic => BesideProblem::InsideNetwork,
        DavError::NoWayToSignIn => BesideProblem::NoWayToSignIn,
        DavError::Certificate(_) => BesideProblem::Certificate {
            details: error_details(error),
        },
        _ => BesideProblem::Other {
            details: error_details(error),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_names_its_server() {
        for typed in [
            " dav.example.org ",
            "https://dav.example.org/calendars/",
            "dav.example.org:8443",
        ] {
            let host = typed_host(typed).expect(typed);
            assert_eq!(format!("{}{}", host.before, host.domain), "dav.example.org");
        }
        for typed in ["", "https://", "two words"] {
            assert_eq!(typed_host(typed), None, "{typed}");
        }
    }

    #[test]
    fn who_doesnt_answer_is_asked_more_and_more_seldom() {
        let first = Duration::from_secs(30);
        let pauses: Vec<u64> = (1..=6).map(|time| pause(first, time).as_secs()).collect();
        assert_eq!(pauses, [30, 120, 480, 1920, 3600, 3600]);
        assert_eq!(pause(first, u32::MAX), LONGEST_PAUSE);
    }
}
