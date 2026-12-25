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
use my_mail_graph::AccessTokens;
use my_mail_model::{DeltaCursor, FolderId, ServerId, Timestamp};
use my_mail_provider::{
    Client, ErrorKind, MessageNews, NewsError, PageOf, Placed, ProviderError, is_elsewhere,
};
use my_mail_store as store;
use my_mail_store::{MessagePage, MessagesApplied, Store};

use crate::config::{Backoff, jitter};

/// How many whole messages are fetched at once. The client keeps the mailbox within Microsoft's
/// limit whatever this is.
const FETCHES_AT_ONCE: usize = 4;

/// How many messages given up earlier are asked for again with one round.
pub(crate) const RETRIES_AT_ONCE: usize = 20;

/// Why a step of the sync failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StepError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// The server answers, and fails to give one single message or folder.
    #[error(transparent)]
    Item(ProviderError),
    #[error(transparent)]
    Store(#[from] store::StoreError),
    /// The server refused to start a round from nothing with "start over".
    #[error("{0} asked to start over a round that had just started")]
    NoStart(&'static str),
    /// A round goes on for longer than the folder explains, or in a circle.
    #[error("the delta round from {0} does not end")]
    Endless(&'static str),
}

impl From<NewsError> for StepError {
    fn from(error: NewsError) -> Self {
        match error {
            NewsError::Mailbox(error) => Self::Provider(error),
            NewsError::Item(error) => Self::Item(error),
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

impl Trying {
    /// Whether the page goes on without a message that was given up `given_up` times before.
    pub(crate) fn leaves_out(self, given_up: u32) -> bool {
        self.leave_out || given_up > 0
    }

    /// When to ask again for a message that was given up `given_up` times before, and now.
    pub(crate) fn retry_at(self, given_up: u32) -> Timestamp {
        let wait = self.backoff.wait(given_up.saturating_add(1), jitter());
        let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
        Timestamp::from_unix_millis(Timestamp::now().unix_millis().saturating_add(wait))
    }
}

/// The folder a page is read of.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub(crate) folder: FolderId,
    pub(crate) server: ServerId,
}

/// What reading a page did; `A` is what the store says of it.
#[derive(Debug)]
pub(crate) enum PageRead<A> {
    /// It is stored; `next` is the link of the page after it, if the round goes on.
    Stored { applied: A, next: Option<String> },
    /// The server asked to start over, and the store is ready to; what is stored stays until the
    /// new pass is in.
    Restarted,
}

/// Reads the next page of the folder's round and stores it. `storing` is set once the page is
/// being written.
pub(crate) async fn read<T: AccessTokens>(
    mailbox: &Client<T>,
    store: &Store,
    source: &Source,
    storing: &AtomicBool,
    trying: Trying,
) -> Result<PageRead<MessagesApplied>, StepError> {
    let state = store.message_sync_state(source.folder).await?;
    let answer = mailbox
        .message_page(PageOf::Folder(&source.server), state.cursor.as_ref())
        .await;
    let page = match answer {
        Ok(page) => page,
        Err(error) if error.kind() == ErrorKind::CursorExpired => {
            if state.cursor.is_none() {
                return Err(StepError::NoStart(mailbox.server_name()));
            }
            tracing::debug!("the folder's delta expired; reading it from the start");
            store.restart_message_sync(source.folder).await?;
            return Ok(PageRead::Restarted);
        }
        Err(error) => return Err(error.into()),
    };
    let cursor = page.cursor;
    let next = next(&cursor);
    let mut entries = entries(store, source, page.news).await?;
    if next.is_none() {
        entries.extend(given_up(store, source, &entries).await?);
    }
    let changes = changes(mailbox, source, entries, trying).await?;
    storing.store(true, Ordering::SeqCst);
    let applied = store
        .apply_message_page(source.folder, MessagePage { changes, cursor })
        .await?;
    Ok(PageRead::Stored { applied, next })
}

/// The link of the next page, if the round goes on.
pub(crate) fn next(cursor: &DeltaCursor) -> Option<String> {
    match cursor {
        DeltaCursor::Next(link) => Some(link.as_str().to_owned()),
        DeltaCursor::Done(_) => None,
    }
}

/// A change of the page, or a message to fetch in its place.
enum Entry {
    Change(Box<store::MessageChange>),
    Fetch {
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
    news: Vec<MessageNews>,
) -> Result<Vec<Entry>, StepError> {
    let partial: Vec<ServerId> = news
        .iter()
        .filter_map(|one| match one {
            MessageNews::Part { id, .. } => Some(id.clone()),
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

    let mut entries = Vec::with_capacity(news.len());
    for one in news {
        let (id, place) = match &one {
            MessageNews::Whole(placed) => (placed.message.server_id.clone(), placed.place.as_ref()),
            MessageNews::Part { id, place, .. } => (id.clone(), place.as_ref()),
            // The last three only a mailbox says (`mailbox.rs`); asking for the whole message is right for them anywhere.
            MessageNews::Removed(id)
            | MessageNews::Marked { id, .. }
            | MessageNews::Listed { id, .. }
            | MessageNews::Fetch(id) => (id.clone(), None),
        };
        if matches!(one, MessageNews::Removed(_)) || is_elsewhere(place, &source.server) {
            held.remove(&id);
            fetching.remove(&id);
            entries.push(Entry::change(store::MessageChange::Remove(id)));
            continue;
        }
        if fetching.contains(&id) {
            // The whole message says it.
            continue;
        }
        match one {
            MessageNews::Whole(placed) => {
                entries.push(Entry::change(upsert(*placed)));
                held.insert(id);
            }
            MessageNews::Part { patch, .. } if held.contains(&id) => {
                entries.push(Entry::change(store::MessageChange::Update {
                    server_id: id,
                    patch: *patch,
                }));
            }
            MessageNews::Part { .. }
            | MessageNews::Marked { .. }
            | MessageNews::Listed { .. }
            | MessageNews::Fetch(_)
            | MessageNews::Removed(_) => {
                fetching.insert(id.clone());
                entries.push(Entry::Fetch { id, given_up: 0 });
            }
        }
    }
    Ok(entries)
}

/// A whole message as the store takes it.
fn upsert(placed: Placed) -> store::MessageChange {
    let names = store::MailNames {
        internet_id: placed.internet_id,
        references: placed.references,
    };
    if names.is_empty() {
        store::MessageChange::Upsert(placed.message)
    } else {
        store::MessageChange::UpsertNamed(placed.message, names)
    }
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
                store::MessageChange::Upsert(message)
                | store::MessageChange::UpsertNamed(message, _) => &message.server_id,
                store::MessageChange::Update { server_id, .. }
                | store::MessageChange::Missing { server_id, .. }
                | store::MessageChange::Remove(server_id) => server_id,
            },
        })
        .collect();
    due.retain(|message| !named.contains(&message.server_id));
    Ok(due
        .into_iter()
        .map(|message| Entry::Fetch {
            id: message.server_id,
            given_up: message.tries,
        })
        .collect())
}

/// The entries as the store takes them, in their order, with the messages to fetch fetched.
async fn changes<T: AccessTokens>(
    mailbox: &Client<T>,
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
        .map(|entry| fetched(mailbox, source, entry, trying))
        .buffered(FETCHES_AT_ONCE)
        .try_collect()
        .await
}

/// The entry's change, fetching its message first if it has to be.
async fn fetched<T: AccessTokens>(
    mailbox: &Client<T>,
    source: &Source,
    entry: Entry,
    trying: Trying,
) -> Result<store::MessageChange, StepError> {
    let (id, given_up) = match entry {
        Entry::Change(change) => return Ok(*change),
        Entry::Fetch { id, given_up } => (id, given_up),
    };
    match mailbox.message(&id).await {
        Ok(found) => Ok(found
            .filter(|found| !is_elsewhere(found.place.as_ref(), &source.server))
            // Gone, or in another folder by now: this one has nothing more to wait for.
            .map_or(store::MessageChange::Remove(id), upsert)),
        Err(error) => match StepError::from(error) {
            StepError::Item(error) if trying.leaves_out(given_up) => {
                tracing::warn!(%error, given_up, "a message cannot be read; it is left for later");
                Ok(store::MessageChange::Missing {
                    server_id: id,
                    retry_at: trying.retry_at(given_up),
                })
            }
            error => Err(error),
        },
    }
}
