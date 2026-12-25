//! What the interface asks about mail and what it is told: the values of the mail commands and
//! events. Plain data the bridge copies into its models; every word shown is the interface's own
//! (`docs/DESIGN.md` §3.1).
//!
//! `Debug` shows no name, address or subject: those are types of the mail model that redact
//! themselves.

use my_mail_model::{
    AccountId, ConversationKey, FolderId, FolderName, FolderRole, ListView, MessageId,
};
use my_mail_store::{ConversationWindow, FavouriteCounts, PaneRow, Window, WindowStart};
use my_mail_sync::SyncStatus;

use super::actions::{ActionCommand, ActionEvent};

/// The interface's name for a list it opened. It picks a new number for every
/// [`MailCommand::OpenList`], so an answer for a list it has left is told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListId(pub u64);

/// What the interface asks about mail.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MailCommand {
    /// Tell everything again: each account's folders ([`MailEvent::Folders`]) and sync
    /// ([`MailEvent::Sync`]), and the favourites ([`MailEvent::Favourites`]).
    Query,
    /// Show a list; it replaces the open one. Answered with [`MailEvent::ListChanged`] (whose
    /// change is [`ListChange::Everything`]), or with [`MailEvent::ListClosed`] when it cannot be
    /// shown. Its folders are read before the others and checked often while it is open.
    ///
    /// Another filter, sort, grouping or Focused/Other tab is another list.
    OpenList {
        /// The interface's name for it.
        list: ListId,
        /// What it shows.
        view: ListView,
    },
    /// The list is no longer shown. Ignored when it is not the open one.
    CloseList {
        /// The list.
        list: ListId,
    },
    /// Read a window of the open list. Always answered, with [`MailEvent::Window`].
    RequestWindow {
        /// The list.
        list: ListId,
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// Where the window starts.
        start: WindowStart,
        /// How many rows it holds at most ([`MAX_WINDOW`](my_mail_store::MAX_WINDOW); more are
        /// cut to that).
        limit: usize,
    },
    /// Read the messages of a conversation the open list shows as one row, to show them under it.
    /// Always answered, with [`MailEvent::Conversation`]. They are the ones the list holds (its
    /// filter and Focused/Other tab), in the list's order, the row's own message among them:
    /// together as many as the row's
    /// [`ConversationSummary::count`](my_mail_model::ConversationSummary::count).
    RequestConversation {
        /// The list.
        list: ListId,
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The conversation: the folder and the conversation of the row's message.
        conversation: ConversationKey,
        /// Where the window starts, among the conversation's messages.
        start: WindowStart,
        /// How many messages it holds at most (cut to [`MAX_WINDOW`](my_mail_store::MAX_WINDOW)).
        limit: usize,
    },
    /// Collapse or expand an account or a folder of the folder pane. Kept between runs. Answered
    /// with [`MailEvent::Folders`]; ignored when the row is gone.
    SetCollapsed {
        /// The row.
        row: PaneRow,
        /// Collapsed, or expanded.
        collapsed: bool,
    },
    /// Put a folder at the end of the favourites, or take it out. Kept between runs. Answered
    /// with [`MailEvent::Favourites`]; ignored when the folder is gone.
    SetFavourite {
        /// The folder.
        folder: FolderId,
        /// In the favourites, or not.
        favourite: bool,
    },
    /// Two favourites change places. Kept between runs. Answered with [`MailEvent::Favourites`];
    /// ignored when one of them is none (any more).
    SwapFavourites {
        /// One folder.
        one: FolderId,
        /// The other.
        other: FolderId,
    },
    /// Which accounts sort their mail into Focused and Other. Answered with
    /// [`MailEvent::Focused`].
    QueryFocused,
    /// Sort an account's mail into Focused and Other, or show it together. Kept between runs.
    /// Answered with [`MailEvent::Focused`]; ignored when the account is gone.
    SetFocused {
        /// The account.
        account: AccountId,
        /// Sort it.
        on: bool,
    },
    /// Something the user does to mail.
    Do(ActionCommand),
    /// Check every account for new mail now.
    Refresh,
}

/// What the interface is told about mail.
///
/// Changes are gathered: however fast mail comes in, each kind of event comes a few times per
/// second at most, with the newest state. What is told is already in the store, so a window
/// requested after an event shows at least what the event told.
///
/// When an account is removed there is no event of its own here: it is no longer in
/// [`Event::Accounts`](crate::Event::Accounts), and its folders and sync go with it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MailEvent {
    /// An account's folders, or their counts, changed. The whole tree, in the pane's order.
    Folders(AccountFolders),
    /// The favourites, or their counts, changed.
    Favourites(Favourites),
    /// The open list was opened, or something in it changed.
    ListChanged(ListUpdate),
    /// The open list cannot be shown any more, or could not be opened.
    ListClosed {
        /// The list.
        list: ListId,
        /// Why.
        reason: ListClosed,
    },
    /// A window that was asked for.
    Window(WindowAnswer),
    /// The messages of a conversation that were asked for.
    Conversation(ConversationAnswer),
    /// What came of what the user did.
    Did(ActionEvent),
    /// How an account's sync stands changed.
    Sync(AccountSync),
    /// Which accounts sort their mail into Focused and Other, in the accounts' order.
    Focused(Vec<(AccountId, bool)>),
}

impl MailEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Folders(_) => "Mail::Folders",
            Self::Favourites(_) => "Mail::Favourites",
            Self::ListChanged(_) => "Mail::ListChanged",
            Self::ListClosed { .. } => "Mail::ListClosed",
            Self::Window(_) => "Mail::Window",
            Self::Conversation(_) => "Mail::Conversation",
            Self::Did(event) => event.kind(),
            Self::Sync(_) => "Mail::Sync",
            Self::Focused(_) => "Mail::Focused",
        }
    }
}

/// An account's folders as the folder pane shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountFolders {
    /// The account.
    pub account: AccountId,
    /// The folders in the pane's order, each followed by its subfolders. Hidden folders are left
    /// out, and those under a collapsed one are here all the same. Empty until the account's
    /// folder list was read for the first time.
    pub rows: Vec<FolderRow>,
    /// Whether the user collapsed the account.
    pub collapsed: bool,
    /// What the account's row shows when it is collapsed: the unread messages of its Inbox.
    pub collapsed_unread: u32,
    /// The folder its snoozed messages wait in, once there is one.
    pub snoozed: Option<FolderId>,
    /// The folders messages were last moved to, the latest first.
    pub recent: Vec<FolderId>,
    /// Whether its mail is sorted into Focused and Other: its server does that, and the user didn't switch it off.
    pub sorts_focused: bool,
}

/// One folder of the folder pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    /// The folder; a list of it is opened with
    /// [`ListScope::Folder`](my_mail_model::ListScope::Folder).
    pub id: FolderId,
    /// Its name, the server's.
    pub name: FolderName,
    /// Its role, which decides its icon and the count it shows
    /// ([`FolderRole::count_shown`]).
    pub role: FolderRole,
    /// How many folders it is under: 0 at the top.
    pub depth: usize,
    /// Whether the rows right after it are its subfolders (it gets a chevron).
    pub has_children: bool,
    /// Whether the user collapsed it: its subfolders are not shown.
    pub collapsed: bool,
    /// Its unread messages.
    pub unread: u32,
    /// All its messages.
    pub total: u32,
    /// Whether all its messages are stored here. Until then the counts are the server's, and a
    /// list of it still grows.
    pub loaded: bool,
}

/// The top of the folder pane: the three favourites every user has (All inboxes, Flagged and
/// Drafts, opened with [`ListScope`](my_mail_model::ListScope)'s variants of those names), and the
/// folders the user added.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Favourites {
    /// The counts of the three.
    pub counts: FavouriteCounts,
    /// The folders, in the order they were added. Folders of accounts that are not shown are left
    /// out until the account is back.
    pub folders: Vec<FavouriteFolder>,
}

/// A folder among the favourites. Its counts are those of its [`FolderRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavouriteFolder {
    /// The folder.
    pub id: FolderId,
    /// The account it belongs to.
    pub account: AccountId,
    /// Its name, the server's.
    pub name: FolderName,
    /// Its role ([`FolderRole::count_shown`]).
    pub role: FolderRole,
    /// Its unread messages.
    pub unread: u32,
    /// All its messages.
    pub total: u32,
}

/// What a list holds altogether.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListState {
    /// How many rows the list has, with its filter, tab and grouping.
    pub rows: u32,
    /// How many messages its folders have, whatever the filter and the tab ("Inbox · 214
    /// messages, 7 unread"). For Flagged, the flagged messages.
    pub messages: u32,
    /// How many of [`ListState::messages`] are unread.
    pub unread: u32,
    /// In a list of the Focused or the Other tab, the unread messages under Other ("Other · 3").
    pub other_unread: Option<u32>,
    /// Whether a folder of it is still being read for the first time: an empty list then shows
    /// placeholders, not "You're all caught up".
    pub loading: bool,
}

/// The open list, and what changed in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListUpdate {
    /// The list.
    pub list: ListId,
    /// What it holds now. While mail comes in, it can already count messages that the next
    /// update names.
    pub state: ListState,
    /// What changed since the last update.
    pub change: ListChange,
    /// In a list of conversations, those the added and changed messages are in now. An expanded
    /// conversation has to be read again ([`MailCommand::RequestConversation`]) when it is one of
    /// these, when a message shown in it is among the changed or removed ones, when its row's
    /// count is no longer the number of its messages, and after [`ListChange::Everything`]
    /// (nothing is named then). Some may not be in the list: the messages were moved elsewhere.
    pub conversations: Vec<ConversationKey>,
}

/// Which messages of the open list's folders changed. Whether each one is in the list, and at
/// which row, is in the windows read after this: a message that was read, for example, leaves a
/// list of unread ones. In a list of conversations the ids are the messages', not the rows'.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListChange {
    /// Anything may have changed: read the rows shown again. Rows keep their identity (their
    /// message's id), so the selection and the place in the list can be kept.
    Everything,
    /// Only these messages; all empty when only [`ListUpdate::state`] changed.
    Messages {
        /// New in the list's folders.
        added: Vec<MessageId>,
        /// Written again: read, flagged, edited, or moved to another folder.
        changed: Vec<MessageId>,
        /// Gone.
        removed: Vec<MessageId>,
    },
}

/// Why a list was closed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ListClosed {
    /// Its folder is gone, or the folder's account was removed: show another one.
    FolderGone,
    /// The mail database failed.
    Storage {
        /// The technical detail.
        details: String,
    },
}

/// The answer to a [`MailCommand::RequestWindow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowAnswer {
    /// The list.
    pub list: ListId,
    /// The request's number.
    pub request: u64,
    /// The rows, or why there are none.
    pub result: Result<Window, WindowProblem>,
}

/// The answer to a [`MailCommand::RequestConversation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationAnswer {
    /// The list.
    pub list: ListId,
    /// The request's number.
    pub request: u64,
    /// The conversation.
    pub conversation: ConversationKey,
    /// Its messages, or why there are none. No messages: the conversation is not in the list any
    /// more.
    pub result: Result<ConversationWindow, WindowProblem>,
}

/// Why a window could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowProblem {
    /// The list is not open (any more).
    ListClosed,
    /// The window starts at a row of a list sorted another way.
    BadStart,
    /// The mail database failed.
    Storage {
        /// The technical detail.
        details: String,
    },
}

/// How an account's sync stands, for the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountSync {
    /// The account.
    pub account: AccountId,
    /// How it stands.
    pub status: SyncStatus,
}
