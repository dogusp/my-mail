//! The calendars and contacts beside an account's mail server: found by the address, or typed, and kept once the server let
//! the user in.
//!
//! - After an account was added both are looked for, and by themselves they come as far as nobody has to be asked: a server
//!   my-mail knows, or the mail server itself, which the user confirmed, gets the mail's password.
//! - **To every other server a password goes only after the user said so**, for its first address and for each further one it
//!   leads to. The types of `crates/dav` say so.
//! - The two have a task each, but sign in one after the other, and a password one server refused is not shown to it a second
//!   time: servers close an account after a few.
//! - The secret is written first, then the server. A secret for a server the account doesn't have is of no use to anybody.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_auth::{AccountSecret, CredentialStoreError};
use my_mail_dav::{DavError, Found, Kind, Limits, NotFound, OtherHost, Service, Unconfirmed};
use my_mail_discover::{Provider, Ready};
use my_mail_model::{AccountId, DavOrigin, DavServer, DavServers, MailServers};
use my_mail_net::{Credential, Host};
use my_mail_store::StoreError;
use secrecy::{ExposeSecret as _, SecretString};
use tokio::task::AbortHandle;

use super::super::adding::{ServerName, TypedPassword};
use super::super::beside::{Beside, BesideCommand, BesideKind, BesideProblem, BesideState};
use super::super::failure::error_details;
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::{Davs, Shared};
use super::super::view::LocalProblem;
use super::{CommitError, Input, Manager, adding::tidy, opened, settle_change};
use crate::Event;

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
    /// A password of its own; `None` for the mail's.
    own: Option<SecretString>,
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
}

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Checking(_) => "Checking",
            Self::Ended(..) => "Ended",
            Self::Written(_) => "Written",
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

fn keyring(error: &CredentialStoreError) -> BesideProblem {
    match error {
        CredentialStoreError::Locked | CredentialStoreError::Dismissed => {
            BesideProblem::KeyringLocked
        }
        CredentialStoreError::Unavailable(_) => BesideProblem::NoKeyring,
        error => BesideProblem::Local {
            problem: LocalProblem::Keyring,
            details: error_details(error),
        },
    }
}

/// The server of a stored one, for the client.
fn service_of(kind: BesideKind, server: &DavServer) -> Option<Service> {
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
    pub(super) fn look_beside(&mut self, id: AccountId) {
        for kind in BOTH {
            let attempt = Attempt {
                from: Start::Address,
                user: String::new(),
                own: None,
                asks: false,
            };
            self.attempt(id, kind, attempt);
        }
        self.tell_beside(id);
    }

    pub(super) async fn beside(&mut self, command: BesideCommand) {
        let (id, kind) = match &command {
            BesideCommand::Show { account } | BesideCommand::Look { account } => (*account, None),
            BesideCommand::Use { account, kind }
            | BesideCommand::Enter { account, kind, .. }
            | BesideCommand::SignIn { account, kind, .. }
            | BesideCommand::Allow { account, kind }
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
        match (command, kind) {
            // Told when it is done.
            (BesideCommand::Leave { .. }, Some(kind)) => {
                self.leave_beside(id, kind);
                return;
            }
            (BesideCommand::Look { .. }, _) => self.look_again(id),
            (command, Some(kind)) => self.press_beside(id, kind, command),
            _ => {}
        }
        self.tell_beside(id);
    }

    /// Those that are kept, where nothing happened in this run yet.
    async fn know_places(&mut self, id: AccountId) {
        let stored = self.records.dav_servers(id).await;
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
                        };
                        place.attempt = Some(Attempt {
                            from: Start::Server(Box::new(service), server.origin()),
                            user: server.login().to_owned(),
                            own: None,
                            asks: true,
                        });
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "where an account's calendars and contacts are cannot be read");
                    place.state = BesideState::Failed(storage(error));
                }
            }
        }
    }

    fn look_again(&mut self, id: AccountId) {
        for kind in BOTH {
            let Some(places) = self.beside.get_mut(&id) else {
                return;
            };
            // What is here stays, and what is on its way or waits for an answer goes on.
            if matches!(
                places.of(kind).state,
                BesideState::Unknown
                    | BesideState::Nothing
                    | BesideState::NeedsPassword { .. }
                    | BesideState::Failed(_)
            ) {
                let attempt = Attempt {
                    from: Start::Address,
                    user: String::new(),
                    own: None,
                    asks: true,
                };
                self.attempt(id, kind, attempt);
            }
        }
    }

    fn press_beside(&mut self, id: AccountId, kind: BesideKind, command: BesideCommand) {
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        let place = places.of(kind);
        let before = place.attempt.clone();
        let attempt = match command {
            BesideCommand::Use { .. } => {
                let (Some(named), Some(before)) = (place.named.take(), before) else {
                    return;
                };
                let origin = origin_of(named.origin());
                Attempt {
                    from: Start::Server(Box::new(named.confirmed()), origin),
                    asks: true,
                    ..before
                }
            }
            BesideCommand::Allow { .. } => {
                let Some(before) = before else { return };
                let (Some(other), Start::Server(service, origin)) =
                    (place.other.take(), before.from)
                else {
                    return;
                };
                Attempt {
                    from: Start::Server(Box::new(service.allowing(other)), origin),
                    asks: true,
                    ..before
                }
            }
            BesideCommand::Enter {
                address,
                user,
                password,
                ..
            } => Attempt {
                from: Start::Typed(address),
                user: user.trim().to_owned(),
                own: own(password),
                asks: true,
            },
            BesideCommand::SignIn { user, password, .. } => {
                let (Some(before), Some(password)) = (before, own(Some(password))) else {
                    return;
                };
                // Whose server it is has to be settled first.
                if !matches!(before.from, Start::Server(..)) || place.other.is_some() {
                    return;
                }
                let user = match user.trim() {
                    "" => before.user,
                    user => user.to_owned(),
                };
                Attempt {
                    from: before.from,
                    user,
                    own: Some(password),
                    asks: true,
                }
            }
            BesideCommand::TryAgain { .. } => match (&place.state, before) {
                (BesideState::Failed(_), Some(before)) => Attempt {
                    asks: true,
                    ..before
                },
                _ => return,
            },
            BesideCommand::Leave { .. }
            | BesideCommand::Show { .. }
            | BesideCommand::Look { .. } => return,
        };
        self.attempt(id, kind, attempt);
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
        place.named = None;
        place.other = None;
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
        match step {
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
                        if let Some(attempt) = &mut place.attempt {
                            attempt.own = None;
                        }
                        BesideState::NeedsPassword { server, user }
                    }
                    (End::Works(now), _) => {
                        self.write_beside(id, kind, generation, Some(*now));
                        return;
                    }
                    (End::Problem(problem), _) => BesideState::Failed(problem),
                };
            }
            Step::Written(Ok(false)) => {
                place.state = BesideState::Unknown;
                place.attempt = None;
            }
            Step::Written(Ok(true)) => {
                let service = match place.attempt.as_ref().map(|attempt| &attempt.from) {
                    Some(Start::Server(service, _)) => name(service),
                    _ => return,
                };
                place.state = BesideState::There { server: service };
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
        self.tell_beside(id);
    }

    /// A password that was typed for one of the two is that of the other as well, where both are at one server.
    fn same_password(&mut self, id: AccountId, kind: BesideKind) {
        let Some(places) = self.beside.get_mut(&id) else {
            return;
        };
        // From here on nothing is typed any more, and "Try again" reads the keyring.
        let own = places.of(kind).attempt.as_mut();
        let Some((own, at)) = own.and_then(|attempt| Some((attempt.own.take()?, attempt.at()?)))
        else {
            return;
        };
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
                own: Some(own),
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

impl Attempt {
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
            attempt.own = attempt.own.take().map(|password| tidy(&ready, password));
        }
        attempt.from = Start::Server(Box::new(service.clone()), origin);
        checking(name(&service));

        // One after the other: a password that is wrong would be shown twice.
        let _turn = self.turn.now.lock().await;
        let refusal = refusal(&service, &attempt.user);
        let (password, of_mail) = if let Some(own) = &attempt.own {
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
                server,
                own: attempt.own.clone(),
                of_mail,
            }))),
            Err(DavError::SignInRefused) => {
                if attempt.own.is_none() {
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
                // A mail program on this computer is no server of calendars.
                let is_program = |host: &Host| {
                    host.as_str() == "localhost"
                        || host.address().is_some_and(|ip| ip.is_loopback())
                };
                let mail = mail_host.as_ref().filter(|host| !is_program(host));
                let mail = mail.map(|host| (host, only_public));
                davs.finder.find(kind, domain, mail).await
            }
        };
        match found {
            Ok(Found::Confirm(named)) => Err(End::Named(Box::new(named))),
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
            Err(error) => return Err(End::Problem(keyring(&error))),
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
    let unkept = |error: &CredentialStoreError| Unwritten::Problem(keyring(error));
    // What an older change left has one entry too many: only then it is clear what belongs to the account.
    match settle_change(records, shared, id).await {
        Ok(()) => {}
        Err(CommitError::Keyring(error)) => return Err(unkept(&error)),
        Err(CommitError::Store(error)) => return Err(unread(&error)),
    }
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
    } else if before != after {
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
