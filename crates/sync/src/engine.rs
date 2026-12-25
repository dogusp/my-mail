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

use my_mail_graph::AccessTokens;
use my_mail_model::{
    AccountId, FailureReason, FolderId, FolderRole, ListScope, ServerId, Timestamp,
};
use my_mail_provider::{CategorySent, Client, ErrorKind, FolderSent, Heard as News, Roles, Told};
use my_mail_store::{
    Answer, FolderResult, FolderWork, MessagesReport, Stopped, Store, StoreError, Touched, Work,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::agenda::{Agenda, Fault, Job, Now, Outcome, Turn};
use crate::config::{Backoff, SyncConfig};
use crate::folders::{self, RoundRead};
use crate::listen::listen;
use crate::mailbox;
use crate::page::{self, PageRead, Source, StepError, Trying};
use crate::status::{Connectivity, FolderChanges, MessageChanges, Notice, ProblemKind, SyncStatus};

/// The pages any round may have, however few messages the folder or the mailbox has.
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
    pub mailbox: Client<T>,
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
    Filled(Vec<ServerId>),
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

    /// Old mail was brought into these folders, past this engine, and some of them may be new: they and the list of folders are looked
    /// at now. A wait after a failure still holds.
    pub fn filled(&self, folders: Vec<ServerId>) {
        self.tell(Input::Filled(folders));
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
        mailbox,
        store,
        mut network,
        notices,
        opened,
        config,
    } = parts;
    let (looked, looks) = watch::channel(None);
    let (telling, told) = mpsc::unbounded_channel();
    let mut worker = Worker {
        account,
        mailbox,
        store,
        notices: notices.clone(),
        roles: Roles::default(),
        listed: HashSet::new(),
        rounds: HashMap::new(),
        item_failures: HashMap::new(),
        begun: HashSet::new(),
        matching: HashMap::new(),
        looked,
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
    let scope = worker.mailbox.capabilities().sync_scope;
    let mut agenda = Agenda::new(config, scope, synced_at);
    if synced_at.is_some() {
        match worker.restore().await {
            Ok(folders) => agenda.restore(&folders),
            Err(error) => tracing::warn!(%error, "the stored folders could not be read"),
        }
    }
    agenda.open(opened, Now::read());
    let connectivity = *network.borrow_and_update();
    agenda.network(connectivity, Now::read());
    let mailbox = worker.mailbox.clone();
    let listening = listen(
        &mailbox,
        looks,
        network.clone(),
        telling,
        config.writes_every,
    );
    let desk = Desk {
        account,
        mailbox: mailbox.clone(),
        agenda,
        inputs,
        server: told,
        network,
        notices,
        told: None,
    };
    tokio::select! {
        () = desk.run(worker) => {}
        // The engine goes on without.
        () = async { listening.await; std::future::pending().await } => {}
    }
}

/// The engine's side towards its owner: the agenda, what comes in and what goes out.
struct Desk<T> {
    account: AccountId,
    mailbox: Client<T>,
    agenda: Agenda,
    inputs: mpsc::UnboundedReceiver<Input>,
    /// What the server says by itself.
    server: mpsc::UnboundedReceiver<News>,
    network: watch::Receiver<Connectivity>,
    notices: Notices,
    /// The status told last.
    told: Option<SyncStatus>,
}

/// What a wait ended with.
enum Heard {
    Input(Input),
    Network(Connectivity),
    Server(News),
    Time,
    /// Nobody can say anything any more.
    Nobody,
}

impl<T: AccessTokens> Desk<T> {
    async fn run(mut self, mut worker: Worker<T>) {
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
    async fn work(&mut self, worker: &mut Worker<T>, job: Job) -> bool {
        self.agenda.started(job.clone(), Now::read());
        self.tell_status();
        let storing = Arc::clone(&worker.storing);
        let asks = Arc::clone(&worker.asks);
        let outcome = {
            let mut doing = std::pin::pin!(worker.perform(&job));
            loop {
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
            }
        };
        let Some(outcome) = outcome else {
            return false;
        };
        // What a mailbox is read by can turn out with its folders: at Gmail over IMAP the user can hide some of those that are needed.
        self.agenda
            .read_by(worker.mailbox.capabilities().sync_scope);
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
            Some(told) = self.server.recv() => Heard::Server(told),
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
            Heard::Input(Input::Filled(folders)) => {
                self.agenda.heard(folders, true, Now::read());
            }
            Heard::Network(network) => {
                self.mailbox.network_changed();
                self.agenda.network(*network, Now::read());
            }
            Heard::Server(told) => self.agenda.heard(&told.folders, told.list, Now::read()),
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

/// What a round is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    /// The folder list.
    Folders,
    /// One folder's messages.
    Folder(FolderId),
    /// The messages of the whole mailbox.
    Mailbox,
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
    mailbox: Client<T>,
    store: Store,
    notices: Notices,
    roles: Roles,
    /// The folders the agenda has.
    listed: HashSet<FolderId>,
    rounds: HashMap<Of, Round>,
    /// How often in a row a round failed because of a single item the server did not give.
    item_failures: HashMap<Of, u32>,
    /// The folders whose messages were looked for under new ids since the engine started, or did not have to be.
    begun: HashSet<FolderId>,
    /// The folders whose messages are being looked for, with where the next part begins.
    matching: HashMap<FolderId, Option<u32>>,
    /// The Inbox, told after each look at it.
    looked: watch::Sender<Option<ServerId>>,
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
        self.learn_folders().await?;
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
            Job::Mailbox => self.whole_mailbox().await,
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
        let leave_out = self.is_last_try(Of::Folders);
        let round = folders::read(
            &self.mailbox,
            &self.store,
            self.account,
            &mut self.roles,
            &self.storing,
            leave_out,
        )
        .await;
        let round = self.counted(Of::Folders, round)?;
        self.learn_folders().await?;
        let RoundRead::Stored(applied) = round else {
            return Ok(Outcome::Restarted);
        };
        let changes = FolderChanges {
            added: applied.added,
            changed: applied.changed,
            removed: applied.removed,
        };
        for folder in &changes.removed {
            self.rounds.remove(&Of::Folder(*folder));
            self.item_failures.remove(&Of::Folder(*folder));
            self.matching.remove(folder);
        }
        if applied.completed_full_pass || changes != FolderChanges::default() {
            self.tell(Notice::Folders(changes));
        }
        let folders = folders::list(&self.store, self.account, |folder| {
            self.listed.contains(&folder)
        })
        .await?;
        self.listed = folders.iter().map(|folder| folder.id).collect();
        if applied.again {
            // Which folders went with one that is gone, only a round that begins now can say.
            return Box::pin(self.folders()).await;
        }
        Ok(Outcome::Folders(folders))
    }

    /// Whether the round failed so often because of single items the server does not give that it goes on without them this
    /// time.
    fn is_last_try(&self, of: Of) -> bool {
        self.item_failures.get(&of).copied().unwrap_or(0) + 1 >= ITEM_TRIES
    }

    /// Counts a round's failures because of single items.
    fn counted<R>(&mut self, of: Of, read: Result<R, StepError>) -> Result<R, StepError> {
        match &read {
            Ok(_) => {
                self.item_failures.remove(&of);
            }
            Err(StepError::Item(_)) => *self.item_failures.entry(of).or_default() += 1,
            Err(_) => {}
        }
        read
    }

    async fn messages(
        &mut self,
        folder: FolderId,
        server: &ServerId,
    ) -> Result<Outcome, StepError> {
        let source = Source {
            folder,
            server: server.clone(),
        };
        if self.match_renumbered(folder, server).await? {
            return Ok(Outcome::Page {
                added: 0,
                more: true,
            });
        }
        let of = Of::Folder(folder);
        let trying = self.trying(of);
        let read = page::read(&self.mailbox, &self.store, &source, &self.storing, trying).await;
        let PageRead::Stored { applied, next } = self.counted(of, read)? else {
            self.rounds.remove(&of);
            if self.mailbox.numbers_folders_anew() {
                self.matching.insert(folder, None);
            }
            return Ok(Outcome::Restarted);
        };
        self.asks.fetch_or(applied.asks, Ordering::SeqCst);
        note_skipped(applied.skipped);
        let added = applied.added.len();
        self.tell_messages(MessageChanges {
            folders: vec![folder],
            added: applied.added,
            changed: applied.changed,
            removed: applied.removed,
            moved_from: applied.moved_from,
            in_full_pass: applied.in_full_pass,
            completed: applied.completed_full_pass,
        });
        let done = self.page_done(of, added, next).await?;
        if matches!(done, Outcome::Page { more: false, .. })
            && self.roles.of(server) == FolderRole::Inbox
        {
            self.looked.send_replace(Some(server.clone()));
        }
        Ok(done)
    }

    /// Where a server gives all messages of a folder other ids at once, those stored are found again before the folder is read
    /// from the start: what the user did to them, and what they wait for, stays with them. Does one part; `false` when there is
    /// nothing (more) to look for.
    ///
    /// An earlier run may have been stopped before it was through, so a folder that has no cursor is looked at too, when messages of it are here or wait to be
    /// deleted for good.
    async fn match_renumbered(
        &mut self,
        folder: FolderId,
        server: &ServerId,
    ) -> Result<bool, StepError> {
        if !self.mailbox.numbers_folders_anew() {
            return Ok(false);
        }
        if !self.begun.contains(&folder) {
            let is_new = self
                .store
                .message_sync_state(folder)
                .await?
                .cursor
                .is_none();
            if is_new && self.store.has_ids_of(folder).await? {
                self.matching.entry(folder).or_insert(None);
            }
            self.begun.insert(folder);
        }
        let Some(before) = self.matching.get(&folder).copied() else {
            return Ok(false);
        };
        let part = self.mailbox.renumbered(server, before).await?;
        self.storing.store(true, Ordering::SeqCst);
        if !part.found.is_empty() {
            let touched = self
                .store
                .match_renumbered(folder, part.numbering.clone(), part.found)
                .await?;
            if !touched.is_empty() {
                self.tell(Notice::Sent(touched));
            }
        }
        // Each part is of lower numbers than the one before, or it would never end.
        let next = part
            .next
            .filter(|next| before.is_none_or(|before| *next < before));
        if next.is_some() {
            self.matching.insert(folder, next);
        } else {
            // A folder that holds no messages has no numbers.
            if !part.numbering.is_empty() {
                let touched = self
                    .store
                    .numbered_anew(folder, part.every, part.numbering)
                    .await?;
                if !touched.is_empty() {
                    self.tell(Notice::Sent(touched));
                }
            }
            self.matching.remove(&folder);
        }
        Ok(true)
    }

    /// Reads a page of a mailbox that has one cursor for all of it.
    async fn whole_mailbox(&mut self) -> Result<Outcome, StepError> {
        let trying = self.trying(Of::Mailbox);
        let read = mailbox::read(
            &self.mailbox,
            &self.store,
            self.account,
            &self.storing,
            trying,
        )
        .await;
        let PageRead::Stored { applied, next } = self.counted(Of::Mailbox, read)? else {
            self.rounds.remove(&Of::Mailbox);
            return Ok(Outcome::Restarted);
        };
        self.asks.fetch_or(applied.asks, Ordering::SeqCst);
        note_skipped(applied.skipped);
        let added = applied.added.len();
        self.tell_messages(MessageChanges {
            folders: applied.folders,
            added: applied.added,
            changed: applied.changed,
            removed: applied.removed,
            moved_from: Vec::new(),
            in_full_pass: applied.in_full_pass,
            completed: applied.completed_full_pass,
        });
        let done = self.page_done(Of::Mailbox, added, next).await?;
        if matches!(done, Outcome::Page { more: false, .. }) {
            // Whoever listens there hears of the whole mailbox.
            let inbox = self.roles.folder(FolderRole::Inbox).cloned();
            self.looked.send_replace(inbox);
        }
        Ok(done)
    }

    fn trying(&self, of: Of) -> Trying {
        Trying {
            leave_out: self.is_last_try(of),
            backoff: self.message_backoff,
        }
    }

    fn tell_messages(&self, changes: MessageChanges) {
        if changes.completed
            || !(changes.added.is_empty()
                && changes.changed.is_empty()
                && changes.removed.is_empty())
        {
            self.tell(Notice::Messages(changes));
        }
    }

    /// A page is stored, and the round goes on with `next`. One that does not end starts over.
    async fn page_done(
        &mut self,
        of: Of,
        added: usize,
        next: Option<String>,
    ) -> Result<Outcome, StepError> {
        let Some(next) = next else {
            self.rounds.remove(&of);
            return Ok(Outcome::Page { added, more: false });
        };
        if self.goes_on(of, &next).await? {
            return Ok(Outcome::Page { added, more: true });
        }
        self.rounds.remove(&of);
        match of {
            Of::Folder(folder) => self.store.restart_message_sync(folder).await?,
            Of::Mailbox => self.store.restart_mailbox_sync(self.account).await?,
            Of::Folders => self.store.restart_folder_sync(self.account).await?,
        }
        Err(StepError::Endless(self.mailbox.server_name()))
    }

    /// Whether the round that sent `next` may go on: the link is new and the round is not longer
    /// than what it is of explains.
    async fn goes_on(&mut self, of: Of, next: &str) -> Result<bool, StepError> {
        let hash = self.hasher.hash_one(next);
        if !self.rounds.contains_key(&of) {
            let folders = match of {
                Of::Folder(folder) => self.store.folder(folder).await?.into_iter().collect(),
                Of::Mailbox | Of::Folders => self.store.folders(self.account).await?,
            };
            // Even one message on each page.
            let most = folders
                .iter()
                .map(|folder| usize::try_from(folder.total).unwrap_or(usize::MAX))
                .fold(MIN_ROUND_PAGES, usize::saturating_add);
            self.rounds.insert(
                of,
                Round {
                    pages: 0,
                    most,
                    links: HashSet::new(),
                },
            );
        }
        let Some(round) = self.rounds.get_mut(&of) else {
            return Ok(true);
        };
        round.pages += 1;
        Ok(round.pages <= round.most && round.links.insert(hash))
    }

    async fn addresses(&mut self) -> Result<Outcome, StepError> {
        let addresses = self.mailbox.addresses().await?;
        let known = self
            .store
            .set_account_addresses(self.account, addresses)
            .await?;
        tracing::debug!(known, "the account's addresses are stored");
        self.tell(Notice::Addresses);
        Ok(Outcome::Addresses)
    }

    async fn categories(&mut self) -> Result<Outcome, StepError> {
        let list = self.mailbox.categories().await?;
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
        let now = Timestamp::now();
        let Some(work) = self.store.next_work(account, now).await? else {
            let next = self.store.next_retry(account, now).await?;
            return Ok(Outcome::NothingToSend(next));
        };
        let mut folders = false;
        let is_check = matches!(work, Work::Check(_));
        let (touched, ended): (Touched, Option<StepError>) = match work {
            Work::Ask(ids) | Work::Check(ids) => (self.ask(ids, is_check).await?, None),
            Work::Messages(work) => {
                let sent = self.mailbox.act(work).await?;
                self.storing.store(true, Ordering::SeqCst);
                folders = sent.folder_gone;
                let now = Timestamp::now();
                let ended = sent.stopped.map(StepError::from);
                let report = MessagesReport {
                    outcomes: sent.report,
                    stopped: ended.as_ref().and_then(|error| stopped(error, now)),
                };
                let mut touched = self.store.messages_sent(report, now).await?;
                for id in sent.gone {
                    let gone = self.store.learn(account, id, Answer::Gone, now).await?;
                    merge(&mut touched, gone);
                }
                (touched, ended)
            }
            Work::Deletions(work) => {
                let deleted = self.mailbox.delete_forever(work).await;
                self.storing.store(true, Ordering::SeqCst);
                let mut touched = Touched::default();
                for (id, result) in deleted.results {
                    let now = Timestamp::now();
                    let one = self.store.message_deleted(account, id, result, now).await?;
                    merge(&mut touched, one);
                }
                (touched, deleted.stopped.map(StepError::from))
            }
            Work::Folder(work) => (self.folder_change(work).await?, None),
            Work::Category(work) => {
                let sent = self.mailbox.change_category(&work).await?;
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
                let result = self.mailbox.change_sender(&work).await?;
                self.storing.store(true, Ordering::SeqCst);
                self.store
                    .sender_sent(account, work, result, Timestamp::now())
                    .await?;
                (Touched::default(), None)
            }
        };
        self.tell(Notice::Sent(touched));
        match ended {
            Some(error) => Err(error),
            None if is_check => Ok(Outcome::Checked),
            None => Ok(Outcome::Sent { folders }),
        }
    }

    async fn ask(&mut self, ids: Vec<ServerId>, is_check: bool) -> Result<Touched, StepError> {
        let mut facts = self.store.mail_facts(self.account, ids.clone()).await?;
        let asked = ids
            .into_iter()
            .map(|id| {
                let facts = facts.remove(&id);
                (id, facts)
            })
            .collect();
        let answers = if is_check {
            self.mailbox.check(asked).await?
        } else {
            self.mailbox.ask(asked).await?
        };
        self.storing.store(true, Ordering::SeqCst);
        let mut touched = Touched::default();
        for (id, answer) in answers {
            let now = Timestamp::now();
            let one = match answer {
                Told::Is(answer) => self.store.learn(self.account, id, answer, now).await?,
                Told::NotFound => self.store.not_found(self.account, id, now).await?,
                Told::Nothing => {
                    self.store.ask_later(self.account, id, now).await?;
                    continue;
                }
            };
            merge(&mut touched, one);
        }
        Ok(touched)
    }

    async fn folder_change(&mut self, work: FolderWork) -> Result<Touched, StepError> {
        let sent = self.mailbox.change_folder(&work, &self.roles).await?;
        let result = match sent {
            FolderSent::Result(result) => result,
            FolderSent::At(result, paths) => {
                return self.folder_at(work.folder, result, paths).await;
            }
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
        let is_gone = matches!(result, FolderResult::Gone);
        let touched = self
            .store
            .folder_sent(work.folder, result, Timestamp::now())
            .await?;
        if is_gone && self.store.folder(work.folder).await?.is_some() {
            // Others were in it: the folder list says where they are.
            if matches!(self.folders().await?, Outcome::Restarted) {
                self.folders().await?;
            }
        }
        Ok(touched)
    }

    /// Reports a folder that has a path of its own at the server. The path is stored before the report, so that a crash in between
    /// does not make a renamed folder look like a new one; and after it, for a folder that was not known by this token before.
    async fn folder_at(
        &mut self,
        folder: FolderId,
        result: FolderResult,
        paths: Vec<(ServerId, String)>,
    ) -> Result<Touched, StepError> {
        self.storing.store(true, Ordering::SeqCst);
        let account = self.account;
        self.store
            .set_folder_addresses(account, paths.clone())
            .await?;
        let now = Timestamp::now();
        let touched = self.store.folder_sent(folder, result, now).await?;
        self.store.set_folder_addresses(account, paths).await?;
        self.learn_folders().await?;
        Ok(touched)
    }

    /// Tells the client where the folders are, and which of them are ours, as the store has it.
    async fn learn_folders(&self) -> Result<(), StepError> {
        let stored = self.store.folders(self.account).await?;
        let snoozed = self.store.own_snoozed_folder(self.account).await?;
        self.mailbox.learn_folders(&stored, snoozed.as_ref());
        if let Some(paths) = self.mailbox.paths() {
            paths.renew(self.store.folder_addresses(self.account).await?);
        }
        Ok(())
    }

    /// Sorts a failure by what to do about it, and tells what only the owner can act on.
    fn failure(&self, job: &Job, error: &StepError) -> Option<Outcome> {
        let fault = fault(job, error)?;
        // Kinds and codes only: the errors' texts name no one, and Microsoft's own message is not
        // in them.
        tracing::debug!(%error, job = job.name(), "a step of the sync failed");
        if fault == Fault::SignInAgain {
            let claims = match error {
                StepError::Provider(error) => error.claims().map(str::to_owned),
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

fn note_skipped(skipped: usize) {
    if skipped > 0 {
        tracing::debug!(skipped, "updates of messages gone meanwhile were left out");
    }
}

fn merge(all: &mut Touched, one: Touched) {
    all.messages.extend(one.messages);
    all.messages.retain(|id| !one.removed.contains(id));
    all.removed.extend(one.removed);
    all.accounts.extend(one.accounts);
}

/// Whether what ended the sending of changes is the server's or the account's trouble, which says nothing about any of them: then they
/// wait for as long as it lasts. Anything else may be one of the changes, and has to end.
fn stopped(error: &StepError, now: Timestamp) -> Option<Stopped> {
    let wait = match fault(&Job::Changes, error)? {
        Fault::Busy { wait } => wait,
        Fault::SignInAgain
        | Fault::Offline
        | Fault::PrivateServer { .. }
        | Fault::Failing { .. }
        | Fault::Account { .. } => None,
        Fault::Job { .. } | Fault::Endless { .. } | Fault::FolderGone => return None,
    };
    let until = wait.map(|wait| {
        let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
        Timestamp::from_unix_millis(now.unix_millis().saturating_add(wait))
    });
    Some(Stopped { until })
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
    let is_messages = matches!(job, Job::Messages { .. } | Job::Mailbox);
    Some(match error {
        StepError::NoStart(_) => of_job(ProblemKind::Unexpected),
        StepError::Endless(_) => Fault::Endless { details },
        StepError::Store(error) => match error {
            StoreError::Closed | StoreError::NotFound { .. } => return None,
            StoreError::FolderNotFound { .. } => Fault::FolderGone,
            StoreError::InvalidRow { .. } if is_messages => of_job(ProblemKind::Storage),
            _ => of_account(ProblemKind::Storage),
        },
        StepError::Provider(error) | StepError::Item(error) => match error.underlying_kind() {
            ErrorKind::SignInAgain => Fault::SignInAgain,
            ErrorKind::Offline => Fault::Offline,
            ErrorKind::Throttled => Fault::Busy {
                wait: error.retry_after(),
            },
            ErrorKind::ServiceUnavailable => match error.retry_after() {
                Some(wait) => Fault::Busy { wait: Some(wait) },
                None => Fault::Failing { details },
            },
            ErrorKind::NotFound if matches!(job, Job::Messages { .. }) => Fault::FolderGone,
            ErrorKind::PrivateServer => Fault::PrivateServer { details },
            ErrorKind::NotSecure => of_account(ProblemKind::NotSecure),
            ErrorKind::ApiDisabled => of_account(ProblemKind::ApiDisabled),
            // Without the folder list there is no mail; anything else is one thing the account may not do.
            kind @ (ErrorKind::AccessDenied
            | ErrorKind::BlockedByAdmin
            | ErrorKind::PermissionMissing) => {
                let kind = match kind {
                    ErrorKind::PermissionMissing => ProblemKind::PermissionMissing,
                    _ => ProblemKind::AccessDenied,
                };
                match job {
                    Job::Folders => of_account(kind),
                    _ => of_job(kind),
                }
            }
            ErrorKind::QuotaExceeded => of_account(ProblemKind::QuotaExceeded),
            ErrorKind::MailboxUnavailable => of_account(ProblemKind::MailboxUnavailable),
            _ if error.is_keyring_locked() => Fault::Account {
                kind: ProblemKind::KeyringLocked,
                details,
                retries: false,
            },
            _ if error.is_without_token() => of_account(ProblemKind::Token),
            _ if error.is_endless() && is_messages => Fault::Endless { details },
            _ => of_job(ProblemKind::Unexpected),
        },
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use my_mail_graph::GraphError;
    use my_mail_imap::{CredentialProblem, CredentialUnavailable, ImapError};
    use my_mail_net::NetError;

    use super::*;

    fn messages() -> Job {
        Job::Messages {
            folder: FolderId::from_raw(1).unwrap(),
            server: "inbox".parse().unwrap(),
        }
    }

    fn of(job: &Job, error: ImapError) -> Fault {
        fault(job, &StepError::Provider(error.into())).unwrap()
    }

    /// What Microsoft never says, each with its own way.
    #[test]
    fn trouble_of_a_mail_server_is_told_apart() {
        let unknown = |cause| ImapError::OutcomeUnknown(Arc::new(cause));
        let private = || ImapError::from(NetError::NotPublic);
        for job in [Job::Folders, messages(), Job::Changes] {
            for error in [private(), unknown(private())] {
                assert!(matches!(of(&job, error), Fault::PrivateServer { .. }));
            }
            assert!(matches!(
                of(&job, ImapError::from(NetError::NoStartTls)),
                Fault::Account {
                    kind: ProblemKind::NotSecure,
                    retries: true,
                    ..
                }
            ));
            // The keyring is locked after the first attempt of a write: the user is asked for it, not told of a riddle.
            let locked = || {
                ImapError::Credential(CredentialUnavailable::new(
                    CredentialProblem::KeyringLocked,
                    None,
                ))
            };
            for error in [locked(), unknown(locked())] {
                assert!(matches!(
                    of(&job, error),
                    Fault::Account {
                        kind: ProblemKind::KeyringLocked,
                        retries: false,
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn only_trouble_that_is_not_about_a_change_lets_it_wait() {
        let now = Timestamp::from_unix_millis(1_000);
        let is = |error: ImapError| stopped(&StepError::Provider(error.into()), now);
        for error in [
            ImapError::from(NetError::NotPublic),
            ImapError::from(NetError::NoStartTls),
            ImapError::OutcomeUnknown(Arc::new(NetError::NotPublic.into())),
        ] {
            assert_eq!(is(error), Some(Stopped { until: None }));
        }
        // What the client itself was asked wrongly will not be right next time.
        assert_eq!(is(ImapError::InvalidInput("a made-up one")), None);
        let busy = GraphError::MailboxPaused {
            retry_after: Duration::from_secs(4),
        };
        let until = Some(Timestamp::from_unix_millis(5_000));
        assert_eq!(
            stopped(&StepError::Provider(busy.into()), now),
            Some(Stopped { until })
        );
        assert_eq!(stopped(&StepError::Store(StoreError::Closed), now), None);
    }
}
