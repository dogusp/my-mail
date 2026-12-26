//! The store: one SQLite connection, owned by a thread of its own, behind an async API.
//!
//! SQLite is synchronous and a connection is used by one thread at a time. Rather than lending
//! the connection to Tokio's blocking pool for every request, the store keeps it on a dedicated
//! thread that takes requests from a channel, one after the other, and answers each through its
//! own one-shot channel. Async callers only ever await channels, so no runtime thread blocks on
//! the disk; requests are serialised without a lock; prepared statements stay cached on the one
//! connection; and the store works from any runtime, or none.

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use my_mail_model::{
    Account, AccountId, CategoryColour, CategoryName, ConversationKey, DisplayName, EmailAddress,
    Folder, FolderId, ListScope, ListView, MailAction, MessageId, MessageSummary, NewAccount,
    ServerId, StepId, Timestamp,
};
use rusqlite::Connection;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::error;

use crate::actions::organise::Rearranged;
use crate::actions::{
    self, Acted, Answer, CategoryProblem, CategoryResult, Chosen, ChosenFacts, Deletion,
    DeletionResult, FolderProblem, FolderResult, HistoryStep, ListedCategory, LongWait,
    MessagesReport, RemoteCategory, SenderResult, SenderWork, StepFailure, Touched, Undone, Work,
    organise, pace, queue, snooze, steps,
};
use crate::contents::Contents;
use crate::db::Db;
use crate::files::DataDirectory;
use crate::folders::{FolderPage, FoldersApplied};
use crate::list::{AccountCounts, ConversationWindow, FavouriteCounts, Window, WindowStart};
use crate::messages::{MessagePage, MessagesApplied};
use crate::missing::{self, MissingMessage};
use crate::pane::{Collapsed, PaneRow};
use crate::search::reader::Reader;
use crate::sync::SyncState;
use crate::{
    StoreError, accounts, calendars, contacts, database, folders, imports, list, messages,
    opened_texts, pane, paths, schema,
};

/// How many requests may wait for the store's thread before callers wait to send theirs.
pub(crate) const QUEUE_LENGTH: usize = 64;

/// How many messages of a removed account one transaction deletes (see
/// [`Store::remove_account`]): about 50 ms of work.
pub const PURGE_CHUNK: usize = 5000;

/// The name of the store's thread, as debuggers and `top -H` show it.
const THREAD_NAME: &str = "my-mail-store";

/// The open database, as the store's thread holds it.
pub(crate) struct Database {
    pub(crate) connection: Connection,
    pub(crate) path: PathBuf,
}

/// A request for the store's thread. It gets the database, or `None` when the store is closing
/// and the request must be answered with [`StoreError::Closed`].
type Job = Box<dyn FnOnce(Option<&mut Database>) + Send>;

/// What the thread of a database is told.
pub(crate) enum Message {
    Job(Job),
    Close(oneshot::Sender<Result<(), StoreError>>),
}

/// my-mail's local database.
///
/// Open it with [`Store::open`] (or [`Store::open_default`] for the user's data directory).
/// A `Store` is a cheap handle: clones share the one database and its thread, and every method
/// takes `&self`, so any number of tasks can use it at once; their requests are handled one at a
/// time, in the order they arrive. The database closes when [`Store::close`] is called or the
/// last handle is dropped.
///
/// A request that was sent is carried out even if the future awaiting it is dropped.
#[derive(Clone, Debug)]
pub struct Store {
    sender: mpsc::Sender<Message>,
    path: Arc<Path>,
    data: DataDirectory,
    contents: Arc<Contents>,
    /// Where searches run, beside the store's thread.
    reader: Arc<Reader>,
    /// Where the calendar's views are read, beside both.
    views: Arc<Reader>,
    /// How many rows the store's thread has written; see [`Store::written`].
    written: watch::Receiver<u64>,
}

impl Store {
    /// Opens the database in `directory` (`mail.db` inside it), creating the directory and the
    /// database when they do not exist, and brings its schema up to date.
    ///
    /// # Errors
    ///
    /// - [`StoreError::RelativeDirectory`] when `directory` is not absolute;
    /// - [`StoreError::ReadOnly`] or [`StoreError::DiskFull`] when the directory or the file
    ///   cannot be created or written;
    /// - [`StoreError::Corrupt`] when the file is not an SQLite database or is damaged,
    ///   [`StoreError::NotMyMail`] when it is another program's, [`StoreError::TooNew`] when a
    ///   newer my-mail wrote it; in all three cases nothing in the file was changed;
    /// - [`StoreError::Busy`] when another process holds the database locked too long;
    /// - [`StoreError::Io`] and [`StoreError::Sqlite`] for any other failure, and
    ///   [`StoreError::Thread`] when the store's thread cannot be started.
    pub async fn open(directory: impl Into<PathBuf>) -> Result<Self, StoreError> {
        Self::open_with(directory.into(), schema::MIGRATIONS).await
    }

    /// Opens the database in my-mail's data directory, `$XDG_DATA_HOME/my-mail`
    /// ([`default_data_directory`](crate::default_data_directory)).
    ///
    /// # Errors
    ///
    /// [`StoreError::NoDataDirectory`] when the environment names no data directory, and the
    /// errors of [`Store::open`].
    pub async fn open_default() -> Result<Self, StoreError> {
        Self::open(paths::default_data_directory()?).await
    }

    pub(crate) async fn open_with(
        directory: PathBuf,
        migrations: &'static [&'static str],
    ) -> Result<Self, StoreError> {
        if !directory.is_absolute() {
            return Err(StoreError::RelativeDirectory { path: directory });
        }
        let (sender, receiver) = mpsc::channel(QUEUE_LENGTH);
        let (opened, opening) = oneshot::channel();
        let (wrote, written) = watch::channel(0);
        thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || run(&directory, migrations, receiver, opened, &wrote))
            .map_err(StoreError::Thread)?;
        let data = opening.await.map_err(|_| StoreError::Interrupted)??;
        let path: Arc<Path> = Arc::from(data.given_database());
        Ok(Self {
            sender,
            reader: Arc::new(Reader::new(data.clone(), "my-mail-search")),
            views: Arc::new(Reader::new(data.clone(), "my-mail-views")),
            path,
            contents: Arc::new(Contents::new(data.clone())),
            data,
            written,
        })
    }

    /// The connection for searching.
    pub(crate) fn reader(&self) -> &Reader {
        &self.reader
    }

    /// The connection for what the calendar shows.
    pub(crate) fn views(&self) -> &Reader {
        &self.views
    }

    /// Changes whenever something was written to the database, whoever asked for it: for what follows
    /// the stored mail without being told of each change (the search index, open results). It ends
    /// with the store.
    #[must_use]
    pub fn written(&self) -> watch::Receiver<u64> {
        self.written.clone()
    }

    /// The files beside the database.
    pub(crate) fn contents(&self) -> &Arc<Contents> {
        &self.contents
    }

    /// Where its files are.
    pub(crate) fn data(&self) -> &DataDirectory {
        &self.data
    }

    /// The database file, in the directory the store was given.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every account, in the user's order (by [`Account::position`]), including those whose
    /// removal is pending ([`Account::removal_pending`]): they keep their place until the removal
    /// is final.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when a stored account cannot be read, [`StoreError::Closed`]
    /// after [`Store::close`], and the database errors of [`Store::open`].
    pub async fn accounts(&self) -> Result<Vec<Account>, StoreError> {
        self.call(|connection, path| accounts::list(connection, path))
            .await
    }

    /// The account with `id`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn account(&self, id: AccountId) -> Result<Option<Account>, StoreError> {
        self.call(move |connection, path| accounts::get(connection, path, id))
            .await
    }

    /// Adds an account at the end of the list, with a new [`AccountId`] and the current time,
    /// and returns it.
    ///
    /// # Errors
    ///
    /// [`StoreError::AlreadyAdded`], with the id of the account already there, when an account
    /// with the same [`IdentityKey`](my_mail_model::IdentityKey) exists; nothing is changed.
    /// [`StoreError::DiskFull`] and [`StoreError::ReadOnly`] when it cannot be written, and the
    /// errors of [`Store::accounts`].
    pub async fn add_account(&self, new: NewAccount) -> Result<Account, StoreError> {
        self.call(move |connection, path| {
            accounts::add(connection, path, new, Timestamp::now(), false)
        })
        .await
    }

    /// Adds an account the way [`Store::add_account`] does, but with its removal pending from
    /// the start ([`Account::removal_pending`]): it is hidden, and it becomes a usable account
    /// only when [`Store::set_removal_pending`] takes the mark away.
    ///
    /// This is how the core adds an account whose refresh token is not in the keyring yet: the
    /// row comes first, the keyring entry second, the confirmation last. If my-mail stops anywhere
    /// in between, the next start finds a pending removal and finishes it, so neither a row
    /// without its sign-in nor a keyring entry without its account is left behind.
    ///
    /// # Errors
    ///
    /// As [`Store::add_account`]; an account with the same identity, pending or not, is
    /// [`StoreError::AlreadyAdded`].
    pub async fn add_pending_account(&self, new: NewAccount) -> Result<Account, StoreError> {
        self.call(move |connection, path| {
            accounts::add(connection, path, new, Timestamp::now(), true)
        })
        .await
    }

    /// Gives the account `id` a new display name and returns the account.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn rename_account(
        &self,
        id: AccountId,
        name: DisplayName,
    ) -> Result<Account, StoreError> {
        self.call(move |connection, path| accounts::rename(connection, path, id, &name))
            .await
    }

    /// Gives the account `id` the name its newest sent mail is from, when it has none and the user never gave it one, and returns the account
    /// then. After a name was found or given this changes nothing.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn name_account_from_sent(
        &self,
        id: AccountId,
    ) -> Result<Option<Account>, StoreError> {
        self.call(move |connection, path| accounts::name_from_sent(connection, path, id))
            .await
    }

    /// Marks the removal of the account `id` as pending (`true`), or takes the mark away again
    /// (`false`, the user's Undo), and returns the account.
    ///
    /// A pending removal is how a removal survives a crash: the account keeps its row and its
    /// place, [`Account::removal_pending`](my_mail_model::Account::removal_pending) tells the core
    /// to hide it, and the core finishes the removal (keyring entry, then
    /// [`Store::remove_account`]) when the undo window ends, at quit, or at the next start.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn set_removal_pending(
        &self,
        id: AccountId,
        pending: bool,
    ) -> Result<Account, StoreError> {
        self.call(move |connection, path| {
            accounts::set_removal_pending(connection, path, id, pending)
        })
        .await
    }

    /// Puts the accounts in the order of `order` (first is first) and returns them in it. The
    /// order names every account, those with a pending removal included.
    ///
    /// # Errors
    ///
    /// [`StoreError::OrderMismatch`] when `order` does not name every account exactly once (an
    /// account was added or removed since the list was read); nothing is changed. The write
    /// errors of [`Store::add_account`].
    pub async fn reorder_accounts(
        &self,
        order: Vec<AccountId>,
    ) -> Result<Vec<Account>, StoreError> {
        self.call(move |connection, path| accounts::reorder(connection, path, &order))
            .await
    }

    /// Removes the account `id` with everything the database keeps for it (folders, messages,
    /// sync state), and returns it as it was, so the caller can remove what is kept outside the
    /// database for it (its refresh token, filed in the keyring under its
    /// [`IdentityKey`](my_mail_model::IdentityKey)). The accounts after it move up one place.
    ///
    /// The mail of an account whose removal is pending (hidden, as the core removes accounts) is
    /// deleted first in short transactions of [`PURGE_CHUNK`] messages, so a large mailbox does
    /// not hold the store, and the other accounts' lists, for seconds. If my-mail stops in
    /// between, the account is still pending and its removal is finished at the next start.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn remove_account(&self, id: AccountId) -> Result<Account, StoreError> {
        while self
            .call(move |connection, path| accounts::purge_mail(connection, path, id, PURGE_CHUNK))
            .await?
            == PURGE_CHUNK
        {}
        // Nobody undoes it any more. A large import has as many rows as the mail.
        self.step(move |db| imports::drop_of_account(db, id))
            .await?;
        self.clear_dropped().await?;
        while self.step(move |db| calendars::purge(db, id)).await? {}
        while self.step(move |db| contacts::purge(db, id)).await? {}
        let removed = self
            .call(move |connection, path| accounts::remove(connection, path, id))
            .await?;
        // The files of its messages. It is removed whatever becomes of them: those that stay are
        // found by the clean-up at the next start.
        if let Err(error) = self.drop_loose_contents().await {
            tracing::warn!(%error, "the files of a removed account are left for the clean-up");
        }
        Ok(removed)
    }

    /// Makes the addresses the account `id` receives mail at its own address and `aliases`
    /// (the addresses the provider lists for the user), and returns how many there are now. The
    /// "To me" filter looks for these among a message's To and Cc recipients, ignoring ASCII
    /// case. An account always has its own address, from the moment it is added.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn set_account_addresses(
        &self,
        id: AccountId,
        aliases: Vec<EmailAddress>,
    ) -> Result<usize, StoreError> {
        self.call(move |connection, path| accounts::set_addresses(connection, path, id, &aliases))
            .await
    }

    /// Every folder of the account `account`, in the order they were first synced; the folder
    /// pane's order is [`folder_tree`](my_mail_model::folder_tree)'s. An unknown account has
    /// none.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when a stored folder cannot be read, and the errors of
    /// [`Store::accounts`].
    pub async fn folders(&self, account: AccountId) -> Result<Vec<Folder>, StoreError> {
        self.call(move |connection, path| folders::list(connection, path, account))
            .await
    }

    /// The folder `id`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn folder(&self, id: FolderId) -> Result<Option<Folder>, StoreError> {
        self.call(move |connection, path| folders::get(connection, path, id))
            .await
    }

    /// Where the folder sync of `account` stands: the cursor to go on from, and whether a full
    /// pass is under way. A sync that never ran has the default state (no cursor).
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when the stored state cannot be read, and the errors of
    /// [`Store::accounts`].
    pub async fn folder_sync_state(&self, account: AccountId) -> Result<SyncState, StoreError> {
        self.call(move |connection, path| folders::sync_state(connection, path, account))
            .await
    }

    /// Applies a page of the folder delta of `account` in one transaction, with the cursor it
    /// ends at: folders are added, changed or removed (with their messages), and when the page
    /// ends a full pass, the folders the pass did not see are removed too.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account; nothing is changed. The write
    /// errors of [`Store::add_account`].
    pub async fn apply_folder_page(
        &self,
        account: AccountId,
        page: FolderPage,
    ) -> Result<FoldersApplied, StoreError> {
        self.call(move |connection, path| {
            folders::apply(connection, path, account, page, Timestamp::now())
        })
        .await
    }

    /// Starts the folder sync of `account` over, as the server asks when its delta link
    /// expired: the next page starts a full pass, which keeps every folder it sees (with its id
    /// and its messages) and removes the others when it ends.
    ///
    /// # Errors
    ///
    /// As [`Store::apply_folder_page`].
    pub async fn restart_folder_sync(&self, account: AccountId) -> Result<(), StoreError> {
        self.call(move |connection, path| folders::restart_sync(connection, path, account))
            .await
    }

    /// Where the message sync of `folder` stands (see [`Store::folder_sync_state`]).
    ///
    /// # Errors
    ///
    /// As [`Store::folder_sync_state`].
    pub async fn message_sync_state(&self, folder: FolderId) -> Result<SyncState, StoreError> {
        self.call(move |connection, path| messages::sync_state(connection, path, folder))
            .await
    }

    /// Which of `server_ids` are in `folder` here: the sync engine asks before it stores a page
    /// of the folder, so an update of any other message is fetched whole instead
    /// ([`MessageChange::Update`](crate::MessageChange::Update) never stores half a message). One
    /// that is here in another folder is not among them: what changed in it over there is not in
    /// the update.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn known_messages(
        &self,
        folder: FolderId,
        server_ids: Vec<ServerId>,
    ) -> Result<Vec<ServerId>, StoreError> {
        self.call(move |connection, path| messages::known(connection, path, folder, &server_ids))
            .await
    }

    /// Applies a page of the message delta of `folder` in one transaction, with the cursor it
    /// ends at: messages are added, changed (and moved here from another folder of the account)
    /// or removed from the folder, and when the page ends a full pass, the folder's messages the
    /// pass did not see are removed too.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`] when there is no such folder; nothing is changed. The
    /// write errors of [`Store::add_account`].
    pub async fn apply_message_page(
        &self,
        folder: FolderId,
        page: MessagePage,
    ) -> Result<MessagesApplied, StoreError> {
        self.call(move |connection, path| {
            messages::apply(connection, path, folder, page, Timestamp::now())
        })
        .await
    }

    /// The messages of `folder` that are missing (see
    /// [`MessageChange::Missing`](crate::MessageChange::Missing)) and due to be asked for again at `now`, the longest
    /// waiting first, at most `limit`.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn missing_messages(
        &self,
        folder: FolderId,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<MissingMessage>, StoreError> {
        self.call(move |connection, path| missing::due(connection, path, folder, now, limit))
            .await
    }

    /// Starts the message sync of `folder` over (see [`Store::restart_folder_sync`]): messages
    /// keep their ids, and those the server no longer lists are removed when the pass ends.
    ///
    /// # Errors
    ///
    /// As [`Store::apply_message_page`].
    pub async fn restart_message_sync(&self, folder: FolderId) -> Result<(), StoreError> {
        self.call(move |connection, path| messages::restart_sync(connection, path, folder))
            .await
    }

    /// The message `id` as the list shows it, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRow`] when the stored message cannot be read, and the errors of
    /// [`Store::accounts`].
    pub async fn message(&self, id: MessageId) -> Result<Option<MessageSummary>, StoreError> {
        self.call(move |connection, path| messages::summary(connection, path, id))
            .await
    }

    /// Which accounts sort their mail into Focused and Other, every account in order. All mail of
    /// one that does not is Focused in every list.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn sorts_focused(&self) -> Result<Vec<(AccountId, bool)>, StoreError> {
        self.call(|connection, path| accounts::sorts_focused(connection, path))
            .await
    }

    /// Says whether the account `id` sorts its mail into Focused and Other.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of
    /// [`Store::add_account`].
    pub async fn set_sorts_focused(&self, id: AccountId, sorts: bool) -> Result<(), StoreError> {
        self.call(move |connection, path| accounts::set_sorts_focused(connection, path, id, sorts))
            .await
    }

    /// How many rows the list `view` has: conversations or messages, as it shows them.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`] when the list is a folder that is gone, and the errors of
    /// [`Store::accounts`].
    pub async fn list_count(&self, view: ListView) -> Result<u32, StoreError> {
        self.call(move |connection, path| list::count(connection, path, &view))
            .await
    }

    /// A window of the list `view`: at most `limit` rows from `start`, in the list's order, and
    /// whether rows come before and after them. Reading on from a row
    /// ([`WindowStart::After`], [`WindowStart::Before`]) costs the same anywhere in the list; an
    /// offset costs more the deeper it goes, so jumps past the middle are best read with
    /// [`WindowStart::OffsetFromEnd`].
    ///
    /// # Errors
    ///
    /// [`StoreError::WindowTooLarge`] when `limit` is over [`MAX_WINDOW`](crate::MAX_WINDOW),
    /// [`StoreError::RowKeyMismatch`] when `start` is a row of a list sorted another way, and
    /// the errors of [`Store::list_count`] and [`Store::message`].
    pub async fn list_window(
        &self,
        view: ListView,
        start: WindowStart,
        limit: usize,
    ) -> Result<Window, StoreError> {
        self.call(move |connection, path| list::window(connection, path, &view, &start, limit))
            .await
    }

    /// A window of the messages behind one row of the list `view`: those of `conversation` that
    /// the list holds (its folder, filter and Focused/Other), in the list's order, the row's own
    /// message among them. Empty when the conversation is not in the list (any more), or when
    /// the list shows messages.
    ///
    /// # Errors
    ///
    /// As [`Store::list_window`].
    pub async fn conversation_window(
        &self,
        view: ListView,
        conversation: ConversationKey,
        start: WindowStart,
        limit: usize,
    ) -> Result<ConversationWindow, StoreError> {
        self.call(move |connection, path| {
            list::conversation_window(connection, path, &view, &conversation, &start, limit)
        })
        .await
    }

    /// The conversations `messages` are in now, as a list of `scope` shows them, each once. Under a label also those of messages that don't
    /// have it, as they may have had it a moment ago.
    ///
    /// # Errors
    ///
    /// As [`Store::message`].
    pub async fn conversations_of(
        &self,
        scope: ListScope,
        messages: Vec<MessageId>,
    ) -> Result<Vec<ConversationKey>, StoreError> {
        self.call(move |connection, path| {
            list::conversations_of(connection, path, scope, &messages)
        })
        .await
    }

    /// The folders the user put among the favourites, in the order they were added.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn favourites(&self) -> Result<Vec<FolderId>, StoreError> {
        self.call(|connection, path| pane::favourites(connection, path))
            .await
    }

    /// Puts `folder` after the other favourites, or takes it out of them. Doing it again changes
    /// nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`], and the errors of [`Store::add_account`].
    pub async fn set_favourite(&self, folder: FolderId, favourite: bool) -> Result<(), StoreError> {
        self.call(move |connection, path| pane::set_favourite(connection, path, folder, favourite))
            .await
    }

    /// Two favourites change places; nothing happens when one is not among them.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::add_account`].
    pub async fn swap_favourites(&self, one: FolderId, other: FolderId) -> Result<(), StoreError> {
        self.call(move |connection, path| pane::swap_favourites(connection, path, one, other))
            .await
    }

    /// The accounts and folders the user collapsed in the folder pane.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn collapsed(&self) -> Result<Collapsed, StoreError> {
        self.call(|connection, path| pane::collapsed(connection, path))
            .await
    }

    /// Collapses or expands a row of the folder pane.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] or [`StoreError::FolderNotFound`] when the row is gone, and the
    /// errors of [`Store::add_account`].
    pub async fn set_collapsed(&self, row: PaneRow, collapsed: bool) -> Result<(), StoreError> {
        self.call(move |connection, path| pane::set_collapsed(connection, path, row, collapsed))
            .await
    }

    /// The counts of every folder of `account` and of the account's collapsed row.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn account_counts(&self, account: AccountId) -> Result<AccountCounts, StoreError> {
        self.call(move |connection, path| list::account_counts(connection, path, account))
            .await
    }

    /// The counts of the favourites: All inboxes, Flagged and Drafts.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn favourite_counts(&self) -> Result<FavouriteCounts, StoreError> {
        self.call(list::favourite_counts).await
    }

    // ----- What the user does (`actions/`) -----

    /// What is known about the messages of `chosen`.
    ///
    /// # Errors
    ///
    /// As [`Store::list_count`].
    pub async fn describe(&self, chosen: Chosen) -> Result<ChosenFacts, StoreError> {
        self.step(move |db| actions::describe(db, &chosen)).await
    }

    /// The messages of `chosen`, by id; `None` when there are more than `most`, or one of them is only on this computer.
    ///
    /// # Errors
    ///
    /// As [`Store::list_count`].
    pub async fn name_chosen(
        &self,
        chosen: Chosen,
        most: usize,
    ) -> Result<Option<Vec<MessageId>>, StoreError> {
        self.step(move |db| actions::name(db, &chosen, most)).await
    }

    /// Does `action` to the messages of `chosen`: at once here, and kept for the server until it
    /// has it ([`Store::next_work`]). Deleting for good is not done but answered with the
    /// [`Acted::ask`] to confirm.
    ///
    /// # Errors
    ///
    /// As [`Store::list_count`] and [`Store::add_account`]; nothing is changed then.
    pub async fn act(&self, chosen: Chosen, action: MailAction) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::act(db, &chosen, &action, Timestamp::now()))
            .await
    }

    /// Deletes for good what the user confirmed: exactly the messages the question was about, as
    /// far as they are still where they were.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn delete_forever(&self, deletion: Deletion) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::delete_forever(db, &deletion))
            .await
    }

    /// Marks everything in `scope` as read, what is still being read included.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn mark_all_read(&self, scope: ListScope) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::mark_all_read(db, scope, Timestamp::now()))
            .await
    }

    /// Marks everything in every folder of `account` as read, what is still being read included.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn mark_account_read(&self, account: AccountId) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::mark_account_read(db, account, Timestamp::now()))
            .await
    }

    /// Moves everything in `folder` to Deleted Items; in Deleted Items and Junk Email, asks to
    /// delete it for good.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`], and as [`Store::act`].
    pub async fn empty_folder(&self, folder: FolderId) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::empty(db, folder, Timestamp::now()))
            .await
    }

    /// Creates a folder in `parent` (`None`: at the top) and moves `then_move` into it, in one
    /// step. It can be used at once.
    ///
    /// # Errors
    ///
    /// As [`Store::act`]. What is wrong with the folder is in the answer.
    pub async fn create_folder(
        &self,
        account: AccountId,
        parent: Option<FolderId>,
        name: String,
        then_move: Option<Chosen>,
    ) -> Result<Result<(FolderId, Acted), FolderProblem>, StoreError> {
        self.durable_step(move |db| {
            let now = Timestamp::now();
            actions::create_folder(db, account, parent, &name, then_move.as_ref(), now)
        })
        .await
    }

    /// Renames `folder`.
    ///
    /// # Errors
    ///
    /// As [`Store::create_folder`].
    pub async fn rename_folder(
        &self,
        folder: FolderId,
        name: String,
    ) -> Result<Result<Acted, FolderProblem>, StoreError> {
        self.durable_step(move |db| actions::change_folder(db, folder, Rearranged::Named(&name)))
            .await
    }

    /// Moves `folder` into `parent` (`None`: to the top).
    ///
    /// # Errors
    ///
    /// As [`Store::create_folder`].
    pub async fn move_folder(
        &self,
        folder: FolderId,
        parent: Option<FolderId>,
    ) -> Result<Result<Acted, FolderProblem>, StoreError> {
        self.durable_step(move |db| actions::change_folder(db, folder, Rearranged::Into(parent)))
            .await
    }

    /// Moves `folder` to Deleted Items; inside it, asks to delete it for good.
    ///
    /// # Errors
    ///
    /// As [`Store::create_folder`].
    pub async fn delete_folder(
        &self,
        folder: FolderId,
    ) -> Result<Result<Acted, FolderProblem>, StoreError> {
        self.durable_step(move |db| actions::delete_folder(db, folder))
            .await
    }

    /// The categories of `account`'s list, by name.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn categories(&self, account: AccountId) -> Result<Vec<ListedCategory>, StoreError> {
        self.step(move |db| organise::categories(db, &account.to_string()))
            .await
    }

    /// Adds a category to `account`'s list and gives it to `add_to`, in one step.
    ///
    /// # Errors
    ///
    /// As [`Store::act`]. What is wrong with the category is in the answer.
    pub async fn create_category(
        &self,
        account: AccountId,
        name: String,
        colour: CategoryColour,
        add_to: Option<Chosen>,
    ) -> Result<Result<Acted, CategoryProblem>, StoreError> {
        self.durable_step(move |db| {
            let now = Timestamp::now();
            actions::create_category(db, account, &name, colour, add_to.as_ref(), now)
        })
        .await
    }

    /// Gives a category another colour, or takes it off the list (`None`). Messages keep its
    /// name.
    ///
    /// # Errors
    ///
    /// As [`Store::create_category`].
    pub async fn change_category(
        &self,
        account: AccountId,
        name: CategoryName,
        colour: Option<CategoryColour>,
    ) -> Result<Result<Acted, CategoryProblem>, StoreError> {
        self.durable_step(move |db| actions::change_category(db, account, &name, colour))
            .await
    }

    /// Sends future mail from the senders of `step`'s messages where the step put those, as a
    /// part of the step. Answers how many senders.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn always_for_sender(&self, step: StepId) -> Result<u32, StoreError> {
        self.durable_step(move |db| actions::always_for_sender(db, step))
            .await
    }

    /// Takes back `step`, or the newest one. `None` when it is not in the history (any more).
    /// Only what still is as the step left it is taken back.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn undo(&self, step: Option<StepId>) -> Result<Option<Undone>, StoreError> {
        self.durable_step(move |db| actions::undo(db, step)).await
    }

    /// Does again what failed of `step`.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn try_again(&self, step: StepId) -> Result<Acted, StoreError> {
        self.durable_step(move |db| actions::try_again(db, step, Timestamp::now()))
            .await
    }

    /// The newest step that can be undone.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn undoable(&self) -> Result<Option<HistoryStep>, StoreError> {
        self.step(steps::newest).await
    }

    /// Forgets the undo history: it is of one run.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn clear_history(&self) -> Result<(), StoreError> {
        self.step(steps::new_run).await
    }

    /// What failed for good and the user was not told of ([`Store::failure_was_told`]), one failure for each step, the oldest first, once
    /// nothing of the step is on its way.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn failures(&self) -> Result<Vec<StepFailure>, StoreError> {
        self.step(steps::untold).await
    }

    /// The user knows that `step` failed.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn failure_was_told(&self, step: StepId) -> Result<(), StoreError> {
        self.step(move |db| steps::was_told(db, step)).await
    }

    /// [`Store::failures`], and each of them was told with that.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn take_failures(&self) -> Result<Vec<StepFailure>, StoreError> {
        self.step(steps::failures).await
    }

    /// How many steps have something the server does not have yet; without those of an account that is
    /// being removed.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn waiting_steps(&self) -> Result<u32, StoreError> {
        self.step(steps::waiting).await
    }

    /// The folder the snoozed messages of `account` wait in, and the folders last moved to.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn action_folders(
        &self,
        account: AccountId,
    ) -> Result<(Option<FolderId>, Vec<FolderId>), StoreError> {
        self.step(move |db| {
            let account = account.to_string();
            let snoozed = organise::snoozed_folder(db, &account)?;
            Ok((
                snoozed.and_then(FolderId::from_raw),
                actions::recent_folders(db, &account)?,
            ))
        })
        .await
    }

    /// The folder for snoozed messages of `account`, where it is ours: my-mail made it, or put messages into it that sleep. The user can have a folder
    /// of that name, which is theirs. `None` before the server has it.
    ///
    /// # Errors
    ///
    /// As [`Store::folders`].
    pub async fn own_snoozed_folder(
        &self,
        account: AccountId,
    ) -> Result<Option<ServerId>, StoreError> {
        self.step(move |db| organise::own_snoozed_folder(db, &account.to_string()))
            .await
    }

    /// Brings the snoozed messages back whose time has come at `now`.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn wake(&self, now: Timestamp) -> Result<Touched, StoreError> {
        self.durable_step(move |db| snooze::wake(db, now)).await
    }

    /// When the next snoozed message comes back.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn next_wake(&self) -> Result<Option<Timestamp>, StoreError> {
        self.step(snooze::next).await
    }

    // ----- What goes to the server (`actions/queue.rs`) -----

    /// The next thing to do on the server for `account`, noted as under way: when nothing is
    /// reported about it, it is asked for before anything is sent again. One at a time.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn next_work(
        &self,
        account: AccountId,
        now: Timestamp,
    ) -> Result<Option<Work>, StoreError> {
        self.durable_step(move |db| queue::next(db, &account.to_string(), now))
            .await
    }

    /// When something of `account` that was put off is to be tried again. `now` is the time [`Store::next_work`] was asked with and had nothing: what
    /// becomes due between two readings of the clock would be in neither answer.
    ///
    /// # Errors
    ///
    /// As [`Store::accounts`].
    pub async fn next_retry(
        &self,
        account: AccountId,
        now: Timestamp,
    ) -> Result<Option<Timestamp>, StoreError> {
        self.step(move |db| queue::next_retry(db, &account.to_string(), now))
            .await
    }

    /// Reports on [`Work::Messages`]: one [`Sent`](crate::Sent) for each [`Send`](crate::Send), and whether the server was busy or away.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn messages_sent(
        &self,
        report: impl Into<MessagesReport>,
        now: Timestamp,
    ) -> Result<Touched, StoreError> {
        let report = report.into();
        self.touching(move |db, touched| {
            queue::sent(db, &report.outcomes, report.stopped, now, touched)
        })
        .await
    }

    /// Reports on [`Work::Ask`]: how the server has a message.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn learn(
        &self,
        account: AccountId,
        server_id: ServerId,
        answer: Answer,
        now: Timestamp,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| {
            queue::learn(db, account, &server_id, &answer, now, touched)
        })
        .await
    }

    /// Reports on [`Work::Ask`]: the message is not where it was, and nobody can say where it is, or which of several it is. It is asked
    /// for again in a while. When the server said that it left its folder, this ends after ten times: what was still to be done to it is
    /// among [`Store::take_failures`], and it goes. Where it is, the sync brings it.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn not_found(
        &self,
        account: AccountId,
        server_id: ServerId,
        now: Timestamp,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| queue::not_found(db, account, &server_id, now, touched))
            .await
    }

    /// Reports on [`Work::Ask`]: the server failed to say, and is asked again in a while.
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn ask_later(
        &self,
        account: AccountId,
        server_id: ServerId,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| queue::ask_later(db, account, &server_id, now))
            .await
    }

    /// Reports on one of [`Work::Deletions`].
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn message_deleted(
        &self,
        account: AccountId,
        server_id: ServerId,
        result: DeletionResult,
        now: Timestamp,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| {
            queue::deleted(db, account, &server_id, &result, now, touched)
        })
        .await
    }

    /// Reports on [`Work::Folder`].
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn folder_sent(
        &self,
        folder: FolderId,
        result: FolderResult,
        now: Timestamp,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| organise::folder_done(db, folder, result, now, touched))
            .await
    }

    /// Reports on [`Work::Category`].
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn category_sent(
        &self,
        account: AccountId,
        name: CategoryName,
        result: CategoryResult,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| organise::category_done(db, &account.to_string(), &name, result, now))
            .await
    }

    /// Takes the server's whole list of categories. Answers whether what is shown changed.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], and as [`Store::act`].
    pub async fn set_categories(
        &self,
        account: AccountId,
        list: Vec<RemoteCategory>,
    ) -> Result<bool, StoreError> {
        self.step(move |db| {
            folders::require_account(db.connection, db.path, account)?;
            organise::heard_categories(db, &account.to_string(), &list)
        })
        .await
    }

    /// What the user did at `before` or earlier and has not reached its server yet, by accounts, the longest wait first.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_since(&self, before: Timestamp) -> Result<Vec<LongWait>, StoreError> {
        self.call(move |connection, path| pace::waiting_since(Db::new(connection, path), before))
            .await
    }

    /// Reports on [`Work::Sender`].
    ///
    /// # Errors
    ///
    /// As [`Store::act`].
    pub async fn sender_sent(
        &self,
        account: AccountId,
        work: SenderWork,
        result: SenderResult,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.step(move |db| organise::sender_done(db, &account.to_string(), &work, result, now))
            .await
    }

    /// Runs `work` in one transaction on the store's thread.
    pub(crate) async fn step<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: std::marker::Send + 'static,
        F: FnOnce(Db<'_>) -> Result<T, StoreError> + std::marker::Send + 'static,
    {
        self.call(move |connection, path| actions::transaction(connection, path, work))
            .await
    }

    /// As [`Store::step`], and on the disk when it is answered: what only this computer knows (what the
    /// user did, a time to come back at) and what the server is about to be asked, which decides what is
    /// known about it after a power cut. What the server said can be asked for again.
    pub(crate) async fn durable_step<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: std::marker::Send + 'static,
        F: FnOnce(Db<'_>) -> Result<T, StoreError> + std::marker::Send + 'static,
    {
        self.call(move |connection, path| {
            accounts::durably(connection, path, |connection| {
                actions::transaction(connection, path, work)
            })
        })
        .await
    }

    /// As [`Store::step`], with what it touched.
    pub(crate) async fn touching<F>(&self, work: F) -> Result<Touched, StoreError>
    where
        F: FnOnce(Db<'_>, &mut Touched) -> Result<(), StoreError> + std::marker::Send + 'static,
    {
        self.step(move |db| {
            let mut touched = Touched::default();
            work(db, &mut touched)?;
            Ok(touched)
        })
        .await
    }

    /// Closes the database after the requests already sent, for every handle. Requests sent after
    /// this, through any handle, fail with [`StoreError::Closed`]. Closing a closed store does
    /// nothing.
    ///
    /// # Errors
    ///
    /// The error SQLite gave when closing the connection.
    pub async fn close(self) -> Result<(), StoreError> {
        // First: the last connection to close is the one that tidies up the write-ahead log.
        self.reader.close().await;
        self.views.close().await;
        end(&self.sender).await
    }

    /// Runs `work` on the store's thread and returns its answer.
    pub(crate) async fn call<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &Path) -> Result<T, StoreError> + Send + 'static,
    {
        ask(&self.sender, work).await
    }
}

/// Runs `work` on the thread of a database and returns its answer.
pub(crate) async fn ask<T, F>(sender: &mpsc::Sender<Message>, work: F) -> Result<T, StoreError>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection, &Path) -> Result<T, StoreError> + Send + 'static,
{
    let (reply, answer) = oneshot::channel();
    let job: Job = Box::new(move |database| {
        let result = match database {
            Some(database) => work(&mut database.connection, &database.path),
            None => Err(StoreError::Closed),
        };
        // The caller may have stopped waiting; then nobody needs the answer.
        let _ = reply.send(result);
    });
    sender
        .send(Message::Job(job))
        .await
        .map_err(|_| StoreError::Closed)?;
    answer.await.map_err(|_| StoreError::Interrupted)?
}

/// Ends the thread of a database after the requests already sent. One that has ended is fine.
pub(crate) async fn end(sender: &mpsc::Sender<Message>) -> Result<(), StoreError> {
    let (reply, answer) = oneshot::channel();
    if sender.send(Message::Close(reply)).await.is_err() {
        return Ok(());
    }
    answer.await.map_err(|_| StoreError::Interrupted)?
}

/// The store's thread: opens the database, reports how that went, then serves requests.
fn run(
    directory: &Path,
    migrations: &[&str],
    receiver: mpsc::Receiver<Message>,
    opened: oneshot::Sender<Result<DataDirectory, StoreError>>,
    wrote: &watch::Sender<u64>,
) {
    let (connection, data) =
        match panic::catch_unwind(AssertUnwindSafe(|| database::open(directory, migrations))) {
            Ok(Ok(open)) => open,
            Ok(Err(failure)) => {
                let _ = opened.send(Err(failure));
                return;
            }
            Err(_) => {
                // Dropping `opened` tells the caller: StoreError::Interrupted.
                error!("opening the mail database panicked");
                return;
            }
        };
    let path = data.given_database();
    if let Err(failure) = opened_texts::write_over_as_needed(&connection, &path) {
        let _ = opened.send(Err(failure));
        return;
    }
    if opened.send(Ok(data)).is_err() {
        // Whoever opened the store stopped waiting; there is nobody to serve.
        return;
    }
    serve(Database { connection, path }, receiver, wrote);
}

/// Handles requests until the store is closed or every handle is dropped.
pub(crate) fn serve(
    mut database: Database,
    mut receiver: mpsc::Receiver<Message>,
    wrote: &watch::Sender<u64>,
) {
    while let Some(message) = receiver.blocking_recv() {
        match message {
            Message::Job(job) => {
                handle(&mut database, job);
                let rows = database.connection.total_changes();
                wrote.send_if_modified(|known| std::mem::replace(known, rows) != rows);
            }
            Message::Close(reply) => {
                close(database, receiver, reply);
                return;
            }
        }
    }
    // Every handle is gone; dropping the connection closes it.
}

/// Runs one request. A request that panics (a bug) loses its answer, which its caller sees as
/// [`StoreError::Interrupted`]; its transaction is rolled back and the store goes on.
fn handle(database: &mut Database, job: Job) {
    if panic::catch_unwind(AssertUnwindSafe(|| job(Some(database)))).is_err() {
        error!("a request to the mail database panicked");
        if !database.connection.is_autocommit()
            && let Err(failure) = database.connection.execute_batch("ROLLBACK")
        {
            error!(error = %failure, "rolling back after the panic failed");
        }
    }
}

/// Refuses what is still queued, closes the connection and answers every caller of `close`.
fn close(
    database: Database,
    mut receiver: mpsc::Receiver<Message>,
    reply: oneshot::Sender<Result<(), StoreError>>,
) {
    receiver.close();
    let mut also_closing = Vec::new();
    while let Some(message) = receiver.blocking_recv() {
        match message {
            Message::Job(job) => job(None),
            Message::Close(reply) => also_closing.push(reply),
        }
    }
    let Database { connection, path } = database;
    let result = connection
        .close()
        .map_err(|(_, failure)| StoreError::from_sqlite(&path, failure));
    let _ = reply.send(result);
    for reply in also_closing {
        // The store is closed; how that went is the first caller's to hear.
        let _ = reply.send(Ok(()));
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{AppRegistration, IdentityKey, ObjectId, TenantId};

    use super::*;

    fn new_account(object: u8) -> NewAccount {
        let mut bytes = [0x22; 16];
        bytes[15] = object;
        NewAccount::microsoft(
            IdentityKey {
                tenant_id: TenantId::PERSONAL_ACCOUNTS,
                object_id: ObjectId::from_bytes(bytes).unwrap(),
            },
            format!("user{object}@example.com").parse().unwrap(),
            DisplayName::new("User"),
            AppRegistration::MyMail,
        )
    }

    /// The setting `synchronous` the last write ran with, when it was a durable one, and the one the
    /// connection has now. FULL is 2, NORMAL 1.
    async fn durability(store: &Store) -> (Option<i64>, i64) {
        store
            .call(|connection, path| {
                let now = connection
                    .pragma_query_value(None, "synchronous", |row| row.get(0))
                    .map_err(|error| StoreError::from_sqlite(path, error))?;
                Ok((accounts::SYNCHRONOUS.with(std::cell::Cell::take), now))
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn what_the_user_did_is_on_the_disk_when_it_is_answered() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = store.add_account(new_account(1)).await.unwrap().id;
        durability(&store).await;
        let nothing = || Chosen::Messages(Vec::new());
        let folder = FolderId::from_raw(1).unwrap();
        let step = StepId::from_raw(1).unwrap();
        let now = Timestamp::from_unix_millis(0);
        let name = || "Trips".to_owned();
        let colour = CategoryColour::NONE;
        // Whether each finds anything to do is no matter here.
        macro_rules! durable {
            ($($call:expr),+ $(,)?) => {$(
                let _ = $call.await;
                assert_eq!(durability(&store).await, (Some(2), 1), stringify!($call));
            )+};
        }
        durable!(
            store.act(nothing(), MailAction::Snooze(now)),
            store.delete_forever(Deletion::default()),
            store.mark_all_read(ListScope::AllInboxes),
            store.empty_folder(folder),
            store.create_folder(account, None, name(), None),
            store.rename_folder(folder, name()),
            store.move_folder(folder, None),
            store.delete_folder(folder),
            store.create_category(account, name(), colour, None),
            store.change_category(account, CategoryName::new("Trips").unwrap(), None),
            store.always_for_sender(step),
            store.undo(None),
            store.try_again(step),
            store.wake(now),
            store.next_work(account, now),
            store.begin_moves(account, Vec::new()),
            store.ask_import_items(imports::ImportId::new(1), Vec::new(), now),
        );
        let answer = crate::PendingAnswer {
            account,
            event: "e".parse().unwrap(),
            message: MessageId::from_raw(1).unwrap(),
            answer: crate::InvitationAnswer::Accepted,
            before: None,
            propose: None,
            comment: String::new(),
            due_at: now,
            asked_at: None,
        };
        durable!(
            store.put_answer(answer),
            store.keep_replies(account, crate::KeptReplies::default()),
            store.set_draft_answer(my_mail_model::DraftId::from_raw(1).unwrap(), None),
        );
        // Who an account is, and what it was allowed: nobody else could say it again, and the keyring goes by it.
        let mail = crate::providers::tests::some_servers("me", my_mail_model::Origin::Typed);
        let dav = my_mail_model::DavServers::default();
        durable!(
            store.set_servers(account, mail, dav.clone(), false),
            store.set_dav_servers(account, dav, false),
            store.set_capabilities(account, my_mail_model::Capabilities::MICROSOFT),
            store.set_permissions(account, my_mail_model::Permissions::default()),
            store.set_confirmed_folders(account, my_mail_model::ConfirmedFolders::default()),
        );
        // What the server said can be asked for again.
        store.waiting_steps().await.unwrap();
        store
            .ask_later(account, "m".parse().unwrap(), now)
            .await
            .unwrap();
        assert_eq!(durability(&store).await, (None, 1));
    }

    #[tokio::test]
    async fn a_full_disk_is_a_typed_error_and_nothing_is_half_written() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        // Cap the file at its current size: SQLite then reports SQLITE_FULL exactly as it does
        // when the disk is full.
        store
            .call(|connection, _| {
                let pages: i64 = connection
                    .query_row("PRAGMA page_count", [], |row| row.get(0))
                    .unwrap();
                connection
                    .pragma_update(None, "max_page_count", pages)
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        let mut added = Vec::new();
        let error = loop {
            match store
                .add_account(new_account(u8::try_from(added.len()).unwrap()))
                .await
            {
                Ok(account) => added.push(account),
                Err(error) => break error,
            }
            assert!(added.len() < 200, "the capped database never filled");
        };
        assert!(
            matches!(&error, StoreError::DiskFull { path, .. } if path == store.path()),
            "{error:?}"
        );
        assert_eq!(store.accounts().await.unwrap(), added);
    }

    #[tokio::test]
    async fn a_panicking_request_is_interrupted_and_the_store_goes_on() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let error = store
            .call::<(), _>(|connection, _| {
                connection.execute_batch("BEGIN IMMEDIATE").unwrap();
                let added = connection
                    .execute(
                        "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, \
                         registration_client_id, registration_tenant_id, added_at, position, removal_pending) \
                         VALUES ('00000000-0000-4000-8000-000000000001', \
                         'work_or_school', '11111111-2222-4333-8444-555555555555', \
                         '11111111-2222-4333-8444-555555555556', 'a@example.com', '', NULL, \
                         NULL, 0, 0, 0)",
                        [],
                    )
                    .unwrap();
                assert_eq!(added, 1);
                panic!("a bug in a request");
            })
            .await
            .unwrap_err();
        assert!(matches!(error, StoreError::Interrupted), "{error:?}");
        // The half-done write was rolled back and the store still answers.
        assert_eq!(store.accounts().await.unwrap(), []);
        store.add_account(new_account(1)).await.unwrap();
        assert_eq!(store.accounts().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_panic_outside_a_transaction_needs_no_rollback() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let error = store
            .call::<(), _>(|_, _| panic!("a bug before any write"))
            .await
            .unwrap_err();
        assert!(matches!(error, StoreError::Interrupted));
        assert_eq!(store.accounts().await.unwrap(), []);
    }

    #[tokio::test]
    async fn opening_with_a_broken_migration_reports_it() {
        let directory = tempfile::tempdir().unwrap();
        let error = Store::open_with(directory.path().to_path_buf(), &["NOT SQL"])
            .await
            .unwrap_err();
        assert!(matches!(error, StoreError::Sqlite { .. }), "{error:?}");
    }
}
