//! What an engine tells its owner: what changed in the store, and how the account's sync stands
//! (everything the status bar of DESIGN §3.1 shows).

use my_mail_model::{FolderId, MessageId, Timestamp};
use my_mail_store::Touched;

/// Whether the computer is online, as far as the desktop says (the freedesktop `NetworkMonitor`
/// portal, which the core follows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Connectivity {
    /// Nothing tells: no bus, no portal, or it went away. The engine then finds out by trying.
    #[default]
    Unknown,
    /// There is no full network.
    Offline,
    /// There is a full network.
    Online,
}

/// Something an engine did or found, for its owner. What it says is already in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// The account's folders changed.
    Folders(FolderChanges),
    /// Messages of a folder changed, or of a mailbox that is followed as a whole.
    Messages(MessageChanges),
    /// The account's own addresses were read again: the "To me" filter may match other messages.
    Addresses,
    /// Something the user changed reached the server, or came back from it refused, and this is
    /// what it touched here. Also sent when it touched nothing: how many changes wait, and what
    /// failed, may be different now.
    Sent(Touched),
    /// The account's list of categories changed.
    Categories,
    /// How the account's sync stands changed.
    Status(SyncStatus),
    /// Microsoft refuses the account's sign-in: the engine has stopped asking until its owner
    /// replaces it after a new sign-in.
    SignInAgain {
        /// What a Conditional Access challenge asked the next sign-in for (the challenge's
        /// `claims`, as Microsoft sent it), if that was the reason.
        claims: Option<String>,
    },
}

/// Which folders a folder round changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderChanges {
    /// New folders.
    pub added: Vec<FolderId>,
    /// Folders written again (renamed, moved, or with new counts).
    pub changed: Vec<FolderId>,
    /// Folders gone, with their messages.
    pub removed: Vec<FolderId>,
}

/// Which messages a page changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageChanges {
    /// The folder the page was of. Where a mailbox is followed as a whole, every folder whose list may show something else,
    /// and which message is in which of them is not said.
    pub folders: Vec<FolderId>,
    /// New messages.
    pub added: Vec<MessageId>,
    /// Messages written again, those moved into it among them.
    pub changed: Vec<MessageId>,
    /// Messages no longer there.
    pub removed: Vec<MessageId>,
    /// Other folders that lost messages to it.
    pub moved_from: Vec<FolderId>,
    /// Whether the page was of the first load or of a pass started over: then what is new
    /// here may be old mail, and nobody is told that it came in.
    pub in_full_pass: bool,
    /// Whether the folder, or the mailbox, is now stored in full (the page ended its first pass, or a pass started
    /// over).
    pub completed: bool,
}

/// How an account's sync stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncStatus {
    /// What is going on.
    pub activity: Activity,
    /// When the account was last found up to date ("Synced 5 min ago"); `None` before the first
    /// time.
    pub synced_at: Option<Timestamp>,
    /// The first load, while it is not finished ("Getting your mail…"). It goes on whatever
    /// [`SyncStatus::activity`] says, also across restarts.
    pub first_load: Option<FirstLoad>,
}

/// What an account's sync is doing, or what keeps it from doing it. When several are true, the
/// one the user can do most about is told.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Activity {
    /// Nothing to do: up to date as of [`SyncStatus::synced_at`]. The regular checks do not leave
    /// this state unless they find much to read, so the status bar does not flicker.
    #[default]
    UpToDate,
    /// Reading: the first load, a refresh the user asked for, or a check that found more than a
    /// page.
    Syncing,
    /// Microsoft cannot be reached.
    Offline {
        /// When the engine tries by itself; `None` when it waits for the network to come back.
        retry_at: Option<Timestamp>,
    },
    /// Microsoft has been throttling the account, or failing, for a while (two minutes).
    Slow {
        /// When the engine tries again; `None` while a request is still being retried.
        retry_at: Option<Timestamp>,
    },
    /// The account has to sign in again; nothing is read until it does.
    NeedsSignIn,
    /// The account's mail cannot be read.
    Problem {
        /// What is wrong.
        kind: ProblemKind,
        /// The technical detail (an error's text, with Microsoft's codes): no address, name or
        /// subject, but not a sentence for the user either.
        details: String,
        /// When the engine tries again; `None` when only a refresh tries again.
        retry_at: Option<Timestamp>,
    },
}

/// What keeps an account's mail from being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProblemKind {
    /// The account has no mailbox Microsoft Graph can reach (none, disabled, or on an
    /// organisation's own server).
    MailboxUnavailable,
    /// The organisation or the granted permissions do not allow reading the mail.
    AccessDenied,
    /// The sign-in did not include the permission for the mail: a new one has to ask for it.
    PermissionMissing,
    /// The interface my-mail uses is switched off in the user's own project at the provider.
    ApiDisabled,
    /// The server's name leads into the network the computer is in, where my-mail does not go on a name's word. It is
    /// tried again as when offline: in another network it leads elsewhere.
    PrivateServer,
    /// No secure connection could be made. Nothing was sent.
    NotSecure,
    /// The mailbox is over its quota.
    QuotaExceeded,
    /// The keyring is locked, so the sign-in in it cannot be read. The engine does not try again
    /// by itself: every try would show the system's unlock prompt.
    KeyringLocked,
    /// No access token could be had for another reason: no keyring, or a sign-in service that
    /// fails.
    Token,
    /// The mail could not be stored on this computer (a full disk, a damaged database).
    Storage,
    /// Anything else: an answer that makes no sense.
    Unexpected,
}

/// How far the first load is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FirstLoad {
    /// Folders stored in full.
    pub folders_done: u32,
    /// Folders there are; 0 until the folder list is in ("Getting your folders…").
    pub folders: u32,
    /// Messages stored so far.
    pub messages_done: u32,
    /// Messages there are, by the server's count; never less than
    /// [`FirstLoad::messages_done`].
    pub messages: u32,
}
