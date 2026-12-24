//! What came of the changes that were sent. What is to be sent, and what is reported of each, are the store's words
//! ([`my_mail_store::Work`]): its queue decides, and a client only does.

use my_mail_model::ServerId;
use my_mail_store::{
    Answer, CategoryResult, DeletionResult, FolderResult, MessageWork, RemoteCategory, Sent,
};

use crate::error::ProviderError;

/// What was said about a message that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// This is how it is.
    Is(Answer),
    /// It is not where it was, or it cannot be told from another: `Store::not_found`, with which the asking comes to an end.
    NotFound,
    /// The server failed to say: `Store::ask_later`.
    Nothing,
}

/// What sending changes of messages did.
#[derive(Debug, Default)]
pub struct MessagesSent {
    /// What became of each change.
    pub report: Vec<(MessageWork, Vec<Sent>)>,
    /// Messages that turned out to be gone.
    pub gone: Vec<ServerId>,
    /// A folder something was to be moved to is gone.
    pub folder_gone: bool,
    /// What ended it early.
    pub stopped: Option<ProviderError>,
}

/// What deleting messages for good did.
#[derive(Debug, Default)]
pub struct Deleted {
    /// What became of each. One that is not named stays in the queue.
    pub results: Vec<(ServerId, DeletionResult)>,
    /// What ended it early.
    pub stopped: Option<ProviderError>,
}

/// What came of a folder's change.
#[derive(Debug)]
pub enum FolderSent {
    /// This is to be reported.
    Result(FolderResult),
    /// This is to be reported, and these folders, by their tokens, are at these paths now: the one that was made or renamed, and
    /// those inside it.
    At(FolderResult, Vec<(ServerId, String)>),
    /// There is one of that name: the folder list says which.
    Taken(Option<String>),
}

/// What came of a change of the list of categories.
#[derive(Debug)]
pub enum CategorySent {
    /// This is to be reported.
    Result(CategoryResult),
    /// The whole list is to be stored; the second is what to say if that does not settle it.
    List(Vec<RemoteCategory>, Option<CategoryResult>),
}
