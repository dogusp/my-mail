//! The mail hub: one task between the sync engines, the store and the interface.
//!
//! **Engines follow the accounts.** The account manager publishes every visible account with its
//! token service; the hub runs one engine for each. An account whose removal started is no longer
//! published, so its engine stops (Undo publishes it again, and a new engine goes on from what is
//! stored); an account signed in again has a new token service, so its engine is replaced. An old
//! engine has stopped, and its last notices were heard, before the new one starts.
//!
//! **Events are gathered.** A notice only marks what is no longer current. The marked parts are
//! read from the store and told together, shortly after the first notice and then at most every
//! [`BETWEEN`]; when reading them takes long (a big mailbox on a slow disk) the pause grows with
//! it, so telling never takes more than a fifth of the store's time from the sync and the
//! windows. Nothing is told that the interface already has.
//!
//! **One thing at a time.** Commands and tellings are awaited in order. The store does one request
//! at a time anyway, and this way a window that was read before a change is also answered before
//! the change is told: the interface can trust the newest thing it heard.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use my_mail_model::{
    AccountId, Capabilities, Classification, ConversationKey, FolderId, FolderRole, Grouping,
    LabelId, ListFilter, ListScope, ListView, folder_tree,
};
use my_mail_provider::Client;
use my_mail_store::{ConversationWindow, FolderCounts, MAX_WINDOW, Store, StoreError, WindowStart};
use my_mail_sync::{
    Activity, Connectivity, Engine, MessageChanges, Notice, Parts, ProblemKind, SyncStatus,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::changes::Changes;
use super::clients::Clients;
use super::view::{
    AccountFolders, AccountSync, ConversationAnswer, FavouriteFolder, Favourites, FolderRow,
    ListChange, ListClosed, ListId, ListState, ListUpdate, MailCommand, MailEvent, WindowAnswer,
    WindowProblem,
};
use super::{At, Input, MailConfig, Mailbox, News};
use crate::Event;
use crate::accounts::error_details;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::notify;

mod acting;

/// How soon a change is told when nothing was told for a while: changes that come together
/// (folders, their counts, a list) are told together, and nobody notices the wait.
const SOON: Duration = Duration::from_millis(30);

/// The shortest time between two tellings: four a second look alive, and leave the interface
/// idle in between.
const BETWEEN: Duration = Duration::from_millis(250);

/// How many times as long as the last telling took the pause after it is at least.
const REST: u32 = 4;

/// How long after mail that could not be read is tried again; it doubles with each failure in a
/// row, up to [`LONGEST_RETRY`].
const RETRY: Duration = Duration::from_secs(1);

/// The longest wait before reading again.
const LONGEST_RETRY: Duration = Duration::from_mins(1);

/// How long stopping waits for the engines. They stop at once unless the disk is stuck; the rest
/// of the core's shutdown needs its time too.
const STOP_TIMEOUT: Duration = Duration::from_secs(1);

/// An account whose mail is kept in sync.
struct Running<M> {
    mailbox: M,
    /// `None` when it could not be started.
    engine: Option<Engine>,
    client: Option<Client<M>>,
    /// What the database says that the account can do.
    can: Option<Capabilities>,
    /// `None` until the engine told it, which it does first thing.
    status: Option<SyncStatus>,
    /// The folders as they are in the store, hidden ones too: their roles say which folders a
    /// favourite reads.
    folders: HashMap<FolderId, Held>,
    /// The tree told last.
    told: Option<AccountFolders>,
}

/// What the hub knows of a stored folder.
#[derive(Debug, Clone, Copy)]
struct Held {
    role: FolderRole,
    counts: FolderCounts,
}

/// The list the interface shows.
struct OpenList {
    list: ListId,
    view: ListView,
    state: ListState,
    changes: Changes,
}

/// What is no longer as it was told.
#[derive(Debug, Default)]
struct Stale {
    folders: BTreeSet<AccountId>,
    favourites: bool,
    statuses: BTreeSet<AccountId>,
    list: bool,
    /// The failures, what waits and what can be undone.
    steps: bool,
    categories: BTreeSet<AccountId>,
    /// What the server said the account can do may be new.
    abilities: BTreeSet<AccountId>,
}

impl Stale {
    fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.statuses.is_empty()
            && self.categories.is_empty()
            && self.abilities.is_empty()
            && !self.favourites
            && !self.list
            && !self.steps
    }
}

/// The hub's state.
pub(super) struct Hub<M> {
    config: MailConfig,
    clients: Clients<M>,
    /// The other hubs.
    news: News,
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    events: EventSink,
    /// Where the engines tell, and where it arrives.
    notices: mpsc::UnboundedSender<(AccountId, Notice)>,
    heard: mpsc::UnboundedReceiver<(AccountId, Notice)>,
    running: BTreeMap<AccountId, Running<M>>,
    open: Option<OpenList>,
    acting: acting::Acting,
    /// When the snoozed messages are looked at.
    wake_at: Instant,
    /// The favourites told last.
    favourites: Option<Favourites>,
    stale: Stale,
    /// When what is stale is told.
    tell_at: Option<Instant>,
    /// Nothing is told before this.
    rest_until: Instant,
    /// How many tellings in a row could not read everything.
    unread: u32,
    /// Changes when something was written to the store, whoever did it.
    written: watch::Receiver<u64>,
    /// When the drafts that changed are listed, and the wait should that fail.
    list_at: Option<Instant>,
    list_retry: Duration,
}

impl<M: Mailbox> Hub<M> {
    pub(super) fn new(
        config: MailConfig,
        clients: Clients<M>,
        news: News,
        store: Store,
        mailboxes: watch::Receiver<Mailboxes<M>>,
        network: watch::Receiver<Connectivity>,
        events: EventSink,
    ) -> Self {
        let (notices, heard) = mpsc::unbounded_channel();
        Self {
            config,
            clients,
            news,
            written: store.written(),
            store,
            mailboxes,
            network,
            events,
            notices,
            heard,
            running: BTreeMap::new(),
            open: None,
            acting: acting::Acting::default(),
            wake_at: Instant::now(),
            favourites: None,
            stale: Stale::default(),
            tell_at: None,
            rest_until: Instant::now(),
            unread: 0,
            list_at: Some(Instant::now()),
            list_retry: RETRY,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.begin_acting().await;
        self.follow_accounts().await;
        // What is stored is shown at once, before anything is asked for: with the drafts that were written
        // and not listed when my-mail ended.
        while self.list_at.is_some_and(|at| at <= Instant::now()) {
            self.list_drafts().await;
        }
        self.stale.favourites = true;
        self.tell().await;
        loop {
            let (tell_at, wake_at, list_at) = (self.tell_at, self.wake_at, self.list_at);
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Wrote { account, roles }) => {
                        let running = self.running.get(&account);
                        if let Some(engine) = running.and_then(|one| one.engine.as_ref()) {
                            engine.wrote(roles);
                        }
                    }
                    Some(Input::Imported { account, folders }) => {
                        let running = self.running.get(&account);
                        if let Some(engine) = running.and_then(|one| one.engine.as_ref()) {
                            engine.filled(folders);
                        }
                    }
                    Some(Input::Touched(touched)) => {
                        self.touched(&touched);
                        self.tell_at = Some(Instant::now());
                    }
                    Some(Input::Shutdown(reply)) => {
                        self.stop().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => {
                        self.stop().await;
                        return;
                    }
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts().await,
                // Before the notices: a first sync that never stops talking is told all the same.
                () = until(tell_at), if tell_at.is_some() => self.tell().await,
                () = tokio::time::sleep_until(wake_at) => self.wake().await,
                Some((account, notice)) = self.heard.recv() => self.notice(account, notice),
                () = until(list_at), if list_at.is_some() => self.list_drafts().await,
                // Last, since a first sync writes all the time.
                Ok(()) = self.written.changed(), if list_at.is_none() => {
                    self.list_at = Some(Instant::now());
                }
            }
        }
    }

    /// Brings the rows of some drafts that only this computer has up to date, and says so. What is left comes
    /// right after.
    async fn list_drafts(&mut self) {
        self.list_at = match super::drafts::list_some(&self.store).await {
            Ok(None) => {
                self.list_retry = RETRY;
                None
            }
            Ok(Some(touched)) => {
                self.list_retry = RETRY;
                if !touched.is_empty() {
                    self.touched(&touched);
                    self.tell_at = Some(Instant::now());
                }
                Some(Instant::now())
            }
            // The store is closing.
            Err(StoreError::Closed) => None,
            Err(error) => {
                tracing::warn!(%error, "drafts could not be listed; it is tried again");
                let wait = self.list_retry;
                self.list_retry = wait.saturating_mul(2).min(LONGEST_RETRY);
                Some(Instant::now() + wait)
            }
        };
    }

    // ----- Engines -----

    /// Stops and starts engines until there is exactly one for every visible account, with the
    /// account's current token service.
    async fn follow_accounts(&mut self) {
        let now = self.mailboxes.borrow_and_update().clone();
        let over: Vec<AccountId> = self
            .running
            .iter()
            .filter(|(id, running)| {
                !now.iter()
                    .any(|(account, mailbox)| account == *id && mailbox.is_same(&running.mailbox))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in over {
            if let Some(engine) = self.running.get_mut(&id).and_then(|old| old.engine.take()) {
                engine.stop().await;
            }
            // All it ever said is in the channel now; none of it may count for the next engine.
            while let Ok((account, notice)) = self.heard.try_recv() {
                self.notice(account, notice);
            }
            if now.iter().any(|(account, _)| *account == id) {
                continue;
            }
            self.running.remove(&id);
            self.account_left(id).await;
        }
        // Nothing stays connected for an account that left.
        self.clients
            .keep_only(|id| now.iter().any(|(account, _)| *account == id));
        for (id, mailbox) in now {
            let known = self.running.remove(&id);
            if let Some(known) = known {
                if known.mailbox.is_same(&mailbox) {
                    self.running.insert(id, known);
                } else {
                    let folders = (known.folders, known.told);
                    self.start(id, mailbox, folders);
                    // The old engine may have been stopped between storing a page and telling
                    // of it.
                    self.stale.folders.insert(id);
                    // Another way in may have labels where there were categories.
                    self.stale.categories.insert(id);
                    self.stale.favourites = true;
                    self.whole_list();
                }
            } else {
                self.start(id, mailbox, (HashMap::new(), None));
                self.stale.folders.insert(id);
                self.stale.categories.insert(id);
                self.stale.favourites = true;
                self.whole_list_unless_folder();
            }
        }
        self.schedule();
    }

    fn start(
        &mut self,
        id: AccountId,
        mailbox: M,
        (folders, told): (HashMap<FolderId, Held>, Option<AccountFolders>),
    ) {
        let (engine, client, status) = match self.clients.mailbox(id, &mailbox) {
            Ok(client) => {
                let kept = client.clone();
                let engine = Engine::start(Parts {
                    account: id,
                    mailbox: client,
                    store: self.store.clone(),
                    network: self.network.clone(),
                    notices: self.notices.clone(),
                    opened: self.open.as_ref().map(|open| open.view.scope),
                    config: self.config.sync,
                });
                (Some(engine), Some(kept), None)
            }
            Err(_) if matches!(mailbox.at(), At::Paused) => (None, None, None),
            Err(error) => {
                tracing::error!(%error, "an account's mail cannot be read: it has no client");
                let status = SyncStatus {
                    activity: Activity::Problem {
                        kind: ProblemKind::Unexpected,
                        details: error_details(&error),
                        retry_at: None,
                    },
                    ..SyncStatus::default()
                };
                self.stale.statuses.insert(id);
                (None, None, Some(status))
            }
        };
        self.running.insert(
            id,
            Running {
                mailbox,
                engine,
                can: client.as_ref().map(Client::capabilities),
                client,
                status,
                folders,
                told,
            },
        );
    }

    /// An account is no longer shown: what was to be told of it is not, and a list of one of its
    /// folders closes.
    async fn account_left(&mut self, id: AccountId) {
        self.stale.folders.remove(&id);
        self.stale.statuses.remove(&id);
        self.stale.abilities.remove(&id);
        self.stale.categories.remove(&id);
        self.acting.account_left(id);
        self.stale.steps = true;
        self.stale.favourites = true;
        self.whole_list_unless_folder();
        if let Some(open) = &self.open
            && let ListScope::Folder(folder) = open.view.scope
            && !self.has_folder(folder).await.unwrap_or(false)
        {
            self.close_list(ListClosed::FolderGone);
        }
        if let Some(open) = &self.open
            && let ListScope::Label(label) = open.view.scope
            && !self.has_label(label).await.unwrap_or(false)
        {
            self.close_list(ListClosed::FolderGone);
        }
    }

    /// Whether `label` is there and belongs to an account that is shown.
    async fn has_label(&self, label: LabelId) -> Result<bool, StoreError> {
        let label = self.store.label(label).await?;
        Ok(label.is_some_and(|label| self.running.contains_key(&label.account)))
    }

    /// Whether `folder` is stored and belongs to an account that is shown.
    async fn has_folder(&self, folder: FolderId) -> Result<bool, StoreError> {
        let folder = self.store.folder(folder).await?;
        Ok(folder.is_some_and(|folder| self.running.contains_key(&folder.account)))
    }

    /// Stops every engine, all at once.
    async fn stop(&mut self) {
        let mut stopping = JoinSet::new();
        for running in self.running.values_mut() {
            if let Some(engine) = running.engine.take() {
                stopping.spawn(engine.stop());
            }
        }
        let all = async { while stopping.join_next().await.is_some() {} };
        if tokio::time::timeout(STOP_TIMEOUT, all).await.is_err() {
            tracing::warn!("a sync engine did not stop in time; it is left behind");
        }
    }

    // ----- Commands -----

    async fn command(&mut self, command: MailCommand) {
        match command {
            MailCommand::Query => {
                for (id, running) in &mut self.running {
                    running.told = None;
                    self.stale.folders.insert(*id);
                    self.stale.statuses.insert(*id);
                    self.stale.categories.insert(*id);
                }
                self.acting.forget_told();
                self.stale.steps = true;
                self.favourites = None;
                self.stale.favourites = true;
                self.tell().await;
            }
            MailCommand::OpenList { list, view } => self.open_list(list, view).await,
            MailCommand::CloseList { list } => {
                if self.open.as_ref().is_some_and(|open| open.list == list) {
                    self.open = None;
                    self.stale.list = false;
                    self.tell_engines();
                }
            }
            MailCommand::RequestWindow {
                list,
                request,
                start,
                limit,
            } => {
                let result = self.window(list, start, limit).await;
                self.emit(MailEvent::Window(WindowAnswer {
                    list,
                    request,
                    result,
                }));
            }
            MailCommand::RequestConversation {
                list,
                request,
                conversation,
                start,
                limit,
            } => {
                let result = self
                    .conversation(list, conversation.clone(), start, limit)
                    .await;
                self.emit(MailEvent::Conversation(ConversationAnswer {
                    list,
                    request,
                    conversation,
                    result,
                }));
            }
            MailCommand::SetCollapsed { row, collapsed } => {
                let kept = self.store.set_collapsed(row, collapsed).await;
                self.changed_pane(kept);
                self.tell().await;
            }
            MailCommand::SetFavourite { folder, favourite } => {
                let kept = self.store.set_favourite(folder, favourite).await;
                self.changed_pane(kept);
                self.tell().await;
            }
            MailCommand::SwapFavourites { one, other } => {
                let kept = self.store.swap_favourites(one, other).await;
                self.changed_pane(kept);
                self.tell().await;
            }
            MailCommand::QueryFocused => self.tell_focused().await,
            MailCommand::SetFocused { account, on } => {
                match self.store.set_sorts_focused(account, on).await {
                    // Its list has other rows now.
                    Ok(()) => {
                        self.stale.list = true;
                        self.stale.folders.insert(account);
                    }
                    // It went a moment ago.
                    Err(StoreError::NotFound { .. }) => {}
                    Err(error) => tracing::warn!(%error, "Focused and Other could not be kept"),
                }
                self.tell_focused().await;
                self.tell().await;
            }
            MailCommand::Do(command) => self.act(command).await,
            MailCommand::Refresh => {
                for engine in self.engines() {
                    engine.refresh();
                }
            }
        }
    }

    /// The user changed the folder pane, or it could not be kept: then what is kept is told
    /// again, so the pane shows what the next start will show.
    async fn tell_focused(&self) {
        match self.store.sorts_focused().await {
            Ok(accounts) => {
                let focused = MailEvent::Focused(accounts);
                self.events.emit(Event::Mail(focused));
            }
            Err(error) => tracing::warn!(%error, "Focused and Other could not be read"),
        }
    }

    fn changed_pane(&mut self, kept: Result<(), StoreError>) {
        if let Err(error) = kept {
            match error {
                // It went a moment ago; the event that says so is on its way.
                StoreError::NotFound { .. } | StoreError::FolderNotFound { .. } => return,
                error => tracing::warn!(%error, "the folder pane could not be kept"),
            }
            for running in self.running.values_mut() {
                running.told = None;
            }
            self.favourites = None;
        }
        self.stale.folders.extend(self.running.keys());
        self.stale.favourites = true;
    }

    fn engines(&self) -> impl Iterator<Item = &Engine> {
        self.running
            .values()
            .filter_map(|running| running.engine.as_ref())
    }

    /// Tells the engines which list is open.
    fn tell_engines(&self) {
        let scope = self.open.as_ref().map(|open| open.view.scope);
        for engine in self.engines() {
            engine.open(scope);
        }
        self.tell_notify(notify::Input::List(scope));
    }

    fn tell_notify(&self, input: notify::Input) {
        if let Some(notify) = &self.news.notify {
            // It ends only with the core.
            let _ = notify.send(input);
        }
    }

    async fn open_list(&mut self, list: ListId, view: ListView) {
        let before = self.open.take().map(|open| open.view.scope);
        self.stale.list = false;
        // The counts it is told with are the ones of the folder pane: bring those up to date.
        self.read_folders().await;
        match self.first_state(&view).await {
            Ok(state) => {
                let mut changes = Changes::default();
                changes.everything();
                let change = changes.take();
                self.open = Some(OpenList {
                    list,
                    view,
                    state,
                    changes,
                });
                self.emit(MailEvent::ListChanged(ListUpdate {
                    list,
                    state,
                    change,
                    conversations: Vec::new(),
                }));
            }
            Err(error) => self.emit(MailEvent::ListClosed {
                list,
                reason: reason(&error),
            }),
        }
        if before != self.open.as_ref().map(|open| open.view.scope) {
            self.tell_engines();
        }
        self.schedule();
    }

    /// What a list to be opened holds; [`StoreError::FolderNotFound`] also for a folder of an
    /// account that is not shown (its removal waits for its Undo to pass).
    async fn first_state(&self, view: &ListView) -> Result<ListState, StoreError> {
        if let ListScope::Folder(id) = view.scope
            && !self.has_folder(id).await?
        {
            return Err(StoreError::FolderNotFound { id });
        }
        if let ListScope::Label(id) = view.scope
            && !self.has_label(id).await?
        {
            return Err(StoreError::LabelNotFound { id });
        }
        self.list_state(view).await
    }

    async fn window(
        &self,
        list: ListId,
        start: WindowStart,
        limit: usize,
    ) -> Result<my_mail_store::Window, WindowProblem> {
        let Some(open) = self.open.as_ref().filter(|open| open.list == list) else {
            return Err(WindowProblem::ListClosed);
        };
        self.store
            .list_window(open.view, start, limit.min(MAX_WINDOW))
            .await
            .map_err(|error| window_problem(&error))
    }

    async fn conversation(
        &self,
        list: ListId,
        conversation: ConversationKey,
        start: WindowStart,
        limit: usize,
    ) -> Result<ConversationWindow, WindowProblem> {
        let Some(open) = self.open.as_ref().filter(|open| open.list == list) else {
            return Err(WindowProblem::ListClosed);
        };
        self.store
            .conversation_window(open.view, conversation, start, limit.min(MAX_WINDOW))
            .await
            .map_err(|error| window_problem(&error))
    }

    // ----- Notices -----

    fn notice(&mut self, account: AccountId, notice: Notice) {
        let Some(running) = self.running.get_mut(&account) else {
            return;
        };
        let about_mail = !matches!(notice, Notice::Status(_) | Notice::SignInAgain { .. });
        match notice {
            Notice::Status(status) => {
                if status.activity == Activity::UpToDate {
                    self.stale.abilities.insert(account);
                    running.mailbox.up_to_date();
                }
                running.status = Some(status);
                self.stale.statuses.insert(account);
            }
            Notice::SignInAgain { claims } => running.mailbox.refused(claims),
            Notice::Folders(changes) => {
                self.stale.folders.insert(account);
                self.stale.favourites = true;
                // A folder that came or went took its messages along.
                if !changes.added.is_empty() || !changes.removed.is_empty() {
                    self.whole_list_unless_folder();
                }
                if let Some(open) = &self.open
                    && let ListScope::Folder(folder) = open.view.scope
                    && (changes.removed.contains(&folder) || changes.changed.contains(&folder))
                {
                    self.stale.list = true;
                }
            }
            Notice::Messages(changes) => {
                if !changes.in_full_pass && !changes.added.is_empty() {
                    self.tell_notify(notify::Input::Came {
                        account,
                        messages: changes.added.clone(),
                    });
                }
                self.stale.folders.insert(account);
                self.stale.favourites = true;
                // How many messages have each one.
                self.stale.categories.insert(account);
                // A page may end a change or show that it failed.
                self.stale.steps = true;
                self.list_messages(account, &changes);
            }
            // What waited is with the server, or came back: rows, counts and names may differ.
            Notice::Sent(touched) => self.touched(&touched),
            Notice::Categories => {
                // Their colours are in the rows too, which the list's own event brings along.
                self.stale.categories.insert(account);
                self.stale.steps = true;
                self.labels_changed();
            }
            Notice::Addresses => {
                let to_me = |open: &OpenList| open.view.filter == ListFilter::ToMe;
                if self.open.as_ref().is_some_and(to_me) {
                    self.whole_list();
                }
            }
        }
        if about_mail {
            self.tell_reading();
        }
        self.schedule();
    }

    /// Notes what a page of messages changed in the open list, if it reads one of its folders.
    fn list_messages(&mut self, account: AccountId, page: &MessageChanges) {
        let Some(open) = &mut self.open else {
            return;
        };
        let folders = self.running.get(&account).map(|running| &running.folders);
        let role = |folder: &FolderId| folders.and_then(|known| known.get(folder)).map(|f| f.role);
        // A folder the hub has not read yet may be any: it counts.
        let reads = |folder: &FolderId| match open.view.scope {
            ListScope::Folder(open) => open == *folder,
            ListScope::AllInboxes => role(folder).is_none_or(|role| role == FolderRole::Inbox),
            ListScope::Drafts => role(folder).is_none_or(|role| role == FolderRole::Drafts),
            // Which labels a message has the page doesn't tell here, nor which it had.
            ListScope::Flagged | ListScope::Label(_) => true,
        };
        if page.folders.iter().any(reads) {
            open.changes.removed(&page.removed);
            open.changes.changed(&page.changed);
            open.changes.added(&page.added);
        } else if page.moved_from.iter().any(reads) {
            // Some of these were in the list a moment ago.
            open.changes.changed(&page.changed);
        } else {
            return;
        }
        self.stale.list = true;
    }

    /// A label got another name or is gone: the list of one is read again, and closes when it is the one that is gone.
    pub(super) fn labels_changed(&mut self) {
        let label = |open: &OpenList| matches!(open.view.scope, ListScope::Label(_));
        if self.open.as_ref().is_some_and(label) {
            self.whole_list();
        }
    }

    /// The open list has to be read again.
    fn whole_list(&mut self) {
        if let Some(open) = &mut self.open {
            open.changes.everything();
            self.stale.list = true;
        }
    }

    /// A list over several folders has to be read again; one of a single folder is not concerned.
    fn whole_list_unless_folder(&mut self) {
        let folder = |open: &OpenList| matches!(open.view.scope, ListScope::Folder(_));
        if !self.open.as_ref().is_some_and(folder) {
            self.whole_list();
        }
    }

    // ----- Telling -----

    fn emit(&self, event: MailEvent) {
        self.events.emit(Event::Mail(event));
    }

    /// Plans the next telling, if there is something to tell and none is planned.
    fn schedule(&mut self) {
        if self.tell_at.is_none() && !self.stale.is_empty() {
            self.tell_at = Some((Instant::now() + SOON).max(self.rest_until));
        }
    }

    /// Reads what is stale and tells it. The mail first and how the sync stands after it, so
    /// "up to date" is never said before the mail it is about.
    async fn tell(&mut self) {
        let begun = Instant::now();
        self.tell_at = None;
        // Something about mail changed, whoever did it.
        self.tell_notify(notify::Input::Changed);
        let mut read = self.read_folders().await;
        if std::mem::take(&mut self.stale.favourites) {
            match self.read_favourites().await {
                Ok(favourites) if self.favourites.as_ref() != Some(&favourites) => {
                    self.favourites = Some(favourites.clone());
                    self.emit(MailEvent::Favourites(favourites));
                }
                Ok(_) => {}
                Err(error) => {
                    self.stale.favourites = unreadable(&error);
                    read = false;
                }
            }
        }
        if std::mem::take(&mut self.stale.list)
            && let Err(error) = self.tell_list().await
        {
            // The list stays as it is, with its changes. Windows answer with the error meanwhile.
            self.stale.list = unreadable(&error);
            read = false;
        }
        read &= self.tell_acting().await;
        for account in std::mem::take(&mut self.stale.statuses) {
            let status = self
                .running
                .get(&account)
                .and_then(|running| running.status.clone());
            if let Some(status) = status {
                self.emit(MailEvent::Sync(AccountSync { account, status }));
            }
        }
        read &= self.keep_abilities().await;
        let done = Instant::now();
        self.rest_until = done + BETWEEN.max((done - begun) * REST);
        if read {
            self.unread = 0;
        } else {
            let wait = RETRY.saturating_mul(2_u32.saturating_pow(self.unread));
            self.unread = self.unread.saturating_add(1);
            self.rest_until = self.rest_until.max(done + wait.min(LONGEST_RETRY));
        }
        // What could not be read stays stale: it is tried again after the rest.
        self.schedule();
    }

    /// Notes what the servers said that the accounts can do, where that is new: it has to be known offline too.
    async fn keep_abilities(&mut self) -> bool {
        let mut kept = true;
        for account in std::mem::take(&mut self.stale.abilities) {
            let Some(running) = self.running.get_mut(&account) else {
                continue;
            };
            // At Gmail it depends on what the user allowed, which is noted at the sign-in.
            let told = running.client.as_ref();
            let told = told.filter(|client| !matches!(client, Client::Gmail(_)));
            let now = told.map(Client::capabilities);
            let Some(can) = now.filter(|_| now != running.can) else {
                continue;
            };
            let is_imap = matches!(running.client, Some(Client::Imap(_)));
            match write_abilities(&self.store, account, can, is_imap).await {
                Ok(()) => {
                    // Whether they are labels is told with the categories.
                    if running.can.map(|can| can.tags) != Some(can.tags) {
                        self.stale.categories.insert(account);
                    }
                    // And whether there is a Focused and an Other with the folders.
                    if running.can.map(|can| can.focused) != Some(can.focused) {
                        self.stale.folders.insert(account);
                    }
                    running.can = Some(can);
                }
                Err(error) => {
                    tracing::warn!(%error, "what an account can do was not kept");
                    if unreadable(&error) {
                        self.stale.abilities.insert(account);
                        kept = false;
                    }
                }
            }
        }
        kept
    }

    /// The favourites as they are now; their folders' names and counts are those of the trees
    /// told last, so the two never disagree.
    async fn read_favourites(&self) -> Result<Favourites, StoreError> {
        let counts = self.store.favourite_counts().await?;
        let folders = self.store.favourites().await?;
        let rows: HashMap<FolderId, (AccountId, &FolderRow)> = self
            .running
            .values()
            .filter_map(|running| running.told.as_ref())
            .flat_map(|tree| tree.rows.iter().map(|row| (row.id, (tree.account, row))))
            .collect();
        let folders = folders
            .into_iter()
            .filter_map(|id| {
                let (account, row) = rows.get(&id)?;
                Some(FavouriteFolder {
                    id,
                    account: *account,
                    name: row.name.clone(),
                    role: row.role,
                    unread: row.unread,
                    total: row.total,
                })
            })
            .collect();
        Ok(Favourites { counts, folders })
    }

    /// Reads the folders and counts of the accounts where they are stale, and tells the trees
    /// that changed. `false` when some could not be read: they stay stale.
    async fn read_folders(&mut self) -> bool {
        let stale = std::mem::take(&mut self.stale.folders);
        if stale.is_empty() {
            return true;
        }
        let pane = async {
            let sorting = self.store.sorts_focused().await?;
            Ok::<_, StoreError>((self.store.collapsed().await?, sorting))
        };
        let (collapsed, sorting) = match pane.await {
            Ok(pane) => pane,
            Err(error) => {
                if unreadable(&error) {
                    self.stale.folders = stale;
                }
                return false;
            }
        };
        let mut all = true;
        for account in stale {
            let read = async {
                let folders = self.store.folders(account).await?;
                let counts = self.store.account_counts(account).await?;
                let (snoozed, recent) = self.store.action_folders(account).await?;
                Ok::<_, StoreError>((folders, counts, snoozed, recent))
            };
            let (folders, counts, snoozed, recent) = match read.await {
                Ok(read) => read,
                // Its removal is being finished.
                Err(StoreError::NotFound { .. }) => continue,
                Err(error) => {
                    if unreadable(&error) {
                        self.stale.folders.insert(account);
                    }
                    all = false;
                    continue;
                }
            };
            let Some(running) = self.running.get_mut(&account) else {
                continue;
            };
            let counted: HashMap<FolderId, FolderCounts> = counts
                .folders
                .iter()
                .map(|counts| (counts.folder, *counts))
                .collect();
            running.folders = folders
                .iter()
                .filter_map(|folder| {
                    let held = Held {
                        role: folder.role,
                        counts: *counted.get(&folder.id)?,
                    };
                    Some((folder.id, held))
                })
                .collect();
            let rows = folder_tree(&folders)
                .into_iter()
                .filter_map(|row| {
                    let folder = &folders[row.index];
                    // A folder written between the two reads: the notice about it is on its way.
                    let counts = counted.get(&folder.id)?;
                    Some(FolderRow {
                        id: folder.id,
                        name: folder.name.clone(),
                        role: folder.role,
                        depth: row.depth,
                        has_children: row.has_children,
                        collapsed: collapsed.folders.contains(&folder.id),
                        unread: counts.unread,
                        total: counts.total,
                        loaded: !counts.from_server,
                    })
                })
                .collect();
            let tree = AccountFolders {
                account,
                rows,
                collapsed: collapsed.accounts.contains(&account),
                collapsed_unread: counts.collapsed_unread,
                snoozed,
                recent,
                sorts_focused: sorting.contains(&(account, true)),
            };
            if running.told.as_ref() != Some(&tree) {
                running.told = Some(tree.clone());
                // A favourite folder's name and counts are the tree's.
                self.stale.favourites = true;
                self.events.emit(Event::Mail(MailEvent::Folders(tree)));
            }
        }
        all
    }

    /// Tells what changed in the open list. When it cannot be read, nothing is told or forgotten.
    async fn tell_list(&mut self) -> Result<(), StoreError> {
        let Some(view) = self.open.as_ref().map(|open| open.view) else {
            return Ok(());
        };
        match self.list_state(&view).await {
            Ok(state) => {
                let Some(open) = &mut self.open else {
                    return Ok(());
                };
                // Rows that came or went without a word: their page is stored and its notice is
                // on its way, which tells both together.
                let unexplained = open.state.rows != state.rows;
                if open.changes.is_empty() && (unexplained || open.state == state) {
                    return Ok(());
                }
                open.state = state;
                let (list, change) = (open.list, open.changes.take());
                let (change, conversations) = self.name_conversations(&view, change).await;
                self.emit(MailEvent::ListChanged(ListUpdate {
                    list,
                    state,
                    change,
                    conversations,
                }));
            }
            Err(StoreError::FolderNotFound { .. } | StoreError::LabelNotFound { .. }) => {
                self.close_list(ListClosed::FolderGone);
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Which conversations a change is about, in a list that shows them. When that cannot be
    /// read, anything may have changed.
    async fn name_conversations(
        &self,
        view: &ListView,
        change: ListChange,
    ) -> (ListChange, Vec<ConversationKey>) {
        let ListChange::Messages { added, changed, .. } = &change else {
            return (change, Vec::new());
        };
        if !view.groups_conversations() {
            return (change, Vec::new());
        }
        let messages = added.iter().chain(changed).copied().collect();
        match self.store.conversations_of(view.scope, messages).await {
            Ok(conversations) => (change, conversations),
            Err(error) => {
                unreadable(&error);
                (ListChange::Everything, Vec::new())
            }
        }
    }

    fn close_list(&mut self, reason: ListClosed) {
        if let Some(open) = self.open.take() {
            self.stale.list = false;
            self.emit(MailEvent::ListClosed {
                list: open.list,
                reason,
            });
            self.tell_engines();
        }
    }

    /// What the list `view` holds.
    async fn list_state(&self, view: &ListView) -> Result<ListState, StoreError> {
        let rows = self.store.list_count(*view).await?;
        let all = ListView {
            focus: None,
            filter: ListFilter::Unread,
            grouping: Grouping::Messages,
            ..*view
        };
        let mut state = ListState {
            rows,
            ..ListState::default()
        };
        let wanted = |id: &FolderId, held: &Held| match view.scope {
            ListScope::Folder(folder) => folder == *id,
            ListScope::AllInboxes => held.role == FolderRole::Inbox,
            ListScope::Drafts => held.role == FolderRole::Drafts,
            // What is flagged, or has a label, may be in any folder.
            ListScope::Flagged | ListScope::Label(_) => true,
        };
        let label_of = match view.scope {
            ListScope::Label(id) => self.store.label(id).await?.map(|label| label.account),
            _ => None,
        };
        let running = self
            .running
            .iter()
            .filter(|(id, _)| label_of.is_none_or(|of| of == **id));
        for (id, held) in running.flat_map(|(_, running)| &running.folders) {
            if wanted(id, held) {
                state.messages = state.messages.saturating_add(held.counts.total);
                state.unread = state.unread.saturating_add(held.counts.unread);
                state.loading |= held.counts.from_server;
            }
        }
        // An account whose folder list was never read has no folder to say so yet.
        state.loading |= !matches!(view.scope, ListScope::Folder(_))
            && self
                .running
                .values()
                .any(|running| running.folders.is_empty());
        if matches!(view.scope, ListScope::Flagged | ListScope::Label(_)) {
            state.unread = self.store.list_count(all).await?;
            state.messages = self
                .store
                .list_count(ListView {
                    filter: ListFilter::All,
                    ..all
                })
                .await?;
        }
        if view.focus.is_some() {
            let other = ListView {
                focus: Some(Classification::Other),
                ..all
            };
            state.other_unread = Some(self.store.list_count(other).await?);
        }
        Ok(state)
    }
}

fn reason(error: &StoreError) -> ListClosed {
    if matches!(
        error,
        StoreError::FolderNotFound { .. } | StoreError::LabelNotFound { .. }
    ) {
        ListClosed::FolderGone
    } else {
        tracing::warn!(%error, "a message list could not be opened");
        ListClosed::Storage {
            details: error_details(error),
        }
    }
}

fn window_problem(error: &StoreError) -> WindowProblem {
    match error {
        // The folder went a moment ago; the event that closes the list is on its way.
        StoreError::FolderNotFound { .. } | StoreError::LabelNotFound { .. } => {
            WindowProblem::ListClosed
        }
        StoreError::RowKeyMismatch { .. } => WindowProblem::BadStart,
        error => {
            tracing::warn!(%error, "a window of the message list could not be read");
            WindowProblem::Storage {
                details: error_details(error),
            }
        }
    }
}

/// Notes what an account can do. A mail server knows nothing of the calendars and contacts beside it: whether there are any,
/// the servers that are kept for them say.
async fn write_abilities(
    store: &Store,
    account: AccountId,
    mut can: Capabilities,
    is_imap: bool,
) -> Result<(), StoreError> {
    if !is_imap {
        return store.set_capabilities(account, can).await;
    }
    loop {
        let beside = store.dav_servers(account).await?;
        can.calendar = beside.calendars.is_some();
        can.contacts = beside.contacts.is_some();
        store.set_capabilities(account, can).await?;
        // They may have been changed in between.
        if store.dav_servers(account).await? == beside {
            return Ok(());
        }
    }
}

/// The mail in the store could not be read for the interface, which keeps what it has. The
/// engines meet the same error and report it as their status.
///
/// Whether trying again makes sense: a closed store stays closed.
fn unreadable(error: &StoreError) -> bool {
    tracing::warn!(%error, "the stored mail could not be read");
    !matches!(error, StoreError::Closed)
}

async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}
