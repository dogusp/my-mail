//! What happens while a mailbox is read for the first time.
//!
//! That can take hours, and new mail has to be there at once. So between the pages of the lists the history is asked what happened, and
//! that is told first.
//!
//! - **Nothing rests on it.** The round after the lists begins at the number from before all of them, and tells everything once more:
//!   what is lost here, by a new start of my-mail or because it was too much, comes then.
//! - **A page of it has new mail and messages that were told before.** One that is changed and was not told yet is told with the lists.
//!   So whatever is new to the store in such a page has just come in, and the user is told of it.
//! - **The lists are older than what was told in between.** A message it was about is not told as they have it, but fetched.
//! - **It is asked for before everything in the background**, the lists among it.
//! - **It never holds the lists up**: after a page of it one of the lists comes, however much happens.

use std::collections::HashSet;

use my_mail_gmail::{GmailError, HistoryId, ListQuery, MessageChange, MessageId, SystemLabel};

use super::GmailMailbox;
use super::cursor::Position;
use super::pages::{FIRST, PAGE, in_order, order};
use crate::error::ProviderError;
use crate::sync::MessageNews;

/// What is known of the round under way.
#[derive(Default)]
pub(super) struct Meanwhile {
    /// The history's number at the beginning of the round.
    since: Option<HistoryId>,
    /// Messages that were told, apart from those of the lists.
    shown: HashSet<MessageId>,
    /// Messages something happened to.
    pub(super) touched: HashSet<MessageId>,
    /// What is still to be told, in the order of a round.
    rest: Vec<(MessageId, MessageChange)>,
    /// The page before was one of these.
    is_turn_of_lists: bool,
}

impl Meanwhile {
    pub(super) fn begin(since: HistoryId, shown: &[MessageId]) -> Self {
        Self {
            since: Some(since),
            shown: shown.iter().cloned().collect(),
            ..Self::default()
        }
    }

    /// Notes what happened, in a round whose lists were told up to `after`.
    fn note(&mut self, changes: Vec<(MessageId, MessageChange)>, after: Option<&MessageId>) {
        for (id, change) in &changes {
            self.touched.insert(id.clone());
            if *change == MessageChange::Arrived {
                self.shown.insert(id.clone());
            }
        }
        let is_told = |id: &MessageId| {
            self.shown.contains(id) || after.is_some_and(|after| order(id, after).is_le())
        };
        self.rest = in_order(changes);
        self.rest
            .retain(|(id, change)| *change == MessageChange::Gone || is_told(id));
    }
}

/// What is to be told between two pages of the lists.
pub(super) struct Between {
    pub(super) news: Vec<MessageNews>,
    /// Up to where the history is told now.
    pub(super) told: HistoryId,
    /// Whether what is new in it has just come in.
    pub(super) is_live: bool,
}

impl GmailMailbox {
    /// What happened since the last time, in a round that is at `position` and whose lists were told up to `after`. `None` when it is
    /// the lists' turn.
    pub(super) async fn between(
        &self,
        position: &Position,
        after: Option<&MessageId>,
    ) -> Result<Option<Between>, ProviderError> {
        let since = position.history;
        let mut told = position.told.unwrap_or(since);
        let is_done = {
            let mut known = self.known();
            let meanwhile = &mut known.meanwhile;
            if meanwhile.since != Some(since) {
                *meanwhile = Meanwhile::begin(since, &[]);
                // Also when my-mail ends after every page.
                meanwhile.is_turn_of_lists = position.has_waited();
            }
            if std::mem::take(&mut meanwhile.is_turn_of_lists) {
                return Ok(None);
            }
            meanwhile.rest.is_empty()
        };
        if is_done {
            match self.client.changes_since(told).await {
                Ok(found) => {
                    told = found.cursor;
                    // A label may have another name by now, or be new.
                    if !found.messages.is_empty() {
                        self.labels_now().await?;
                    }
                    self.known().meanwhile.note(found.messages, after);
                }
                // The lists go on to their end, and the newest say what is new. Which of them just came nobody knows any more.
                Err(GmailError::HistoryExpired(_) | GmailError::EndlessList) => {
                    let (told, ids) = self.newest_ids().await?;
                    let news = self.whole(&self.client, &ids).await?;
                    let mut known = self.known();
                    known.meanwhile.touched.extend(ids.iter().cloned());
                    known.meanwhile.shown.extend(ids);
                    known.meanwhile.is_turn_of_lists = true;
                    return Ok(Some(Between {
                        news,
                        told,
                        is_live: false,
                    }));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let page: Vec<_> = {
            let known = self.known();
            known.meanwhile.rest.iter().take(PAGE).cloned().collect()
        };
        let news = self.news_of(&self.client, &page).await?;
        let mut known = self.known();
        let rest = &mut known.meanwhile.rest;
        rest.drain(..page.len().min(rest.len()));
        known.meanwhile.is_turn_of_lists = !news.is_empty();
        Ok(Some(Between {
            news,
            told,
            is_live: true,
        }))
    }

    /// The newest messages of the Inbox, and the history's number from before they were listed.
    pub(super) async fn newest_ids(&self) -> Result<(HistoryId, Vec<MessageId>), ProviderError> {
        let history = self.client.profile().await?.history_id;
        self.labels_now().await?;
        let inbox = self
            .client
            .message_page(&ListQuery::labelled(SystemLabel::Inbox), None)
            .await?;
        let ids = inbox.items.into_iter().take(FIRST).map(|one| one.id);
        Ok((history, ids.collect()))
    }
}
