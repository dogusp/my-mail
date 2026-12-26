//! The account manager: one task that owns the accounts, the sign-in in progress and every
//! account's token service.
//!
//! It takes its inputs one at a time from a channel: the interface's commands (forwarded by the
//! command loop) and the results of the work it started. Quick database requests are awaited in
//! place, so the list it holds is always what the database says. Anything that can wait on the
//! user or the network runs as a task of its own and reports back: the browser, the sign-in's
//! answer, every keyring write (which can bring up the keyring's unlock prompt) and the database
//! writes that go with them.
//!
//! **Keyring and database stay consistent.** Every task that writes the keyring holds one lock
//! (`writes`) for the keyring write and the database writes that belong to it, and so does every
//! rotated refresh token a session saves; they never interleave. Adding an account writes its row
//! hidden first (`removal_pending`), then its refresh token, then confirms the row; removing one
//! marks its row, then deletes the keyring entry, then the row. Whatever step my-mail dies at, the
//! database holds a pending removal, which the next start finishes: there is never a visible
//! account without its sign-in, nor a sign-in without its account.
//!
//! **A new sign-in wins over a refresh.** Before a sign-in's refresh token is written, the
//! account's old token service is retired under the same lock, so a refresh it still has running
//! cannot save its own rotated token over the new one afterwards (its quiet save takes the lock
//! and finds the service retired).
//!
//! **The keyring** is read without asking the user anything (`docs/DESIGN.md` §3.48). It is looked at when the manager
//! starts, whenever a refresh token is read, and every few seconds while it is locked; only the user's press brings up the
//! system's window. When it is open again, every account whose sign-in could not be read gets a new token service, which
//! starts its mail anew, and the removals that waited for it are finished.
//!
//! **Offline.** A sign-in that could not reach Microsoft is started again by itself, once, when
//! the `NetworkMonitor` portal says the connection is back ([`network`](super::network)); without
//! the portal it is not, and the failure says so.

pub(super) mod adding;
pub(super) mod beside;
mod google;
mod own_client;
pub(crate) mod permission;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use my_mail_auth::{
    AccountSecret, Ask, AuthError, AuthErrorKind, CredentialStoreError, SignInRegistration,
    SignInRequest, SignInStopper, SignedIn, Tenant,
};
use my_mail_discover::Ready;
use my_mail_model::{
    Account, AccountId, ClientId, DisplayName, EmailAddress, Identity, MailServers, NewAccount,
    Permissions, address_key,
};
use my_mail_net::{InvalidHost, NetError, TlsClient};
use my_mail_store::{Losses, NotOnServer, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinSet;

use self::adding::Wants;
use self::google::OwnClient;
use self::own_client::{Prepared, Unchanged};
use super::adding::{AddingCommand, AddingState, Leaving, LeftOut};
use super::failure::{error_details, sign_in_failure};
use super::page::{AccountChange, AccountPage, PageServers};
use super::permission::PermissionCommand;
use super::portal::BrowserError;
use super::ports::{Browser, Records, Vault};
use super::tokens::{Reached, Seen, Shared, TokenService, Told};
use super::view::{
    AccountAction, AccountSummary, AccountsProblem, KeyringState, LocalProblem, ParentWindow,
    RemovalFacts, SignInAttempt, SignInFailure, SignInState, SignInTarget, check_registration,
};
use crate::event::EventSink;
use crate::status::StatusCell;
use crate::{Command, Event};

/// How long quitting waits for a sign-in being saved and the removals still pending before it
/// leaves them for the next start (where a half-saved sign-in is a pending removal too). Shorter
/// than the core's default shutdown timeout, so the database is closed cleanly.
const QUIT_REMOVALS_TIMEOUT: Duration = Duration::from_secs(3);

/// How many accounts removed for good in this run the manager remembers, to answer a late Undo
/// for them. An Undo comes from a removal toast, and only one toast shows at a time.
const DEPARTED_KEPT: usize = 16;

/// What the manager is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(Command),
    /// The browser opened, or did not, for the sign-in of `generation`.
    Browser {
        generation: u64,
        result: Result<(), BrowserError>,
    },
    /// The sign-in of `generation` got its answer.
    Answer {
        generation: u64,
        result: Result<SignedIn, AuthError>,
    },
    /// A step of adding an account by its address was done.
    Adding { generation: u64, step: adding::Step },
    /// How it goes with the calendars or contacts beside a mail server.
    Beside(beside::Told),
    /// Saving the sign-in of `generation` ended; `claims` are the hidden accounts its plan held.
    Saved {
        generation: u64,
        claims: Claims,
        outcome: Outcome,
    },
    /// The answer to [`Command::DescribeRemoval`] was looked up, with the mails that are open.
    NotOnServer {
        account: AccountId,
        result: Result<NotOnServer, StoreError>,
    },
    /// Finishing the removal of an account ended; `ask` is whether the user could be asked to unlock the keyring.
    Committed {
        account: AccountSummary,
        ask: Ask,
        result: Result<(), CommitError>,
    },
    /// An import needs a permission, for old mail or for contacts: ask for it in the browser. Answered when that ended, with what
    /// the organisation or Microsoft said if they refused it; whether it is allowed now is seen by using it. Dropped when another sign-in
    /// takes its place.
    AllowImport {
        account: AccountId,
        permission: super::Permission,
        window: ParentWindow,
        answer: oneshot::Sender<Option<String>>,
    },
    /// Nobody waits for that answer any more.
    ImportGivenUp,
    /// The keyring was looked at, or opened because the user asked for it.
    Keyring {
        asked: bool,
        result: Result<(), CredentialStoreError>,
    },
    /// Stop: finish what must be finished, close the database, then answer.
    Shutdown(oneshot::Sender<()>),
}

/// Why finishing a removal failed; the account stays hidden and pending, for the next try.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CommitError {
    /// The keyring entry could not be deleted.
    #[error("the sign-in could not be deleted from the keyring")]
    Keyring(#[source] CredentialStoreError),
    /// The database could not be changed.
    #[error("the account could not be deleted from the mail database")]
    Store(#[source] StoreError),
}

/// What a sign-in is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// A new account.
    Add,
    /// An account that is already here: "Sign in again".
    Again(AccountId),
}

/// What a finished sign-in brought, to be kept.
#[derive(Debug)]
pub(crate) enum Fresh {
    /// Microsoft's tokens.
    Microsoft(Box<SignedIn>),
    /// Passwords that two mail servers took.
    Mailbox(Box<Mailbox>),
    /// A sign-in at Google with the user's own client.
    Google(Box<OwnClient>),
}

/// See [`Fresh::Mailbox`].
#[derive(Debug)]
pub(crate) struct Mailbox {
    identity: Identity,
    secret: AccountSecret,
    /// The server doesn't say which folder is for what.
    asks_folders: bool,
}

impl Fresh {
    const fn way(&self) -> Way {
        match self {
            Self::Microsoft(_) => Way::Browser,
            Self::Mailbox(_) | Self::Google(_) => Way::Address,
        }
    }

    const fn asks_folders(&self) -> bool {
        match self {
            Self::Microsoft(_) | Self::Google(_) => false,
            Self::Mailbox(mailbox) => mailbox.asks_folders,
        }
    }

    fn left_out(&self) -> LeftOut {
        match self {
            Self::Google(own) => own.left_out(),
            Self::Microsoft(_) | Self::Mailbox(_) => LeftOut::default(),
        }
    }
}

/// Which of the two streams of states tells how it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// [`Event::SignIn`].
    Browser,
    /// [`Event::Adding`].
    Address,
}

/// How a sign-in ends for the user, once it is saved or not.
enum Ending {
    Done {
        account: AccountSummary,
        asks_folders: bool,
        left_out: LeftOut,
    },
    /// An account that was here signs in with something new.
    Renewed {
        account: AccountSummary,
        left_out: LeftOut,
    },
    ServersChanged {
        account: AccountSummary,
        is_other_mailbox: bool,
    },
    WouldLose {
        account: AccountSummary,
        losses: Losses,
    },
    AlreadyAdded(AccountSummary),
    Gone,
    KeyringLocked,
    NoKeyring,
    Local {
        problem: LocalProblem,
        details: String,
    },
}

impl From<Ending> for SignInState {
    fn from(ending: Ending) -> Self {
        Self::Failed(match ending {
            // The last three are of accounts at a mail server, which are told in the other stream.
            Ending::Done { account, .. }
            | Ending::Renewed { account, .. }
            | Ending::ServersChanged { account, .. }
            | Ending::WouldLose { account, .. } => return Self::SignedIn { account },
            Ending::KeyringLocked => return Self::KeyringLocked,
            Ending::NoKeyring => return Self::NoKeyring,
            Ending::AlreadyAdded(existing) => SignInFailure::AlreadyAdded { existing },
            Ending::Gone => SignInFailure::AccountGone,
            Ending::Local { problem, details } => SignInFailure::Local { problem, details },
        })
    }
}

impl From<Ending> for AddingState {
    fn from(ending: Ending) -> Self {
        match ending {
            Ending::Done {
                account,
                asks_folders,
                left_out,
            } => Self::Added {
                account,
                asks_folders,
                left_out,
            },
            Ending::KeyringLocked => Self::KeyringLocked,
            Ending::NoKeyring => Self::NoKeyring,
            Ending::AlreadyAdded(existing) => Self::AlreadyAdded { existing },
            Ending::Renewed { account, left_out } => Self::Renewed { account, left_out },
            Ending::ServersChanged {
                account,
                is_other_mailbox,
            } => Self::ServersChanged {
                account,
                is_other_mailbox,
            },
            Ending::WouldLose { account, losses } => Self::WouldLose { account, losses },
            Ending::Gone => Self::AccountGone,
            Ending::Local { problem, details } => Self::Local { problem, details },
        }
    }
}

/// What saving a finished sign-in does.
#[derive(Debug, Clone)]
pub(crate) enum Plan {
    /// Add a new account; first finish the pending removal of `replace` (the same identity,
    /// removed with another registration in this undo window).
    Add {
        new: Box<NewAccount>,
        replace: Option<Box<Account>>,
    },
    /// Give account `id` its new refresh token; `restore` takes back its pending removal (it was
    /// added again in its undo window); `already_added` reports "already in my-mail" afterwards
    /// (the user added an account that is here, with the same registration: its sign-in is
    /// renewed quietly).
    Renew {
        id: AccountId,
        restore: bool,
        already_added: bool,
    },
    /// Give account `id` these servers. Where that loses something it is refused, unless `anyway`.
    Servers {
        id: AccountId,
        servers: Box<MailServers>,
        anyway: bool,
    },
    /// Have account `id`, which has an app password, reached with the user's own Google client. `tries` are over already.
    OwnClient {
        id: AccountId,
        prepared: Prepared,
        tries: u32,
    },
}

impl Plan {
    /// The accounts the plan holds while it runs: a hidden one it brings back (no removal may finish
    /// it meanwhile), a hidden one it replaces (its removal is finished by the plan itself), and one whose servers it
    /// changes (nobody may work for it meanwhile).
    fn claims(&self) -> Claims {
        match self {
            Self::Add { replace, .. } => Claims {
                committing: replace.as_ref().map(|old| old.id),
                ..Claims::default()
            },
            Self::Renew { id, restore, .. } => Claims {
                restoring: restore.then_some(*id),
                ..Claims::default()
            },
            Self::Servers { id, .. } | Self::OwnClient { id, .. } => Claims {
                changing: Some(*id),
                ..Claims::default()
            },
        }
    }

    /// The account it is for, when that is here already.
    const fn account(&self) -> Option<AccountId> {
        match self {
            Self::Add { .. } => None,
            Self::Renew { id, .. } | Self::Servers { id, .. } | Self::OwnClient { id, .. } => {
                Some(*id)
            }
        }
    }
}

/// See [`Plan::claims`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Claims {
    restoring: Option<AccountId>,
    committing: Option<AccountId>,
    changing: Option<AccountId>,
}

/// How saving a finished sign-in ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    Added {
        account: Account,
        signed_in: Fresh,
    },
    Renewed {
        id: AccountId,
        signed_in: Fresh,
        already_added: bool,
        /// Its removal was taken back.
        restored: bool,
    },
    ServersChanged {
        id: AccountId,
        signed_in: Fresh,
        is_other_mailbox: bool,
    },
    /// The account is reached with the user's own Google client now.
    HasOwnClient {
        id: AccountId,
        signed_in: Fresh,
    },
    /// Not at this moment: the account goes on as it was, and it is tried again.
    OnceMore {
        plan: Plan,
        signed_in: Fresh,
    },
    /// The account keeps its app password.
    NoOwnClient {
        id: AccountId,
        signed_in: Fresh,
        agreed: Box<Leaving>,
        why: Unchanged,
    },
    /// The user cancelled the change to the own Google client, and nothing was changed.
    GivenUp {
        id: AccountId,
    },
    /// Nothing was changed, since something would be lost.
    WouldLose {
        id: AccountId,
        losses: Losses,
        plan: Plan,
        signed_in: Fresh,
    },
    AlreadyAdded {
        existing: AccountId,
    },
    /// The keyring is locked: the sign-in waits in memory (state 9).
    Held {
        plan: Plan,
        signed_in: Fresh,
    },
    NoKeyring,
    /// The account was removed before the sign-in could be saved for it: nothing was written.
    Gone,
    /// Something on this computer failed: the database or the keyring.
    Failed {
        problem: LocalProblem,
        details: String,
    },
}

impl Outcome {
    /// The database failed.
    fn storage(error: &StoreError) -> Self {
        Self::Failed {
            problem: LocalProblem::Storage,
            details: error_details(error),
        }
    }
}

/// Why it is not known how a mail server is reached.
#[derive(Debug, thiserror::Error)]
enum Unreached {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the account has no mail servers")]
    None,
    #[error("a mail server's name is none")]
    Name(#[from] InvalidHost),
    #[error(transparent)]
    Tls(#[from] NetError),
}

/// The sign-in in progress.
enum Flow {
    Idle,
    /// Waiting for the browser's answer (states 1 and 2).
    Waiting {
        generation: u64,
        purpose: Purpose,
        url: String,
        stopper: SignInStopper,
        browser_failed: bool,
        /// The command to repeat by itself if Microsoft cannot be reached; `None` when this
        /// sign-in is that repetition already.
        retry: Option<Command>,
    },
    /// State 6 with the retry armed: Microsoft could not be reached, and `retry` runs once when
    /// the network is back.
    Offline {
        retry: Command,
    },
    /// The keyring is asked to open, for the card of an account that is here.
    Unlocking {
        generation: u64,
        account: AccountId,
        wants: Wants,
    },
    /// An account is being added by its address.
    Adding(Box<adding::Adding>),
    /// The answer is in; saving it.
    Finishing {
        generation: u64,
        way: Way,
    },
    /// The keyring is locked; the sign-in is held in memory only (state 9).
    Held {
        generation: u64,
        plan: Box<Plan>,
        signed_in: Fresh,
    },
    /// Something would be lost; it is done only if the user says so.
    Asking {
        generation: u64,
        plan: Box<Plan>,
        signed_in: Fresh,
    },
}

/// The manager's state.
pub(crate) struct Manager<R, V, B> {
    records: R,
    shared: Arc<Shared<V>>,
    browser: Arc<B>,
    events: EventSink,
    status: StatusCell,
    inputs: mpsc::UnboundedSender<Input>,
    /// Every account, in order, pending removals included: what the database says.
    accounts: Vec<Account>,
    /// How the mail servers of the accounts that have one are reached; `None` for one that can't be: it is tried again when the
    /// list is read again.
    reached: HashMap<AccountId, Option<Reached>>,
    /// What the accounts at a provider allowed.
    granted: HashMap<AccountId, Permissions>,
    /// Hidden accounts whose removal is being finished.
    committing: HashSet<AccountId>,
    /// Hidden accounts a sign-in is bringing back.
    restoring: HashSet<AccountId>,
    /// The calendars and contacts of accounts at a mail server that were asked about or looked for in this run.
    beside: HashMap<AccountId, beside::Places>,
    /// Accounts whose servers are being changed, with the generation of the change.
    changing: HashMap<AccountId, u64>,
    /// The last accounts whose removal was finished in this run (newest last), so a late Undo for
    /// one of them can be answered with its name.
    departed: VecDeque<AccountSummary>,
    /// The change to the user's own Google client that can still be cancelled.
    giving_up: Option<Prepared>,
    keyring: KeyringState,
    /// Hidden accounts whose removal goes on when the keyring is open.
    awaiting_keyring: HashSet<AccountId>,
    /// Whether the keyring is being looked at or opened.
    keyring_busy: bool,
    /// Whether that is the user's press.
    keyring_asked: bool,
    /// The user pressed "Unlock…" while it was only looked at.
    unlock_waits: bool,
    flow: Flow,
    generation: u64,
    /// The import that waits for the end of a sign-in, and which one that is.
    import: Option<(SignInAttempt, oneshot::Sender<Option<String>>)>,
    /// The number the interface gave the latest sign-in.
    attempt: SignInAttempt,
    /// Work that must finish before the database closes: saving sign-ins, finishing removals.
    essential: JoinSet<()>,
    /// Work that can be dropped: the browser, a sign-in waiting for its answer.
    incidental: JoinSet<()>,
    /// Whether the computer is online, from the `NetworkMonitor` portal.
    network: watch::Receiver<Connectivity>,
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    /// A manager for these accounts (as the database lists them).
    #[expect(
        clippy::too_many_arguments,
        reason = "the manager's parts, given once by its one caller (`assemble`); a struct of them \
                  would only repeat these names"
    )]
    pub(crate) fn new(
        records: R,
        shared: Arc<Shared<V>>,
        browser: B,
        events: EventSink,
        status: StatusCell,
        inputs: mpsc::UnboundedSender<Input>,
        network: watch::Receiver<Connectivity>,
        accounts: Vec<Account>,
    ) -> Self {
        let mut manager = Self {
            records,
            shared,
            browser: Arc::new(browser),
            events,
            status,
            inputs,
            accounts,
            reached: HashMap::new(),
            granted: HashMap::new(),
            committing: HashSet::new(),
            restoring: HashSet::new(),
            beside: HashMap::new(),
            changing: HashMap::new(),
            departed: VecDeque::new(),
            giving_up: None,
            keyring: KeyringState::Open,
            awaiting_keyring: HashSet::new(),
            keyring_busy: false,
            keyring_asked: false,
            unlock_waits: false,
            flow: Flow::Idle,
            generation: 0,
            import: None,
            attempt: SignInAttempt::default(),
            essential: JoinSet::new(),
            incidental: JoinSet::new(),
            network,
        };
        manager.sync_tokens();
        manager
    }

    /// The visible accounts, as the interface lists them.
    pub(crate) fn summaries(&self) -> Vec<AccountSummary> {
        self.accounts
            .iter()
            .filter(|account| !account.removal_pending)
            .map(|account| self.summary(account))
            .collect()
    }

    fn summary(&self, account: &Account) -> AccountSummary {
        let needs_sign_in = self
            .shared
            .tokens(account.id)
            .is_some_and(|tokens| tokens.needs_sign_in());
        AccountSummary::of(account, needs_sign_in)
    }

    fn find(&self, id: AccountId) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == id)
    }

    fn visible(&self, id: AccountId) -> Option<&Account> {
        self.find(id).filter(|account| !account.removal_pending)
    }

    /// The accounts at `address`, however it is written.
    fn visible_at(&self, address: &EmailAddress) -> impl Iterator<Item = &Account> {
        let key = address_key(address.as_str());
        self.accounts.iter().filter(move |account| {
            !account.removal_pending && address_key(account.address.as_str()) == key
        })
    }

    fn has_visible(&self) -> bool {
        self.accounts.iter().any(|account| !account.removal_pending)
    }

    /// Gives every visible account a token service and retires those of the others. A visible
    /// account whose service was retired (a sign-in being saved retires it first, and the save may
    /// have failed or be held) gets a new one that reads the keyring.
    fn sync_tokens(&mut self) {
        let visible: HashSet<AccountId> = self
            .accounts
            .iter()
            .filter(|account| !account.removal_pending)
            .map(|account| account.id)
            .collect();
        let mut services = self.shared.services();
        services.retain(|id, tokens| {
            let keep = visible.contains(id) && tokens.is_alive();
            if !keep {
                tokens.retire();
            }
            keep
        });
        for account in &self.accounts {
            if account.removal_pending || services.contains_key(&account.id) {
                continue;
            }
            if self.changing.contains_key(&account.id) {
                // Removed and brought back meanwhile.
                let paused = TokenService::paused(account.id, Arc::clone(&self.shared));
                services.insert(account.id, paused);
                continue;
            }
            let id = match &account.identity {
                Identity::Microsoft(id) => id,
                Identity::Mailbox(_) => {
                    // One that is not in it yet comes right after ([`Self::reach`]).
                    if let Some(reached) = self.reached.get(&account.id) {
                        let service = TokenService::at_server(
                            account.id,
                            account.identity.clone(),
                            reached.clone(),
                            None,
                            Arc::clone(&self.shared),
                        );
                        services.insert(account.id, service);
                    }
                    continue;
                }
                Identity::Google(_) => {
                    let shared = Arc::clone(&self.shared);
                    let identity = account.identity.clone();
                    let service = TokenService::at_google(account.id, identity, None, shared);
                    services.insert(account.id, service);
                    continue;
                }
            };
            let identity = my_mail_auth::AccountIdentity {
                id: *id,
                username: Some(account.address.as_str().to_owned()),
                display_name: Some(account.display_name.as_str().to_owned()),
            };
            services.insert(
                account.id,
                TokenService::stored(
                    account.id,
                    identity,
                    SignInRegistration::from(&account.registration),
                    Arc::clone(&self.shared),
                ),
            );
        }
        drop(services);
        self.shared.publish_mailboxes();
    }

    /// Tells the interface the list (and the status, when the count changed).
    fn publish(&self) {
        let summaries = self.summaries();
        let count = summaries.len();
        self.status.set_kinds(&summaries);
        self.events.emit(Event::Accounts(summaries));
        self.status.set_accounts(count, &self.events);
    }

    fn sign_in_state(&mut self, state: SignInState) {
        self.answer_import(&state);
        let attempt = self.attempt;
        self.events.emit(Event::SignIn { attempt, state });
    }

    fn adding_state(&self, state: AddingState) {
        self.events.emit(Event::Adding(state));
    }

    fn ended(&mut self, way: Way, ending: Ending) {
        match way {
            Way::Browser => self.sign_in_state(ending.into()),
            Way::Address => self.adding_state(ending.into()),
        }
    }

    /// Notes that nobody has looked yet at which folder is which. Without the note only the page's notice is missing.
    async fn folders_guessed(&self, id: AccountId) {
        if let Err(error) = self.records.note_folders_guessed(id).await {
            tracing::warn!(%error, "that the folders were guessed could not be noted");
        }
    }

    /// Reads the list again from the database. A failure keeps the list as it was (the next
    /// change reads it again).
    async fn reload(&mut self) {
        match self.records.accounts().await {
            Ok(accounts) => {
                self.set_accounts(accounts);
                self.reach().await;
            }
            Err(error) => tracing::warn!(%error, "the account list could not be read again"),
        }
    }

    /// Finds out how the mail servers are reached, for the accounts where that is not known, and gives them their services.
    pub(crate) async fn reach(&mut self) {
        self.learn_servers().await;
        self.learn_permissions().await;
        self.sync_tokens();
    }

    async fn learn_servers(&mut self) {
        self.reached
            .retain(|id, _| self.accounts.iter().any(|account| account.id == *id));
        let unknown: Vec<AccountId> = self
            .accounts
            .iter()
            .filter(|account| matches!(account.identity, Identity::Mailbox(_)))
            .map(|account| account.id)
            .filter(|id| !matches!(self.reached.get(id), Some(Some(_))))
            .collect();
        for id in unknown {
            let reached = match self.reach_one(id).await {
                Ok(reached) => Some(reached),
                Err(error) => {
                    tracing::warn!(%error, "how a mail server is reached cannot be told");
                    None
                }
            };
            // One that could not say where its server is makes way.
            let mut services = self.shared.services();
            if reached.is_some() && services.get(&id).is_some_and(|old| !old.is_paused()) {
                services.remove(&id).inspect(TokenService::retire);
            }
            drop(services);
            self.reached.insert(id, reached);
        }
    }

    async fn reach_one(&self, id: AccountId) -> Result<Reached, Unreached> {
        let servers = self
            .records
            .mail_servers(id)
            .await?
            .ok_or(Unreached::None)?;
        let can = self.records.capabilities(id).await?;
        let tls = self.shared.tls.get_or_try_init(TlsClient::load).await?;
        let ready = Ready::of_kept(&servers)?;
        let server = ready.imap_server();
        #[cfg(test)]
        let server = match self.shared.gmail_imap.get() {
            Some(gmail) if servers.incoming().host() == "imap.gmail.com" => gmail.clone(),
            _ => server,
        };
        Ok(Reached {
            server,
            tls: tls.clone(),
            kept: servers.incoming().clone(),
            outgoing: ready.smtp_server(),
            outgoing_kept: servers.outgoing().clone(),
            can,
        })
    }

    /// Takes the list as the database has it now; hidden accounts no longer in it are remembered
    /// as removed for good.
    fn set_accounts(&mut self, accounts: Vec<Account>) {
        let gone: Vec<AccountSummary> = self
            .accounts
            .iter()
            .filter(|old| !accounts.iter().any(|row| row.id == old.id))
            .map(|old| self.summary(old))
            .collect();
        for summary in gone {
            self.departed.retain(|known| known.id != summary.id);
            if self.departed.len() == DEPARTED_KEPT {
                self.departed.pop_front();
            }
            self.departed.push_back(summary);
        }
        self.accounts = accounts;
        self.sync_tokens();
    }

    /// Runs until it is told to shut down.
    pub(crate) async fn run(
        mut self,
        mut inputs: mpsc::UnboundedReceiver<Input>,
        mut told: mpsc::UnboundedReceiver<Told>,
    ) {
        self.finish_leftover_removals();
        self.clear_entries();
        if self.has_visible() {
            self.look_at_keyring();
        }
        let look_every = self.shared.vault.look_every();
        loop {
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Shutdown(reply)) => {
                        self.shutdown().await;
                        let _ = reply.send(());
                        return;
                    }
                    Some(input) => self.handle(input).await,
                    None => {
                        self.shutdown().await;
                        return;
                    }
                },
                Some(told) = told.recv() => match told {
                    Told::NeedsSignIn(id) => {
                        if self.visible(id).is_some() {
                            self.publish();
                        }
                    }
                    Told::Unsettled(id) => self.settle_change(id),
                    Told::FurtherRefused(id) => self.further_refused(id).await,
                    Told::OldMailRefused(id) => self.old_mail_refused(id).await,
                    Told::UpToDate(id) => self.name_from_sent(id).await,
                    Told::Keyring(seen) => self.keyring_seen(seen).await,
                },
                Ok(()) = self.network.changed() => {
                    if *self.network.borrow() == Connectivity::Online {
                        self.beside_online();
                    }
                    self.network_changed().await;
                }
                Some(_) = self.essential.join_next(), if !self.essential.is_empty() => {}
                Some(_) = self.incidental.join_next(), if !self.incidental.is_empty() => {}
                // Without a keyring only the user's press looks for one: opening one that has just been started can make it
                // ask for a password.
                () = tokio::time::sleep(look_every), if !self.keyring_busy
                    && matches!(
                        self.keyring,
                        KeyringState::Locked | KeyringState::StillLocked | KeyringState::NewVersion
                    ) =>
                {
                    self.look_at_keyring();
                }
            }
        }
    }

    /// Removals left pending by an earlier run (its undo window, or a crash) are finished now.
    fn finish_leftover_removals(&mut self) {
        let pending: Vec<AccountId> = self
            .accounts
            .iter()
            .filter(|account| account.removal_pending)
            .map(|account| account.id)
            .collect();
        if !pending.is_empty() {
            tracing::debug!(
                count = pending.len(),
                "finishing removals left from the last run"
            );
        }
        for id in pending {
            self.commit(id, Ask::Nobody);
        }
    }

    /// my-mail was stopped while it changed an account's servers: the keyring keeps what is right for those it has.
    fn settle_change(&mut self, id: AccountId) {
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        self.essential.spawn(async move {
            if let Err(error) = settle_change(&records, &shared, id).await {
                tracing::warn!(%error, "a change of servers is left for the next start");
            }
        });
    }

    // ----- The keyring -----

    /// Deletes the entries that the database says are to go. A locked keyring keeps them until it is opened.
    fn clear_entries(&mut self) {
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        self.essential.spawn(async move {
            let _writes = shared.writes.lock().await;
            if let Err(error) = clear_entries(&records, &shared, Ask::Nobody).await {
                tracing::debug!(%error, "entries of no use stay in the keyring for now");
            }
        });
    }

    /// Looks whether the sign-ins can be read, without asking the user anything.
    fn look_at_keyring(&mut self) {
        let shared = Arc::clone(&self.shared);
        self.with_keyring(false, async move { shared.vault.check().await });
    }

    /// "Unlock…" and "Try again".
    fn unlock_keyring(&mut self) {
        let shared = Arc::clone(&self.shared);
        self.with_keyring(true, async move { shared.vault.unlock().await });
    }

    fn with_keyring(
        &mut self,
        asked: bool,
        work: impl Future<Output = Result<(), CredentialStoreError>> + Send + 'static,
    ) {
        if self.keyring_busy {
            // The user's press isn't lost to a look that is just going on.
            self.unlock_waits |= asked && !self.keyring_asked;
            return;
        }
        self.keyring_busy = true;
        self.keyring_asked = asked;
        let inputs = self.inputs.clone();
        self.incidental.spawn(async move {
            let result = work.await;
            let _ = inputs.send(Input::Keyring { asked, result });
        });
    }

    async fn keyring_answered(&mut self, asked: bool, result: &Result<(), CredentialStoreError>) {
        self.keyring_busy = false;
        if let Err(error) = result {
            tracing::debug!(%error, asked, "the keyring can't be read");
        }
        let seen = Seen::of(result);
        if !asked {
            if let Some(seen) = seen {
                self.keyring_seen(seen).await;
            }
            if std::mem::take(&mut self.unlock_waits) {
                self.unlock_keyring();
            }
            return;
        }
        let before = self.keyring;
        match seen {
            Some(seen @ (Seen::Open | Seen::Missing)) => self.keyring_seen(seen).await,
            // Also when it failed: the user pressed the button, and it is not open.
            Some(Seen::Locked) | None => self.set_keyring(KeyringState::StillLocked),
        }
        if self.keyring == before {
            self.events.emit(Event::Keyring(before));
        }
    }

    async fn keyring_seen(&mut self, seen: Seen) {
        if seen == Seen::Open {
            self.set_keyring(KeyringState::Open);
            for id in std::mem::take(&mut self.awaiting_keyring) {
                self.commit(id, Ask::Nobody);
            }
            return;
        }
        if !self.has_visible() {
            // Nobody's mail waits for it.
            return;
        }
        match (seen, self.keyring) {
            // What the user was told after their press stays. Open was dealt with above.
            (Seen::Open, _)
            | (
                Seen::Locked,
                KeyringState::Locked | KeyringState::StillLocked | KeyringState::NewVersion,
            ) => {}
            (Seen::Locked, KeyringState::Open | KeyringState::Missing) => {
                let is_new_version = self.shared.vault.asks_about_new_version().await;
                self.set_keyring(if is_new_version {
                    KeyringState::NewVersion
                } else {
                    KeyringState::Locked
                });
            }
            (Seen::Missing, _) => self.set_keyring(KeyringState::Missing),
        }
    }

    fn set_keyring(&mut self, now: KeyringState) {
        if self.keyring == now {
            return;
        }
        self.keyring = now;
        self.events.emit(Event::Keyring(now));
        if now == KeyringState::Open {
            self.clear_entries();
            // Whoever waits for these accounts' mail starts anew with a new service.
            for tokens in self.shared.services().values() {
                if !tokens.is_loaded() {
                    tokens.retire();
                }
            }
            self.sync_tokens();
        }
    }

    pub(crate) async fn handle(&mut self, input: Input) {
        match input {
            Input::Command(command) => self.command(command).await,
            Input::Browser { generation, result } => self.browser_answered(generation, result),
            Input::Answer { generation, result } => self.answered(generation, result).await,
            Input::Adding { generation, step } => self.adding_step(generation, step).await,
            Input::Beside(told) => self.beside_told(told),
            Input::Saved {
                generation,
                claims,
                outcome,
            } => self.saved(generation, claims, outcome).await,
            Input::NotOnServer { account, result } => self.removal_facts(account, result).await,
            Input::Committed {
                account,
                ask,
                result,
            } => self.committed(account, ask, result).await,
            Input::AllowImport {
                account,
                permission,
                window,
                answer,
            } => {
                self.allow_import(account, permission, window, answer).await;
            }
            Input::ImportGivenUp => self.import_given_up(),
            Input::Keyring { asked, result } => self.keyring_answered(asked, &result).await,
            Input::Shutdown(reply) => {
                self.shutdown().await;
                let _ = reply.send(());
            }
        }
    }

    async fn command(&mut self, command: Command) {
        if matches!(
            command,
            Command::StartSignIn { .. }
                | Command::SignInAgain { .. }
                | Command::Adding(_)
                | Command::Permission(PermissionCommand::Allow { .. })
        ) {
            // The sign-in it waits for may give way to this one.
            self.import = None;
        }
        match command {
            Command::QueryAccounts => {
                self.events.emit(Event::Accounts(self.summaries()));
                if self.keyring != KeyringState::Open {
                    // It is usually seen before the window is there.
                    self.events.emit(Event::Keyring(self.keyring));
                }
            }
            Command::StartSignIn { .. } | Command::SignInAgain { .. } => {
                self.sign_in(command, true).await;
            }
            Command::OpenSignInPage { window } => self.open_page_again(window),
            Command::CancelSignIn { attempt } => self.cancel_sign_in(attempt),
            Command::ContinueSignIn => self.continue_sign_in(Way::Browser),
            Command::Adding(command) => self.adding(command).await,
            Command::Beside(command) => self.beside(command).await,
            Command::Permission(command) => self.permission(command).await,
            Command::MoveAccount { account, position } => {
                self.move_account(account, position).await;
            }
            Command::ShowAccount { account } => self.show_account(account, None).await,
            Command::ChangeAccount { account, change } => {
                self.change_account(account, change).await;
            }
            Command::DescribeRemoval { account } => self.describe_removal(account).await,
            Command::RemoveAccount { account } => self.remove(account).await,
            Command::UndoRemoveAccount { account } => self.undo_remove(account).await,
            Command::FinishRemovingAccount { account } => {
                if self.find(account).is_some_and(|a| a.removal_pending)
                    && !self.restoring.contains(&account)
                {
                    self.commit(account, Ask::User);
                }
            }
            Command::UnlockKeyring => self.unlock_keyring(),
            Command::LeaveKeyring => {
                if self.keyring == KeyringState::NewVersion {
                    self.set_keyring(KeyringState::Locked);
                }
            }
            // The command loop answers these, or sends them to the mail hub.
            Command::QueryStatus
            | Command::QuerySettings
            | Command::ChangeSetting(_)
            | Command::ChooseFile { .. }
            | Command::Mail(_)
            | Command::Reading(_)
            | Command::Writing(_)
            | Command::Agenda(_)
            | Command::Calendar(_)
            | Command::Contacts(_)
            | Command::App(_)
            | Command::Search(_)
            | Command::Storage(_)
            | Command::Replies(_)
            | Command::Keys(..)
            | Command::Rules(_)
            | Command::Import(_)
            | Command::Export(_)
            | Command::Notify(_) => {}
        }
    }

    // ----- Sign-in -----

    /// Starts the sign-in `command` asks for; `retry` arms its repetition when Microsoft cannot be
    /// reached (the repetition itself is not repeated).
    async fn sign_in(&mut self, command: Command, retry: bool) {
        let retry = retry.then(|| command.clone());
        match command {
            Command::StartSignIn {
                attempt,
                target,
                window,
            } => {
                self.attempt = attempt;
                self.start_sign_in(target, window, retry).await;
            }
            Command::SignInAgain {
                attempt,
                account,
                window,
            } => {
                self.attempt = attempt;
                self.sign_in_again(account, window, retry).await;
            }
            Command::Adding(AddingCommand::Start {
                attempt,
                address,
                window,
            }) => {
                self.attempt = attempt;
                self.start_adding(&address, window, retry.is_some());
            }
            Command::Permission(PermissionCommand::Allow {
                attempt,
                account,
                permission,
                window,
            }) => {
                self.allow(attempt, account, permission, window, retry.is_some())
                    .await;
            }
            _ => {}
        }
    }

    async fn start_sign_in(
        &mut self,
        target: SignInTarget,
        window: ParentWindow,
        retry: Option<Command>,
    ) {
        let registration = match target {
            SignInTarget::Ours => SignInRegistration::ours(),
            SignInTarget::Organisation { client_id, tenant } => {
                let problems = check_registration(&client_id, &tenant);
                let (Ok(client_id), Ok(tenant)) =
                    (client_id.parse::<ClientId>(), tenant.parse::<Tenant>())
                else {
                    self.sign_in_state(SignInState::Failed(SignInFailure::InvalidRegistration(
                        problems,
                    )));
                    return;
                };
                SignInRegistration::organisation(client_id, tenant)
            }
        };
        self.begin(
            SignInRequest::new(registration),
            Purpose::Add,
            window,
            retry,
        )
        .await;
    }

    async fn sign_in_again(&mut self, id: AccountId, window: ParentWindow, retry: Option<Command>) {
        let Some(account) = self.visible(id) else {
            self.stop_flow();
            self.sign_in_state(SignInState::Failed(SignInFailure::AccountGone));
            return;
        };
        if matches!(account.identity, Identity::Mailbox(_)) {
            self.open_known(id, Wants::Password).await;
            return;
        }
        if matches!(account.identity, Identity::Google(_)) {
            self.open_google(id, None, None);
            return;
        }
        // Not for what it was allowed beside its mail: if that was taken back, the user could not even get the mail again.
        self.known_sign_in(id, Vec::new(), window, retry).await;
    }

    /// The browser for an account at Microsoft that is here, which also asks for `further`.
    async fn known_sign_in(
        &mut self,
        id: AccountId,
        further: Vec<String>,
        window: ParentWindow,
        retry: Option<Command>,
    ) {
        let Some(account) = self.visible(id) else {
            return;
        };
        let mut request = SignInRequest::new(SignInRegistration::from(&account.registration))
            .with_login_hint(account.address.as_str())
            .with_further(further);
        if let Some(claims) = self.shared.tokens(id).and_then(|tokens| tokens.claims()) {
            request = request.with_claims(claims);
        }
        self.begin(request, Purpose::Again(id), window, retry).await;
    }

    /// Stops the sign-in in progress, if any, without telling the interface.
    fn stop_flow(&mut self) {
        if let Flow::Waiting { stopper, .. } = &self.flow {
            stopper.stop();
        }
        if let Flow::Adding(adding) = &self.flow {
            adding.stop();
        }
        if let Flow::Held { plan, .. } = &self.flow {
            let claims = plan.claims();
            self.release(claims);
        }
        if let Some(prepared) = self.giving_up.take() {
            prepared.give_up();
        }
        self.flow = Flow::Idle;
        self.generation += 1;
    }

    async fn begin(
        &mut self,
        request: SignInRequest,
        purpose: Purpose,
        window: ParentWindow,
        retry: Option<Command>,
    ) {
        self.stop_flow();
        let generation = self.generation;
        let pending = match self.shared.authenticator.start_sign_in(request).await {
            Ok(pending) => pending,
            Err(error) => {
                tracing::warn!(%error, "the sign-in could not start");
                self.sign_in_state(SignInState::Failed(sign_in_failure(&error)));
                return;
            }
        };
        let url = pending.authorization_url().to_string();
        let stopper = pending.stopper();
        self.flow = Flow::Waiting {
            generation,
            purpose,
            url: url.clone(),
            stopper,
            browser_failed: false,
            retry,
        };
        self.sign_in_state(SignInState::WaitingForBrowser { url: url.clone() });
        self.open_browser(generation, url, window);
        let inputs = self.inputs.clone();
        self.incidental.spawn(async move {
            let result = pending.finish().await;
            let _ = inputs.send(Input::Answer { generation, result });
        });
    }

    fn open_browser(&mut self, generation: u64, url: String, window: ParentWindow) {
        let browser = Arc::clone(&self.browser);
        let inputs = self.inputs.clone();
        self.incidental.spawn(async move {
            let result = browser.open(&url, &window).await;
            let _ = inputs.send(Input::Browser { generation, result });
        });
    }

    fn open_page_again(&mut self, window: ParentWindow) {
        if let Flow::Waiting {
            generation, url, ..
        } = &self.flow
        {
            let (generation, url) = (*generation, url.clone());
            self.open_browser(generation, url, window);
        }
    }

    fn browser_answered(&mut self, answered: u64, result: Result<(), BrowserError>) {
        if let Flow::Adding(adding) = &self.flow {
            if adding.is_at(answered) {
                self.google_page_answered(&result);
            }
            return;
        }
        let Flow::Waiting {
            generation,
            url,
            browser_failed,
            ..
        } = &mut self.flow
        else {
            return;
        };
        if *generation != answered {
            return;
        }
        match result {
            Ok(()) if *browser_failed => {
                *browser_failed = false;
                let url = url.clone();
                self.sign_in_state(SignInState::WaitingForBrowser { url });
            }
            Ok(()) => {}
            Err(error) => {
                // The variant only: a D-Bus error's text can name the bus's address.
                tracing::debug!(reason = error.kind(), "the browser could not be opened");
                *browser_failed = true;
                let url = url.clone();
                self.sign_in_state(SignInState::BrowserNotOpened { url });
            }
        }
    }

    fn cancel_sign_in(&mut self, attempt: SignInAttempt) {
        if attempt != self.attempt {
            tracing::debug!("a sign-in that is over was cancelled");
            return;
        }
        // Adding an account has no number for each of its ways: what is stopped there says so on its own card, which would wait for ever.
        let adds = matches!(self.flow, Flow::Adding(_) | Flow::Unlocking { .. });
        self.stop_flow();
        if adds {
            self.adding_state(AddingState::Idle);
        }
        self.sign_in_state(SignInState::Idle);
    }

    fn continue_sign_in(&mut self, way: Way) {
        if !matches!(&self.flow, Flow::Held { signed_in, .. } if signed_in.way() == way) {
            return;
        }
        let flow = std::mem::replace(&mut self.flow, Flow::Idle);
        let Flow::Held {
            generation,
            plan,
            signed_in,
        } = flow
        else {
            self.flow = flow;
            return;
        };
        self.release(plan.claims());
        self.finishing(generation, way);
        self.save(generation, *plan, signed_in);
    }

    /// "Change anyway": what would be lost is lost.
    fn change_anyway(&mut self) {
        let flow = std::mem::replace(&mut self.flow, Flow::Idle);
        let Flow::Asking {
            generation,
            mut plan,
            signed_in,
        } = flow
        else {
            self.flow = flow;
            return;
        };
        if let Plan::Servers { anyway, .. } = &mut *plan {
            *anyway = true;
        }
        self.finishing(generation, signed_in.way());
        self.save(generation, *plan, signed_in);
    }

    fn finishing(&mut self, generation: u64, way: Way) {
        self.flow = Flow::Finishing { generation, way };
        match way {
            Way::Browser => self.sign_in_state(SignInState::Finishing),
            Way::Address => self.adding_state(AddingState::Saving),
        }
    }

    async fn answered(&mut self, answered: u64, result: Result<SignedIn, AuthError>) {
        let (purpose, retry) = match &mut self.flow {
            Flow::Waiting {
                generation,
                purpose,
                retry,
                ..
            } if *generation == answered => (*purpose, retry.take()),
            // A sign-in that was stopped or replaced: its answer is dropped.
            _ => return,
        };
        let signed_in = match result {
            Ok(signed_in) => signed_in,
            Err(AuthError::Stopped) => return,
            Err(error) if error.kind() == AuthErrorKind::Offline => {
                tracing::debug!("Microsoft's sign-in service could not be reached");
                self.flow = Flow::Idle;
                self.offline(retry).await;
                return;
            }
            Err(error) => {
                // Kind and code only: Microsoft's text can name the account.
                tracing::debug!(kind = ?error.kind(), code = ?error.code(), "the sign-in failed");
                self.flow = Flow::Idle;
                self.sign_in_state(SignInState::Failed(sign_in_failure(&error)));
                return;
            }
        };
        self.finishing(answered, Way::Browser);
        match self.plan(purpose, &signed_in) {
            Ok(plan) => self.save(answered, plan, Fresh::Microsoft(Box::new(signed_in))),
            Err(failure) => {
                self.flow = Flow::Idle;
                self.sign_in_state(SignInState::Failed(failure));
            }
        }
    }

    /// Microsoft could not be reached. With the network monitor portal, the sign-in is started
    /// again once: at once if the portal already says the network is there (it came back while
    /// the answer was on its way), otherwise when it says so. Without the portal, or for the
    /// repetition itself, state 6 offers "Try again" only.
    async fn offline(&mut self, retry: Option<Command>) {
        let connectivity = *self.network.borrow_and_update();
        match (retry, connectivity) {
            (Some(command), Connectivity::Online) => {
                tracing::debug!("the network is there: the sign-in starts again");
                Box::pin(self.sign_in(command, false)).await;
            }
            (Some(command), Connectivity::Offline) => {
                self.flow = Flow::Offline { retry: command };
                self.sign_in_state(SignInState::Failed(SignInFailure::Offline {
                    retries_when_online: true,
                }));
            }
            _ => self.sign_in_state(SignInState::Failed(SignInFailure::Offline {
                retries_when_online: false,
            })),
        }
    }

    /// The network monitor portal told a change: the armed retry runs when the network is back,
    /// and is given up when the portal is gone (the interface is told it no longer retries).
    async fn network_changed(&mut self) {
        let connectivity = *self.network.borrow_and_update();
        if matches!(self.flow, Flow::Adding(_)) {
            self.adding_network_changed(connectivity);
            return;
        }
        if !matches!(self.flow, Flow::Offline { .. }) {
            return;
        }
        match connectivity {
            Connectivity::Online => {
                let Flow::Offline { retry } = std::mem::replace(&mut self.flow, Flow::Idle) else {
                    return;
                };
                tracing::debug!("the network is back: the sign-in starts again");
                self.sign_in(retry, false).await;
            }
            Connectivity::Unknown => {
                self.flow = Flow::Idle;
                self.sign_in_state(SignInState::Failed(SignInFailure::Offline {
                    retries_when_online: false,
                }));
            }
            Connectivity::Offline => {}
        }
    }

    /// Decides what a finished sign-in does to the accounts.
    fn plan(&self, purpose: Purpose, signed_in: &SignedIn) -> Result<Plan, SignInFailure> {
        let identity = signed_in.account.id;
        let registration = signed_in.app_registration();
        if let Purpose::Again(id) = purpose {
            let account = self.visible(id).ok_or(SignInFailure::AccountGone)?;
            if account.identity != identity {
                return Err(SignInFailure::WrongAccount {
                    expected: self.summary(account),
                });
            }
            return Ok(Plan::Renew {
                id,
                restore: false,
                already_added: false,
            });
        }
        if let Some(existing) = self.accounts.iter().find(|a| a.identity == identity) {
            let id = existing.id;
            let same_registration = existing.registration == registration;
            if !existing.removal_pending {
                if same_registration {
                    return Ok(Plan::Renew {
                        id,
                        restore: false,
                        already_added: true,
                    });
                }
                return Err(SignInFailure::AlreadyAdded {
                    existing: self.summary(existing),
                });
            }
            if !self.committing.contains(&id) {
                if same_registration {
                    return Ok(Plan::Renew {
                        id,
                        restore: true,
                        already_added: false,
                    });
                }
                return Ok(Plan::Add {
                    new: Box::new(new_account(signed_in)?),
                    replace: Some(Box::new(existing.clone())),
                });
            }
            // Its removal is being finished; the new account is added after it.
        }
        Ok(Plan::Add {
            new: Box::new(new_account(signed_in)?),
            replace: None,
        })
    }

    /// Holds the hidden accounts of a plan.
    fn claim(&mut self, claims: Claims) {
        self.restoring.extend(claims.restoring);
        self.committing.extend(claims.committing);
    }

    /// Lets go of the accounts of a plan.
    fn release(&mut self, claims: Claims) {
        if let Some(id) = claims.restoring {
            self.restoring.remove(&id);
        }
        if let Some(id) = claims.committing {
            self.committing.remove(&id);
        }
        if let Some(id) = claims.changing {
            self.changing.remove(&id);
        }
    }

    fn save(&mut self, generation: u64, plan: Plan, signed_in: Fresh) {
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        let inputs = self.inputs.clone();
        let claims = plan.claims();
        self.claim(claims);
        self.changing
            .extend(claims.changing.map(|id| (id, generation)));
        self.essential.spawn(async move {
            let outcome = save(&records, &shared, plan, signed_in).await;
            let _ = inputs.send(Input::Saved {
                generation,
                claims,
                outcome,
            });
        });
    }

    async fn saved(&mut self, saved: u64, claims: Claims, outcome: Outcome) {
        let current = match self.flow {
            Flow::Finishing { generation, way } if generation == saved => Some(way),
            _ => None,
        };
        if current.is_some() {
            self.flow = Flow::Idle;
            self.giving_up = None;
        }
        self.release(claims);
        self.reload().await;
        if let Some(id) = claims.changing {
            let is_changed = matches!(
                outcome,
                Outcome::ServersChanged { .. } | Outcome::HasOwnClient { .. }
            );
            self.go_on(id, is_changed).await;
        }
        if let Outcome::Renewed { id, .. } = &outcome {
            self.awaiting_keyring.remove(id);
        }
        if matches!(
            outcome,
            Outcome::Added { .. } | Outcome::Renewed { .. } | Outcome::HasOwnClient { .. }
        ) {
            // The sign-in was saved in it.
            self.keyring_seen(Seen::Open).await;
        }
        if let Outcome::Added {
            account: Account { id, .. },
            ..
        }
        | Outcome::Renewed { id, .. }
        | Outcome::HasOwnClient { id, .. } = &outcome
        {
            self.granted_anew(*id).await;
        }
        if let Some(ending) = self.settle(saved, current.is_some(), outcome).await
            && let Some(way) = current
        {
            self.ended(way, ending);
        }
    }

    /// Takes over what was saved in `generation`, and says how it ended. `is_current` is whether its card is still shown.
    async fn settle(
        &mut self,
        generation: u64,
        is_current: bool,
        outcome: Outcome,
    ) -> Option<Ending> {
        match outcome {
            Outcome::Added { account, signed_in } => Some(self.added(account, signed_in).await),
            Outcome::Renewed {
                id,
                signed_in,
                already_added,
                restored,
            } => Some(self.renewed(id, signed_in, already_added, restored).await),
            Outcome::ServersChanged {
                id,
                signed_in,
                is_other_mailbox,
            } => {
                let asks_folders = is_other_mailbox && signed_in.asks_folders();
                self.install(id, signed_in).await;
                if asks_folders {
                    self.folders_guessed(id).await;
                }
                self.publish();
                self.mailbox_changed(id).await;
                Some(self.ending(id, |account| Ending::ServersChanged {
                    account,
                    is_other_mailbox,
                }))
            }
            outcome @ (Outcome::HasOwnClient { .. }
            | Outcome::OnceMore { .. }
            | Outcome::NoOwnClient { .. }
            | Outcome::GivenUp { .. }) => {
                self.own_client_settled(generation, is_current, outcome)
                    .await
            }
            // Its card was closed: nobody is there to be asked.
            Outcome::WouldLose { .. } if !is_current => None,
            Outcome::WouldLose {
                id,
                losses,
                plan,
                signed_in,
            } => {
                if self.visible(id).is_some() {
                    self.flow = Flow::Asking {
                        generation,
                        plan: Box::new(plan),
                        signed_in,
                    };
                }
                Some(self.ending(id, |account| Ending::WouldLose { account, losses }))
            }
            Outcome::AlreadyAdded { existing } => {
                self.publish();
                Some(self.ending(existing, Ending::AlreadyAdded))
            }
            Outcome::Gone => {
                self.publish();
                Some(Ending::Gone)
            }
            Outcome::Held { plan, signed_in } => {
                if is_current {
                    self.claim(plan.claims());
                    self.flow = Flow::Held {
                        generation,
                        plan: Box::new(plan),
                        signed_in,
                    };
                    Some(Ending::KeyringLocked)
                } else {
                    // Cancelled meanwhile: the sign-in is dropped.
                    None
                }
            }
            Outcome::NoKeyring => {
                self.publish();
                Some(Ending::NoKeyring)
            }
            Outcome::Failed { problem, details } => {
                self.publish();
                Some(Ending::Local { problem, details })
            }
        }
    }

    /// What is said of an account that is there, or that it is gone.
    fn ending(&self, id: AccountId, of: impl FnOnce(AccountSummary) -> Ending) -> Ending {
        self.visible(id)
            .map_or(Ending::Gone, |account| of(self.summary(account)))
    }

    /// A new account is in the database: it gets its service, and shows.
    async fn added(&mut self, account: Account, signed_in: Fresh) -> Ending {
        if self.find(account.id).is_none() {
            // The list could not be read again; the database has the account.
            self.accounts.push(account.clone());
            self.reach().await;
        }
        let (asks_folders, left_out) = (signed_in.asks_folders(), signed_in.left_out());
        let is_at_server = matches!(signed_in, Fresh::Mailbox(_));
        self.install(account.id, signed_in).await;
        if asks_folders {
            self.folders_guessed(account.id).await;
        }
        self.publish();
        if is_at_server {
            self.look_beside(account.id).await;
        }
        self.visible(account.id)
            .map_or(Ending::Gone, |account| Ending::Done {
                account: self.summary(account),
                asks_folders,
                left_out,
            })
    }

    async fn renewed(
        &mut self,
        id: AccountId,
        signed_in: Fresh,
        already_added: bool,
        restored: bool,
    ) -> Ending {
        let (way, left_out) = (signed_in.way(), signed_in.left_out());
        self.install(id, signed_in).await;
        self.publish();
        self.ending(id, |account| {
            if already_added {
                Ending::AlreadyAdded(account)
            } else if way == Way::Address && !restored {
                Ending::Renewed { account, left_out }
            } else {
                // Its folders were named when it was added.
                Ending::Done {
                    account,
                    asks_folders: false,
                    left_out,
                }
            }
        })
    }

    /// An account whose work was stopped to change its servers goes on: with the new ones, or as it was.
    async fn go_on(&mut self, id: AccountId, is_changed: bool) {
        if is_changed {
            // [`Self::install`] gives it its service.
            self.reached.remove(&id);
            self.learn_servers().await;
        } else {
            let paused = self.shared.services().remove(&id);
            if let Some(account) = self.visible(id)
                && let Some(paused) = paused.filter(TokenService::is_paused)
            {
                let reached = self.reached.get(&id).cloned().flatten();
                let service = paused.resumed(account.identity.clone(), reached);
                self.shared.services().insert(id, service);
            }
            self.sync_tokens();
        }
    }

    /// Gives a visible account the token service of a fresh sign-in.
    async fn install(&mut self, id: AccountId, signed_in: Fresh) {
        if self.visible(id).is_none() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let service = match signed_in {
            Fresh::Microsoft(signed_in) => TokenService::signed_in(id, *signed_in, shared).await,
            Fresh::Mailbox(mailbox) => {
                let Mailbox {
                    identity, secret, ..
                } = *mailbox;
                if self.changing.contains_key(&id) {
                    // Saved while the change waited: nobody works for the account until that is over.
                    let paused = TokenService::paused_with(id, secret, shared);
                    self.shared.services().insert(id, paused);
                    return;
                }
                let reached = self.reached.get(&id).cloned().flatten();
                TokenService::at_server(id, identity, reached, Some(secret), shared)
            }
            Fresh::Google(own) => {
                let OwnClient {
                    identity,
                    client,
                    signed_in,
                } = *own;
                TokenService::at_google(id, identity, Some((client, signed_in)), shared)
            }
        };
        let old = self.shared.services().insert(id, service);
        if let Some(old) = old {
            old.retire();
        }
        self.shared.publish_mailboxes();
    }

    // ----- The list -----

    async fn move_account(&mut self, id: AccountId, position: usize) {
        // The order names every row, so a row that a running task (a removal being finished, a
        // sign-in being saved) adds or deletes meanwhile makes the database refuse it. Each such
        // task changes the rows at most once, so one more try than there are tasks always ends;
        // the extra one covers a list read before a change this task did not see.
        let attempts = self.essential.len() + 2;
        for attempt in 0..attempts {
            let visible: Vec<AccountId> = self
                .accounts
                .iter()
                .filter(|account| !account.removal_pending)
                .map(|account| account.id)
                .collect();
            let Some(from) = visible.iter().position(|candidate| *candidate == id) else {
                return;
            };
            let to = position.min(visible.len() - 1);
            if from == to {
                return;
            }
            let order = moved(&self.accounts, id, to);
            match self.records.reorder(order).await {
                Ok(accounts) => {
                    self.set_accounts(accounts);
                    self.publish();
                    if let Some(account) = self.visible(id) {
                        self.events.emit(Event::AccountMoved {
                            account: self.summary(account),
                            position: to,
                            count: visible.len(),
                        });
                    }
                    return;
                }
                // Another change came first: read the list again and try again.
                Err(StoreError::OrderMismatch) if attempt + 1 < attempts => self.reload().await,
                Err(error) => {
                    self.problem(AccountAction::Move, id, &error).await;
                    return;
                }
            }
        }
    }

    /// What would be lost with an account, when nobody holds mails that are open.
    /// Looked up each time: what a mail server can do is learned while its mail is fetched.
    async fn show_account(&self, id: AccountId, not_saved: Option<String>) {
        if self.visible(id).is_none() {
            return;
        }
        let page = async {
            let can = self.records.capabilities(id).await?;
            let servers = self.records.mail_servers(id).await?;
            let can_have_own_client = self.can_have_own_client(id);
            let leaving = if can_have_own_client {
                own_client::leaving(&self.records, id).await?
            } else {
                Leaving::default()
            };
            Ok(AccountPage {
                can_have_own_client,
                leaving,
                can,
                sent_copies: self.records.sent_copies(id).await?,
                folders_guessed: self.records.folders_are_guessed(id).await?,
                not_saved,
                servers: servers.map(|servers| PageServers {
                    incoming: servers.incoming().host().to_owned(),
                    outgoing: servers.outgoing().host().to_owned(),
                }),
            })
        };
        let page: Result<AccountPage, StoreError> = page.await;
        self.events.emit(Event::AccountPage {
            account: id,
            page: page.map_err(|error| {
                tracing::warn!(%error, "what an account's page shows cannot be read");
                error_details(&error)
            }),
        });
    }

    /// What the user changed on the account's page. It is told anew whatever came of it, so that it shows what there is.
    async fn change_account(&mut self, id: AccountId, change: AccountChange) {
        if self.visible(id).is_none() {
            return;
        }
        let changed = match change {
            AccountChange::Name(name) => self.rename(id, &DisplayName::new(&name)).await,
            AccountChange::SentCopy(choice) => self.records.choose_sent_copy(id, choice).await,
        };
        let not_saved = changed.err().map(|error| {
            tracing::warn!(%error, "a change on an account's page could not be written down");
            error_details(&error)
        });
        self.show_account(id, not_saved).await;
    }

    async fn rename(&mut self, id: AccountId, name: &DisplayName) -> Result<(), StoreError> {
        if self
            .find(id)
            .is_none_or(|account| account.display_name == *name)
        {
            return Ok(());
        }
        let renamed = self.records.rename(id, name.clone()).await?;
        self.renamed(renamed);
        Ok(())
    }

    fn renamed(&mut self, renamed: Account) {
        if let Some(account) = self.accounts.iter_mut().find(|one| one.id == renamed.id) {
            account.display_name = renamed.display_name;
        }
        self.publish();
        self.shared.accounts_renamed();
    }

    /// A mail server says no name with a sign-in, and a mail would go out with the address alone. The user's own mail says it.
    async fn name_from_sent(&mut self, id: AccountId) {
        let is_nameless = |account: &Account| account.display_name.as_str().is_empty();
        if !self.find(id).is_some_and(is_nameless) {
            return;
        }
        match self.records.name_from_sent(id).await {
            Ok(Some(named)) => self.renamed(named),
            Ok(None) => {}
            // The next time the mail is up to date it is looked for again.
            Err(error) => tracing::warn!(%error, "no name could be looked for"),
        }
    }

    async fn describe_removal(&mut self, id: AccountId) {
        let result = self.records.not_on_server(id).await;
        self.removal_facts(id, result).await;
    }

    /// Every question is answered, so the interface never waits.
    async fn removal_facts(&mut self, id: AccountId, result: Result<NotOnServer, StoreError>) {
        let Some(account) = self.visible(id).map(|account| self.summary(account)) else {
            self.events.emit(Event::Accounts(self.summaries()));
            return;
        };
        match result {
            Ok(there) => self.events.emit(Event::Removal(RemovalFacts {
                account,
                changes: there
                    .changes
                    .saturating_add(u32::try_from(there.drafts.len()).unwrap_or(u32::MAX)),
                unsent: there.unsent,
                event_drafts: there.event_drafts,
                snoozed: there.snoozed,
            })),
            Err(error) => self.problem(AccountAction::Remove, id, &error).await,
        }
    }

    async fn remove(&mut self, id: AccountId) {
        if self.visible(id).is_none() {
            return;
        }
        match self.records.set_removal_pending(id, true).await {
            Ok(account) => {
                self.replace_row(account.clone());
                self.sync_tokens();
                self.publish();
                self.events
                    .emit(Event::AccountRemoved(self.summary(&account)));
                self.beside.remove(&id);
                self.forget_sign_in_for(id);
            }
            Err(error) => self.problem(AccountAction::Remove, id, &error).await,
        }
    }

    /// A sign-in held for an account that was just removed (state 9 of "Sign in again") ends:
    /// the account is gone. One still waiting for the browser or being saved learns it when its
    /// answer comes, and one offline when it starts again.
    fn forget_sign_in_for(&mut self, id: AccountId) {
        let is_its_card = match &self.flow {
            Flow::Adding(adding) => adding.account() == Some(id),
            Flow::Asking { plan, .. } => plan.account() == Some(id),
            Flow::Unlocking { account, .. } => *account == id,
            _ => false,
        };
        if is_its_card {
            self.stop_flow();
            self.ended(Way::Address, Ending::Gone);
            return;
        }
        if let Flow::Held { plan, .. } = &self.flow
            && plan.account() == Some(id)
        {
            let way = match &self.flow {
                Flow::Held { signed_in, .. } => signed_in.way(),
                _ => Way::Browser,
            };
            self.stop_flow();
            self.ended(way, Ending::Gone);
        }
    }

    /// Undo of a removal. Every Undo is answered, so the interface never waits: the account comes
    /// back (the list), or it is visible already (the list again), or its removal is finished or
    /// being finished ([`AccountsProblem`] with [`AccountAction::Undo`]), or nothing is known of it
    /// (the list again).
    async fn undo_remove(&mut self, id: AccountId) {
        let Some(account) = self.find(id) else {
            if let Some(account) = self.departed.iter().find(|known| known.id == id).cloned() {
                self.too_late(account);
            } else {
                tracing::debug!("nothing to undo: no such account");
                self.events.emit(Event::Accounts(self.summaries()));
            }
            return;
        };
        if !account.removal_pending {
            tracing::debug!("nothing to undo: the account is here");
            self.events.emit(Event::Accounts(self.summaries()));
            return;
        }
        if self.committing.contains(&id) {
            let account = self.summary(account);
            self.too_late(account);
            return;
        }
        match self.records.set_removal_pending(id, false).await {
            Ok(account) => {
                self.awaiting_keyring.remove(&id);
                self.replace_row(account);
                self.sync_tokens();
                self.publish();
            }
            Err(error) => self.problem(AccountAction::Undo, id, &error).await,
        }
    }

    /// An Undo that came after the removal was finished (or while it is being finished).
    fn too_late(&self, account: AccountSummary) {
        tracing::debug!("nothing to undo: the removal is final");
        self.events.emit(Event::AccountsProblem(AccountsProblem {
            action: AccountAction::Undo,
            account,
            details: error_details(&AlreadyRemoved),
        }));
    }

    fn replace_row(&mut self, account: Account) {
        if let Some(row) = self.accounts.iter_mut().find(|row| row.id == account.id) {
            *row = account;
        }
    }

    /// Reports a failed action on an account and shows the list as the database has it.
    async fn problem(&mut self, action: AccountAction, id: AccountId, error: &StoreError) {
        tracing::warn!(%error, ?action, "an account action failed");
        let account = self.find(id).map(|account| self.summary(account));
        self.reload().await;
        self.publish();
        if let Some(account) = account {
            self.events.emit(Event::AccountsProblem(AccountsProblem {
                action,
                account,
                details: error_details(error),
            }));
        }
    }

    // ----- Finishing removals -----

    /// Starts finishing the removal of a hidden account: its keyring entry, then its row.
    /// `ask` is whether a locked keyring may ask the user.
    fn commit(&mut self, id: AccountId, ask: Ask) {
        let Some(summary) = self.find(id).map(|account| self.summary(account)) else {
            return;
        };
        if !self.committing.insert(id) {
            return;
        }
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        let inputs = self.inputs.clone();
        self.essential.spawn(async move {
            let result = commit(&records, &shared, id, ask).await;
            let _ = inputs.send(Input::Committed {
                account: summary,
                ask,
                result,
            });
        });
    }

    async fn committed(
        &mut self,
        account: AccountSummary,
        ask: Ask,
        result: Result<(), CommitError>,
    ) {
        self.committing.remove(&account.id);
        self.reload().await;
        if let Err(error) = result {
            if let CommitError::Keyring(keyring) = &error
                && let Some(seen @ (Seen::Locked | Seen::Missing)) = Seen::of_error(keyring)
            {
                self.awaiting_keyring.insert(account.id);
                self.keyring_seen(seen).await;
                if ask == Ask::Nobody {
                    // The user did nothing just now, and the bar says what is wrong with the keyring.
                    tracing::debug!(%error, "a removal waits for the keyring");
                    return;
                }
            }
            tracing::warn!(%error, "an account's removal could not be finished; the next start tries again");
            self.events.emit(Event::AccountsProblem(AccountsProblem {
                action: AccountAction::Remove,
                account,
                details: error_details(&error),
            }));
        }
    }

    /// Stops the sign-in, lets the essential work end, finishes the removals still pending
    /// (within [`QUIT_REMOVALS_TIMEOUT`]) and closes the database.
    async fn shutdown(&mut self) {
        self.stop_flow();
        self.incidental.shutdown().await;
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        let essential = &mut self.essential;
        let finish = async move {
            // A sign-in being saved finishes first (it may be waiting for the keyring's prompt).
            while essential.join_next().await.is_some() {}
            let accounts = match records.accounts().await {
                Ok(accounts) => accounts,
                Err(error) => {
                    tracing::warn!(%error, "the removals are left for the next start");
                    return;
                }
            };
            for account in accounts.iter().filter(|account| account.removal_pending) {
                if let Err(error) = commit(&records, &shared, account.id, Ask::Nobody).await {
                    tracing::warn!(%error, "a removal is left for the next start");
                }
            }
        };
        if tokio::time::timeout(QUIT_REMOVALS_TIMEOUT, finish)
            .await
            .is_err()
        {
            tracing::warn!("quitting took too long; the next start finishes what is left");
        }
        self.essential.shutdown().await;
        // Every service holds the shared state that lists it: emptying the list ends the cycle.
        for (_, tokens) in self.shared.services().drain() {
            tokens.retire();
        }
        self.shared.publish_mailboxes();
        if let Err(error) = self.records.clone().close().await {
            tracing::warn!(%error, "the mail database did not close cleanly");
        }
    }
}

/// The order of every account (hidden ones included) after the visible account `id` moved to
/// the visible position `to`. Hidden accounts keep their place relative to their neighbours.
pub(crate) fn moved(accounts: &[Account], id: AccountId, to: usize) -> Vec<AccountId> {
    let mut order: Vec<&Account> = accounts.iter().filter(|a| a.id != id).collect();
    let visible_slots: Vec<usize> = order
        .iter()
        .enumerate()
        .filter(|(_, account)| !account.removal_pending)
        .map(|(index, _)| index)
        .collect();
    let insert_at = match visible_slots.get(to) {
        Some(index) => *index,
        // After the last visible account (or at the start when there is none).
        None => visible_slots.last().map_or(0, |index| index + 1),
    };
    let mut ids: Vec<AccountId> = order.drain(..).map(|account| account.id).collect();
    ids.insert(insert_at.min(ids.len()), id);
    ids
}

/// The new account a sign-in describes.
fn new_account(signed_in: &SignedIn) -> Result<NewAccount, SignInFailure> {
    let address = signed_in
        .account
        .username
        .as_deref()
        .and_then(|username| username.parse().ok())
        .ok_or_else(|| SignInFailure::Other {
            details: error_details(&NoAddress),
        })?;
    let mut new = NewAccount::microsoft(
        signed_in.account.id,
        address,
        DisplayName::new(signed_in.account.display_name.as_deref().unwrap_or("")),
        signed_in.app_registration(),
    );
    new.permissions = Permissions::new(&signed_in.tokens.granted_scopes.join(" "));
    Ok(new)
}

/// An Undo came after the account's removal was finished, or while it was being finished.
#[derive(Debug, thiserror::Error)]
#[error("the account was already removed for good, with its sign-in")]
struct AlreadyRemoved;

/// Microsoft's answer named no usable address for the account (its sign-in name is missing or a
/// phone number).
#[derive(Debug, thiserror::Error)]
#[error(
    "Microsoft's answer does not give the account's email address (the ID token's \
     preferred_username is missing or not an address)"
)]
struct NoAddress;

/// Saves a finished sign-in as `plan` says, under the keyring lock.
async fn save<R: Records, V: Vault>(
    records: &R,
    shared: &Arc<Shared<V>>,
    plan: Plan,
    signed_in: Fresh,
) -> Outcome {
    if let Plan::OwnClient {
        id,
        prepared,
        tries,
    } = plan
    {
        return own_client::switch(records, shared, id, prepared, tries, signed_in).await;
    }
    if let Plan::Servers { id, .. } = &plan
        && !pause(shared, *id).await
    {
        return Outcome::Failed {
            problem: LocalProblem::Storage,
            details: error_details(&StillAtWork),
        };
    }
    let _writes = shared.writes.lock().await;
    match plan {
        Plan::Add { new, replace } => add(records, shared, new, replace, signed_in).await,
        Plan::Renew {
            id,
            restore,
            already_added,
        } => renew(records, shared, id, restore, already_added, signed_in).await,
        // Handled above.
        Plan::OwnClient { id, .. } => Outcome::GivenUp { id },
        Plan::Servers { .. } => change_servers(records, shared, plan, signed_in).await,
    }
}

/// Adds an account: first the replaced one goes, then the new row is written hidden, then its
/// refresh token, then the row is confirmed. A failure on the way takes back what was done.
///
/// A hidden row of the same person found only now (its removal could not be finished, or a
/// half-added account was left) is replaced the same way.
async fn add<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    new: Box<NewAccount>,
    replace: Option<Box<Account>>,
    signed_in: Fresh,
) -> Outcome {
    let mut replace = replace;
    // An older password can still be there, noted as one to go. The new row takes the note away.
    let has_old_entry = match records.entries_to_remove().await {
        Ok(noted) => noted.contains(&new.identity),
        Err(error) => return Outcome::storage(&error),
    };
    // Two rounds at most: the second only after a hidden row was found and deleted, under the
    // lock, so nothing can add the same person in between.
    let mut rounds = 0;
    let row = loop {
        rounds += 1;
        if let Some(old) = &replace {
            // Hidden accounts have no live token service; a refresh of the old one, had it any,
            // must not save after this (see the module's documentation).
            if let Some(tokens) = shared.tokens(old.id) {
                tokens.retire();
            }
            if let Err(error) = shared.vault.delete(&old.identity, Ask::User).await {
                return keyring_outcome(error, Plan::Add { new, replace }, signed_in);
            }
            match records.remove(old.id).await {
                Ok(_) | Err(StoreError::NotFound { .. }) => {}
                Err(error) => return Outcome::storage(&error),
            }
        }
        match records.add_pending((*new).clone()).await {
            Ok(row) => break row,
            Err(StoreError::AlreadyAdded { existing }) => match records.account(existing).await {
                Ok(Some(found)) if found.removal_pending && rounds == 1 => {
                    replace = Some(Box::new(found));
                }
                Ok(_) => return Outcome::AlreadyAdded { existing },
                Err(error) => return Outcome::storage(&error),
            },
            Err(error) => return Outcome::storage(&error),
        }
    };
    if let Err(error) = keep(shared, &signed_in).await {
        // Nothing of the sign-in stays: the hidden row goes (or the next start removes it). It is what still knows of an older
        // entry, so that one goes first. An entry that was not noted may be another computer's and stays.
        let old_entry = if has_old_entry {
            shared.vault.delete(&row.identity, Ask::Nobody).await
        } else {
            Ok(())
        };
        if let Err(delete) = old_entry {
            tracing::warn!(error = %delete, "a half-added account is left for the next start");
        } else if let Err(remove) = records.remove(row.id).await {
            tracing::warn!(error = %remove, "a half-added account is left for the next start");
        }
        return keyring_outcome(error, Plan::Add { new, replace: None }, signed_in);
    }
    match records.set_removal_pending(row.id, false).await {
        Ok(account) => Outcome::Added { account, signed_in },
        Err(error) => {
            if let Err(delete) = shared.vault.delete(&row.identity, Ask::User).await {
                tracing::warn!(error = %delete, "a half-added account is left for the next start");
            } else if let Err(remove) = records.remove(row.id).await {
                tracing::warn!(error = %remove, "a half-added account is left for the next start");
            }
            Outcome::storage(&error)
        }
    }
}

/// Saves what signs the user in, which has just worked. The keyring never writes over what it can't read; an entry that is
/// broken helps nobody, so it is taken away first. One of a newer my-mail stays, and the user is told.
async fn keep<V: Vault>(shared: &Shared<V>, fresh: &Fresh) -> Result<(), CredentialStoreError> {
    let entry = match fresh {
        Fresh::Microsoft(signed_in) => Entry::Token(signed_in),
        Fresh::Mailbox(mailbox) => Entry::Secret(&mailbox.identity, &mailbox.secret),
        Fresh::Google(own) => {
            let secret = own.secret();
            return put(shared, Entry::Secret(&own.identity, &secret)).await;
        }
    };
    put(shared, entry).await
}

/// What is written into the keyring.
#[derive(Clone, Copy)]
enum Entry<'a> {
    Token(&'a SignedIn),
    Secret(&'a Identity, &'a AccountSecret),
}

/// See [`keep`].
async fn put<V: Vault>(shared: &Shared<V>, entry: Entry<'_>) -> Result<(), CredentialStoreError> {
    let mut saved = write(shared, entry).await;
    if matches!(saved, Err(CredentialStoreError::Corrupt)) {
        // Once more: it may have been the answer that was cut short, and not the entry.
        saved = write(shared, entry).await;
    }
    match saved {
        Err(CredentialStoreError::Corrupt) => {
            tracing::warn!("the broken sign-in of an account is replaced by the new one");
            let identity = match entry {
                Entry::Token(signed_in) => signed_in.account.id.into(),
                Entry::Secret(identity, _) => identity.clone(),
            };
            shared.vault.delete(&identity, Ask::User).await?;
            write(shared, entry).await
        }
        result => result,
    }
}

async fn write<V: Vault>(shared: &Shared<V>, entry: Entry<'_>) -> Result<(), CredentialStoreError> {
    match entry {
        Entry::Token(signed_in) => {
            let token = &signed_in.tokens.refresh;
            shared.vault.save(&signed_in.account, token).await
        }
        Entry::Secret(identity, secret) => shared.vault.save_secret(identity, secret).await,
    }
}

/// Gives an account that is here its new refresh token, and brings it back if `restore`. An
/// account removed meanwhile (gone, or hidden when this sign-in was not bringing it back) gets
/// nothing.
async fn renew<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    restore: bool,
    already_added: bool,
    signed_in: Fresh,
) -> Outcome {
    match records.account(id).await {
        Ok(Some(row)) if !row.removal_pending || restore => {}
        Ok(_) => return Outcome::Gone,
        Err(error) => return Outcome::storage(&error),
    }
    let signed_in = match for_its_servers(records, shared, id, signed_in).await {
        Ok(signed_in) => signed_in,
        Err(Unfit::OtherServers | Unfit::Keyring(..)) if already_added => {
            tracing::debug!("an account added twice keeps its old sign-in");
            return Outcome::AlreadyAdded { existing: id };
        }
        Err(Unfit::OtherServers) => {
            return Outcome::Failed {
                problem: LocalProblem::Storage,
                details: error_details(&ServersChangedMeanwhile),
            };
        }
        Err(Unfit::Store(error)) => return Outcome::storage(&error),
        Err(Unfit::Keyring(error, signed_in)) => {
            let plan = Plan::Renew {
                id,
                restore,
                already_added,
            };
            return keyring_outcome(error, plan, signed_in);
        }
    };
    // The old token service goes first, under the lock: a refresh it still has running would
    // otherwise save its rotated token over this one (see the module's documentation). If the
    // save below fails, the manager gives the account a new service that reads the keyring.
    if let Some(tokens) = shared.tokens(id) {
        tokens.retire();
    }
    if let Err(error) = keep(shared, &signed_in).await {
        if already_added {
            tracing::debug!(%error, "an account added twice keeps its old sign-in");
            return Outcome::AlreadyAdded { existing: id };
        }
        let plan = Plan::Renew {
            id,
            restore,
            already_added,
        };
        return keyring_outcome(error, plan, signed_in);
    }
    if let Fresh::Google(own) = &signed_in {
        let (permissions, can) = (own.permissions(), own.capabilities());
        if let Err(error) = records.set_granted(id, permissions, can).await {
            return Outcome::storage(&error);
        }
    }
    if let Fresh::Microsoft(at_microsoft) = &signed_in
        && let Err(error) =
            permission::note_granted(records, id, &at_microsoft.tokens.granted_scopes).await
    {
        return Outcome::storage(&error);
    }
    if restore && let Err(error) = records.set_removal_pending(id, false).await {
        return Outcome::storage(&error);
    }
    Outcome::Renewed {
        id,
        signed_in,
        already_added,
        restored: restore,
    }
}

#[derive(Debug, thiserror::Error)]
#[error("the account's servers were changed meanwhile")]
struct ServersChangedMeanwhile;

/// Why what signs in can't be saved for an account.
enum Unfit {
    /// It was given for other servers than the account has.
    OtherServers,
    Store(StoreError),
    Keyring(CredentialStoreError, Fresh),
}

/// A new password for the servers the account has now, under the keyring lock, with everything else its entry holds.
async fn for_its_servers<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    signed_in: Fresh,
) -> Result<Fresh, Unfit> {
    let Fresh::Mailbox(mut mailbox) = signed_in else {
        return Ok(signed_in);
    };
    let servers = records.mail_servers(id).await.map_err(Unfit::Store)?;
    if !servers.is_some_and(|servers| mailbox.secret.fits(&servers)) {
        return Err(Unfit::OtherServers);
    }
    match opened(shared, &mailbox.identity).await {
        Ok(Some(before)) => mailbox.secret = mailbox.secret.with_the_rest_of(&before),
        Ok(None) => {}
        Err(error) => return Err(Unfit::Keyring(error, Fresh::Mailbox(mailbox))),
    }
    Ok(Fresh::Mailbox(mailbox))
}

/// What the keyring has, which the user is asked to open. A broken entry is none: it is replaced.
async fn opened<V: Vault>(
    shared: &Shared<V>,
    identity: &Identity,
) -> Result<Option<AccountSecret>, CredentialStoreError> {
    shared.vault.unlock().await?;
    match shared.vault.load_secret(identity).await {
        Err(CredentialStoreError::Corrupt) => Ok(None),
        kept => kept,
    }
}

/// How long an account's work may take to end before its servers are changed. The engine stops at once, unless the disk is
/// stuck; a file that is being fetched or a mail that is being sent may take a while.
const WORK_ENDS_WITHIN: Duration = Duration::from_mins(1);

#[derive(Debug, thiserror::Error)]
#[error("the account's work did not end in time; its servers stay as they were")]
struct StillAtWork;

/// Puts a paused service in the place of the account's, which it returns.
fn put_paused<V: Vault>(shared: &Arc<Shared<V>>, id: AccountId) -> Option<TokenService<V>> {
    let mut services = shared.services();
    let paused = services.get(&id).map_or_else(
        || TokenService::paused(id, Arc::clone(shared)),
        TokenService::pause,
    );
    services.insert(id, paused)
}

/// Stops everything that is done for an account, and waits for its end: a page of its old server that came later would be
/// written into the new mailbox. False when it did not end. The account goes on when the manager heard how it went.
async fn pause<V: Vault>(shared: &Arc<Shared<V>>, id: AccountId) -> bool {
    let old = put_paused(shared, id);
    let Some(old) = old else {
        return true;
    };
    old.retire();
    shared.publish_mailboxes();
    let limit = shared.work_ends_within.get().copied();
    tokio::time::timeout(limit.unwrap_or(WORK_ENDS_WITHIN), old.gone())
        .await
        .is_ok()
}

/// Gives an account whose work is over its new servers: first the secret, then the servers with the identity they make. If the
/// servers are refused, the old secret is there again.
///
/// The keyring and the database can't be written in one step. Where the entry stays the same one, it has the old secret too in between, each
/// for its own servers, so that a my-mail that is stopped there goes on right either way ([`settle_change`]). Where the new servers make
/// another entry, the old one isn't touched, and the database knows at every moment which of the two has to go ([`clear_entries`]).
async fn change_servers<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    plan: Plan,
    signed_in: Fresh,
) -> Outcome {
    let (Plan::Servers { id, servers, .. }, Fresh::Mailbox(mailbox)) = (&plan, &signed_in) else {
        return Outcome::Gone;
    };
    let id = *id;
    if !mailbox.secret.fits(servers) {
        return Outcome::Failed {
            problem: LocalProblem::Storage,
            details: error_details(&ServersChangedMeanwhile),
        };
    }
    let all = match records.accounts().await {
        Ok(all) => all,
        Err(error) => return Outcome::storage(&error),
    };
    let mut rows = all.iter().filter(|row| !row.removal_pending);
    let Some(was) = rows.find(|row| row.id == id).map(|row| &row.identity) else {
        return Outcome::Gone;
    };
    // Before the keyring is written: the entry of the other account stays its own.
    match make_way(records, shared, &all, id, &mailbox.identity).await {
        Ok(None) => {}
        Ok(Some(existing)) => return Outcome::AlreadyAdded { existing },
        Err(NoEntry::Keyring(error)) => return keyring_outcome(error, plan, signed_in),
        Err(NoEntry::Store(error)) => return Outcome::storage(&error),
    }
    let had = match records.mail_servers(id).await {
        Ok(had) => had,
        Err(error) => return Outcome::storage(&error),
    };
    let before = match opened(shared, was).await {
        Ok(before) => match had {
            // An earlier change may not have ended.
            Some(had) => before.map(|before| before.settled(&had)),
            None => before,
        },
        Err(error) => return keyring_outcome(error, plan, signed_in),
    };
    write_change(records, shared, plan, signed_in, was, before).await
}

/// Sees to it that no other account has `identity`, which account `id` is to have. Says which one has it, when that one stays; one that was removed
/// and is not gone yet goes now, as when it is added again in another way.
async fn make_way<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    all: &[Account],
    id: AccountId,
    identity: &Identity,
) -> Result<Option<AccountId>, NoEntry> {
    let mut others = all.iter();
    let Some(other) = others.find(|row| row.id != id && row.identity == *identity) else {
        return Ok(None);
    };
    if !other.removal_pending {
        return Ok(Some(other.id));
    }
    let gone = shared.vault.delete(&other.identity, Ask::User).await;
    gone.map_err(NoEntry::Keyring)?;
    match records.remove(other.id).await {
        Ok(_) | Err(StoreError::NotFound { .. }) => Ok(None),
        Err(error) => Err(NoEntry::Store(error)),
    }
}

/// What was in the entry that a change of servers writes to.
enum Entered {
    /// The account's own, with what signed it in.
    Own(Option<AccountSecret>),
    /// Nothing, or what an earlier change left. The database has it noted as one to go until the account has it.
    New,
    /// Something nobody here put there: another my-mail with the same keyring, or a database that was put aside. It isn't ours to
    /// delete. `None` when it could not be read.
    Theirs(Option<AccountSecret>),
}

/// Why a change of servers has no entry to write to.
enum NoEntry {
    Keyring(CredentialStoreError),
    Store(StoreError),
}

/// Looks what is in the entry of `identity`, which no account has, and writes down that it has to go if it will be ours.
async fn enter<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    identity: &Identity,
) -> Result<Entered, NoEntry> {
    let noted = records.entries_to_remove().await.map_err(NoEntry::Store)?;
    if !noted.contains(identity) {
        match shared.vault.load_secret(identity).await {
            Ok(None) => {}
            Ok(theirs) => return Ok(Entered::Theirs(theirs)),
            Err(CredentialStoreError::Corrupt) => return Ok(Entered::Theirs(None)),
            Err(error) => return Err(NoEntry::Keyring(error)),
        }
        let noted = records.note_entry(identity.clone()).await;
        noted.map_err(NoEntry::Store)?;
    }
    Ok(Entered::New)
}

/// The writes of [`change_servers`], over `before`, which is what `was` signs in with.
async fn write_change<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    plan: Plan,
    signed_in: Fresh,
    was: &Identity,
    before: Option<AccountSecret>,
) -> Outcome {
    let (
        Plan::Servers {
            id,
            servers,
            anyway,
        },
        Fresh::Mailbox(mut mailbox),
    ) = (plan.clone(), signed_in)
    else {
        return Outcome::Gone;
    };
    if let Some(before) = &before {
        mailbox.secret = mailbox.secret.with_the_rest_of(before);
    }
    let mut dav = match records.dav_servers(id).await {
        Ok(dav) => dav,
        Err(error) => return Outcome::storage(&error),
    };
    // Those that had the mail's password keep the old one, as one of their own.
    for server in [&mut dav.calendars, &mut dav.contacts] {
        *server = server.take().map(|server| {
            let is_own = mailbox.secret.has_own_for(&server);
            server.with_own_password(is_own)
        });
    }
    let identity = mailbox.identity.clone();
    let mut secret = mailbox.secret.clone();
    let entered = if identity == *was {
        if let Some(before) = before.clone() {
            secret = secret.instead_of(before);
        }
        Entered::Own(before)
    } else {
        match enter(records, shared, &identity).await {
            Ok(entered) => entered,
            Err(NoEntry::Store(error)) => return Outcome::storage(&error),
            Err(NoEntry::Keyring(error)) => {
                return keyring_outcome(error, plan, Fresh::Mailbox(mailbox));
            }
        }
    };
    if let Err(error) = put(shared, Entry::Secret(&identity, &secret)).await {
        // Whether it was written nobody knows. If it is noted, it goes; an own entry has the old secret in it.
        clear_after_change(records, shared, Ask::Nobody).await;
        return keyring_outcome(error, plan, Fresh::Mailbox(mailbox));
    }
    let error = match records.change_servers(id, *servers, dav, anyway).await {
        Ok(is_other_mailbox) => {
            if matches!(entered, Entered::Own(_)) {
                let settled = &mailbox.secret;
                let settled = shared.vault.save_secret_quietly(&identity, settled).await;
                if let Err(error) = settled {
                    tracing::warn!(%error, "the password of an account's old servers stays in the keyring for now");
                }
            } else {
                clear_after_change(records, shared, Ask::Nobody).await;
            }
            return Outcome::ServersChanged {
                id,
                signed_in: Fresh::Mailbox(mailbox),
                is_other_mailbox,
            };
        }
        Err(error) => error,
    };
    take_back(records, shared, &identity, entered).await;
    match error {
        StoreError::MailboxNotDone { losses, .. } => Outcome::WouldLose {
            id,
            losses,
            plan,
            signed_in: Fresh::Mailbox(mailbox),
        },
        StoreError::AlreadyAdded { existing } => Outcome::AlreadyAdded { existing },
        StoreError::NotFound { .. } => Outcome::Gone,
        error => Outcome::storage(&error),
    }
}

/// The keyring as it was before a change that did not happen. What stays is settled when it is read the next time.
async fn take_back<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    identity: &Identity,
    entered: Entered,
) {
    let secret = match entered {
        Entered::New => {
            clear_after_change(records, shared, Ask::User).await;
            return;
        }
        Entered::Own(Some(secret)) | Entered::Theirs(Some(secret)) => secret,
        // There was nothing that could be read. What is there now is given to no server but its own.
        Entered::Own(None) | Entered::Theirs(None) => return,
    };
    if let Err(error) = shared.vault.save_secret(identity, &secret).await {
        tracing::warn!(%error, "the keyring keeps the password of servers that were not taken for now");
    }
}

/// [`clear_entries`] at the end of a change, which ends well all the same: what is noted goes later.
async fn clear_after_change<R: Records, V: Vault>(records: &R, shared: &Shared<V>, ask: Ask) {
    if let Err(error) = clear_entries(records, shared, ask).await {
        tracing::warn!(%error, "the password of servers an account doesn't have stays in the keyring for now");
    }
}

/// Deletes from the keyring what the database has written down as of no use, and nothing else. A note goes when the keyring has said that
/// the entry is gone. The caller holds the lock of every keyring write; which entries no account uses is asked anew before each one.
async fn clear_entries<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    ask: Ask,
) -> Result<(), CommitError> {
    let mut tried: Vec<Identity> = Vec::new();
    let mut ended = Ok(());
    loop {
        let noted = records.entries_to_remove().await;
        let noted = noted.map_err(CommitError::Store)?;
        let Some(entry) = noted.into_iter().find(|entry| !tried.contains(entry)) else {
            return ended;
        };
        match shared.vault.delete(&entry, ask).await {
            Ok(()) => {
                let removed = records.entry_removed(entry.clone()).await;
                removed.map_err(CommitError::Store)?;
            }
            Err(error) if matches!(Seen::of_error(&error), Some(Seen::Locked | Seen::Missing)) => {
                // It is closed, or there is none: the others would fail the same way, or ask the user once more.
                return Err(CommitError::Keyring(error));
            }
            Err(error) => ended = Err(CommitError::Keyring(error)),
        }
        tried.push(entry);
    }
}

/// Ends in the keyring what a my-mail that was stopped in the middle of [`change_servers`] left there. The database says
/// which servers the account has.
async fn settle_change<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
) -> Result<(), CommitError> {
    let _writes = shared.writes.lock().await;
    let row = records.account(id).await.map_err(CommitError::Store)?;
    let servers = records.mail_servers(id).await.map_err(CommitError::Store)?;
    let (Some(row), Some(servers)) = (row, servers) else {
        return Ok(());
    };
    let kept = shared.vault.load_secret(&row.identity).await;
    let Some(kept) = kept.map_err(CommitError::Keyring)? else {
        return Ok(());
    };
    if !kept.is_unsettled() {
        return Ok(());
    }
    let settled = kept.settled(&servers);
    let saved = shared.vault.save_secret_quietly(&row.identity, &settled);
    saved.await.map_err(CommitError::Keyring)
}

/// What a keyring failure while saving a sign-in leads to: state 9 (held), 10, or the keyring's
/// own failure.
fn keyring_outcome(error: CredentialStoreError, plan: Plan, signed_in: Fresh) -> Outcome {
    match error {
        CredentialStoreError::Locked | CredentialStoreError::Dismissed => {
            Outcome::Held { plan, signed_in }
        }
        CredentialStoreError::Unavailable(_) => Outcome::NoKeyring,
        other => Outcome::Failed {
            problem: LocalProblem::Keyring,
            details: error_details(&other),
        },
    }
}

/// Finishes the removal of a hidden account, under the keyring lock: its keyring entry, then its
/// row. An account that is no longer pending (brought back meanwhile) or gone is left alone.
async fn commit<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    ask: Ask,
) -> Result<(), CommitError> {
    let _writes = shared.writes.lock().await;
    let account = match records.account(id).await.map_err(CommitError::Store)? {
        Some(account) if account.removal_pending => account,
        _ => return Ok(()),
    };
    shared
        .vault
        .delete(&account.identity, ask)
        .await
        .map_err(CommitError::Keyring)?;
    match records.remove(id).await {
        Ok(_) | Err(StoreError::NotFound { .. }) => {}
        Err(error) => return Err(CommitError::Store(error)),
    }
    // What an earlier change of its servers may have left: the keyring is open now.
    clear_after_change(records, shared, ask).await;
    Ok(())
}

/// The lock every keyring write holds, with the database writes that go with it.
pub(crate) fn writes_lock() -> Arc<Mutex<()>> {
    Arc::new(Mutex::new(()))
}
