//! Mail in the core: the sync engines, one per visible account, and what the interface shows of
//! the mail in the local store: the folder tree, the favourites, one message list and how each
//! account's sync stands (`docs/ARCHITECTURE.md` §5 "The sync engine", §9.4).
//!
//! - **the hub** ([`hub`]), one task that starts, replaces and stops the engines as accounts come
//!   and go, holds the open list, and turns the engines' notices into events, a few per second at
//!   most however fast a first sync goes;
//! - **the open list's changes** ([`changes`]), gathered between two events;
//! - **the values** the interface sends and receives ([`view`]).

mod changes;
mod hub;
mod view;

use my_mail_graph::{AccessTokens, GraphConfig};
use my_mail_store::Store;
use my_mail_sync::{Connectivity, SyncConfig};
use tokio::sync::{mpsc, oneshot, watch};

pub use view::{
    AccountFolders, AccountSync, ConversationAnswer, FavouriteFolder, Favourites, FolderRow,
    ListChange, ListClosed, ListId, ListState, ListUpdate, MailCommand, MailEvent, WindowAnswer,
    WindowProblem,
};

use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;

/// How the core reads mail.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct MailConfig {
    /// How Microsoft Graph is reached.
    pub graph: GraphConfig,
    /// How often the mail is checked and how long the engines wait after a failure.
    pub sync: SyncConfig,
}

impl MailConfig {
    /// The same, with another way to Microsoft Graph.
    #[must_use]
    pub fn with_graph(mut self, graph: GraphConfig) -> Self {
        self.graph = graph;
        self
    }

    /// The same, with other intervals.
    #[must_use]
    pub fn with_sync(mut self, sync: SyncConfig) -> Self {
        self.sync = sync;
        self
    }
}

/// What gives a sync engine its access tokens: an account's token service.
pub(crate) trait Mailbox: AccessTokens + Clone {
    /// Whether both are the same (clones of one). An account signed in again has another one.
    fn is_same(&self, other: &Self) -> bool;

    /// Microsoft refuses the account's sign-in; `claims` is what the next one has to ask for.
    fn refused(&self, claims: Option<String>);
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(MailCommand),
    /// Stop the engines, then answer. The store may be closed after that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends mail commands (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run once the first events are out.
    pub(crate) run: Work,
}

/// Makes the hub over `store`, for the accounts in `mailboxes`.
pub(crate) fn open<M: Mailbox>(
    config: MailConfig,
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    events: EventSink,
) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(config, store, mailboxes, network, events).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail (it manages no accounts): every list is closed,
/// so the interface does not wait for an answer that never comes.
pub(crate) fn answer_without_mail(command: &MailCommand, events: &EventSink) {
    match command {
        MailCommand::OpenList { list, .. } => {
            events.emit(Event::Mail(MailEvent::ListClosed {
                list: *list,
                reason: ListClosed::FolderGone,
            }));
        }
        MailCommand::RequestWindow { list, request, .. } => {
            events.emit(Event::Mail(MailEvent::Window(WindowAnswer {
                list: *list,
                request: *request,
                result: Err(WindowProblem::ListClosed),
            })));
        }
        MailCommand::RequestConversation {
            list,
            request,
            conversation,
            ..
        } => {
            events.emit(Event::Mail(MailEvent::Conversation(ConversationAnswer {
                list: *list,
                request: *request,
                conversation: conversation.clone(),
                result: Err(WindowProblem::ListClosed),
            })));
        }
        MailCommand::Query
        | MailCommand::CloseList { .. }
        | MailCommand::SetCollapsed { .. }
        | MailCommand::SetFavourite { .. }
        | MailCommand::Refresh => {}
    }
}

#[cfg(test)]
mod tests;
