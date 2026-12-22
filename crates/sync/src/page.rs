//! One page of a folder's message delta, from the server into the store.
//!
//! The page is fetched, turned into the store's changes and applied in one transaction together
//! with the link the next page comes from, so whatever happens in between, the store holds whole
//! pages and knows where to go on.
//!
//! **Moves.** A message keeps its id when it moves (immutable ids), and two folders' deltas report
//! the move: one that it left, one that it came. They may be read in either order: a removal only
//! takes a message out of the folder it is reported for, and an arrival takes it from wherever
//! it is. What would break this is an old page applied after a newer one of another folder (it
//! would take the message back, and nobody would ever report it again). An account therefore reads
//! one page at a time and stores it before it asks for the next: pages are applied in the order
//! the server made them.
//!
//! **Half messages.** An update may carry only what changed. For a message the store holds in this
//! folder, it is a patch. Any other message is fetched whole, and left out when it is gone or in
//! another folder by then; half a message is never stored. That goes for one the store holds in
//! another folder too: what changed in it there, before it came here, was for that folder's round
//! to say, which now only says that it left.
//!
//! **Messages the server does not give.** One message it names and then fails to give must not
//! keep the rest of the folder out for good. The page fails a few times, as for any failure; then
//! it is stored without the message, which is noted in the store and asked for again with later
//! rounds, less and less often, until it is read or gone.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::{StreamExt as _, TryStreamExt as _};
use my_mail_graph::{
    AccessTokens, DeltaLink, ErrorKind, GraphClient, GraphError, MessageChange, MessageDelta,
    MessageId, MessageWindow, NextLink, PageNext,
};
use my_mail_model::{DeltaCursor, FolderId, ServerId, Timestamp};
use my_mail_store as store;
use my_mail_store::{MessagePage, MessagesApplied, Store};

use crate::config::{Backoff, jitter};
use crate::map;

/// How many whole messages are fetched at once. The client keeps the mailbox within Microsoft's
/// limit whatever this is.
const FETCHES_AT_ONCE: usize = 4;

/// How many messages given up earlier are asked for again with one round.
const RETRIES_AT_ONCE: usize = 20;

/// Why a step of the sync failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StepError {
    #[error(transparent)]
    Graph(#[from] GraphError),
    /// The server answers, and fails to give one single message or folder.
    #[error(transparent)]
    Item(GraphError),
    #[error(transparent)]
    Store(#[from] store::StoreError),
    /// The server refused to start a round from nothing with "start over".
    #[error("Microsoft Graph asked to start over a round that had just started")]
    NoStart,
    /// The server handed out a link that cannot be kept (far too long).
    #[error("Microsoft Graph's link for the next page cannot be stored")]
    UnusableLink,
}

impl StepError {
    /// The failure to fetch one message or folder: of that one alone, unless it says something
    /// about the account or the connection.
    pub(crate) fn of_item(error: GraphError) -> Self {
        let of_it_alone = match error.kind() {
            ErrorKind::ServiceUnavailable | ErrorKind::AccessDenied => true,
            ErrorKind::Other => matches!(
                error,
                GraphError::Rejected(_)
                    | GraphError::Decode(_)
                    | GraphError::UnexpectedResponse { .. }
            ),
            _ => false,
        };
        if of_it_alone {
            Self::Item(error)
        } else {
            Self::Graph(error)
        }
    }
}

/// What to do about messages the server fails to give.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Trying {
    /// Store the page without them, and note them for later. Otherwise the page fails with
    /// [`StepError::Item`].
    pub(crate) leave_out: bool,
    /// When to ask for a noted one again.
    pub(crate) backoff: Backoff,
}

/// The folder a page is read of.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub(crate) folder: FolderId,
    pub(crate) server: my_mail_graph::FolderId,
}

/// What reading a page did.
#[derive(Debug)]
pub(crate) enum PageRead {
    /// It is stored; `next` is the link of the page after it, if the round goes on.
    Stored {
        applied: MessagesApplied,
        next: Option<String>,
    },
    /// The server asked to start over, and the store is ready to; what is stored stays until the
    /// new pass is in.
    Restarted,
}

/// Reads the next page of the folder's round and stores it. `storing` is set once the page is
/// being written.
pub(crate) async fn read<T: AccessTokens>(
    graph: &GraphClient<T>,
    store: &Store,
    source: &Source,
    storing: &AtomicBool,
    trying: Trying,
) -> Result<PageRead, StepError> {
    let state = store.message_sync_state(source.folder).await?;
    let answer = match &state.cursor {
        None => {
            graph
                .message_delta(MessageDelta::Start {
                    folder: &source.server,
                    window: MessageWindow::All,
                })
                .await
        }
        Some(DeltaCursor::Next(link)) => match NextLink::from_stored(link.as_str()) {
            Ok(link) => graph.message_delta(MessageDelta::Next(&link)).await,
            Err(error) => Err(error),
        },
        Some(DeltaCursor::Done(link)) => match DeltaLink::from_stored(link.as_str()) {
            Ok(link) => graph.message_delta(MessageDelta::Resume(&link)).await,
            Err(error) => Err(error),
        },
    };
    let page = match answer {
        Ok(page) => page,
        Err(error) if error.kind() == ErrorKind::DeltaExpired => {
            if state.cursor.is_none() {
                return Err(StepError::NoStart);
            }
            tracing::debug!("the folder's delta expired; reading it from the start");
            store.restart_message_sync(source.folder).await?;
            return Ok(PageRead::Restarted);
        }
        Err(error) => return Err(error.into()),
    };
    let link = |text: &str| text.parse().map_err(|_| StepError::UnusableLink);
    let (cursor, next) = match &page.next {
        PageNext::More(next) => (
            DeltaCursor::Next(link(next.as_str())?),
            Some(next.as_str().to_owned()),
        ),
        PageNext::Done(done) => (DeltaCursor::Done(link(done.as_str())?), None),
    };
    let mut entries = entries(store, source, page.changes).await?;
    if next.is_none() {
        entries.extend(given_up(store, source, &entries).await?);
    }
    let changes = changes(graph, source, entries, trying).await?;
    storing.store(true, Ordering::SeqCst);
    let applied = store
        .apply_message_page(source.folder, MessagePage { changes, cursor })
        .await?;
    Ok(PageRead::Stored { applied, next })
}

/// Starts the folder over: the store forgets where its round was and keeps its messages.
pub(crate) async fn restart(store: &Store, folder: FolderId) -> Result<(), StepError> {
    Ok(store.restart_message_sync(folder).await?)
}

/// A change of the page, or a message to fetch in its place.
enum Entry {
    Change(Box<store::MessageChange>),
    Fetch {
        server: MessageId,
        id: ServerId,
        /// How often it was given up already.
        given_up: u32,
    },
}

impl Entry {
    fn change(change: store::MessageChange) -> Self {
        Self::Change(Box::new(change))
    }
}

/// What the page says, in its order. A page may speak of a message more than once.
async fn entries(
    store: &Store,
    source: &Source,
    changes: Vec<MessageChange>,
) -> Result<Vec<Entry>, StepError> {
    let partial: Vec<ServerId> = changes
        .iter()
        .filter_map(|change| match change {
            MessageChange::Upsert(record) if !map::is_whole(record) => map::message_id(&record.id),
            _ => None,
        })
        .collect();
    // The messages stored in this folder at each point of the page, as far as that is known.
    let mut held: HashSet<ServerId> = if partial.is_empty() {
        HashSet::new()
    } else {
        store
            .known_messages(source.folder, partial)
            .await?
            .into_iter()
            .collect()
    };
    // Those being fetched: what the page says of them further on is older than the answer.
    let mut fetching: HashSet<ServerId> = HashSet::new();

    let mut entries = Vec::with_capacity(changes.len());
    for change in changes {
        match change {
            MessageChange::Removed { id, .. } => {
                let Some(id) = map::message_id(&id) else {
                    continue;
                };
                held.remove(&id);
                fetching.remove(&id);
                entries.push(Entry::change(store::MessageChange::Remove(id)));
            }
            MessageChange::Upsert(record) => {
                let Some(id) = map::message_id(&record.id) else {
                    continue;
                };
                if map::placed_elsewhere(&record, &source.server) {
                    held.remove(&id);
                    fetching.remove(&id);
                    entries.push(Entry::change(store::MessageChange::Remove(id)));
                } else if fetching.contains(&id) {
                    // The whole message says it.
                } else if map::is_whole(&record) {
                    if let Some(message) = map::message(&record) {
                        entries.push(Entry::change(store::MessageChange::Upsert(message)));
                        held.insert(id);
                    }
                } else if held.contains(&id) {
                    entries.push(Entry::change(store::MessageChange::Update {
                        server_id: id,
                        patch: map::patch(&record),
                    }));
                } else {
                    fetching.insert(id.clone());
                    entries.push(Entry::Fetch {
                        server: record.id.clone(),
                        id,
                        given_up: 0,
                    });
                }
            }
        }
    }
    Ok(entries)
}

/// The messages given up earlier that are due now, except those the page itself speaks of.
async fn given_up(
    store: &Store,
    source: &Source,
    entries: &[Entry],
) -> Result<Vec<Entry>, StepError> {
    let mut due = store
        .missing_messages(source.folder, Timestamp::now(), RETRIES_AT_ONCE)
        .await?;
    if due.is_empty() {
        return Ok(Vec::new());
    }
    let named: HashSet<&ServerId> = entries
        .iter()
        .map(|entry| match entry {
            Entry::Fetch { id, .. } => id,
            Entry::Change(change) => match change.as_ref() {
                store::MessageChange::Upsert(message) => &message.server_id,
                store::MessageChange::Update { server_id, .. }
                | store::MessageChange::Missing { server_id, .. }
                | store::MessageChange::Remove(server_id) => server_id,
            },
        })
        .collect();
    due.retain(|message| !named.contains(&message.server_id));
    Ok(due
        .into_iter()
        .filter_map(|message| {
            Some(Entry::Fetch {
                server: MessageId::from_stored(message.server_id.as_str())?,
                id: message.server_id,
                given_up: message.tries,
            })
        })
        .collect())
}

/// The entries as the store takes them, in their order, with the messages to fetch fetched.
async fn changes<T: AccessTokens>(
    graph: &GraphClient<T>,
    source: &Source,
    entries: Vec<Entry>,
    trying: Trying,
) -> Result<Vec<store::MessageChange>, StepError> {
    let fetches = entries
        .iter()
        .filter(|entry| matches!(entry, Entry::Fetch { .. }))
        .count();
    if fetches > 0 {
        tracing::debug!(fetches, "fetching messages the page only half describes");
    }
    futures_util::stream::iter(entries)
        .map(|entry| fetched(graph, source, entry, trying))
        .buffered(FETCHES_AT_ONCE)
        .try_collect()
        .await
}

/// The entry's change, fetching its message first if it has to be.
async fn fetched<T: AccessTokens>(
    graph: &GraphClient<T>,
    source: &Source,
    entry: Entry,
    trying: Trying,
) -> Result<store::MessageChange, StepError> {
    let (server, id, given_up) = match entry {
        Entry::Change(change) => return Ok(*change),
        Entry::Fetch {
            server,
            id,
            given_up,
        } => (server, id, given_up),
    };
    match graph.fetch_message(&server).await {
        Ok(record) => Ok(record
            .filter(|record| !map::placed_elsewhere(record, &source.server))
            .and_then(|record| map::message(&record))
            // Gone, or in another folder by now: this one has nothing more to wait for.
            .map_or(
                store::MessageChange::Remove(id),
                store::MessageChange::Upsert,
            )),
        Err(error) => match StepError::of_item(error) {
            StepError::Item(error) if trying.leave_out || given_up > 0 => {
                tracing::warn!(%error, given_up, "a message cannot be read; it is left for later");
                let wait = trying
                    .backoff
                    .wait(given_up.saturating_add(1), jitter())
                    .as_millis();
                let now = Timestamp::now().unix_millis();
                Ok(store::MessageChange::Missing {
                    server_id: id,
                    retry_at: Timestamp::from_unix_millis(
                        now.saturating_add(i64::try_from(wait).unwrap_or(i64::MAX)),
                    ),
                })
            }
            error => Err(error),
        },
    }
}
