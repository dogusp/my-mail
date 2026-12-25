//! What the interface asks of a search, and what it is told (`docs/ARCHITECTURE.md` §9.10).
//!
//! `Debug` shows nothing of what was searched for or found.

use std::fmt;

use my_mail_model::{
    AccountId, FolderName, FolderRole, MessageId, RemoteMessage, ServerId, Timestamp,
};
use my_mail_search::{DateOrder, Snippet, Weekday};
use my_mail_store::{FolderOfResults, FoundMessage, FoundPerson, SearchOrder};

use crate::reading::Problem;

/// The number the interface gives a search; a higher one than every search before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SearchId(pub u64);

/// A search as it was typed.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchRequest {
    /// Its number.
    pub id: SearchId,
    /// What was typed, the filters among it.
    pub text: String,
    /// The order of the results on this computer; those of the server come by time.
    pub order: SearchOrder,
    /// What 5/6 means to this user.
    pub date_order: DateOrder,
    /// The first day of this user's week.
    pub week_start: Weekday,
}

impl fmt::Debug for SearchRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchRequest")
            .field("id", &self.id)
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}

/// What the interface asks. What names a search that is not the current one is ignored: another took
/// its place.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchCommand {
    /// Searches. It takes the place of the search before, of which nothing more is told.
    /// Answered with [`SearchEvent::Results`], again whenever they change.
    Search(SearchRequest),
    /// Reads rows of the results, at most [`MAX_ROWS`]; answered with [`SearchEvent::Rows`], and again
    /// when what is shown of them changes.
    RequestRows {
        /// The search.
        search: SearchId,
        /// The first row, from 0.
        first: u32,
        /// How many.
        count: u32,
    },
    /// Searches the server too: every account, or after a failure those that failed.
    SearchServer {
        /// The search.
        search: SearchId,
    },
    /// Opens a result; answered with [`SearchEvent::Opened`] or [`SearchEvent::OpenFailed`]. The search
    /// becomes the newest of the recent ones.
    Open {
        /// The search.
        search: SearchId,
        /// The result.
        result: ResultKey,
    },
    /// Asks what the "From" or the "Folder" filter can be set to; answered with [`SearchEvent::Choices`].
    RequestChoices {
        /// The search.
        search: SearchId,
        /// Which of the two.
        of: ChoicesOf,
    },
    /// Ends the search. One that found something becomes the newest of the recent ones.
    Close {
        /// The search.
        search: SearchId,
    },
    /// Asks for the recent searches; answered with [`SearchEvent::Recents`].
    QueryRecents,
    /// Forgets one of them.
    ForgetRecent(String),
    /// Forgets them all.
    ClearRecents,
    /// Asks whether encrypted mail is found by its text; answered with [`SearchEvent::InsideEncrypted`], again whenever it changes.
    QueryInsideEncrypted,
    /// Whether encrypted messages that are opened are found by their words from now on. Off: what was kept of them goes at once.
    FindInsideEncrypted(bool),
}

impl fmt::Debug for SearchCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Search(request) => f.debug_tuple("Search").field(request).finish(),
            Self::RequestRows {
                search,
                first,
                count,
            } => f
                .debug_struct("RequestRows")
                .field("search", search)
                .field("first", first)
                .field("count", count)
                .finish(),
            Self::SearchServer { search } => f.debug_tuple("SearchServer").field(search).finish(),
            Self::Open { search, .. } => f.debug_tuple("Open").field(search).finish(),
            Self::RequestChoices { search, of } => f
                .debug_tuple("RequestChoices")
                .field(search)
                .field(of)
                .finish(),
            Self::Close { search } => f.debug_tuple("Close").field(search).finish(),
            Self::QueryRecents => f.write_str("QueryRecents"),
            Self::ForgetRecent(_) => f.write_str("ForgetRecent"),
            Self::ClearRecents => f.write_str("ClearRecents"),
            Self::QueryInsideEncrypted => f.write_str("QueryInsideEncrypted"),
            Self::FindInsideEncrypted(is_on) => {
                f.debug_tuple("FindInsideEncrypted").field(is_on).finish()
            }
        }
    }
}

/// Whether encrypted messages are found by their text ("Find encrypted mail by its text").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InsideEncrypted {
    /// No: nothing of their text is kept.
    #[default]
    Off,
    /// Those that were opened since it was switched on.
    On,
    /// It was switched off, and what was kept is being deleted.
    Leaving,
    /// Not all of what was kept could be deleted, so it is still on.
    NotLeft,
    /// It is off: switching it on could not be written down.
    NotOn,
}

/// The most rows one [`SearchCommand::RequestRows`] reads.
pub const MAX_ROWS: u32 = 200;

/// The filters whose choices come from what was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChoicesOf {
    /// "From": people.
    From,
    /// "Folder".
    Folder,
}

/// Which result.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ResultKey {
    /// A message that is on this computer.
    Stored(MessageId),
    /// A message only the server has.
    OnServer {
        /// Whose it is.
        account: AccountId,
        /// The server's id.
        id: ServerId,
    },
}

/// A row of the results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultRow {
    /// A message that is on this computer.
    Stored(Box<FoundMessage>),
    /// A message only the server has.
    OnServer(Box<ServerMessage>),
}

impl ResultRow {
    /// What opens it.
    #[must_use]
    pub fn key(&self) -> ResultKey {
        match self {
            Self::Stored(found) => ResultKey::Stored(found.message.id),
            Self::OnServer(found) => ResultKey::OnServer {
                account: found.account,
                id: found.message.server_id.clone(),
            },
        }
    }
}

/// A message only the server has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerMessage {
    /// Whose it is.
    pub account: AccountId,
    /// What the server says of it.
    pub message: RemoteMessage,
    /// Its folder, when that is known here.
    pub folder: Option<(FolderName, FolderRole)>,
    /// The part of its first words that matches; `None` when they do not.
    pub snippet: Option<Snippet>,
}

/// What was found. The rows are those on this computer and then the server's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResults {
    /// The search.
    pub search: SearchId,
    /// The number of these results: rows that come under a lower one are of those before.
    pub revision: u64,
    /// How many messages of this computer were found.
    pub here: u32,
    /// There are more of them than that ([`my_mail_store::MAX_FOUND`]).
    pub more_here: bool,
    /// How many the server has beside them: they stand after the others.
    pub on_server: u32,
    /// People whose name or address matches.
    pub people: Vec<FoundPerson>,
    /// How far back everything on this computer was searched, the texts too; `None` while there is no
    /// mail.
    pub back_to: Option<Timestamp>,
    /// How many messages of this computer are not in the index yet, as after an update of my-mail or in
    /// a first sync: others may still be found. 0 for a few, which are in it a moment later.
    pub waiting: u32,
    /// Where the server's search stands.
    pub server: ServerSearch,
}

/// Where the server's search stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerSearch {
    /// Nobody asked for it yet ("Search on the server").
    Ready,
    /// There is no connection.
    Offline,
    /// It is being asked.
    Searching {
        /// The accounts whose server has not answered yet.
        accounts: Vec<AccountId>,
    },
    /// It has answered.
    Done {
        /// The accounts whose server was asked.
        asked: Vec<AccountId>,
        /// Those whose server has more and does not give it. What can still be had is not told of: it comes by itself when the
        /// rows near it are looked at. Where there are no rows to look at it is.
        cut: Vec<AccountId>,
        /// The accounts whose server did not answer, and why ("Try again").
        failed: Vec<(AccountId, Problem)>,
        /// The accounts whose server cannot be asked this, where another's can: only what is here of them was searched. Asking
        /// again changes nothing.
        left_out: Vec<AccountId>,
    },
    /// The server cannot be asked this: there is nothing in it that its search knows (only `is:unread`,
    /// for example), or no account it is about.
    Unavailable,
}

/// What a filter can be set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choices {
    /// Who the results are from, those with the most first.
    From(Vec<FoundPerson>),
    /// The folders the results are in, those with the most first.
    Folder(Vec<FolderOfResults>),
}

/// What the interface is told.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SearchEvent {
    /// What a search found, or finds now.
    Results(SearchResults),
    /// Rows of the results.
    Rows {
        /// The search.
        search: SearchId,
        /// The results they are of.
        revision: u64,
        /// The place of the first.
        first: u32,
        /// They; fewer than asked for at the end.
        rows: Vec<ResultRow>,
    },
    /// The result can be read.
    Opened {
        /// The search.
        search: SearchId,
        /// What was asked for.
        result: ResultKey,
        /// The message on this computer.
        message: MessageId,
    },
    /// The result could not be had.
    OpenFailed {
        /// The search.
        search: SearchId,
        /// What was asked for.
        result: ResultKey,
        /// Why.
        problem: Problem,
    },
    /// What a filter can be set to.
    Choices {
        /// The search.
        search: SearchId,
        /// The choices.
        choices: Choices,
    },
    /// The recent searches, the newest first.
    Recents(Vec<String>),
    /// Whether encrypted mail is found by its text.
    InsideEncrypted(InsideEncrypted),
    /// This computer's mail could not be searched.
    Failed {
        /// The search.
        search: SearchId,
        /// Why.
        problem: Problem,
    },
}

impl SearchEvent {
    /// Its name, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Results(_) => "Search::Results",
            Self::Rows { .. } => "Search::Rows",
            Self::Opened { .. } => "Search::Opened",
            Self::OpenFailed { .. } => "Search::OpenFailed",
            Self::Choices { .. } => "Search::Choices",
            Self::Recents(_) => "Search::Recents",
            Self::InsideEncrypted(_) => "Search::InsideEncrypted",
            Self::Failed { .. } => "Search::Failed",
        }
    }
}

impl fmt::Debug for SearchEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind())
    }
}
