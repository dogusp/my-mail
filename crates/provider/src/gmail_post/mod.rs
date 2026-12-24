//! Sending through Gmail's own way, for an account with the user's own Google client: a sealed message is laid into a draft at Gmail,
//! and the draft is sent by its number.
//!
//! - **Never `messages.send`.** It has no number to ask about after a lost answer. A draft has one, and sending uses it up: a second
//!   request for the same draft finds none. So "send again" asks for the *same* draft as long as it is there.
//! - **Everything is written down before it is asked for** ([`AtGmail`], a text for the store), so that a crash or a lost answer never
//!   leads to a second draft that nobody knows of, or to a second message.
//! - **Gmail reads who gets a message from its header**, Bcc included, and takes Bcc out for the others. So the
//!   header has to name exactly those the message is for, and [`GmailLetter::read`] takes no other: an encrypted message never names Bcc
//!   beside To and Cc, and the one for a person of Bcc names that person alone (To and Cc are inside).
//! - Whether Gmail keeps our `Message-ID` in what it sends is not known, so the proof is the draft itself, and after it a sent message
//!   with our date, subject and people ([`GmailPost::settle`]).

mod error;
mod letter;
mod note;

use std::fmt;

use my_mail_gmail::{
    Draft, GmailClient, GmailError, HistoryId, ListQuery, Message, MessageId, SendAttempt, Settled,
    SystemLabel, ThreadId,
};
use my_mail_model::{InternetId, ServerId, Timestamp};

pub use error::GmailPostError;
pub use letter::GmailLetter;
pub use note::AtGmail;

use crate::gmail::{AnyTokens, GmailMailbox};
use crate::post::MarkError;
use note::{Laid, State};

/// How many messages are described at a time.
const AT_A_TIME: usize = 100;

/// How a message leaves through one account at Gmail. Cheap to clone.
#[derive(Clone)]
pub struct GmailPost {
    client: GmailClient<AnyTokens>,
}

impl fmt::Debug for GmailPost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GmailPost")
    }
}

/// What is known of a message after an attempt. There is no fourth.
#[must_use]
#[derive(Debug)]
pub enum GmailDelivery {
    /// Gmail took it. Its copy is this message, in Sent; nothing has to be put there.
    Accepted(ServerId),
    /// This attempt sent nothing, for certain.
    NotSent(GmailPostError),
    /// Nobody knows: [`GmailPost::settle`] looks.
    Unknown,
}

/// What a look after an attempt showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailLook {
    /// It was sent; this is the message in Sent.
    Sent(ServerId),
    /// The draft is there, so it was not sent so far. The request can still be on its way.
    StillDraft {
        /// Whether somebody else changed it meanwhile: then it is not what was to be sent.
        is_changed: bool,
    },
    /// The draft is gone, and nothing that was sent is ours: it was deleted elsewhere, sent with changes, or Gmail's history is
    /// behind. Nothing follows from it.
    Unsure,
}

impl GmailPost {
    /// The way out of the account behind `mailbox`, with the same connections and limits.
    #[must_use]
    pub fn new(mailbox: &GmailMailbox) -> Self {
        Self {
            client: mailbox.client().clone(),
        }
    }

    /// Lays the message into a draft at Gmail: into the one that is there, or into a new one, in the conversation `thread` when it is an
    /// answer. What is given back is stored before anything else, and is what [`GmailPost::send`] sends.
    ///
    /// `so_far` is what was stored for this message, or [`AtGmail::draft`] for a draft the user's text was saved in. A message that
    /// lies there already is not laid there again. `note` is asked before a new draft is made, and writes down durably what it
    /// is given: after a crash or a lost answer the draft is found by it, and no other is made.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`]. Nothing was sent. [`GmailPostError::ChangedElsewhere`] and [`GmailPostError::Gone`] are about the draft in
    /// `so_far`; without one the message gets a draft of its own.
    pub async fn lay<M, F>(
        &self,
        letter: &GmailLetter,
        thread: Option<&ServerId>,
        so_far: Option<&AtGmail>,
        note: M,
    ) -> Result<AtGmail, GmailPostError>
    where
        M: FnOnce(AtGmail) -> F,
        F: Future<Output = Result<(), MarkError>>,
    {
        let since = match so_far.map(|at| &at.0) {
            Some(State::Draft(draft)) => return self.lay_into(letter, draft).await,
            Some(State::Laid(laid) | State::Handed(laid, _)) => {
                return self.lay_again(letter, laid).await;
            }
            Some(State::Asked { since, at, named }) => {
                if let Some(found) = self.find(named, *since, *at).await? {
                    return self.take(letter, found).await;
                }
                if !named.contains(letter.internet_id()) {
                    // The earlier request can still come through, so both are looked for from now on.
                    let mut named = named.clone();
                    named.push(letter.internet_id().clone());
                    let (since, at) = (*since, *at);
                    note(AtGmail(State::Asked { since, at, named }))
                        .await
                        .map_err(GmailPostError::NotMarked)?;
                }
                *since
            }
            None => {
                let since = self.client.profile().await?.history_id;
                let at = Timestamp::now();
                let named = vec![letter.internet_id().clone()];
                note(AtGmail(State::Asked { since, at, named }))
                    .await
                    .map_err(GmailPostError::NotMarked)?;
                since
            }
        };
        let thread = thread.and_then(|id| ThreadId::new(id.as_str()));
        let made = match self.make(letter, thread.as_ref()).await {
            // The conversation went meanwhile: the message begins one of its own.
            Err(GmailError::NotFound(_)) if thread.is_some() => self.make(letter, None).await,
            made => made,
        };
        match made {
            Ok(draft) => self.look_at(letter, draft).await,
            Err(error @ GmailError::OutcomeUnknown(_)) => {
                let named = std::slice::from_ref(letter.internet_id());
                match self.find(named, since, Timestamp::now()).await {
                    Ok(Some((draft, _))) => self.look_at(letter, draft).await,
                    // It is looked for again before another is made.
                    _ => Err(error.into()),
                }
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn make(
        &self,
        letter: &GmailLetter,
        thread: Option<&ThreadId>,
    ) -> Result<Draft, GmailError> {
        self.client
            .create_draft(letter.bytes(), thread, &|_| {})
            .await
    }

    /// Replaces what a draft holds.
    async fn lay_into(
        &self,
        letter: &GmailLetter,
        draft: &Draft,
    ) -> Result<AtGmail, GmailPostError> {
        match self
            .client
            .update_draft(draft, letter.bytes(), &|_| {})
            .await
        {
            Ok(draft) => self.look_at(letter, draft).await,
            Err(GmailError::DraftChanged) => {
                // Perhaps by us: an answer was lost, or my-mail ended before it was written down.
                let Some(now) = self.client.draft(&draft.id).await? else {
                    return Err(GmailPostError::Gone);
                };
                let message = self.described(&now.message_id).await?;
                if message.is_some_and(|message| is_named(&message, letter.internet_id())) {
                    return self.look_at(letter, now).await;
                }
                Err(GmailPostError::ChangedElsewhere)
            }
            Err(GmailError::NotFound(_)) => Err(GmailPostError::Gone),
            Err(error) => Err(error.into()),
        }
    }

    /// The same for one that was laid down before: this message, or an earlier sealing of it.
    async fn lay_again(
        &self,
        letter: &GmailLetter,
        laid: &Laid,
    ) -> Result<AtGmail, GmailPostError> {
        if laid.internet_id != *letter.internet_id() {
            return self.lay_into(letter, &laid.draft).await;
        }
        match self.client.draft(&laid.draft.id).await? {
            None => Err(GmailPostError::Gone),
            Some(now) if now.message_id == laid.draft.message_id => {
                Ok(AtGmail(State::Laid(laid.clone())))
            }
            Some(_) => Err(GmailPostError::ChangedElsewhere),
        }
    }

    /// Takes a draft that was found by one of our names: what lies in it is this sealing, or an earlier one that it replaces.
    async fn take(
        &self,
        letter: &GmailLetter,
        (draft, lies_there): (Draft, InternetId),
    ) -> Result<AtGmail, GmailPostError> {
        if lies_there == *letter.internet_id() {
            self.look_at(letter, draft).await
        } else {
            self.lay_into(letter, &draft).await
        }
    }

    /// The draft that a request without an answer made for one of the sealings `named`, and which one lies in it.
    async fn find(
        &self,
        named: &[InternetId],
        since: HistoryId,
        at: Timestamp,
    ) -> Result<Option<(Draft, InternetId)>, GmailPostError> {
        let drafts = match self.client.drafts_made_since(since).await {
            Err(GmailError::HistoryExpired(_)) => {
                // Days ago: Gmail's search knows it by now.
                tracing::debug!(
                    at = at.unix_millis(),
                    "the history is gone; searching for a draft"
                );
                let mut found = Vec::new();
                for id in named {
                    let words = format!("rfc822msgid:{}", id.as_str());
                    let query = ListQuery::labelled(SystemLabel::Draft).matching(&words);
                    found.extend(self.client.all_messages(&query).await?);
                }
                let mut drafts = if found.is_empty() {
                    Vec::new()
                } else {
                    self.client.all_drafts().await?
                };
                drafts.retain(|draft| found.iter().any(|one| one.id == draft.message_id));
                drafts
            }
            drafts => drafts?,
        };
        let mut ours = Vec::new();
        for drafts in drafts.chunks(AT_A_TIME) {
            let ids: Vec<MessageId> = drafts.iter().map(|one| one.message_id.clone()).collect();
            let messages = self.client.message_summaries(&ids).await?;
            for (draft, message) in drafts.iter().zip(messages) {
                let name = message.and_then(|message| name_of(&message));
                let name = name.filter(|name| named.contains(name));
                ours.extend(name.map(|name| (draft.clone(), name)));
            }
        }
        if ours.len() > 1 {
            // A request came through after it was given up. The others stay: nothing is removed on a guess.
            tracing::warn!(count = ours.len(), "a message lies in several drafts");
        }
        // The latest sealing: with it the least is left to do.
        Ok(ours
            .into_iter()
            .max_by_key(|(_, name)| named.iter().position(|one| one == name)))
    }

    /// The draft that was made holds the message, as a look shows and not as the answer says.
    async fn look_at(&self, letter: &GmailLetter, draft: Draft) -> Result<AtGmail, GmailPostError> {
        let message = self
            .described(&draft.message_id)
            .await?
            .ok_or(GmailPostError::Gone)?;
        let laid = Laid {
            // As Gmail has it now, which is what its copy may be found by.
            header: message.headers.get("Message-ID").map(str::to_owned),
            internet_id: letter.internet_id().clone(),
            draft,
        };
        Ok(AtGmail(State::Laid(laid)))
    }

    async fn described(&self, id: &MessageId) -> Result<Option<Message>, GmailError> {
        let ids = std::slice::from_ref(id);
        Ok(self.client.message_summaries(ids).await?.pop().flatten())
    }

    /// Sends what [`GmailPost::lay`] laid down, once.
    ///
    /// `mark` is asked once, right before. It writes down durably, in one step, what it is given in place of what was stored, and that
    /// nobody can know from now on whether the message was sent. When it fails, nothing leaves. A message whose earlier attempt is
    /// not settled can be sent again with what was stored then: it is the same draft, which goes once.
    ///
    /// When `stop` completes it ends at once, with whichever is true. A mark that is being written is written to the end; then it is
    /// "not sent", though the mark is there: whoever stores this end puts back what was stored before. Without a wish to stop it is [`pending`](std::future::pending).
    pub async fn send<M, F>(
        &self,
        at: &AtGmail,
        mark: M,
        stop: impl Future<Output = ()>,
    ) -> GmailDelivery
    where
        M: FnOnce(AtGmail) -> F,
        F: Future<Output = Result<(), MarkError>>,
    {
        let (laid, before) = match &at.0 {
            State::Laid(laid) => (laid, None),
            State::Handed(laid, before) => (laid, Some(before.clone())),
            State::Asked { .. } | State::Draft(_) => {
                return GmailDelivery::NotSent(GmailPostError::NotLaid);
            }
        };
        let mut stop = std::pin::pin!(stop);
        let was_tried = before.is_some();
        // A look covers the time since the first attempt.
        let attempt = if let Some(attempt) = before {
            attempt
        } else {
            let profile = tokio::select! {
                biased;
                () = &mut stop => return GmailDelivery::NotSent(GmailPostError::Stopped),
                profile = self.client.profile() => profile,
            };
            match profile {
                Ok(profile) => SendAttempt {
                    draft: laid.draft.clone(),
                    since: profile.history_id,
                    at: Timestamp::now(),
                    message_id_header: laid.header.clone(),
                },
                Err(error) => return GmailDelivery::NotSent(error.into()),
            }
        };
        // Not given up in the middle: a mark that was written and is not known of would be a question for the user.
        let handed = AtGmail(State::Handed(laid.clone(), attempt.clone()));
        if let Err(error) = mark(handed).await {
            return GmailDelivery::NotSent(GmailPostError::NotMarked(error));
        }
        tokio::select! {
            biased;
            () = &mut stop => return GmailDelivery::NotSent(GmailPostError::Stopped),
            () = std::future::ready(()) => {}
        }
        let sent = tokio::select! {
            biased;
            sent = self.client.send_draft(&attempt) => sent,
            () = &mut stop => return GmailDelivery::Unknown,
        };
        match sent {
            Ok(sent) => match server_id(&sent.id) {
                Some(id) => GmailDelivery::Accepted(id),
                None => GmailDelivery::Unknown,
            },
            Err(error @ GmailError::OutcomeUnknown(_)) => {
                tracing::warn!(%error, "nobody knows whether a message was sent");
                GmailDelivery::Unknown
            }
            // The first request may have used it up.
            Err(GmailError::NotFound(_)) if was_tried => GmailDelivery::Unknown,
            Err(GmailError::NotFound(_)) => GmailDelivery::NotSent(GmailPostError::Gone),
            Err(GmailError::DraftChanged) => {
                GmailDelivery::NotSent(GmailPostError::ChangedElsewhere)
            }
            Err(error) => {
                tracing::debug!(%error, "a message was not sent");
                GmailDelivery::NotSent(error.into())
            }
        }
    }

    /// Looks what became of a message, after [`GmailDelivery::Unknown`], after a crash, and when its draft is
    /// [gone](GmailPostError::Gone). It changes nothing.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`]; then it is as unknown as before.
    pub async fn settle(
        &self,
        letter: &GmailLetter,
        at: &AtGmail,
    ) -> Result<GmailLook, GmailPostError> {
        let State::Handed(laid, attempt) = &at.0 else {
            return Err(GmailPostError::NotLaid);
        };
        if laid.internet_id != *letter.internet_id() {
            return Err(GmailPostError::NotLaid);
        }
        let found = match self.client.settle_send(attempt).await? {
            Settled::Sent(sent) => {
                return Ok(server_id(&sent.id).map_or(GmailLook::Unsure, GmailLook::Sent));
            }
            Settled::StillDraft(now) => {
                return Ok(GmailLook::StillDraft {
                    is_changed: now.message_id != attempt.draft.message_id,
                });
            }
            Settled::Gone(found) => found,
        };
        for message in found.iter().filter(|message| letter.is_like(message)) {
            // The form of a list has no Bcc, and several parcels of one mail differ in nothing else.
            let whole = self.client.full_message(&message.id).await?;
            let headers = whole.and_then(|whole| whole.content).map(|top| top.headers);
            if headers.is_some_and(|headers| letter.has_these_people(&headers))
                && let Some(id) = server_id(&message.id)
            {
                return Ok(GmailLook::Sent(id));
            }
        }
        Ok(GmailLook::Unsure)
    }
}

fn name_of(message: &Message) -> Option<InternetId> {
    message.headers.get("Message-ID").and_then(InternetId::new)
}

fn is_named(message: &Message, id: &InternetId) -> bool {
    name_of(message).as_ref() == Some(id)
}

fn server_id(id: &MessageId) -> Option<ServerId> {
    id.as_str().parse().ok()
}

#[cfg(test)]
mod tests;
