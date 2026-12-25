//! Search in the core (`docs/ARCHITECTURE.md` §9.10): what is typed in the search box, answered from
//! this computer while it is typed, and from the server when the user asks for that.
//!
//! - **the hub** ([`hub`]), one task that holds the one search there is and drops what comes too late
//!   for it;
//! - **the server's side** ([`server`]): whom to ask what, and the answers as results;
//! - **encrypted mail** ([`inside`]): whether it is found by its text, which the user says;
//! - **the indexer** ([`indexer`]): the index of the stored mail and of the events, kept current beside everything else;
//! - **the filters** ([`filters`]) and **the marks** ([`marks`]): what the interface asks of a text,
//!   without the hub;
//! - **the values** the interface sends and receives ([`view`]).

mod filters;
mod hub;
pub(crate) mod indexer;
mod inside;
mod marks;
mod server;
mod view;

use std::time::Duration;

use my_mail_store::Store;
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

pub use filters::{
    DateRange, FilterValue, SearchFilter, SetFilter, clear_filter, filters_set, mail_from,
    searches_for_anything, set_filter,
};
pub use marks::{SearchMarks, utf16_marks};
pub use view::{
    Choices, ChoicesOf, InsideEncrypted, MAX_ROWS, ResultKey, ResultRow, SearchCommand,
    SearchEvent, SearchId, SearchRequest, SearchResults, ServerMessage, ServerSearch,
};

use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::Problem;
use crate::{Event, Settings};

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(SearchCommand),
    /// Stop everything, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends search commands (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// How fast the hub works.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// How long after something was written the results are looked at again: a sync writes many pages
    /// in a row.
    pub(crate) refresh: Duration,
    /// How long one server may take for a part of an answer. The others' results are shown meanwhile.
    pub(crate) patience: Duration,
    /// The indexer's.
    pub(crate) indexer: indexer::Pace,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            refresh: Duration::from_millis(500),
            patience: Duration::from_mins(2),
            indexer: indexer::Pace::default(),
        }
    }
}

/// What the hub works with.
pub(crate) struct Parts<M> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) settings: watch::Receiver<Settings>,
    pub(crate) pace: Pace,
    pub(crate) events: EventSink,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox>(parts: Parts<M>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail: nothing is found.
pub(crate) fn answer_without_mail(command: &SearchCommand, events: &EventSink) {
    let answer = match command {
        SearchCommand::Search(request) => SearchEvent::Results(SearchResults {
            search: request.id,
            revision: 0,
            here: 0,
            more_here: false,
            on_server: 0,
            people: Vec::new(),
            back_to: None,
            waiting: 0,
            server: ServerSearch::Unavailable,
        }),
        SearchCommand::RequestRows { search, first, .. } => SearchEvent::Rows {
            search: *search,
            revision: 0,
            first: *first,
            rows: Vec::new(),
        },
        SearchCommand::Open { search, result } => SearchEvent::OpenFailed {
            search: *search,
            result: result.clone(),
            problem: Problem::not_found(),
        },
        SearchCommand::RequestChoices { search, of } => SearchEvent::Choices {
            search: *search,
            choices: match of {
                ChoicesOf::From => Choices::From(Vec::new()),
                ChoicesOf::Folder => Choices::Folder(Vec::new()),
            },
        },
        SearchCommand::QueryRecents
        | SearchCommand::ForgetRecent(_)
        | SearchCommand::ClearRecents => SearchEvent::Recents(Vec::new()),
        SearchCommand::QueryInsideEncrypted | SearchCommand::FindInsideEncrypted(_) => {
            SearchEvent::InsideEncrypted(InsideEncrypted::Off)
        }
        SearchCommand::SearchServer { .. } | SearchCommand::Close { .. } => return,
    };
    events.emit(Event::Search(answer));
}

#[cfg(test)]
pub(crate) mod tests;
