//! Mail in the core: the sync engines, one per visible account, and what the interface shows of
//! the mail in the local store: the folder tree, the favourites, one message list and how each
//! account's sync stands (`docs/ARCHITECTURE.md` §5 "The sync engine", §9.4).
//!
//! - **the hub** ([`hub`]), one task that starts, replaces and stops the engines as accounts come
//!   and go, holds the open list, and turns the engines' notices into events, a few per second at
//!   most however fast a first sync goes;
//! - **the clients** ([`clients`]), one for each account, shared with the reading hub;
//! - **the open list's changes** ([`changes`]), gathered between two events;
//! - **what the user does** to mail and what comes of it ([`actions`], `hub/acting.rs`);
//! - **the values** the interface sends and receives ([`view`]).

pub(crate) mod actions;
mod changes;
pub(crate) mod clients;
mod drafts;
mod hub;
mod view;

use my_mail_gmail::GmailConfig;
use my_mail_graph::{AccessTokens, GraphConfig};
use my_mail_imap::ImapServer;
use my_mail_model::{AccountId, DavServer, EmailAddress, FolderRole, ServerId};
use my_mail_net::TlsClient;
use my_mail_provider::gmail::AnyTokens;
use my_mail_provider::imap::AnyCredentials;
use my_mail_provider::post::Post;
use my_mail_store::{Store, Touched};
use my_mail_sync::{Connectivity, SyncConfig};
use tokio::sync::{mpsc, oneshot, watch};

pub use actions::{
    AccountCategories, ActionCommand, ActionDone, ActionEvent, ActionFailed, ActionUndone,
    Category, CategoryProblem, FolderProblem, MOST_DRAGGED, NamedFolder, Question, QuestionId,
    QuestionKind, Selection, SelectionFacts, UndoHistory, WaitingChanges,
};
pub use view::{
    AccountFolders, AccountSync, ConversationAnswer, FavouriteFolder, Favourites, FolderRow,
    ListChange, ListClosed, ListId, ListState, ListUpdate, MailCommand, MailEvent, WindowAnswer,
    WindowProblem,
};

use crate::Event;
use crate::accounts::tokens::{Mailboxes, Reached};
use crate::calendar::clients::{CalendarsAt, NoCalendars};
use crate::contacts::clients::{ContactsAt, NoContacts};
use crate::driver::Work;
use crate::event::EventSink;
use crate::notify;
use crate::reading::{self, ReadingConfig};
use crate::storage;
use crate::writing::WritingConfig;

/// How the core reads mail.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct MailConfig {
    /// How Microsoft Graph is reached.
    pub graph: GraphConfig,
    /// How often the mail is checked and how long the engines wait after a failure.
    pub sync: SyncConfig,
    /// How messages are read and answered.
    pub reading: ReadingConfig,
    /// How mail is written and sent.
    pub writing: WritingConfig,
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

    /// The same, with mail written this way.
    #[must_use]
    pub fn with_writing(mut self, writing: WritingConfig) -> Self {
        self.writing = writing;
        self
    }

    /// The same, with messages read this way.
    #[must_use]
    pub fn with_reading(mut self, reading: ReadingConfig) -> Self {
        self.reading = reading;
        self
    }
}

/// What gives a sync engine its access tokens: an account's token service.
pub(crate) trait Mailbox: AccessTokens + Clone {
    /// Whether both are the same (clones of one). An account signed in again has another one.
    fn is_same(&self, other: &Self) -> bool;

    /// Microsoft refuses the account's sign-in; `claims` is what the next one has to ask for.
    fn refused(&self, claims: Option<String>);

    /// The account's mail is stored as it is at the server: what the account still lacks may be in it.
    fn up_to_date(&self) {}

    /// Where the mail is.
    fn at(&self) -> At {
        At::Microsoft
    }

    /// The outgoing server by which mails leave the account; `None` where the provider itself is told to send (Microsoft, Gmail), or for as long as nobody
    /// knows where that server is.
    fn outgoing(&self) -> Option<Post> {
        None
    }

    /// How old mail gets into an account at Microsoft, which is by its mail server alone; `None` where that isn't allowed, or isn't
    /// needed. `address` is the account's.
    fn imap_beside_graph(
        &self,
        _address: &EmailAddress,
    ) -> impl Future<Output = Option<Beside>> + Send {
        std::future::ready(None)
    }

    /// Where the account's calendars are, with what signs in there. `server` is the one beside its mail server, if it has one.
    fn calendars_at(
        &self,
        _server: Option<&DavServer>,
    ) -> impl Future<Output = Result<CalendarsAt, NoCalendars>> + Send {
        std::future::ready(Ok(CalendarsAt::Microsoft))
    }

    /// Where the account's contacts are, with what signs in there. `server` is the one beside its mail server, if it has one.
    fn contacts_at(
        &self,
        _server: Option<&DavServer>,
    ) -> impl Future<Output = Result<ContactsAt, NoContacts>> + Send {
        std::future::ready(Ok(ContactsAt::Microsoft))
    }
}

/// A mail server beside Microsoft Graph, with what it is signed in with.
pub(crate) struct Beside {
    pub(crate) server: ImapServer,
    pub(crate) tls: TlsClient,
    pub(crate) credentials: AnyCredentials,
}

/// Where an account's mail is.
#[derive(Debug)]
pub(crate) enum At {
    /// Behind Microsoft Graph.
    Microsoft,
    /// At a mail server, with what it is signed in with.
    Server(Box<Reached>, AnyCredentials),
    /// Behind the Gmail API, with what gives its access tokens.
    Gmail(Box<GmailConfig>, AnyTokens),
    /// Nowhere for the moment: the account's servers are being changed.
    Paused,
    /// Nowhere any more: another speaks for the account now, or it was removed.
    Over,
    /// At a mail server that can't be reached: the database can't say where it is, or this computer knows no certificates.
    Unknown,
}

impl At {
    pub(crate) const fn is_microsoft(&self) -> bool {
        matches!(self, Self::Microsoft)
    }
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(MailCommand),
    /// The writing hub saved, sent or deleted something in the folders with these roles.
    Wrote {
        account: AccountId,
        roles: &'static [FolderRole],
    },
    /// Old mail came into these folders of the account, which may be new.
    Imported {
        account: AccountId,
        folders: Vec<ServerId>,
    },
    /// The writing hub hid or brought back messages here.
    Touched(Touched),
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

/// The other hubs, which hear what the sync finds.
#[derive(Debug, Clone, Default)]
pub(crate) struct News {
    /// Hears when stored messages changed.
    pub(crate) reading: Option<mpsc::UnboundedSender<reading::Input>>,
    /// Hears that too, what mail came in, and which list is open.
    pub(crate) notify: Option<mpsc::UnboundedSender<notify::Input>>,
    /// Hears when stored messages changed.
    pub(crate) storage: Option<mpsc::UnboundedSender<storage::Input>>,
}

/// Makes the hub over `store`, for the accounts in `mailboxes`. `news` hear what it finds.
pub(crate) fn open<M: Mailbox>(
    config: MailConfig,
    clients: clients::Clients<M>,
    news: News,
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    events: EventSink,
) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(
            hub::Hub::new(config, clients, news, store, mailboxes, network, events).run(receiver),
        ),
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
        MailCommand::Do(command) => {
            if let Some(event) = without_mail(command) {
                events.emit(Event::Mail(MailEvent::Did(event)));
            }
        }
        MailCommand::QueryFocused => {
            events.emit(Event::Mail(MailEvent::Focused(Vec::new())));
        }
        MailCommand::Query
        | MailCommand::CloseList { .. }
        | MailCommand::SetCollapsed { .. }
        | MailCommand::SetFavourite { .. }
        | MailCommand::SwapFavourites { .. }
        | MailCommand::SetFocused { .. }
        | MailCommand::Refresh => {}
    }
}

/// The answer to a command that always gets one.
fn without_mail(command: &ActionCommand) -> Option<ActionEvent> {
    Some(match command {
        ActionCommand::DescribeSelection { request, .. } => ActionEvent::Selection {
            request: *request,
            facts: SelectionFacts::default(),
        },
        ActionCommand::NameMessages { request, .. } => ActionEvent::MessagesNamed {
            request: *request,
            messages: Vec::new(),
        },
        ActionCommand::CreateFolder { request, .. }
        | ActionCommand::RenameFolder { request, .. }
        | ActionCommand::MoveFolder { request, .. } => ActionEvent::FolderAnswer {
            request: *request,
            result: Err(FolderProblem::Gone),
        },
        ActionCommand::NameFolders { request, .. } => ActionEvent::FoldersNamed {
            request: *request,
            result: Err(FolderProblem::Gone),
        },
        ActionCommand::CreateCategory { request, .. } => ActionEvent::CategoryAnswer {
            request: *request,
            result: Err(CategoryProblem::Gone),
        },
        _ => return None,
    })
}

#[cfg(test)]
pub(crate) mod tests;
