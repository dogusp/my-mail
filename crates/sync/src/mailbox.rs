//! One page of what is new in a mailbox that has one cursor for all of it (Gmail), from the server into the store.
//!
//! As in [`crate::page`], the page and the link to go on from are stored in one transaction, one page after the other. What is
//! different is what a page can say, and what follows from it:
//!
//! - It speaks of the whole mailbox, so there is no "elsewhere": a message that moved is the same message with another place, and
//!   one that is removed is gone for good.
//! - **Nothing is removed for being left out.** At the end of a full pass the store has the messages the pass did not name in
//!   doubt, and they come as work to ask about, like any message whose state is not known.
//! - A message that is not stored, and of which the page has only a part, is fetched whole. That is how the first load reads all of
//!   them, so several are fetched at once.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::{StreamExt as _, TryStreamExt as _};
use my_mail_graph::AccessTokens;
use my_mail_model::{AccountId, DeltaCursor, ServerId, Timestamp};
use my_mail_provider::{
    Client, ErrorKind, MessageNews, NewsError, NewsPage, PageOf, Placed, ProviderError,
};
use my_mail_store::{MailboxApplied, MailboxChange, MailboxPage, Store};

use crate::page::{self, PageRead, RETRIES_AT_ONCE, StepError, Trying};

/// How many whole messages are fetched at once. The client keeps the mailbox within its server's limits whatever this is.
const FETCHES_AT_ONCE: usize = 8;

/// Where the news comes from: the account's client, and in the tests what they say.
pub(crate) trait Source: Sync {
    fn server_name(&self) -> &'static str;

    fn page(
        &self,
        cursor: Option<&DeltaCursor>,
    ) -> impl Future<Output = Result<NewsPage, ProviderError>> + Send;

    fn message(
        &self,
        id: &ServerId,
    ) -> impl Future<Output = Result<Option<Placed>, NewsError>> + Send;
}

impl<T: AccessTokens> Source for Client<T> {
    fn server_name(&self) -> &'static str {
        self.server_name()
    }

    async fn page(&self, cursor: Option<&DeltaCursor>) -> Result<NewsPage, ProviderError> {
        self.message_page(PageOf::Mailbox, cursor).await
    }

    async fn message(&self, id: &ServerId) -> Result<Option<Placed>, NewsError> {
        self.message(id).await
    }
}

/// Reads the next page of the mailbox's round and stores it. `storing` is set once the page is being written.
pub(crate) async fn read(
    source: &impl Source,
    store: &Store,
    account: AccountId,
    storing: &AtomicBool,
    trying: Trying,
) -> Result<PageRead<MailboxApplied>, StepError> {
    let state = store.mailbox_sync_state(account).await?;
    let page = match source.page(state.cursor.as_ref()).await {
        Ok(page) => page,
        Err(error) if error.kind() == ErrorKind::CursorExpired => {
            if state.cursor.is_none() {
                return Err(StepError::NoStart(source.server_name()));
            }
            tracing::debug!("the mailbox's history expired; reading it from the start");
            store.restart_mailbox_sync(account).await?;
            return Ok(PageRead::Restarted);
        }
        Err(error) => return Err(error.into()),
    };
    let next = page::next(&page.cursor);
    let mut entries = entries(store, account, page.news).await?;
    if next.is_none() {
        entries.extend(given_up(store, account, &entries).await?);
    }
    let fetches = entries
        .iter()
        .filter(|entry| matches!(entry, Entry::Fetch { .. }))
        .count();
    tracing::debug!(entries = entries.len(), fetches, "a page of the mailbox");
    let changes = futures_util::stream::iter(entries)
        .map(|entry| fetched(source, entry, trying))
        .buffered(FETCHES_AT_ONCE)
        .try_collect()
        .await?;
    storing.store(true, Ordering::SeqCst);
    let (cursor, is_live) = (page.cursor, page.is_live);
    let mut applied = store
        .apply_mailbox_page(account, MailboxPage { changes, cursor })
        .await?;
    // What just came in is new mail, also while the old is still being read.
    applied.in_full_pass &= !is_live;
    Ok(PageRead::Stored { applied, next })
}

/// A change of the page, or a message to fetch in its place.
enum Entry {
    Change(ServerId, Box<MailboxChange>),
    Fetch {
        id: ServerId,
        /// How often it was given up already.
        given_up: u32,
    },
}

impl Entry {
    const fn id(&self) -> &ServerId {
        match self {
            Self::Change(id, _) | Self::Fetch { id, .. } => id,
        }
    }
}

/// What the page says, in its order. A page may speak of a message more than once.
async fn entries(
    store: &Store,
    account: AccountId,
    news: Vec<MessageNews>,
) -> Result<Vec<Entry>, StepError> {
    let partial: Vec<ServerId> = news
        .iter()
        .filter_map(|one| match one {
            MessageNews::Part { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    // The messages stored at each point of the page, as far as that matters.
    let mut held: HashSet<ServerId> = if partial.is_empty() {
        HashSet::new()
    } else {
        let known = store.known_in_mailbox(account, partial).await?;
        known.into_iter().collect()
    };
    // Those being fetched: what the page says of them further on is older than the answer.
    let mut fetching: HashSet<ServerId> = HashSet::new();
    let mut entries = Vec::with_capacity(news.len());
    for one in news {
        let (id, change) = match one {
            MessageNews::Removed(id) => {
                held.remove(&id);
                fetching.remove(&id);
                let change = MailboxChange::Remove(id.clone());
                entries.push(Entry::Change(id, Box::new(change)));
                continue;
            }
            MessageNews::Whole(placed) => {
                let id = placed.message.server_id.clone();
                (id, upsert(*placed))
            }
            MessageNews::Part { id, patch, place } => {
                let update = held.contains(&id).then(|| MailboxChange::Update {
                    server_id: id.clone(),
                    patch,
                    place,
                });
                (id, update)
            }
            // The whole message says which marks it has.
            MessageNews::Marked { id, .. }
            | MessageNews::Listed { id, .. }
            | MessageNews::Fetch(id) => (id, None),
        };
        if fetching.contains(&id) {
            continue;
        }
        entries.push(if let Some(change) = change {
            held.insert(id.clone());
            Entry::Change(id, Box::new(change))
        } else {
            fetching.insert(id.clone());
            Entry::Fetch { id, given_up: 0 }
        });
    }
    Ok(entries)
}

/// A whole message as the store takes it; `None` when it was not said where it is.
fn upsert(placed: Placed) -> Option<MailboxChange> {
    Some(MailboxChange::Upsert {
        place: placed.place?,
        message: Box::new(placed.message),
        internet_id: placed.internet_id,
    })
}

/// The messages given up earlier that are due now, except those the page itself speaks of.
async fn given_up(
    store: &Store,
    account: AccountId,
    entries: &[Entry],
) -> Result<Vec<Entry>, StepError> {
    let due = store
        .missing_in_mailbox(account, Timestamp::now(), RETRIES_AT_ONCE)
        .await?;
    let named: HashSet<&ServerId> = entries.iter().map(Entry::id).collect();
    Ok(due
        .into_iter()
        .filter(|message| !named.contains(&message.server_id))
        .map(|message| Entry::Fetch {
            id: message.server_id,
            given_up: message.tries,
        })
        .collect())
}

/// The entry's change, fetching its message first if it has to be.
async fn fetched(
    source: &impl Source,
    entry: Entry,
    trying: Trying,
) -> Result<MailboxChange, StepError> {
    let (id, given_up) = match entry {
        Entry::Change(_, change) => return Ok(*change),
        Entry::Fetch { id, given_up } => (id, given_up),
    };
    let error = match source.message(&id).await {
        Ok(None) => return Ok(MailboxChange::Remove(id)),
        Ok(Some(found)) => match upsert(found) {
            Some(change) => return Ok(change),
            None => None,
        },
        Err(error) => match StepError::from(error) {
            StepError::Item(error) if trying.leaves_out(given_up) => Some(error),
            error => return Err(error),
        },
    };
    let error = error.as_ref().map(tracing::field::display);
    tracing::warn!(
        error,
        given_up,
        "a message, or where it is, cannot be read; it is left for later"
    );
    Ok(MailboxChange::Missing {
        server_id: id,
        retry_at: trying.retry_at(given_up),
    })
}

#[cfg(test)]
#[path = "mailbox_tests.rs"]
mod tests;
