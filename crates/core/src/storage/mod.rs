//! Mail on this computer (`docs/ARCHITECTURE.md` §9.11): the texts and files that are kept so that
//! newer mail opens without a connection, for as long as the user wants them, and the room they take.
//!
//! [`hub`] is one task that removes what is too old, answers the page in the settings, and runs one
//! quiet worker for each account ([`worker`]) that fetches what is not here yet.

mod hub;
mod worker;

use std::path::{Path, PathBuf};
use std::time::Duration;

use my_mail_model::AccountId;
use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Calendars, Locks};
use crate::{Event, Settings};

/// Below this much free space the disk is nearly full, and nothing is fetched ahead.
pub(crate) const NEARLY_FULL: u64 = 2 * 1024 * 1024 * 1024;

/// What the page about mail on this computer asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageCommand {
    /// The page opened: report the room mail takes, now and as it changes.
    Query,
    /// The page closed.
    Close,
    /// Remove the texts and files that are kept, not the list. Answered with
    /// [`StorageEvent::Freed`] or [`StorageEvent::FreeUpFailed`].
    FreeUp,
}

/// What the page is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageEvent {
    /// The room mail takes.
    Space {
        /// How many bytes each account has here, in the accounts' order.
        accounts: Vec<(AccountId, u64)>,
        /// How many bytes are free on this disk; `None` when the system does not say.
        free: Option<u64>,
        /// The disk is nearly full.
        nearly_full: bool,
        /// Space was freed within the time mail is kept for: what came before that is fetched
        /// when it is opened, not ahead.
        freed: bool,
    },
    /// "Free up space" is done.
    Freed {
        /// How many bytes it gave back.
        bytes: u64,
    },
    /// "Free up space" did not work.
    FreeUpFailed,
}

impl StorageEvent {
    /// The event's name, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Space { .. } => "Storage.Space",
            Self::Freed { .. } => "Storage.Freed",
            Self::FreeUpFailed => "Storage.FreeUpFailed",
        }
    }
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(StorageCommand),
    /// Stored messages changed.
    Changed,
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// How fast the hub works; the tests are quicker.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// How long after the start the first fetching begins, when the first window and list are there.
    pub(crate) first: Duration,
    /// The pause between two messages, so that the network is not taken from others.
    pub(crate) between: Duration,
    /// How long after something that cannot be had now it is tried again.
    pub(crate) again: Duration,
    /// How often the page is told at most.
    pub(crate) tell: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(30),
            between: Duration::from_millis(100),
            again: Duration::from_mins(5),
            tell: Duration::from_secs(2),
        }
    }
}

/// How much room there is on a disk.
pub(crate) type FreeSpace = fn(&Path) -> Option<u64>;

/// The room on the disk of `directory` that this user can take.
pub(crate) fn free_space(directory: &Path) -> Option<u64> {
    my_mail_store::room(directory)
}

/// What the hub works with.
pub(crate) struct Parts<M> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    /// Whether the connection costs money by its use.
    pub(crate) metered: watch::Receiver<bool>,
    /// Whether the user waits for a message.
    pub(crate) waited_for: watch::Receiver<bool>,
    /// Shared with what shows messages.
    pub(crate) locks: Locks,
    /// For the invitations among what is fetched.
    pub(crate) calendars: Option<Calendars<M>>,
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) free_space: FreeSpace,
    pub(crate) pace: Pace,
    pub(crate) events: EventSink,
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends storage commands (and the shutdown), and the mail hub its news.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox>(parts: Parts<M>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail: it takes no room.
pub(crate) fn answer_without_mail(command: StorageCommand, events: &EventSink) {
    events.emit(Event::Storage(match command {
        StorageCommand::Query => StorageEvent::Space {
            accounts: Vec::new(),
            free: None,
            nearly_full: false,
            freed: false,
        },
        StorageCommand::FreeUp => StorageEvent::Freed { bytes: 0 },
        StorageCommand::Close => return,
    }));
}

/// The directory whose disk counts: the database's.
pub(crate) fn directory(store: &Store) -> PathBuf {
    store
        .path()
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf)
}

#[cfg(test)]
mod tests;
