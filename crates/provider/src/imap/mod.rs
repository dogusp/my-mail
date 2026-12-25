//! A mailbox at any IMAP server behind the seam: iCloud, Yahoo, Fastmail, a company's or one's own.
//!
//! - `folders`: the list with roles and names, and the folders' tokens;
//! - `pages`: what is new in a folder, by the best way its server has;
//! - `cursor`: what is remembered of a folder between two looks;
//! - `map`: messages, flags and keywords as my-mail's types;
//! - `preview`: the first words of a text;
//! - `reading` and `skeleton`: a message's text and files, a part at a time;
//! - `search`: finding messages at the server;
//! - `renumbered`: a folder whose numbers changed;
//! - `news`: the server's own word that something changed;
//! - `act`: the user's changes of messages, and what became of them;
//! - `organise`: changes of folders and categories;
//! - `keep`: drafts, and the copy of what was sent;
//! - `moving`: moves by copying that were begun, and what is written down of them;
//! - `putting`: old mail from an import;
//! - `labelled`: a Gmail account whose labels are followed: which folders and labels there are, and what those of a message say;
//! - `relabel`: the user's changes of messages there;
//! - `gmail_ids`: what everything is called by the Gmail API;
//! - `ids` and `credentials`: the ids of folders and messages; whatever the account signs in with.
//!
//! **Nothing is concluded from what is missing** unless the server's list is as long as its folder: `crates/imap` proves
//! that, and here only what it proved is passed on as gone.
//!
//! **What is kept in memory only saves work.** The store's cursor is enough to go on from, after a crash too; a page that was
//! never stored leaves the memory of a later state behind, and it is recognised by its cursor and thrown away.

mod act;
mod at_gmail;
mod credentials;
mod cursor;
mod folders;
mod gmail_ids;
mod ids;
mod keep;
mod labelled;
mod map;
mod moving;
mod news;
mod organise;
mod pages;
mod preview;
mod putting;
pub(crate) mod reading;
mod relabel;
mod renumbered;
mod search;
mod sent;
mod skeleton;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use my_mail_imap::{
    Connection, Feature, FolderRef, ImapClient, ImapError, Lease, MailboxName, UidSet, UidValidity,
};
use my_mail_model::{Capabilities, ServerId, SyncScope, Tags};

use crate::error::ProviderError;
use crate::paths::FolderPaths;
use crate::sync::{NewsError, Placed};

pub use act::Identity;
pub use credentials::AnyCredentials;
pub use folders::ListedFolders;
pub use gmail_ids::AtGmail;
pub use keep::{Kept, KeptDraft, OldDraft, OwnCopy, OwnLook, OwnMessage, StillThere};
pub use moving::{MoveLog, MoveLogUnavailable, Waiting};
pub(crate) use search::SearchRest;
pub use sent::{FolderPosition, SentLook, SentMessage};

use folders::Listed;
use ids::MessageAt;
use labelled::Labelled;
use moving::{Log, Moving};
use pages::Memory;

/// How errors and the log name the server.
pub(crate) const NAME: &str = "The mail server";

/// The mailbox of one account at an IMAP server. Cheap to clone: every clone has the same connections, paths and memory.
#[derive(Clone)]
pub struct ImapMailbox {
    client: ImapClient<AnyCredentials>,
    paths: FolderPaths,
    log: Log,
    known: Arc<Mutex<Known>>,
}

/// What was learned since my-mail started.
struct Known {
    can: Capabilities,
    folders: HashMap<ServerId, Memory>,
    listed: Listed,
    /// Moves whose end nobody told, by the id the message had.
    moving: HashMap<ServerId, Moving>,
    /// Messages somebody asked about that were where they had been, at a server that moves by copying.
    asked: HashSet<ServerId>,
    /// The message the server failed at last with a failure of its own, if it did nothing for any other since.
    failed_at: Option<ServerId>,
    /// Messages of a command for several at which the server failed: each goes alone from then on, which shows whose fault it was.
    alone: HashSet<ServerId>,
    /// Gmail's own folders, once they were asked for.
    at_gmail: Option<at_gmail::Folders>,
    /// The labels, while the account is followed by them and since they were last listed.
    labelled: Option<Arc<Labelled>>,
    /// Our label for snoozed messages, as the store has noted it.
    snoozed: Option<ServerId>,
    /// The folders there were before one for snoozed messages was asked for, when no answer to that came.
    before_snoozed: Option<HashSet<MailboxName>>,
}

impl fmt::Debug for ImapMailbox {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ImapMailbox")
            .field("client", &self.client)
            .field("paths", &self.paths)
            .field("log", &self.log)
            .finish_non_exhaustive()
    }
}

/// A folder as its path says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    name: MailboxName,
    /// Some folders are only a level of the tree.
    holds_messages: bool,
}

impl ImapMailbox {
    /// The mailbox behind `client`. `can` is what the account was found to do before, or [`Capabilities::IMAP`].
    #[must_use]
    pub fn new(client: ImapClient<AnyCredentials>, can: Capabilities) -> Self {
        Self {
            client,
            paths: FolderPaths::default(),
            log: Log::default(),
            known: Arc::new(Mutex::new(Known {
                can,
                folders: HashMap::new(),
                listed: Listed::default(),
                moving: HashMap::new(),
                asked: HashSet::new(),
                failed_at: None,
                alone: HashSet::new(),
                at_gmail: None,
                labelled: None,
                snoozed: None,
                before_snoozed: None,
            })),
        }
    }

    /// Writes down in `log` what is begun and takes more than one command. Without it, a move that was cut off is remembered only until
    /// my-mail ends.
    #[must_use]
    pub fn with_move_log(self, log: impl MoveLog + 'static) -> Self {
        Self {
            log: Log::new(log),
            ..self
        }
    }

    /// The connections, to say that the network or the password changed.
    #[must_use]
    pub const fn client(&self) -> &ImapClient<AnyCredentials> {
        &self.client
    }

    /// Where the folders are ([`FolderPaths`]).
    #[must_use]
    pub const fn paths(&self) -> &FolderPaths {
        &self.paths
    }

    /// What the mailbox can do, as far as the server said by now. To be kept with the account.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        self.known().can
    }

    /// Never held while something is waited for.
    fn known(&self) -> MutexGuard<'_, Known> {
        // Every change leaves it whole, also if a thread panicked.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where a folder is. One without a path is not said to be gone: the paths come from the store, and may not have yet.
    fn place(&self, folder: &ServerId) -> Result<Place, ProviderError> {
        let path = self.paths.path(folder).ok_or(ImapError::NotReady)?;
        Ok(ids::read_path(&path).ok_or(ImapError::NotReady)?)
    }

    /// Takes over what this connection shows of the server.
    fn learn(&self, connection: &Connection) {
        let mut known = self.known();
        known.can.delete_forever = connection.can(Feature::UidPlus);
        known.can.push = connection.can(Feature::Idle);
        if known.can.sync_scope == SyncScope::Mailbox {
            // The labels are what a message is tagged with, whatever a folder keeps beside them.
            return;
        }
        // Only an open folder says whether it keeps keywords.
        if let Some(open) = connection.open_folder().filter(|open| !open.read_only) {
            if open.permanent_flags.any_keyword {
                known.can.tags = Tags::Keywords;
            } else if open.name.is_inbox() {
                known.can.tags = Tags::None;
            }
        }
    }

    async fn connection(&self) -> Result<Lease<AnyCredentials>, ProviderError> {
        let lease = self.client.connection().await?;
        self.learn(&lease);
        Ok(lease)
    }

    async fn connection_for(
        &self,
        name: &MailboxName,
    ) -> Result<Lease<AnyCredentials>, ProviderError> {
        let lease = self.client.connection_for(name).await?;
        self.learn(&lease);
        Ok(lease)
    }

    /// One message as it is now, with its first words; `None` when it is gone, or marked as deleted.
    ///
    /// # Errors
    ///
    /// Any [`NewsError`]. When the folder was numbered anew, the id says nothing any more: that is
    /// [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired), and not a message that is gone.
    pub async fn message(&self, id: &ServerId) -> Result<Option<Placed>, NewsError> {
        let Some(at) = MessageAt::read(id) else {
            // No message of this server ever had it.
            return Ok(None);
        };
        let place = self.place(&at.folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let labelled = self.labelled(&mut connection).await?;
        let labelled = labelled.as_deref();
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let one = UidSet::from(at.uid);
        let mut batch = connection.messages(folder, &one).await?;
        if batch.gone.contains(at.uid) {
            return Ok(None);
        }
        let Some(record) = batch.found.pop() else {
            return Err(NewsError::Item(ImapError::Incomplete.into()));
        };
        if record.flags.deleted {
            return Ok(None);
        }
        let previews = preview::of(&mut connection, folder, std::slice::from_ref(&record)).await?;
        let words = previews.get(&at.uid);
        let placed = map::placed_by(labelled, &at.folder, folder.validity, &record, words);
        // Without its labels nobody can say where it is.
        let placed = placed.ok_or_else(|| NewsError::Item(ImapError::Incomplete.into()))?;
        Ok(Some(placed))
    }
}

/// The folder's generation as the first look has it.
async fn validity_of(
    connection: &mut Connection,
    name: &MailboxName,
) -> Result<UidValidity, ImapError> {
    Ok(connection.open(name).await?.validity)
}

#[cfg(test)]
#[path = "tests/mod.rs"]
pub(crate) mod tests;
