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
//! What happens while this goes on is told between the pages (`meanwhile`).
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

use my_mail_gmail::{GmailClient, GmailError, HistoryId, LabelId, MessageChange, MessageId};
use my_mail_model::{DeltaCursor, ServerId, Timestamp};

use super::cursor::{Position, Step};
use super::listing::Listing;
use super::meanwhile::Meanwhile;
use super::{AnyTokens, GmailMailbox, NAME, is_of_one_item, map};
use crate::error::ProviderError;
use crate::sync::{MessageNews, NewsPage};

/// How many of the newest messages come first.
pub(super) const FIRST: usize = 50;
/// How many messages a page tells of: about what a third of a minute's quota reads.
pub(super) const PAGE: usize = 100;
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
pub(super) struct Lists {
    /// In the order they are told.
    pub(super) messages: Vec<(MessageId, Vec<LabelId>)>,
    /// They agreed in the end.
    pub(super) is_complete: bool,
}

/// What happened since a number of the history.
struct Changes {
    /// Where the history stood when it was asked.
    now: HistoryId,
    /// In the order they are told.
    messages: Vec<(MessageId, MessageChange)>,
}

/// The order of a round: by id, which nothing changes. Gmail numbers messages as they come, so the newest are first.
pub(super) fn order(one: &MessageId, other: &MessageId) -> Ordering {
    let key = |id: &MessageId| id.as_str().len();
    key(other).cmp(&key(one)).then_with(|| other.cmp(one))
}

pub(super) fn in_order<T>(mut messages: Vec<(MessageId, T)>) -> Vec<(MessageId, T)> {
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
            Step::List { .. } => self.list(position).await,
            Step::Listed { ref after, .. } => {
                let after = after.clone();
                self.go_on(position, Some(&after)).await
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
        {
            let mut known = self.known();
            known.reading = None;
            known.listing = None;
        }
        let (history, ids) = self.newest_ids().await?;
        self.known().meanwhile = Meanwhile::begin(history, &ids);
        let position = Position {
            step: Step::List { waited: 0 },
            history,
            told: None,
            again: None,
        };
        Ok(NewsPage {
            news: self.whole(&self.client, &ids).await?,
            cursor: position.cursor()?,
            is_live: false,
        })
    }

    /// While the lists are read: what happened, or their first page when they are there.
    async fn list(&self, position: Position) -> Result<NewsPage, ProviderError> {
        if self
            .lists(position.history, Duration::ZERO)
            .await?
            .is_some()
        {
            return self.go_on(position, None).await;
        }
        let between = self.between(&position, None).await?;
        let (news, told, is_live) = match between {
            Some(between) => (between.news, Some(between.told), between.is_live),
            None => (Vec::new(), position.told, true),
        };
        if news.is_empty() && self.lists(position.history, self.wait).await?.is_some() {
            return self.listed(Position { told, ..position }, None).await;
        }
        let next = Position { told, ..position }.waited();
        Ok(NewsPage {
            news,
            cursor: next.cursor()?,
            is_live,
        })
    }

    /// What happened meanwhile, or the next page of the lists.
    async fn go_on(
        &self,
        mut position: Position,
        after: Option<&MessageId>,
    ) -> Result<NewsPage, ProviderError> {
        if let Some(between) = self.between(&position, after).await? {
            position.told = Some(between.told);
            if !between.news.is_empty() {
                return Ok(NewsPage {
                    news: between.news,
                    cursor: position.waited().cursor()?,
                    is_live: between.is_live,
                });
            }
        }
        // After a new start they are read again.
        if self.lists(position.history, self.wait).await?.is_none() {
            return Ok(NewsPage {
                news: Vec::new(),
                cursor: position.waited().cursor()?,
                is_live: true,
            });
        }
        self.listed(position, after).await
    }

    /// The lists of the round that began at `since`, as soon as they are there and `wait` is not over.
    async fn lists(
        &self,
        since: HistoryId,
        wait: Duration,
    ) -> Result<Option<Arc<Lists>>, ProviderError> {
        if let Some(Told::Lists(lists)) = self.in_memory(since) {
            return Ok(Some(lists));
        }
        let waiting = {
            let mut known = self.known();
            let listing = known
                .listing
                .take()
                .filter(|listing| listing.is_of(since))
                .unwrap_or_else(|| {
                    Listing::begin(self.client.clone(), since, known.snoozed.clone())
                });
            let waiting = listing.waiting(wait);
            known.listing = Some(listing);
            waiting
        };
        waiting.await;
        let outcome = {
            let mut known = self.known();
            let outcome = known.listing.as_ref().and_then(Listing::take);
            if outcome.is_some() {
                known.listing = None;
            }
            outcome
        };
        let Some(lists) = outcome.transpose()? else {
            return Ok(None);
        };
        let lists = Arc::new(lists);
        // Those they were read with, or newer ones.
        self.labels_now().await?;
        self.keep(since, Told::Lists(Arc::clone(&lists)));
        Ok(Some(lists))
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
        let Some(Told::Lists(lists)) = self.in_memory(position.history) else {
            return Err(ProviderError::StartOver(NAME));
        };
        let labels = self.labels().await?;
        let (page, next) = page_of(&lists.messages, after);
        let news = {
            let known = self.known();
            page.iter()
                .filter_map(|(id, on)| {
                    let server = id_of(id)?;
                    Some(if known.meanwhile.touched.contains(id) {
                        MessageNews::Fetch(server)
                    } else {
                        MessageNews::Listed {
                            id: server,
                            marks: labels.marks(on),
                        }
                    })
                })
                .collect()
        };
        let told = position.told.filter(|_| next.is_some());
        let next = Position {
            step: next.map_or(Step::Rest, |after| Step::Listed {
                waited: 0,
                after: after.clone(),
            }),
            // Of all that were read in this round: what lists before a new start hid is still missing.
            again: position
                .again
                .or_else(|| (!lists.is_complete).then(in_a_while)),
            told,
            ..position
        };
        Ok(NewsPage {
            news,
            cursor: next.cursor()?,
            is_live: false,
        })
    }

    /// What happened since the last round.
    async fn look(&self, position: Position) -> Result<NewsPage, ProviderError> {
        {
            let mut known = self.known();
            known.reading = None;
            known.meanwhile = Meanwhile::default();
        }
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
        let (page, next) = page_of(&changes.messages, after);
        let news = self.news_of(&self.client.in_background(), page).await?;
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
            is_live: false,
        })
    }

    /// What this says of the messages; `client` asks for those that have to be read.
    pub(super) async fn news_of(
        &self,
        client: &GmailClient<AnyTokens>,
        page: &[(MessageId, MessageChange)],
    ) -> Result<Vec<MessageNews>, ProviderError> {
        let labels = self.labels().await?;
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
        news.extend(self.whole(client, &to_read).await?);
        Ok(news)
    }

    /// These messages whole, those that are gone as removed. When Gmail fails to give one of them, nobody knows which: then each is
    /// to be fetched by itself.
    pub(super) async fn whole(
        &self,
        client: &GmailClient<AnyTokens>,
        ids: &[MessageId],
    ) -> Result<Vec<MessageNews>, ProviderError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let found = match client.message_summaries(ids).await {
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
