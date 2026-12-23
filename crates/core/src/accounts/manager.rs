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
//! **Offline.** A sign-in that could not reach Microsoft is started again by itself, once, when
//! the `NetworkMonitor` portal says the connection is back ([`network`](super::network)); without
//! the portal it is not, and the failure says so.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use my_mail_auth::{
    AuthError, AuthErrorKind, CredentialStoreError, SignInRegistration, SignInRequest,
    SignInStopper, SignedIn, Tenant,
};
use my_mail_model::{Account, AccountId, ClientId, DisplayName, NewAccount};
use my_mail_store::{NotOnServer, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinSet;

use super::failure::{error_details, sign_in_failure};
use super::portal::BrowserError;
use super::ports::{Browser, Records, Vault};
use super::tokens::{Shared, TokenService};
use super::view::{
    AccountAction, AccountSummary, AccountsProblem, LocalProblem, ParentWindow, RemovalFacts,
    SignInFailure, SignInState, SignInTarget, check_registration,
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
    /// Finishing the removal of an account ended.
    Committed {
        account: AccountSummary,
        result: Result<(), CommitError>,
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
}

impl Plan {
    /// The hidden accounts the plan holds while it runs: one it brings back (no removal may finish
    /// it meanwhile) and one it replaces (its removal is finished by the plan itself).
    fn claims(&self) -> Claims {
        match self {
            Self::Add { replace, .. } => Claims {
                restoring: None,
                committing: replace.as_ref().map(|old| old.id),
            },
            Self::Renew { id, restore, .. } => Claims {
                restoring: restore.then_some(*id),
                committing: None,
            },
        }
    }
}

/// See [`Plan::claims`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Claims {
    restoring: Option<AccountId>,
    committing: Option<AccountId>,
}

/// How saving a finished sign-in ended.
#[derive(Debug)]
pub(crate) enum Outcome {
    Added {
        account: Account,
        signed_in: Box<SignedIn>,
    },
    Renewed {
        id: AccountId,
        signed_in: Box<SignedIn>,
        already_added: bool,
    },
    AlreadyAdded {
        existing: AccountId,
    },
    /// The keyring is locked: the sign-in waits in memory (state 9).
    Held {
        plan: Plan,
        signed_in: Box<SignedIn>,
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
    /// The answer is in; saving it.
    Finishing {
        generation: u64,
    },
    /// The keyring is locked; the sign-in is held in memory only (state 9).
    Held {
        generation: u64,
        plan: Box<Plan>,
        signed_in: Box<SignedIn>,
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
    /// Hidden accounts whose removal is being finished.
    committing: HashSet<AccountId>,
    /// Hidden accounts a sign-in is bringing back.
    restoring: HashSet<AccountId>,
    /// The last accounts whose removal was finished in this run (newest last), so a late Undo for
    /// one of them can be answered with its name.
    departed: VecDeque<AccountSummary>,
    flow: Flow,
    generation: u64,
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
            committing: HashSet::new(),
            restoring: HashSet::new(),
            departed: VecDeque::new(),
            flow: Flow::Idle,
            generation: 0,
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
            let identity = my_mail_auth::AccountIdentity {
                id: account.identity,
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

    fn sign_in_state(&self, state: SignInState) {
        self.events.emit(Event::SignIn(state));
    }

    /// Reads the list again from the database. A failure keeps the list as it was (the next
    /// change reads it again).
    async fn reload(&mut self) {
        match self.records.accounts().await {
            Ok(accounts) => self.set_accounts(accounts),
            Err(error) => tracing::warn!(%error, "the account list could not be read again"),
        }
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
        mut needs_sign_in: mpsc::UnboundedReceiver<AccountId>,
    ) {
        self.finish_leftover_removals();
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
                Some(id) = needs_sign_in.recv() => {
                    if self.visible(id).is_some() {
                        self.publish();
                    }
                }
                Ok(()) = self.network.changed() => self.network_changed().await,
                Some(_) = self.essential.join_next(), if !self.essential.is_empty() => {}
                Some(_) = self.incidental.join_next(), if !self.incidental.is_empty() => {}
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
            self.commit(id);
        }
    }

    pub(crate) async fn handle(&mut self, input: Input) {
        match input {
            Input::Command(command) => self.command(command).await,
            Input::Browser { generation, result } => self.browser_answered(generation, result),
            Input::Answer { generation, result } => self.answered(generation, result).await,
            Input::Saved {
                generation,
                claims,
                outcome,
            } => self.saved(generation, claims, outcome).await,
            Input::NotOnServer { account, result } => self.removal_facts(account, result).await,
            Input::Committed { account, result } => self.committed(account, result).await,
            Input::Shutdown(reply) => {
                self.shutdown().await;
                let _ = reply.send(());
            }
        }
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::QueryAccounts => self.events.emit(Event::Accounts(self.summaries())),
            Command::StartSignIn { .. } | Command::SignInAgain { .. } => {
                self.sign_in(command, true).await;
            }
            Command::OpenSignInPage { window } => self.open_page_again(window),
            Command::CancelSignIn => self.cancel_sign_in(),
            Command::ContinueSignIn => self.continue_sign_in(),
            Command::MoveAccount { account, position } => {
                self.move_account(account, position).await;
            }
            Command::DescribeRemoval { account } => self.describe_removal(account).await,
            Command::RemoveAccount { account } => self.remove(account).await,
            Command::UndoRemoveAccount { account } => self.undo_remove(account).await,
            Command::FinishRemovingAccount { account } => {
                if self.find(account).is_some_and(|a| a.removal_pending)
                    && !self.restoring.contains(&account)
                {
                    self.commit(account);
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
            | Command::App(_)
            | Command::Search(_)
            | Command::Storage(_)
            | Command::Replies(_)
            | Command::Notify(_) => {}
        }
    }

    // ----- Sign-in -----

    /// Starts the sign-in `command` asks for; `retry` arms its repetition when Microsoft cannot be
    /// reached (the repetition itself is not repeated).
    async fn sign_in(&mut self, command: Command, retry: bool) {
        let retry = retry.then(|| command.clone());
        match command {
            Command::StartSignIn { target, window } => {
                self.start_sign_in(target, window, retry).await;
            }
            Command::SignInAgain { account, window } => {
                self.sign_in_again(account, window, retry).await;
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
        let mut request = SignInRequest::new(SignInRegistration::from(&account.registration))
            .with_login_hint(account.address.as_str());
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
        if let Flow::Held { plan, .. } = &self.flow {
            let claims = plan.claims();
            self.release(claims);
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

    fn cancel_sign_in(&mut self) {
        self.stop_flow();
        self.sign_in_state(SignInState::Idle);
    }

    fn continue_sign_in(&mut self) {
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
        self.flow = Flow::Finishing { generation };
        self.sign_in_state(SignInState::Finishing);
        self.save(generation, *plan, signed_in);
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
        self.flow = Flow::Finishing {
            generation: answered,
        };
        self.sign_in_state(SignInState::Finishing);
        match self.plan(purpose, &signed_in) {
            Ok(plan) => self.save(answered, plan, Box::new(signed_in)),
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

    /// Lets go of the hidden accounts of a plan.
    fn release(&mut self, claims: Claims) {
        if let Some(id) = claims.restoring {
            self.restoring.remove(&id);
        }
        if let Some(id) = claims.committing {
            self.committing.remove(&id);
        }
    }

    fn save(&mut self, generation: u64, plan: Plan, signed_in: Box<SignedIn>) {
        let records = self.records.clone();
        let shared = Arc::clone(&self.shared);
        let inputs = self.inputs.clone();
        let claims = plan.claims();
        self.claim(claims);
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
        let current = matches!(self.flow, Flow::Finishing { generation } if generation == saved);
        if current {
            self.flow = Flow::Idle;
        }
        self.release(claims);
        self.reload().await;
        let gone = SignInState::Failed(SignInFailure::AccountGone);
        let state = match outcome {
            Outcome::Added { account, signed_in } => {
                if self.find(account.id).is_none() {
                    // The list could not be read again; the database has the account.
                    self.accounts.push(account.clone());
                    self.sync_tokens();
                }
                self.install(account.id, *signed_in);
                self.publish();
                Some(
                    self.visible(account.id)
                        .map_or(gone, |account| SignInState::SignedIn {
                            account: self.summary(account),
                        }),
                )
            }
            Outcome::Renewed {
                id,
                signed_in,
                already_added,
            } => {
                self.install(id, *signed_in);
                self.publish();
                Some(self.visible(id).map_or(gone, |account| {
                    let account = self.summary(account);
                    if already_added {
                        SignInState::Failed(SignInFailure::AlreadyAdded { existing: account })
                    } else {
                        SignInState::SignedIn { account }
                    }
                }))
            }
            Outcome::AlreadyAdded { existing } => {
                self.publish();
                Some(self.visible(existing).map_or(gone, |account| {
                    SignInState::Failed(SignInFailure::AlreadyAdded {
                        existing: self.summary(account),
                    })
                }))
            }
            Outcome::Gone => {
                self.publish();
                Some(gone)
            }
            Outcome::Held { plan, signed_in } => {
                if current {
                    self.claim(plan.claims());
                    self.flow = Flow::Held {
                        generation: saved,
                        plan: Box::new(plan),
                        signed_in,
                    };
                    Some(SignInState::KeyringLocked)
                } else {
                    // Cancelled meanwhile: the sign-in is dropped.
                    None
                }
            }
            Outcome::NoKeyring => {
                self.publish();
                Some(SignInState::NoKeyring)
            }
            Outcome::Failed { problem, details } => {
                self.publish();
                Some(SignInState::Failed(SignInFailure::Local {
                    problem,
                    details,
                }))
            }
        };
        if current && let Some(state) = state {
            self.sign_in_state(state);
        }
    }

    /// Gives a visible account the token service of a fresh sign-in.
    fn install(&mut self, id: AccountId, signed_in: SignedIn) {
        if self.visible(id).is_none() {
            return;
        }
        let service = TokenService::signed_in(id, signed_in, Arc::clone(&self.shared));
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
                self.forget_sign_in_for(id);
            }
            Err(error) => self.problem(AccountAction::Remove, id, &error).await,
        }
    }

    /// A sign-in held for an account that was just removed (state 9 of "Sign in again") ends:
    /// the account is gone. One still waiting for the browser or being saved learns it when its
    /// answer comes, and one offline when it starts again.
    fn forget_sign_in_for(&mut self, id: AccountId) {
        if let Flow::Held { plan, .. } = &self.flow
            && matches!(**plan, Plan::Renew { id: held, .. } if held == id)
        {
            self.stop_flow();
            self.sign_in_state(SignInState::Failed(SignInFailure::AccountGone));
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
    fn commit(&mut self, id: AccountId) {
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
            let result = commit(&records, &shared, id).await;
            let _ = inputs.send(Input::Committed {
                account: summary,
                result,
            });
        });
    }

    async fn committed(&mut self, account: AccountSummary, result: Result<(), CommitError>) {
        self.committing.remove(&account.id);
        self.reload().await;
        if let Err(error) = result {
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
                if let Err(error) = commit(&records, &shared, account.id).await {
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
    Ok(NewAccount {
        identity: signed_in.account.id,
        address,
        display_name: DisplayName::new(signed_in.account.display_name.as_deref().unwrap_or("")),
        registration: signed_in.app_registration(),
    })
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
    shared: &Shared<V>,
    plan: Plan,
    signed_in: Box<SignedIn>,
) -> Outcome {
    let _writes = shared.writes.lock().await;
    match plan {
        Plan::Add { new, replace } => add(records, shared, new, replace, signed_in).await,
        Plan::Renew {
            id,
            restore,
            already_added,
        } => renew(records, shared, id, restore, already_added, signed_in).await,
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
    signed_in: Box<SignedIn>,
) -> Outcome {
    let mut replace = replace;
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
            if let Err(error) = shared.vault.delete(&old.identity).await {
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
    if let Err(error) = shared
        .vault
        .save(&signed_in.account, &signed_in.tokens.refresh)
        .await
    {
        // Nothing of the sign-in stays: the hidden row goes (or the next start removes it).
        if let Err(remove) = records.remove(row.id).await {
            tracing::warn!(error = %remove, "a half-added account is left for the next start");
        }
        return keyring_outcome(error, Plan::Add { new, replace: None }, signed_in);
    }
    match records.set_removal_pending(row.id, false).await {
        Ok(account) => Outcome::Added { account, signed_in },
        Err(error) => {
            if let Err(delete) = shared.vault.delete(&signed_in.account.id).await {
                tracing::warn!(error = %delete, "a half-added account is left for the next start");
            } else if let Err(remove) = records.remove(row.id).await {
                tracing::warn!(error = %remove, "a half-added account is left for the next start");
            }
            Outcome::storage(&error)
        }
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
    signed_in: Box<SignedIn>,
) -> Outcome {
    match records.account(id).await {
        Ok(Some(row)) if !row.removal_pending || restore => {}
        Ok(_) => return Outcome::Gone,
        Err(error) => return Outcome::storage(&error),
    }
    // The old token service goes first, under the lock: a refresh it still has running would
    // otherwise save its rotated token over this one (see the module's documentation). If the
    // save below fails, the manager gives the account a new service that reads the keyring.
    if let Some(tokens) = shared.tokens(id) {
        tokens.retire();
    }
    if let Err(error) = shared
        .vault
        .save(&signed_in.account, &signed_in.tokens.refresh)
        .await
    {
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
    if restore && let Err(error) = records.set_removal_pending(id, false).await {
        return Outcome::storage(&error);
    }
    Outcome::Renewed {
        id,
        signed_in,
        already_added,
    }
}

/// What a keyring failure while saving a sign-in leads to: state 9 (held), 10, or the keyring's
/// own failure.
fn keyring_outcome(error: CredentialStoreError, plan: Plan, signed_in: Box<SignedIn>) -> Outcome {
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
) -> Result<(), CommitError> {
    let _writes = shared.writes.lock().await;
    let account = match records.account(id).await.map_err(CommitError::Store)? {
        Some(account) if account.removal_pending => account,
        _ => return Ok(()),
    };
    shared
        .vault
        .delete(&account.identity)
        .await
        .map_err(CommitError::Keyring)?;
    match records.remove(id).await {
        Ok(_) | Err(StoreError::NotFound { .. }) => Ok(()),
        Err(error) => Err(CommitError::Store(error)),
    }
}

/// The lock every keyring write holds, with the database writes that go with it.
pub(crate) fn writes_lock() -> Arc<Mutex<()>> {
    Arc::new(Mutex::new(()))
}
