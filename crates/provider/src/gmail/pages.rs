//! What is new in the mailbox, a page at a time.
//!
//! **The first time**, and when Gmail's history does not go back far enough any more:
//!
//! 1. The history's number is taken, before anything is read.
//! 2. The newest messages of the Inbox come first, whole, so that there is something to see.
//! 3. Everything is listed: the ids of all messages, and of those with each label, until the lists agree
//!    ([`Inventory`](my_mail_gmail::Inventory)). They are told a hundred at a time. What is not stored yet is fetched above; what is
//!    stored and was not named, or has a mark the lists do not have, is in doubt and asked about. **No list removes anything.**
//!
//! **Afterwards** each round asks the history what happened since. New messages are read here, a hundred at a time in batches; changed
//! labels need no request.
//!
//! **What was read is kept in memory** until its last page was told, and a page can be asked for again. If the memory is lost, by a new
//! start of my-mail, the lists or the history are asked again, and **the round goes on behind the last message it told**: a mailbox is
//! read in the end however often my-mail is closed meanwhile. That those asked again are newer does no harm. Whatever happened since the
//! round began is told once more by the next one, which sets the same labels again.

use std::cmp::Ordering;
use std::sync::Arc;
use std::time::Duration;

use my_mail_gmail::{
    GmailError, HistoryId, LabelId, ListQuery, MessageChange, MessageId, SystemLabel,
};
use my_mail_model::{DeltaCursor, ServerId, Timestamp};

use super::cursor::{Position, Step};
use super::{GmailMailbox, NAME, is_of_one_item, map};
use crate::error::ProviderError;
use crate::sync::{MessageNews, NewsPage};

/// How many of the newest messages come first.
const FIRST: usize = 50;
/// How many messages a page tells of: about what a third of a minute's quota reads.
const PAGE: usize = 100;
/// When lists that never agreed are read again. Until then the history tells what changes, and only what the lists hid is missing.
const LIST_AGAIN: Duration = Duration::from_hours(1);

/// What is told a page at a time.
pub(super) struct Reading {
    /// The history's number at the beginning of its round.
    since: HistoryId,
    told: Told,
}

#[derive(Clone)]
enum Told {
    Lists(Arc<Lists>),
    Changes(Arc<Changes>),
}

/// The mailbox as its lists say it is.
struct Lists {
    /// In the order they are told.
    messages: Vec<(MessageId, Vec<LabelId>)>,
    /// They agreed in the end.
    is_complete: bool,
}

/// What happened since a number of the history.
struct Changes {
    /// Where the history stood when it was asked.
    now: HistoryId,
    /// In the order they are told.
    messages: Vec<(MessageId, MessageChange)>,
}

/// The order of a round: by id, which nothing changes. Gmail numbers messages as they come, so the newest are first.
fn order(one: &MessageId, other: &MessageId) -> Ordering {
    let key = |id: &MessageId| id.as_str().len();
    key(other).cmp(&key(one)).then_with(|| other.cmp(one))
}

fn in_order<T>(mut messages: Vec<(MessageId, T)>) -> Vec<(MessageId, T)> {
    messages.sort_unstable_by(|(one, _), (other, _)| order(one, other));
    messages
}

fn id_of(message: &MessageId) -> Option<ServerId> {
    message.as_str().parse().ok()
}

/// The page of `all` that begins behind the message `after`, or behind where that one was, and the last message of the page if more
/// follow.
fn page_of<'a, T>(
    all: &'a [(MessageId, T)],
    after: Option<&MessageId>,
) -> (&'a [(MessageId, T)], Option<&'a MessageId>) {
    let from = after.map_or(0, |after| {
        all.partition_point(|(id, _)| order(id, after).is_le())
    });
    let rest = &all[from..];
    match rest.split_at_checked(PAGE) {
        Some((page, more)) if !more.is_empty() => (page, page.last().map(|(id, _)| id)),
        _ => (rest, None),
    }
}

impl GmailMailbox {
    /// The next page of what is new.
    pub(crate) async fn message_page(
        &self,
        cursor: Option<&DeltaCursor>,
    ) -> Result<NewsPage, ProviderError> {
        let Some(cursor) = cursor else {
            return self.newest().await;
        };
        let position =
            Position::read(cursor.link().as_str()).ok_or(ProviderError::StartOver(NAME))?;
        match position.step {
            Step::List => self.listed(position, None).await,
            Step::Listed { ref after } => {
                let after = after.clone();
                self.listed(position, Some(&after)).await
            }
            Step::Rest => self.look(position).await,
            Step::Changes { now, ref after } => {
                let after = after.clone();
                let changes = match self.in_memory(position.history) {
                    Some(Told::Changes(changes)) => changes,
                    _ => self.ask_history(position.history).await?,
                };
                self.changes(position, now, &changes, Some(&after)).await
            }
        }
    }

    /// The first page of a mailbox nothing is known of.
    async fn newest(&self) -> Result<NewsPage, ProviderError> {
        self.known().reading = None;
        let history = self.client.profile().await?.history_id;
        self.labels_now().await?;
        let inbox = self
            .client
            .message_page(&ListQuery::labelled(SystemLabel::Inbox), None)
            .await?;
        let ids: Vec<MessageId> = inbox
            .items
            .into_iter()
            .take(FIRST)
            .map(|one| one.id)
            .collect();
        let position = Position {
            step: Step::List,
            history,
            again: None,
        };
        Ok(NewsPage {
            news: self.whole(&ids).await?,
            cursor: position.cursor()?,
        })
    }

    /// Reads all lists into the memory, for the round that began at `since`.
    async fn lists(&self, since: HistoryId) -> Result<Arc<Lists>, ProviderError> {
        let client = self.client.in_background();
        let labels = self.labels_now().await?;
        let inventory = match client.inventory(&labels.that_count(), None).await {
            // A label went meanwhile: once more without it.
            Err(GmailError::NotFound(_) | GmailError::Rejected(_)) => {
                let labels = self.labels_now().await?;
                client.inventory(&labels.that_count(), None).await
            }
            inventory => inventory,
        }?;
        if !inventory.is_complete() {
            tracing::info!(
                "the mailbox did not rest while it was listed; it is listed again later"
            );
        }
        let lists = Arc::new(Lists {
            is_complete: inventory.is_complete(),
            messages: in_order(inventory.into_messages()),
        });
        self.keep(since, Told::Lists(Arc::clone(&lists)));
        Ok(lists)
    }

    fn keep(&self, since: HistoryId, told: Told) {
        self.known().reading = Some(Reading { since, told });
    }

    /// What was read for the round that began at `since`.
    fn in_memory(&self, since: HistoryId) -> Option<Told> {
        let known = self.known();
        let reading = known.reading.as_ref()?;
        (reading.since == since).then(|| reading.told.clone())
    }

    async fn listed(
        &self,
        position: Position,
        after: Option<&MessageId>,
    ) -> Result<NewsPage, ProviderError> {
        let lists = match self.in_memory(position.history) {
            Some(Told::Lists(lists)) => lists,
            _ => self.lists(position.history).await?,
        };
        let labels = self.labels().await?;
        let (page, next) = page_of(&lists.messages, after);
        let news = page
            .iter()
            .filter_map(|(id, on)| {
                Some(MessageNews::Listed {
                    id: id_of(id)?,
                    marks: labels.marks(on),
                })
            })
            .collect();
        let next = Position {
            step: next.map_or(Step::Rest, |after| Step::Listed {
                after: after.clone(),
            }),
            // Of all that were read in this round: what lists before a new start hid is still missing.
            again: position
                .again
                .or_else(|| (!lists.is_complete).then(in_a_while)),
            ..position
        };
        Ok(NewsPage {
            news,
            cursor: next.cursor()?,
        })
    }

    /// What happened since the last round.
    async fn look(&self, position: Position) -> Result<NewsPage, ProviderError> {
        self.known().reading = None;
        if position
            .again
            .is_some_and(|again| again <= Timestamp::now())
        {
            return Err(ProviderError::StartOver(NAME));
        }
        let changes = self.ask_history(position.history).await?;
        self.changes(position, changes.now, &changes, None).await
    }

    /// Reads what happened since `since` into the memory.
    async fn ask_history(&self, since: HistoryId) -> Result<Arc<Changes>, ProviderError> {
        let found = match self.client.changes_since(since).await {
            Ok(found) => found,
            // So much happened that the lists are the shorter way.
            Err(GmailError::EndlessList) => return Err(ProviderError::StartOver(NAME)),
            Err(error) => return Err(error.into()),
        };
        // A label may have another name by now, or be new.
        if !found.messages.is_empty() {
            self.labels_now().await?;
        }
        let changes = Arc::new(Changes {
            now: found.cursor,
            messages: in_order(found.messages),
        });
        if changes.messages.len() > PAGE {
            self.keep(since, Told::Changes(Arc::clone(&changes)));
        }
        Ok(changes)
    }

    async fn changes(
        &self,
        position: Position,
        now: HistoryId,
        changes: &Changes,
        after: Option<&MessageId>,
    ) -> Result<NewsPage, ProviderError> {
        let labels = self.labels().await?;
        let (page, next) = page_of(&changes.messages, after);
        let mut news = Vec::with_capacity(page.len());
        let mut to_read = Vec::new();
        for (id, change) in page {
            match change {
                MessageChange::Arrived | MessageChange::Look => to_read.push(id.clone()),
                MessageChange::Gone => news.extend(id_of(id).map(MessageNews::Removed)),
                MessageChange::Labels { added, removed } => {
                    // One nobody knows was made and taken away again, or is made this moment.
                    if added.iter().any(|label| !labels.knows(label)) {
                        to_read.push(id.clone());
                        continue;
                    }
                    let on = labels.marks(added);
                    let mut off = labels.marks(removed);
                    // A category stays while another label of the same name was put on.
                    off.take(&on);
                    if !(on.is_empty() && off.is_empty()) {
                        news.extend(id_of(id).map(|id| MessageNews::Marked { id, on, off }));
                    }
                }
            }
        }
        news.extend(self.whole(&to_read).await?);
        let next = match next {
            Some(after) => Position {
                step: Step::Changes {
                    now,
                    after: after.clone(),
                },
                ..position
            },
            None => Position {
                step: Step::Rest,
                history: now,
                ..position
            },
        };
        Ok(NewsPage {
            news,
            cursor: next.cursor()?,
        })
    }

    /// These messages whole, those that are gone as removed. When Gmail fails to give one of them, nobody knows which: then each is
    /// to be fetched by itself.
    async fn whole(&self, ids: &[MessageId]) -> Result<Vec<MessageNews>, ProviderError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let found = match self.client.in_background().message_summaries(ids).await {
            Ok(found) => found,
            Err(error) if is_of_one_item(&error) => {
                tracing::debug!(%error, "messages could not be read together");
                let ids = ids.iter().filter_map(id_of);
                return Ok(ids.map(MessageNews::Fetch).collect());
            }
            Err(error) => return Err(error.into()),
        };
        let labels = self.labels_of(found.iter().flatten()).await?;
        Ok(ids
            .iter()
            .zip(found)
            .filter_map(|(id, message)| match message {
                Some(message) => {
                    let placed = map::placed(&message, &labels)?;
                    Some(MessageNews::Whole(Box::new(placed)))
                }
                None => id_of(id).map(MessageNews::Removed),
            })
            .collect())
    }
}

/// When lists that did not agree are due again.
fn in_a_while() -> Timestamp {
    let wait = i64::try_from(LIST_AGAIN.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(Timestamp::now().unix_millis().saturating_add(wait))
}

#[cfg(test)]
mod unit {
    use super::*;

    fn id(number: usize) -> MessageId {
        MessageId::new(&format!("{number:x}")).unwrap()
    }

    #[test]
    fn a_page_begins_behind_the_last_message_told() {
        // More digits are more: 0x100 is newer than 0xff.
        let all = in_order(
            (1..=2 * PAGE + 100)
                .map(|number| (id(number), ()))
                .collect(),
        );
        assert_eq!(all[0].0, id(2 * PAGE + 100));
        assert_eq!(all[2 * PAGE + 99].0, id(1));
        let (first, next) = page_of(&all, None);
        assert_eq!((first, next), (&all[..PAGE], Some(&all[PAGE - 1].0)));
        let (second, next) = page_of(&all, next);
        assert_eq!(
            (second, next),
            (&all[PAGE..2 * PAGE], Some(&all[2 * PAGE - 1].0))
        );
        // A last page that is full is the last all the same.
        assert_eq!(page_of(&all, next), (&all[2 * PAGE..], None));
        assert_eq!(page_of(&all, Some(&id(1))), (&[][..], None));
        assert_eq!(page_of(&all[..0], None), (&[][..], None));

        // The one it was is gone, and newer ones came.
        let mut now = all.clone();
        now.remove(PAGE - 1);
        now.insert(0, (id(0xffff), ()));
        assert_eq!(page_of(&now, Some(&all[PAGE - 1].0)).0, second);
    }
}
