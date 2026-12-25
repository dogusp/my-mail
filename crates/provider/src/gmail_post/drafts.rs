//! Drafts the user writes, saved at Gmail. One draft there has a number that stays, and every version of it is another message.
//!
//! - **Never a second draft.** Before one is made it is written down that it is asked for ([`AtGmail`]). After a lost answer it is
//!   looked for by its `Message-ID`, and as long as the request can still come through no other is made ([`GmailSaved::NotYet`]).
//! - **Nothing of another device is written over.** A draft whose message is not one of ours any more stays as it is
//!   ([`GmailPostError::ChangedElsewhere`]). Which are ours is told by the `Message-ID`, that each version has for itself: an answer that was
//!   lost can have been to a version whose number nobody here heard of.

use std::time::Duration;

use bytes::Bytes;
use my_mail_gmail::{Draft, GmailError, ThreadId};
use my_mail_model::{InternetId, ServerId, Timestamp};

use super::note::State;
use super::{AtGmail, GmailPost, GmailPostError, GmailTakenBack, name_of, server_id};
use crate::post::MarkError;

/// A version of a draft, as my-mail wrote it. Cheap to clone.
#[derive(Clone)]
pub struct GmailText {
    /// Its `Message-ID`, which no other version has.
    pub internet_id: InternetId,
    /// The message, with everybody in Bcc.
    pub bytes: Bytes,
}

impl std::fmt::Debug for GmailText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "GmailText({} bytes)", self.bytes.len())
    }
}

/// What came of saving a draft.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailSaved {
    /// It is there.
    There {
        /// To be stored in place of what was there before.
        at: AtGmail,
        /// The message it is now.
        message: ServerId,
    },
    /// An earlier request without an answer may still make one. Nothing was done; ask again later.
    NotYet,
}

/// How a saved draft stands ([`GmailPost::saved`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GmailStands {
    /// It is ours. The newest of our versions may be another than was known.
    Ours {
        /// Where it stands.
        at: AtGmail,
        /// Which version lies there, where that is another than was known.
        turned: Option<InternetId>,
    },
    /// Somebody else changed it.
    Changed {
        /// The message it is now.
        message: ServerId,
    },
    /// It is not there: it was sent or deleted elsewhere.
    Gone,
}

/// One of our versions is in this draft, as it is now.
struct Now {
    draft: Draft,
    named: Option<InternetId>,
}

impl GmailPost {
    /// Saves a version of a draft: into the one that is there, or into a new one, in the conversation `thread` when it is an answer.
    ///
    /// `so_far` is what was stored of it, and `ours` are the names of all versions that were asked for. `note` is asked before a new
    /// draft is made, and writes durably what it is given. `patience` is how long a request without an answer may still come through.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`]. [`GmailPostError::ChangedElsewhere`] and [`GmailPostError::Gone`] are about the draft in `so_far`, and
    /// nothing was done to it. When the outcome is unknown the version may be there: it is told by its name the next time.
    pub async fn save<M, F>(
        &self,
        text: &GmailText,
        thread: Option<&ServerId>,
        so_far: Option<&AtGmail>,
        ours: &[InternetId],
        patience: Duration,
        note: M,
    ) -> Result<GmailSaved, GmailPostError>
    where
        M: Fn(AtGmail) -> F,
        F: Future<Output = Result<(), MarkError>>,
    {
        let mut names = Vec::new();
        match so_far.map(|at| &at.0) {
            Some(State::Draft(draft)) => return self.save_into(text, draft, ours).await,
            Some(State::Laid(laid) | State::Handed(laid)) => {
                return self.save_into(text, &laid.draft, ours).await;
            }
            Some(State::Asked { since, at, named }) => {
                if let Some((draft, lies_there)) = self.find(named, *since, *at).await? {
                    if lies_there == text.internet_id {
                        return there(draft);
                    }
                    return self.save_into(text, &draft, ours).await;
                }
                if may_come(*at, patience) {
                    return Ok(GmailSaved::NotYet);
                }
                names.clone_from(named);
            }
            None => {}
        }
        let (since, at) = self.moment().await?;
        if !names.contains(&text.internet_id) {
            names.push(text.internet_id.clone());
        }
        let asked = State::Asked {
            since,
            at,
            named: names.clone(),
        };
        note(AtGmail(asked))
            .await
            .map_err(GmailPostError::NotMarked)?;
        let thread = thread.and_then(|id| ThreadId::new(id.as_str()));
        let begin = async |thread: Option<&ThreadId>| {
            let made = self
                .client
                .create_draft(text.bytes.clone(), thread, &|_| {});
            made.await
        };
        let made = match begin(thread.as_ref()).await {
            // The conversation went meanwhile: the draft begins one of its own.
            Err(GmailError::NotFound(_)) if thread.is_some() => begin(None).await,
            made => made,
        };
        match made {
            Ok(draft) => there(draft),
            Err(error @ GmailError::OutcomeUnknown(_)) => {
                match self.find(&names, since, at).await {
                    Ok(Some((draft, name))) if name == text.internet_id => there(draft),
                    _ => Err(error.into()),
                }
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn save_into(
        &self,
        text: &GmailText,
        last_seen: &Draft,
        ours: &[InternetId],
    ) -> Result<GmailSaved, GmailPostError> {
        let update = async |draft: &Draft| {
            let bytes = text.bytes.clone();
            self.client.update_draft(draft, bytes, &|_| {}).await
        };
        match update(last_seen).await {
            Ok(draft) => return there(draft),
            Err(GmailError::NotFound(_)) => return Err(GmailPostError::Gone),
            Err(GmailError::DraftChanged) => {}
            Err(error) => return Err(error.into()),
        }
        // Perhaps by us: an answer was lost, or my-mail ended before it was written down.
        let now = self.now(last_seen).await?.ok_or(GmailPostError::Gone)?;
        match now.named {
            Some(name) if name == text.internet_id => there(now.draft),
            Some(name) if ours.contains(&name) => match update(&now.draft).await {
                Ok(draft) => there(draft),
                Err(GmailError::NotFound(_)) => Err(GmailPostError::Gone),
                Err(GmailError::DraftChanged) => Err(GmailPostError::ChangedElsewhere),
                Err(error) => Err(error.into()),
            },
            _ => Err(GmailPostError::ChangedElsewhere),
        }
    }

    async fn now(&self, draft: &Draft) -> Result<Option<Now>, GmailPostError> {
        let Some(draft) = self.client.draft(&draft.id).await? else {
            return Ok(None);
        };
        let message = self.described(&draft.message_id).await?;
        let named = message.as_ref().and_then(name_of);
        Ok(Some(Now { draft, named }))
    }

    /// How a saved draft stands. It changes nothing. One that is only asked for stands as it was.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`]; then nothing is known.
    pub async fn saved(
        &self,
        at: &AtGmail,
        ours: &[InternetId],
    ) -> Result<GmailStands, GmailPostError> {
        let draft = match &at.0 {
            State::Asked { .. } => {
                return Ok(GmailStands::Ours {
                    at: at.clone(),
                    turned: None,
                });
            }
            State::Draft(draft) => draft,
            State::Laid(laid) | State::Handed(laid) => &laid.draft,
        };
        let Some(now) = self.client.draft(&draft.id).await? else {
            return Ok(GmailStands::Gone);
        };
        if now.message_id == draft.message_id {
            return Ok(GmailStands::Ours {
                at: at.clone(),
                turned: None,
            });
        }
        let Some(now) = self.now(draft).await? else {
            return Ok(GmailStands::Gone);
        };
        if let Some(name) = now.named.filter(|name| ours.contains(name)) {
            return Ok(GmailStands::Ours {
                at: AtGmail(State::Draft(now.draft)),
                turned: Some(name),
            });
        }
        let message = server_id(&now.draft.message_id).ok_or(GmailPostError::Damaged)?;
        Ok(GmailStands::Changed { message })
    }

    /// Deletes a saved draft that nobody wants any more, as it was thrown away or sent, unless somebody else changed it.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`]; then it is to be asked again.
    pub async fn discard_saved(
        &self,
        at: &AtGmail,
        ours: &[InternetId],
    ) -> Result<GmailTakenBack, GmailPostError> {
        let taken = self.take_back(at).await?;
        let known = match &at.0 {
            State::Draft(draft) => draft,
            State::Laid(laid) | State::Handed(laid) => &laid.draft,
            State::Asked { .. } => return Ok(taken),
        };
        if !matches!(taken, GmailTakenBack::Kept { .. }) {
            return Ok(taken);
        }
        let Some(now) = self.now(known).await? else {
            return Ok(GmailTakenBack::Gone);
        };
        if now.named.is_none_or(|name| !ours.contains(&name)) {
            return Ok(taken);
        }
        self.take_back(&AtGmail(State::Draft(now.draft))).await
    }

    /// Where the draft whose message this is stands; `None` when no draft has it.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`].
    pub async fn draft_of(&self, message: &ServerId) -> Result<Option<AtGmail>, GmailPostError> {
        let drafts = self.client.all_drafts().await?;
        let mut drafts = drafts.into_iter();
        let found = drafts.find(|draft| draft.message_id.as_str() == message.as_str());
        Ok(found.map(|draft| AtGmail(State::Draft(draft))))
    }

    /// Deletes another device's version of a draft, as the user wants, if it is still this message. The subject it has now, when it is not.
    ///
    /// # Errors
    ///
    /// Any [`GmailPostError`].
    pub async fn delete_version(
        &self,
        message: &ServerId,
    ) -> Result<GmailTakenBack, GmailPostError> {
        match self.draft_of(message).await? {
            Some(at) => self.take_back(&at).await,
            None => Ok(GmailTakenBack::Gone),
        }
    }
}

fn there(draft: Draft) -> Result<GmailSaved, GmailPostError> {
    let message = server_id(&draft.message_id).ok_or(GmailPostError::Damaged)?;
    Ok(GmailSaved::There {
        at: AtGmail(State::Draft(draft)),
        message,
    })
}

/// Whether a request from then can still come through. A time that is still to come says nothing: the clock was set.
fn may_come(at: Timestamp, patience: Duration) -> bool {
    let passed = Timestamp::now()
        .unix_millis()
        .saturating_sub(at.unix_millis());
    u64::try_from(passed).is_ok_and(|passed| Duration::from_millis(passed) < patience)
}
