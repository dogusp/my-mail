//! What a mailbox says is new, in my-mail's own types.

use std::collections::HashMap;

use my_mail_graph as graph;
pub use my_mail_model::Whereabouts;
use my_mail_model::{
    DeltaCursor, Folder, FolderRole, InternetId, Marks, MessagePatch, References, RemoteMessage,
    ServerId,
};
use my_mail_store::{FolderChange, Renumbered};

use crate::error::ProviderError;
use crate::gmail::ListedLabels;
use crate::imap::ListedFolders;

/// The folders with a role (Inbox, Drafts, …), as far as they are known.
#[derive(Debug, Default)]
pub struct Roles {
    pub(crate) ids: HashMap<ServerId, FolderRole>,
    /// Whether the missing ones were asked for since the engine started.
    pub(crate) asked: bool,
}

impl Roles {
    /// The roles the store keeps.
    #[must_use]
    pub fn stored(folders: &[Folder]) -> Self {
        Self {
            ids: folders
                .iter()
                .filter(|folder| folder.role != FolderRole::Regular)
                .map(|folder| (folder.server_id.clone(), folder.role))
                .collect(),
            asked: false,
        }
    }

    /// The role of a folder.
    #[must_use]
    pub fn of(&self, folder: &ServerId) -> FolderRole {
        self.ids.get(folder).copied().unwrap_or(FolderRole::Regular)
    }

    /// The folder with this role.
    #[must_use]
    pub fn folder(&self, role: FolderRole) -> Option<&ServerId> {
        let mut all = self.ids.iter();
        all.find(|(_, one)| **one == role).map(|(id, _)| id)
    }

    /// Takes the roles from what is stored now: a folder that is gone frees its role for the one the server makes in its
    /// place.
    pub fn renew(&mut self, folders: &[Folder]) {
        self.ids = Self::stored(folders).ids;
    }
}

/// A round of the folder list as the server gave it. [`Client::folder_changes`](crate::Client::folder_changes) makes changes
/// of it, with the folders that are stored by then.
#[derive(Debug)]
pub struct FolderRound {
    /// Where the next round begins.
    pub cursor: DeltaCursor,
    pub(crate) news: FolderNews,
}

/// A round in the words of its provider.
#[derive(Debug)]
pub(crate) enum FolderNews {
    Graph(Vec<graph::FolderChange>),
    Gmail(ListedLabels),
    Imap(ListedFolders),
}

/// The changes of a round.
#[derive(Debug)]
pub struct FolderChanges {
    /// The last word on each folder. At a server that knows folders by their path, each comes with it
    /// ([`FolderChange::UpsertAt`]) under the token [`FolderPaths`](crate::FolderPaths) has for that path.
    pub changes: Vec<FolderChange>,
    /// A folder the server did not give was left out: the whole list has to be read again.
    pub left_out: bool,
}

/// What a page of news is read of. [`Capabilities::sync_scope`](my_mail_model::Capabilities::sync_scope) says which of the two a
/// mailbox takes, and there is one cursor for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOf<'a> {
    /// One folder. A round that began without a cursor names everything in it: at its end, what was not named is not there.
    Folder(&'a ServerId),
    /// The whole mailbox. A round that began without a cursor proves only what it names. What is stored and was not named, or
    /// was [`Listed`](MessageNews::Listed) without a mark it is stored with, is **in doubt**: it stays, and
    /// [`Client::ask`](crate::Client::ask) says of each what became of it. Nothing is removed for being left out.
    /// What the lists hide of new messages and new marks nobody above can notice: the client reads them until they agree.
    Mailbox,
}

/// One page of what is new in a folder or a mailbox.
#[derive(Debug)]
pub struct NewsPage {
    /// What it says, in its order. It may speak of a message more than once.
    pub news: Vec<MessageNews>,
    /// Where to go on: with the next page of this round, or with the next round.
    pub cursor: DeltaCursor,
    /// While everything is read for the first time: this page has what happened meanwhile, and a message that is new in it has just
    /// come in.
    pub is_live: bool,
}

/// What a page says of one message.
#[derive(Debug)]
pub enum MessageNews {
    /// All of it.
    Whole(Box<Placed>),
    /// Only what changed.
    Part {
        /// The message.
        id: ServerId,
        /// What is different.
        patch: Box<MessagePatch>,
        /// Where it is, when that is said.
        place: Option<Whereabouts>,
    },
    /// Marks were put on it and taken off; the rest of it did not change. Only of a mailbox. One that is not stored is
    /// fetched.
    Marked {
        /// The message.
        id: ServerId,
        /// What it has now.
        on: Marks,
        /// What it does not have any more; nothing is in both.
        off: Marks,
    },
    /// It is there, with these marks at least. Only of a mailbox, in a round that began without a cursor. One that is not
    /// stored is fetched. One that is gets the marks it lacks, and is in doubt when it has one that is not among them.
    Listed {
        /// The message.
        id: ServerId,
        /// What the lists say it has.
        marks: Marks,
    },
    /// Something about it is new, and the server failed to say what: it is to be fetched by itself. Only of a mailbox.
    Fetch(ServerId),
    /// It is not in this folder any more; of a mailbox, it is gone for good.
    Removed(ServerId),
}

/// A message, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// The message.
    pub message: RemoteMessage,
    /// Where it is, when the server says; of a mailbox with labels always.
    pub place: Option<Whereabouts>,
    /// Its `Message-ID`, where the server gives it another id when it is moved, and it has to be found again.
    pub internet_id: Option<InternetId>,
    /// The messages it answers, where the server does not say which conversation it is of.
    pub references: References,
}

/// What the server says of its own accord: a sign to look, never the news itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Heard {
    /// The folders something changed in.
    pub folders: Vec<ServerId>,
    /// Folders were made, renamed or removed, or their numbers changed: read the list.
    pub list: bool,
}

/// Part of a folder whose messages have other ids than before, for
/// [`Store::match_renumbered`](my_mail_store::Store::match_renumbered).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenumberedPart {
    /// What every id of the folder begins with, in this numbering and any other.
    pub every: String,
    /// What every id begins with now.
    pub numbering: String,
    /// The messages, as far as they can be recognised.
    pub found: Vec<Renumbered>,
    /// Where the next part begins; `None` when this is the last.
    pub next: Option<u32>,
}

/// Whether a message said to be in `place` is in another folder than `folder`. One that does not say is where it is told of.
#[must_use]
pub fn is_elsewhere(place: Option<&Whereabouts>, folder: &ServerId) -> bool {
    matches!(place, Some(Whereabouts::Folder(place)) if place != folder)
}

/// Why news could not be had.
#[derive(Debug, thiserror::Error)]
pub enum NewsError {
    /// The connection, the mailbox, the sign-in, or the request itself.
    #[error(transparent)]
    Mailbox(ProviderError),
    /// The server answers, and fails to give one single message or folder.
    #[error(transparent)]
    Item(ProviderError),
}

impl<E: Into<ProviderError>> From<E> for NewsError {
    fn from(error: E) -> Self {
        Self::Mailbox(error.into())
    }
}

impl NewsError {
    /// The error, for who does not tell the two apart.
    #[must_use]
    pub fn into_error(self) -> ProviderError {
        match self {
            Self::Mailbox(error) | Self::Item(error) => error,
        }
    }
}
