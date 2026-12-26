//! Drafts and sending: how a message leaves exactly once.
//!
//! Gmail has no key that makes a request count once. What it has is the draft: its id stays while
//! its message is replaced at every save, and sending it deletes it and makes "a new message with
//! an updated ID […] with the SENT system label"
//! (<https://developers.google.com/workspace/gmail/api/guides/drafts>). So a message is only ever
//! sent by its draft's id ([`GmailClient::send_draft`]), never directly, and after a lost answer
//! the mailbox itself is asked what happened ([`GmailClient::settle_send`]):
//!
//! | What is there | What it means |
//! |---|---|
//! | the draft's message with the label Sent, or a sent message with our `Message-ID` | [`Settled::Sent`] |
//! | the draft | [`Settled::StillDraft`]: not sent so far, though the request may still be on its way |
//! | neither | [`Settled::Gone`], with the messages sent since, for the caller to compare |
//!
//! Developers report that Gmail replaces our `Message-ID`; a live run has to show it. Until then
//! the last line is the usual one, and the caller compares recipients, subject and time.

use std::fmt;

use bytes::Bytes;
use my_mail_model::Timestamp;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::client::{CHECK_HOLDS, Call, GmailClient, Repeat};
use crate::error::{ErrorKind, GmailError};
use crate::history::HistoryEvent;
use crate::ids::{DraftId, HistoryId, LabelId, MessageId, PageToken, SystemLabel, ThreadId};
use crate::lists::{ListPage, ListQuery, PAGE, Pages};
use crate::messages::{CLOCK_ROOM, Message};
use crate::tokens::AccessTokens;
use crate::uploads::{Content, MAX_DRAFT_BYTES, MessageFile, Upload};

/// The most drafts one list may have.
const MAX_DRAFTS: usize = 100_000;
/// The most messages sent since an attempt that are looked at.
const MAX_CANDIDATES: usize = 100;

/// A draft: its own id, and the message it holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// Its id, which stays.
    pub id: DraftId,
    /// Its message, which is another one after every save.
    pub message_id: MessageId,
    /// Its conversation.
    pub thread_id: Option<ThreadId>,
}

impl Draft {
    fn parse(value: &Value) -> Result<Self, &'static str> {
        let message = &value["message"];
        Ok(Self {
            id: value["id"]
                .as_str()
                .and_then(DraftId::new)
                .ok_or("a draft in the answer has no usable id")?,
            message_id: message["id"]
                .as_str()
                .and_then(MessageId::new)
                .ok_or("a draft in the answer has no message")?,
            thread_id: message["threadId"].as_str().and_then(ThreadId::new),
        })
    }
}

/// Everything that has to be known about a send before it is tried. Store it first, then send.
#[derive(Clone, PartialEq, Eq)]
pub struct SendAttempt {
    /// The draft, as it was looked at when the message was ready.
    pub draft: Draft,
    /// Where the mailbox stood then ([`Profile::history_id`](crate::Profile::history_id)).
    pub since: HistoryId,
    /// When that was.
    pub at: Timestamp,
    /// The `Message-ID` in the draft, `<` and `>` included.
    pub message_id_header: Option<String>,
}

impl fmt::Debug for SendAttempt {
    /// Without the `Message-ID`, which holds the sender's domain.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendAttempt")
            .field("draft", &self.draft)
            .field("since", &self.since)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// A message that was sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    /// The new message, in Sent.
    pub id: MessageId,
    /// Its conversation.
    pub thread_id: Option<ThreadId>,
}

/// What became of a send nobody answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settled {
    /// It was sent: this is the message.
    Sent(Sent),
    /// The draft is there, unsent so far. It does not prove that the request is not on its way.
    StillDraft(Draft),
    /// The draft is gone. Sent since then were these, the newest first, with the headers of a list:
    /// ours is among them when it was sent, and when none is ours, the draft was deleted elsewhere.
    Gone(Vec<Message>),
}

impl<T: AccessTokens> GmailClient<T> {
    /// Makes a draft of a message (RFC 5322), in a conversation when it is an answer: then its
    /// subject and its `References` have to fit too
    /// (<https://developers.google.com/workspace/gmail/api/guides/threads>). Ten quota units.
    /// `progress` is told how many bytes arrived.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]. After [`GmailError::OutcomeUnknown`] a draft may be there: look for it
    /// with [`GmailClient::drafts_made_since`] before making another.
    pub async fn create_draft(
        &self,
        message: impl Into<Bytes> + Send,
        thread: Option<&ThreadId>,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Draft, GmailError> {
        let mut about = json!({"message": {}});
        if let Some(thread) = thread {
            about["message"]["threadId"] = thread.as_str().into();
        }
        let upload = Upload {
            method: Method::POST,
            url: self.inner.config.endpoint.upload(["drafts"]),
            about,
            limit: MAX_DRAFT_BYTES,
            repeat: Repeat::Never,
            units: 10,
            last_seen: None,
            progress,
        };
        self.upload(&upload, Content::Here(message.into()), Draft::parse)
            .await
    }

    /// Replaces the message of a draft, when it still is the one last seen: another computer or the
    /// web page may have changed it. Gmail has no condition for this, so the draft is looked at
    /// right before, and again before the last piece when the message takes several or one has to be sent again.
    /// Thirty-five quota units, and twenty for each further look.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::DraftChanged`] when it holds another message, and
    /// [`GmailError::NotFound`] when it is gone: sent or deleted. After
    /// [`GmailError::OutcomeUnknown`] it may hold the new message.
    pub async fn update_draft(
        &self,
        last_seen: &Draft,
        message: impl Into<Bytes> + Send,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Draft, GmailError> {
        let now = self
            .json(&self.look(&last_seen.id))
            .await?
            .read(Draft::parse)?;
        if now.message_id != last_seen.message_id {
            return Err(GmailError::DraftChanged);
        }
        let mut about = json!({"id": last_seen.id.as_str(), "message": {}});
        if let Some(thread) = &now.thread_id {
            about["message"]["threadId"] = thread.as_str().into();
        }
        let upload = Upload {
            method: Method::PUT,
            url: self
                .inner
                .config
                .endpoint
                .upload(["drafts", last_seen.id.as_str()]),
            about,
            limit: MAX_DRAFT_BYTES,
            repeat: Repeat::Harmless,
            units: 15,
            last_seen: Some(last_seen),
            progress,
        };
        self.upload(&upload, Content::Here(message.into()), Draft::parse)
            .await
    }

    /// Deletes a draft for good, when it still is the one last seen; not into the bin. The draft is looked at right
    /// before each request, also before one that is sent again. Thirty quota units. Whether this deleted it: `false` when it was gone by then,
    /// because of somebody else or of an earlier request that had no answer.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found"; [`GmailError::DraftChanged`] when it holds another message, and stays.
    pub async fn delete_draft(&self, last_seen: &Draft) -> Result<bool, GmailError> {
        let mut retry = 0;
        loop {
            let look = self.look(&last_seen.id).and_reserve(10);
            let now = match self.json(&look).await {
                Err(error) if error.is_not_found() => return Ok(false),
                now => now?.read(Draft::parse)?,
            };
            if now.message_id != last_seen.message_id {
                return Err(GmailError::DraftChanged);
            }
            let call = Call::delete(self.me(["drafts", last_seen.id.as_str()]), 0).once();
            match self.done(&call).await {
                Ok(()) => return Ok(true),
                Err(error) if error.is_not_found() => return Ok(false),
                // Another device can write into it during the pause.
                Err(
                    error @ (GmailError::Throttled { .. } | GmailError::ServiceUnavailable { .. }),
                ) => self.wait(error, retry).await?,
                Err(error) => return Err(error),
            }
            retry += 1;
        }
    }

    /// Whether a draft is there and still the one last seen.
    pub(crate) async fn is_still(&self, last_seen: &Draft) -> Result<(), GmailError> {
        let now = self.json(&self.look(&last_seen.id)).await?;
        if now.read(Draft::parse)?.message_id == last_seen.message_id {
            Ok(())
        } else {
            Err(GmailError::DraftChanged)
        }
    }

    fn look(&self, id: &DraftId) -> Call {
        let mut url = self.me(["drafts", id.as_str()]);
        url.query_pairs_mut().append_pair("format", "minimal");
        Call::get(url, 20)
    }

    /// A draft as it is now; `None` when it was sent or deleted. Its content is its message's
    /// ([`GmailClient::raw_message`]). Twenty quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`] but "not found".
    pub async fn draft(&self, id: &DraftId) -> Result<Option<Draft>, GmailError> {
        let answer = self.json_if_there(&self.look(id)).await?;
        answer.map(|answer| answer.read(Draft::parse)).transpose()
    }

    /// One page of drafts, the newest first. Five quota units. By it a message with the label
    /// Drafts finds its draft.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn draft_page(
        &self,
        page: Option<&PageToken>,
    ) -> Result<ListPage<Draft>, GmailError> {
        let mut url = self.me(["drafts"]);
        url.query_pairs_mut()
            .append_pair("maxResults", &PAGE.to_string());
        if let Some(page) = page {
            url.query_pairs_mut()
                .append_pair("pageToken", page.as_str());
        }
        self.json(&Call::get(url, 5))
            .await?
            .read(|value| ListPage::parse(value, "drafts", Draft::parse))
    }

    /// Every draft.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn all_drafts(&self) -> Result<Vec<Draft>, GmailError> {
        let mut drafts: Vec<Draft> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut pages = Pages::default();
        let mut next = None;
        loop {
            let page = self.draft_page(next.as_ref()).await?;
            let count = page.items.len();
            drafts.extend(
                page.items
                    .into_iter()
                    .filter(|draft| seen.insert(draft.id.clone())),
            );
            next = pages.follow(count, page.next, MAX_DRAFTS)?;
            if next.is_none() {
                return Ok(drafts);
            }
        }
    }

    /// The drafts whose message came since `since`: where the draft is that
    /// [`GmailClient::create_draft`] made without saying so. The caller compares their content.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]; [`GmailError::HistoryExpired`] when it is too long ago: then
    /// [`GmailClient::all_drafts`] is left.
    pub async fn drafts_made_since(&self, since: HistoryId) -> Result<Vec<Draft>, GmailError> {
        let added = self.added_since(since).await?;
        if added.is_empty() {
            return Ok(Vec::new());
        }
        let mut drafts = self.all_drafts().await?;
        drafts.retain(|draft| added.contains(&draft.message_id));
        Ok(drafts)
    }

    /// Sends a draft. A hundred and twenty quota units: it is looked at once more right before, and
    /// it leaves within [`CHECK_HOLDS`] of that or not at all.
    ///
    /// It is sent again only after an answer that says nothing was done. A `200` proves that Gmail
    /// took it, not that it is delivered: past the day's limit of an account it may come back as a
    /// message.
    ///
    /// # Errors
    ///
    /// [`GmailError::OutcomeUnknown`] when nobody answered: [`GmailClient::settle_send`] finds out.
    /// Every other error means that it was not sent, [`GmailError::DraftChanged`] and
    /// [`GmailError::NotFound`] that the draft is not what was to be sent.
    pub async fn send_draft(&self, attempt: &SendAttempt) -> Result<Sent, GmailError> {
        // The look and the send are paid for before the look, so that no wait comes between them.
        let look = self.look(&attempt.draft.id).and_reserve(100);
        let now = self.json(&look).await?.read(Draft::parse)?;
        let looked = Instant::now();
        if now.message_id != attempt.draft.message_id {
            return Err(GmailError::DraftChanged);
        }
        let call = Call::post(self.me(["drafts", "send"]), Repeat::Never, 0)
            .json(&json!({"id": attempt.draft.id.as_str()}))
            .leaves_by(looked + CHECK_HOLDS);
        let answer = self.json(&call).await?;
        answer
            .read(|value| {
                Ok(Sent {
                    id: crate::messages::message_id(value)?,
                    thread_id: value["threadId"].as_str().and_then(ThreadId::new),
                })
            })
            .map_err(GmailError::unknown)
    }

    /// What became of a send that ended in [`GmailError::OutcomeUnknown`]. It changes nothing and
    /// may be asked as often as wanted. How soon a sent message shows in the history, no page says:
    /// when [`Settled::Gone`] holds none of ours, ask again a little later before taking the
    /// message for not sent.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]: then it is still not known.
    pub async fn settle_send(&self, attempt: &SendAttempt) -> Result<Settled, GmailError> {
        let ours = std::slice::from_ref(&attempt.draft.message_id);
        if let Some(message) = self
            .message_labels(ours)
            .await?
            .into_iter()
            .flatten()
            .next()
            && message.has(SystemLabel::Sent)
        {
            return Ok(Settled::Sent(sent(&message)));
        }
        if let Some(draft) = self.draft(&attempt.draft.id).await? {
            return Ok(Settled::StillDraft(draft));
        }
        let mut found = self.sent_since(attempt.since, attempt.at).await?;
        if let Some(header) = &attempt.message_id_header
            && let Some(message) = found.iter().find(|message| {
                message.headers.get("Message-ID").map(str::trim) == Some(header.trim())
            })
        {
            return Ok(Settled::Sent(sent(message)));
        }
        found.sort_by_key(|message| std::cmp::Reverse(message.received_at));
        Ok(Settled::Gone(found))
    }

    /// The messages sent since the mailbox stood at `since`, which was the moment `at`, as a list describes them. It changes nothing.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`].
    pub async fn sent_since(
        &self,
        since: HistoryId,
        at: Timestamp,
    ) -> Result<Vec<Message>, GmailError> {
        let ids = match self.added_since(since).await {
            Ok(ids) => ids,
            Err(error) if error.kind() == ErrorKind::HistoryExpired => {
                let earliest = at
                    .unix_millis()
                    .saturating_sub(i64::try_from(CLOCK_ROOM.as_millis()).unwrap_or(i64::MAX));
                let query = ListQuery::labelled(SystemLabel::Sent)
                    .with_spam_and_trash()
                    .received_after(Timestamp::from_unix_millis(earliest));
                self.all_messages(&query)
                    .await?
                    .into_iter()
                    .map(|message| message.id)
                    .collect()
            }
            Err(error) => return Err(error),
        };
        let mut found = Vec::new();
        for ids in ids.chunks(MAX_CANDIDATES) {
            let messages = self.message_summaries(ids).await?;
            found.extend(
                messages
                    .into_iter()
                    .flatten()
                    .filter(|message| message.has(SystemLabel::Sent)),
            );
        }
        Ok(found)
    }

    /// The messages that came since `since`, whatever became of them.
    async fn added_since(&self, since: HistoryId) -> Result<Vec<MessageId>, GmailError> {
        let mut added: Vec<MessageId> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut pages = Pages::default();
        let mut next = None;
        loop {
            let page = self.history_page(since, next.as_ref()).await?;
            let count = page.records.len();
            for event in page.records.into_iter().flat_map(|record| record.events) {
                // A draft that is sent may show as a new message or as a label put on one.
                let (HistoryEvent::Added { id, .. } | HistoryEvent::LabelsAdded { id, .. }) = event
                else {
                    continue;
                };
                if seen.insert(id.clone()) {
                    added.push(id);
                }
            }
            next = pages.follow(count, page.next, MAX_DRAFTS)?;
            if next.is_none() {
                return Ok(added);
            }
        }
    }
}

fn sent(message: &Message) -> Sent {
    Sent {
        id: message.id.clone(),
        thread_id: message.thread_id.clone(),
    }
}

/// How an old message is put into the mailbox.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Insertion {
    /// The labels it gets; with none it is in All mail alone. Unread is one of them.
    pub labels: Vec<LabelId>,
    /// The conversation it belongs to; without one, Gmail finds it by its headers.
    pub thread: Option<ThreadId>,
    /// Lets Gmail look at it as if it had just arrived: spam, filters and categories
    /// (`messages.import`), though never into spam. Otherwise it goes in as it is, "bypassing most
    /// scanning and classification" (`messages.insert`).
    pub as_if_received: bool,
}

impl<T: AccessTokens> GmailClient<T> {
    /// Puts a message (RFC 5322) into the mailbox without sending it to anybody: old mail brought
    /// along. It is ordered by its own `Date`. Twenty-five quota units.
    ///
    /// # Errors
    ///
    /// Any [`GmailError`]. After [`GmailError::OutcomeUnknown`] look for it by its `Message-ID`
    /// ([`ListQuery::matching`] with `rfc822msgid:`) before putting it in again.
    pub async fn insert_message(
        &self,
        message: impl Into<Bytes> + Send,
        how: &Insertion,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Message, GmailError> {
        self.insert(Content::Here(message.into()), how, progress)
            .await
    }

    /// As [`GmailClient::insert_message`], for a message in a file: `size` bytes from its start. It is
    /// read a piece at a time.
    ///
    /// # Errors
    ///
    /// The same; [`GmailError::Source`] when the file cannot be read or is shorter: then the message
    /// was not put in.
    pub async fn insert_file(
        &self,
        file: &mut dyn MessageFile,
        size: u64,
        how: &Insertion,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Message, GmailError> {
        self.insert(Content::File(file, size), how, progress).await
    }

    async fn insert(
        &self,
        message: Content<'_>,
        how: &Insertion,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Message, GmailError> {
        if how
            .labels
            .iter()
            .any(|label| label.system() == Some(SystemLabel::Draft))
        {
            return Err(GmailError::InvalidInput("a draft is made, not put in"));
        }
        let mut about = json!({"labelIds": LabelId::texts(&how.labels)});
        if let Some(thread) = &how.thread {
            about["threadId"] = thread.as_str().into();
        }
        let endpoint = &self.inner.config.endpoint;
        let mut url = if how.as_if_received {
            endpoint.upload(["messages", "import"])
        } else {
            endpoint.upload(["messages"])
        };
        url.query_pairs_mut()
            .append_pair("internalDateSource", "dateHeader");
        if how.as_if_received {
            url.query_pairs_mut().append_pair("neverMarkSpam", "true");
        }
        let upload = Upload {
            method: Method::POST,
            url,
            about,
            limit: crate::uploads::MAX_INSERT_BYTES,
            repeat: Repeat::Never,
            units: 25,
            last_seen: None,
            progress,
        };
        self.upload(&upload, message, Message::parse).await
    }
}
