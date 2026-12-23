//! The engine: one task per account that asks the [agenda](crate::agenda) what to do, does it, and
//! tells its owner what changed.
//!
//! **Nothing committed is lost.** A page and the link to go on from are stored in one
//! transaction, so an engine that stops, at any point, leaves whole pages behind and the next one
//! goes on from there. Stopping does not wait for the network: the request in flight is dropped.
//!
//! **Bounded.** One page is in memory at a time. A round that does not end (a next link the server
//! sent before, or far more pages than the folder has messages) is given up and started over
//! later.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_graph::{AccessTokens, ErrorKind, GraphClient, GraphError, TokenProblem};
use my_mail_model::{
    AccountId, EmailAddress, FailureReason, FolderId, FolderRole, ListScope, ServerId, Timestamp,
};
use my_mail_store::{
    Answer, FolderResult, FolderWork, MessagesApplied, Store, StoreError, Touched, Work,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::agenda::{Agenda, Fault, Job, Now, Outcome, Turn};
use crate::changes::{self, CategorySent, FolderSent};
use crate::config::{Backoff, SyncConfig};
use crate::folders::{self, Roles, RoundRead};
use crate::page::{self, PageRead, Source, StepError, Trying};
use crate::status::{Connectivity, FolderChanges, MessageChanges, Notice, ProblemKind, SyncStatus};

/// The pages any folder's round may have, however few messages the folder has.
const MIN_ROUND_PAGES: usize = 1_000;

/// How many times in a row a round may fail because of single items the server does not give: the
/// last of these tries goes on without them.
const ITEM_TRIES: u32 = 3;

/// Where an engine's notices go, with the account they are about.
pub type Notices = mpsc::UnboundedSender<(AccountId, Notice)>;

/// What an engine works with.
#[derive(Debug)]
pub struct Parts<T> {
    /// The account it keeps in sync.
    pub account: AccountId,
    /// The account's mailbox.
    pub graph: GraphClient<T>,
    /// Where everything is kept.
    pub store: Store,
    /// Whether the computer is online.
    pub network: watch::Receiver<Connectivity>,
    /// Who is told.
    pub notices: Notices,
    /// The list the user has open, if any ([`Engine::open`]).
    pub opened: Option<ListScope>,
    /// How often it asks and how long it waits.
    pub config: SyncConfig,
}

/// A running sync engine. Dropping it stops it too, without waiting.
#[derive(Debug)]
pub struct Engine {
    inputs: mpsc::UnboundedSender<Input>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

#[derive(Debug)]
enum Input {
    Open(Option<ListScope>),
    Refresh,
    Changes,
    Wrote(&'static [FolderRole]),
}

impl Engine {
    /// Starts the engine of one account on the current Tokio runtime. An account must not have
    /// two engines at once: stop the old one first.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime.
    #[must_use]
    pub fn start<T: AccessTokens>(parts: Parts<T>) -> Self {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let task = tokio::spawn(async move {
            tokio::select! {
                biased;
                () = stopped.cancelled() => {}
                () = run(parts, receiver) => {}
            }
        });
        Self { inputs, stop, task }
    }

    /// The list the user has open (`None`: none). Its folders in this account are read before
    /// the others, checked at once and then often. A list of another account's folder has none
    /// here.
    pub fn open(&self, scope: Option<ListScope>) {
        self.tell(Input::Open(scope));
    }

    /// Checks everything now ("Sync now"), whatever failed before. A pause Microsoft asked for
    /// still holds.
    pub fn refresh(&self) {
        self.tell(Input::Refresh);
    }

    /// The user changed something: it is in the store's queue, and to be sent.
    pub fn changed(&self) {
        self.tell(Input::Changes);
    }

    /// Something was written to the folders with these roles, and not by this engine: a draft was
    /// saved, a message sent. They are looked at now, and again a little later, because the server's
    /// list of changes can lag behind. Many writes in a row do not make as many requests.
    pub fn wrote(&self, roles: &'static [FolderRole]) {
        self.tell(Input::Wrote(roles));
    }

    fn tell(&self, input: Input) {
        // The engine ends by itself only when the store is closed or the account is gone; then
        // there is nothing to do any more.
        let _ = self.inputs.send(input);
    }

    /// Stops the engine and waits until it no longer touches the store. The wait is short: a
    /// request in flight is dropped.
    pub async fn stop(mut self) {
        self.stop.cancel();
        if let Err(error) = (&mut self.task).await
            && error.is_panic()
        {
            tracing::error!("a sync engine had failed");
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn run<T: AccessTokens>(parts: Parts<T>, inputs: mpsc::UnboundedReceiver<Input>) {
    let Parts {
        account,
        graph,
        store,
        mut network,
        notices,
        opened,
        config,
    } = parts;
    let mut worker = Worker {
        account,
        graph,
        store,
        notices: notices.clone(),
        roles: Roles::default(),
        listed: HashSet::new(),
        rounds: HashMap::new(),
        item_failures: HashMap::new(),
        message_backoff: config.message_backoff,
        hasher: RandomState::new(),
        storing: Arc::default(),
        asks: Arc::default(),
    };
    let synced_at = match worker.store.folder_sync_state(account).await {
        Ok(state) => state.synced_at,
        // The first job meets the same error and reports it.
        Err(_) => None,
    };
    let mut agenda = Agenda::new(config, synced_at);
    if synced_at.is_some() {
        match worker.restore().await {
            Ok(folders) => agenda.restore(folders),
            Err(error) => tracing::warn!(%error, "the stored folders could not be read"),
        }
    }
    agenda.open(opened, Now::read());
    let connectivity = *network.borrow_and_update();
    agenda.network(connectivity, Now::read());
    Desk {
        account,
        agenda,
        inputs,
        network,
        notices,
        told: None,
    }
    .run(worker)
    .await;
}

/// The engine's side towards its owner: the agenda, what comes in and what goes out.
struct Desk {
    account: AccountId,
    agenda: Agenda,
    inputs: mpsc::UnboundedReceiver<Input>,
    network: watch::Receiver<Connectivity>,
    notices: Notices,
    /// The status told last.
    told: Option<SyncStatus>,
}

/// What a wait ended with.
enum Heard {
    Input(Input),
    Network(Connectivity),
    Time,
    /// Nobody can say anything any more.
    Nobody,
}

impl Desk {
    async fn run<T: AccessTokens>(mut self, mut worker: Worker<T>) {
        loop {
            let turn = self.agenda.next(Now::read());
            self.tell_status();
            let go_on = match turn {
                Turn::Do(job) => self.work(&mut worker, job).await,
                Turn::Wait(until) => self.wait(until).await,
            };
            if !go_on {
                return;
            }
        }
    }

    /// Does one job, listening meanwhile. `false` when the engine is over.
    async fn work<T: AccessTokens>(&mut self, worker: &mut Worker<T>, job: Job) -> bool {
        self.agenda.started(job.clone(), Now::read());
        self.tell_status();
        let storing = Arc::clone(&worker.storing);
        let asks = Arc::clone(&worker.asks);
        let mut doing = std::pin::pin!(worker.perform(&job));
        let outcome = loop {
            tokio::select! {
                biased;
                outcome = &mut doing => break outcome,
                heard = self.listen(None) => match heard {
                    Heard::Network(Connectivity::Online) if !storing.load(Ordering::SeqCst) => {
                        // The connection the request went out on may be dead: ask again on the
                        // new one instead of waiting for its timeout. Nothing was stored yet.
                        self.take(&Heard::Network(Connectivity::Online));
                        self.agenda.abandoned();
                        return true;
                    }
                    Heard::Nobody => return false,
                    heard => {
                        self.take(&heard);
                        self.tell_status();
                    }
                },
            }
        };
        let Some(outcome) = outcome else {
            return false;
        };
        self.agenda.finished(&job, outcome, Now::read());
        if asks.swap(false, Ordering::SeqCst) {
            self.agenda.asks();
        }
        true
    }

    /// Waits for something to happen, or for `until`. `false` when the engine is over.
    async fn wait(&mut self, until: Option<Instant>) -> bool {
        match self.listen(until).await {
            Heard::Nobody => false,
            heard => {
                self.take(&heard);
                true
            }
        }
    }

    /// The next thing that happens, at `until` or when the status changes by itself at the
    /// latest.
    async fn listen(&mut self, until: Option<Instant>) -> Heard {
        let slow = self.agenda.slow_at(Instant::now());
        let wake = match (until, slow) {
            (Some(until), Some(slow)) => Some(until.min(slow)),
            (until, slow) => until.or(slow),
        };
        tokio::select! {
            Some(input) = self.inputs.recv() => Heard::Input(input),
            Ok(()) = self.network.changed() => Heard::Network(*self.network.borrow_and_update()),
            () = sleep_until(wake), if wake.is_some() => Heard::Time,
            else => Heard::Nobody,
        }
    }

    fn take(&mut self, heard: &Heard) {
        match heard {
            Heard::Input(Input::Open(scope)) => self.agenda.open(*scope, Now::read()),
            Heard::Input(Input::Refresh) => self.agenda.refresh(),
            Heard::Input(Input::Changes) => self.agenda.changed(),
            Heard::Input(Input::Wrote(roles)) => self.agenda.wrote(roles, Now::read()),
            Heard::Network(network) => self.agenda.network(*network, Now::read()),
            Heard::Time | Heard::Nobody => {}
        }
    }

    /// Tells the status when it is not what was told last.
    fn tell_status(&mut self) {
        let status = self.agenda.status(Now::read());
        if self.told.as_ref() != Some(&status) {
            self.told = Some(status.clone());
            // An owner that stopped listening is about to stop the engine.
            let _ = self.notices.send((self.account, Notice::Status(status)));
        }
    }
}

async fn sleep_until(wake: Option<Instant>) {
    match wake {
        Some(wake) => tokio::time::sleep_until(wake).await,
        None => std::future::pending().await,
    }
}

/// A round being read, to notice one that does not end.
struct Round {
    pages: usize,
    most: usize,
    /// The hashes of the links followed. Two different links of one round share a hash with a
    /// chance below 1 in 10^11 even in a round of ten thousand pages, and then the folder is only
    /// read again.
    links: HashSet<u64>,
}

/// The engine's side towards the server and the store: does the jobs.
struct Worker<T> {
    account: AccountId,
    graph: GraphClient<T>,
    store: Store,
    notices: Notices,
    roles: Roles,
    /// The folders the agenda has.
    listed: HashSet<FolderId>,
    rounds: HashMap<FolderId, Round>,
    /// How often in a row the round of a folder (`None`: the folder list) failed because of a
    /// single item the server did not give.
    item_failures: HashMap<Option<FolderId>, u32>,
    message_backoff: Backoff,
    hasher: RandomState,
    /// Whether a page is being written: from then on the job is not given up, so that what is
    /// stored is also told.
    storing: Arc<AtomicBool>,
    /// Whether the last job left something to ask the server for.
    asks: Arc<AtomicBool>,
}

impl<T: AccessTokens> Worker<T> {
    fn tell(&self, notice: Notice) {
        let _ = self.notices.send((self.account, notice));
    }

    /// What an earlier run left: the folders and their roles.
    async fn restore(&mut self) -> Result<Vec<crate::agenda::Listed>, StepError> {
        self.roles = Roles::stored(&self.store.folders(self.account).await?);
        let folders = folders::list(&self.store, self.account, |_| false).await?;
        self.listed = folders.iter().map(|folder| folder.id).collect();
        Ok(folders)
    }

    /// Does `job`. `None` when the engine is over: the store is closed or the account is gone.
    async fn perform(&mut self, job: &Job) -> Option<Outcome> {
        self.storing.store(false, Ordering::SeqCst);
        let result = match job {
            Job::Folders => self.folders().await,
            Job::Messages { folder, server } => self.messages(*folder, server).await,
            Job::Addresses => self.addresses().await,
            Job::Categories => self.categories().await,
            Job::Changes => self.changes().await,
        };
        match result {
            Ok(outcome) => Some(outcome),
            Err(error) => self.failure(job, &error),
        }
    }

    async fn folders(&mut self) -> Result<Outcome, StepError> {
        let leave_out = self.is_last_try(None);
        let round = folders::read(
            &self.graph,
            &self.store,
            self.account,
            &mut self.roles,
            &self.storing,
            leave_out,
        )
        .await;
        let round = self.counted(None, round)?;
        let RoundRead::Stored(applied) = round else {
            return Ok(Outcome::Restarted);
        };
        let changes = FolderChanges {
            added: applied.added,
            changed: applied.changed,
            removed: applied.removed,
        };
        for folder in &changes.removed {
            self.rounds.remove(folder);
            self.item_failures.remove(&Some(*folder));
        }
        if applied.completed_full_pass || changes != FolderChanges::default() {
            self.tell(Notice::Folders(changes));
        }
        let folders = folders::list(&self.store, self.account, |folder| {
            self.listed.contains(&folder)
        })
        .await?;
        self.listed = folders.iter().map(|folder| folder.id).collect();
        Ok(Outcome::Folders(folders))
    }

    /// Whether the round of `folder` (`None`: the folder list) failed so often because of single
    /// items the server does not give that it goes on without them this time.
    fn is_last_try(&self, folder: Option<FolderId>) -> bool {
        self.item_failures.get(&folder).copied().unwrap_or(0) + 1 >= ITEM_TRIES
    }

    /// Counts a round's failures because of single items.
    fn counted<R>(
        &mut self,
        folder: Option<FolderId>,
        read: Result<R, StepError>,
    ) -> Result<R, StepError> {
        match &read {
            Ok(_) => {
                self.item_failures.remove(&folder);
            }
            Err(StepError::Item(_)) => *self.item_failures.entry(folder).or_default() += 1,
            Err(_) => {}
        }
        read
    }

    async fn messages(
        &mut self,
        folder: FolderId,
        server: &my_mail_graph::FolderId,
    ) -> Result<Outcome, StepError> {
        let source = Source {
            folder,
            server: server.clone(),
        };
        let trying = Trying {
            leave_out: self.is_last_try(Some(folder)),
            backoff: self.message_backoff,
        };
        let read = page::read(&self.graph, &self.store, &source, &self.storing, trying).await;
        let read = self.counted(Some(folder), read)?;
        let PageRead::Stored { applied, next } = read else {
            self.rounds.remove(&folder);
            return Ok(Outcome::Restarted);
        };
        let added = applied.added.len();
        self.asks.fetch_or(applied.asks, Ordering::SeqCst);
        self.tell_messages(folder, applied);
        let Some(next) = next else {
            self.rounds.remove(&folder);
            return Ok(Outcome::Page { added, more: false });
        };
        if self.goes_on(folder, &next).await? {
            return Ok(Outcome::Page { added, more: true });
        }
        self.rounds.remove(&folder);
        page::restart(&self.store, folder).await?;
        Err(GraphError::EndlessRound.into())
    }

    fn tell_messages(&self, folder: FolderId, applied: MessagesApplied) {
        if applied.skipped > 0 {
            tracing::debug!(
                skipped = applied.skipped,
                "updates of messages gone meanwhile were left out"
            );
        }
        let changes = MessageChanges {
            folder,
            added: applied.added,
            changed: applied.changed,
            removed: applied.removed,
            moved_from: applied.moved_from,
            in_full_pass: applied.in_full_pass,
            completed: applied.completed_full_pass,
        };
        if changes.completed
            || !(changes.added.is_empty()
                && changes.changed.is_empty()
                && changes.removed.is_empty())
        {
            self.tell(Notice::Messages(changes));
        }
    }

    /// Whether the round that sent `next` may go on: the link is new and the round is not longer
    /// than the folder explains.
    async fn goes_on(&mut self, folder: FolderId, next: &str) -> Result<bool, StepError> {
        let hash = self.hasher.hash_one(next);
        if !self.rounds.contains_key(&folder) {
            let messages = self
                .store
                .folder(folder)
                .await?
                .map_or(0, |folder| folder.total);
            self.rounds.insert(
                folder,
                Round {
                    pages: 0,
                    // Even one message on each page.
                    most: MIN_ROUND_PAGES
                        .saturating_add(usize::try_from(messages).unwrap_or(usize::MAX)),
                    links: HashSet::new(),
                },
            );
        }
        let Some(round) = self.rounds.get_mut(&folder) else {
            return Ok(true);
        };
        round.pages += 1;
        Ok(round.pages <= round.most && round.links.insert(hash))
    }

    async fn addresses(&mut self) -> Result<Outcome, StepError> {
        let addresses: Vec<EmailAddress> = self
            .graph
            .mailbox_addresses()
            .await?
            .iter()
            .filter_map(|address| address.parse().ok())
            .collect();
        let known = self
            .store
            .set_account_addresses(self.account, addresses)
            .await?;
        tracing::debug!(known, "the account's addresses are stored");
        self.tell(Notice::Addresses);
        Ok(Outcome::Addresses)
    }

    async fn categories(&mut self) -> Result<Outcome, StepError> {
        let list = changes::categories(&self.graph).await?;
        self.storing.store(true, Ordering::SeqCst);
        if self.store.set_categories(self.account, list).await? {
            self.tell(Notice::Categories);
        }
        Ok(Outcome::Categories)
    }

    /// Sends one piece of what the user changed. When this ends before its report (no answer, the
    /// network changed, my-mail stopped) the store asks before it sends that again.
    async fn changes(&mut self) -> Result<Outcome, StepError> {
        let account = self.account;
        let Some(work) = self.store.next_work(account, Timestamp::now()).await? else {
            let next = self.store.next_retry(account).await?;
            return Ok(Outcome::NothingToSend(next));
        };
        let mut folders = false;
        let (touched, stopped) = match work {
            Work::Ask(ids) => (self.ask(ids).await?, None),
            Work::Messages(work) => {
                let sent = changes::send_messages(&self.graph, work).await?;
                self.storing.store(true, Ordering::SeqCst);
                folders = sent.folder_gone;
                let now = Timestamp::now();
                let mut touched = self.store.messages_sent(sent.report, now).await?;
                for id in sent.gone {
                    let gone = self.store.learn(account, id, Answer::Gone, now).await?;
                    merge(&mut touched, gone);
                }
                (touched, sent.stopped)
            }
            Work::Deletions(work) => {
                let deleted = changes::delete(&self.graph, work).await;
                self.storing.store(true, Ordering::SeqCst);
                let mut touched = Touched::default();
                for (id, result) in deleted.results {
                    let now = Timestamp::now();
                    let one = self.store.message_deleted(account, id, result, now).await?;
                    merge(&mut touched, one);
                }
                (touched, deleted.stopped)
            }
            Work::Folder(work) => (self.folder_change(work).await?, None),
            Work::Category(work) => {
                let sent = changes::send_category(&self.graph, &work).await?;
                self.storing.store(true, Ordering::SeqCst);
                let now = Timestamp::now();
                match sent {
                    CategorySent::Result(result) => {
                        self.store
                            .category_sent(account, work.name, result, now)
                            .await?;
                    }
                    CategorySent::List(list, refused) => {
                        let named = list.iter().any(|one| one.name.key() == work.name.key());
                        self.store.set_categories(account, list).await?;
                        if let Some(refused) = refused.filter(|_| !named) {
                            self.store
                                .category_sent(account, work.name, refused, now)
                                .await?;
                        }
                    }
                }
                self.tell(Notice::Categories);
                (Touched::default(), None)
            }
            Work::Sender(work) => {
                let result = changes::send_sender(&self.graph, &work).await?;
                self.storing.store(true, Ordering::SeqCst);
                self.store
                    .sender_sent(account, work, result, Timestamp::now())
                    .await?;
                (Touched::default(), None)
            }
        };
        self.tell(Notice::Sent(touched));
        match stopped {
            Some(error) => Err(error),
            None => Ok(Outcome::Sent { folders }),
        }
    }

    async fn ask(&mut self, ids: Vec<ServerId>) -> Result<Touched, StepError> {
        let answers = changes::ask(&self.graph, ids).await?;
        self.storing.store(true, Ordering::SeqCst);
        let mut touched = Touched::default();
        for (id, answer) in answers {
            let now = Timestamp::now();
            match answer {
                Some(answer) => {
                    let one = self.store.learn(self.account, id, answer, now).await?;
                    merge(&mut touched, one);
                }
                None => self.store.ask_later(self.account, id, now).await?,
            }
        }
        Ok(touched)
    }

    async fn folder_change(&mut self, work: FolderWork) -> Result<Touched, StepError> {
        let roles = &self.roles;
        let sent = changes::send_folder(&self.graph, &work, |id| roles.of(id)).await?;
        let result = match sent {
            FolderSent::Result(result) => result,
            FolderSent::Taken(details) => {
                // Made by a request whose answer was lost, or on another device: the folder list
                // has it, and the store takes the two for one.
                if matches!(self.folders().await?, Outcome::Restarted) {
                    self.folders().await?;
                }
                match self.store.folder(work.folder).await? {
                    Some(folder) if folder.server_id.is_provisional() => {
                        FolderResult::Refused(FailureReason::NameTaken, details)
                    }
                    _ => return Ok(Touched::default()),
                }
            }
        };
        self.storing.store(true, Ordering::SeqCst);
        Ok(self
            .store
            .folder_sent(work.folder, result, Timestamp::now())
            .await?)
    }

    /// Sorts a failure by what to do about it, and tells what only the owner can act on.
    fn failure(&self, job: &Job, error: &StepError) -> Option<Outcome> {
        let fault = fault(job, error)?;
        // Kinds and codes only: the errors' texts name no one, and Microsoft's own message is not
        // in them.
        tracing::debug!(%error, job = job.name(), "a step of the sync failed");
        if fault == Fault::SignInAgain {
            let claims = match error {
                StepError::Graph(error) => error.claims().map(str::to_owned),
                _ => None,
            };
            self.tell(Notice::SignInAgain { claims });
        }
        if matches!(fault, Fault::Job { .. }) {
            match job {
                // The account's own address is enough until the next turn, and so is the list of
                // categories the store has.
                Job::Addresses => return Some(Outcome::Addresses),
                Job::Categories => return Some(Outcome::Categories),
                _ => {}
            }
        }
        Some(Outcome::Failed(fault))
    }
}

fn merge(all: &mut Touched, one: Touched) {
    all.messages.extend(one.messages);
    all.messages.retain(|id| !one.removed.contains(id));
    all.removed.extend(one.removed);
    all.accounts.extend(one.accounts);
}

/// What to do about `error` in `job`; `None` when the engine is over.
fn fault(job: &Job, error: &StepError) -> Option<Fault> {
    let details = error.to_string();
    let of_job = |kind| Fault::Job {
        kind,
        details: details.clone(),
    };
    let of_account = |kind| Fault::Account {
        kind,
        details: details.clone(),
        retries: true,
    };
    let is_messages = matches!(job, Job::Messages { .. });
    Some(match error {
        StepError::NoStart | StepError::UnusableLink => of_job(ProblemKind::Unexpected),
        StepError::Store(error) => match error {
            StoreError::Closed | StoreError::NotFound { .. } => return None,
            StoreError::FolderNotFound { .. } => Fault::FolderGone,
            StoreError::InvalidRow { .. } if is_messages => of_job(ProblemKind::Storage),
            _ => of_account(ProblemKind::Storage),
        },
        StepError::Graph(error) | StepError::Item(error) => match error.underlying().kind() {
            ErrorKind::SignInAgain => Fault::SignInAgain,
            ErrorKind::Offline => Fault::Offline,
            ErrorKind::Throttled => Fault::Busy {
                wait: error.retry_after(),
            },
            ErrorKind::ServiceUnavailable => match error.retry_after() {
                Some(wait) => Fault::Busy { wait: Some(wait) },
                None => Fault::Failing { details },
            },
            ErrorKind::NotFound if is_messages => Fault::FolderGone,
            ErrorKind::AccessDenied if *job == Job::Folders => {
                of_account(ProblemKind::AccessDenied)
            }
            ErrorKind::AccessDenied => of_job(ProblemKind::AccessDenied),
            ErrorKind::QuotaExceeded => of_account(ProblemKind::QuotaExceeded),
            ErrorKind::MailboxUnavailable => of_account(ProblemKind::MailboxUnavailable),
            _ => match error.underlying() {
                GraphError::Token(token) if token.problem() == TokenProblem::KeyringLocked => {
                    Fault::Account {
                        kind: ProblemKind::KeyringLocked,
                        details,
                        retries: false,
                    }
                }
                GraphError::Token(_) => of_account(ProblemKind::Token),
                GraphError::EndlessRound if is_messages => Fault::Endless { details },
                _ => of_job(ProblemKind::Unexpected),
            },
        },
    })
}
