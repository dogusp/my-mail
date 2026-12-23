//! What is done on the server for one draft: saving its text, its files, sending it, looking
//! whether it was sent, and throwing it away.
//!
//! Each is a task that **works from what is stored** and writes down what came of it before it ends; the
//! hub starts it again when it was stopped anywhere. So every step is one of these:
//!
//! - harmless when it is done twice **to a draft** (writing the text over itself, removing a file). A message
//!   that was sent meanwhile is no draft: a file added to it or taken out would change what Sent Items
//!   says was sent, so that it still is one is asked right before (`my-mail-graph` does that for files);
//! - looked up before it is done again, because the store says it was begun (`asked`): creating the
//!   draft, by its key, and attaching a file, by the draft's list;
//! - **sending, which is never done again** by itself. The hub writes the attempt down before
//!   [`Courier::send`], and what has no answer is only ever looked at ([`Courier::look`]).
//!
//! **Changed on another device.** Graph documents no "only if unchanged" for `PATCH`, so the draft is
//! read before it is written and compared with how it was after our last write. When it says something
//! else, ours becomes a draft of its own and the other stays as it is: nothing of either is lost. A
//! change that comes in the moment between the look and the write is still written over.
//!
//! **What proves what** is a table in ARCHITECTURE §9.12, and nothing here goes beyond it. Above all: how the
//! draft was after our write is said by the *answer* to that, not by a later look; without an
//! answer, a draft is ours when it has the words that were noted before the request; and a file is
//! ours by its id or by its content, never by its name.
//!
//! **What goes out is what is here.** `send` sends whatever the server has, so [`Courier::check`]
//! compares all of it (text, people, files, and the folder it is in) right before that. One that was
//! deleted or sent on another device is not sent: the user is asked.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use my_mail_compose::{FailureReason, Outcome, Wait};
use my_mail_graph::{
    Attachment, AttachmentId, AttachmentUpload, DownloadError, DraftKey, ErrorKind, FolderId,
    GraphClient, GraphError, MAX_ATTACHMENT_BYTES, MessageBody, MessageId, MessageRecord,
    NewAttachment, SavedDraft, SendState, WellKnownFolder,
};
use my_mail_model::{AccountId, DraftId, FolderRole, ServerId, Timestamp};
use my_mail_store::{DraftFile, DraftRow, ServerCopy, Store, StoreError, Touched};

use sha2::{Digest as _, Sha256};
use tokio::io::AsyncWrite;

use super::record::{Fields, graph_id, seen, words_sent, words_there};
use super::view::FileFault;
use crate::mail::Mailbox;
use crate::reading::Problem;

/// How often one saving looks at the server's copy again because it was made, or is another one.
const ROUNDS: usize = 4;

/// The wait before a message is tried again when the server does not say how long.
const AGAIN_AFTER_MILLIS: i64 = 60_000;

/// How often a draft is asked for to be moved to Deleted Items, each time after another look at it.
const DISCARDS: u32 = 4;

/// The longest wait between two of them.
const LONGEST_DISCARD_WAIT: Duration = Duration::from_secs(30);

/// Why something was not done.
#[derive(Debug, thiserror::Error)]
pub(super) enum Trouble {
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("a file cannot go along: {0:?}")]
    File(FileFault),
    /// The server's copy is another one each time it is looked at.
    #[error("the draft on the server does not hold still")]
    Restless,
    /// What is stored of a draft cannot be read whole.
    #[error("the draft on this computer cannot be read whole")]
    Unreadable,
}

/// What can be done about a [`Trouble`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Remedy {
    /// The connection has to come back.
    Connection,
    /// The user has to sign in.
    SignIn,
    /// Time; the server may say how much.
    Later(Option<std::time::Duration>),
    /// Another attempt, but only a few: when they all end like this, it is refused for this reason.
    Soon(FailureReason),
    /// Nothing by itself.
    None(FailureReason),
}

impl Trouble {
    pub(super) fn remedy(&self) -> Remedy {
        match self {
            Self::Graph(error) => remedy(error),
            Self::Store(_) | Self::Restless | Self::Unreadable => Remedy::Later(None),
            Self::File(FileFault::TooLarge) => Remedy::None(FailureReason::TooLarge),
            Self::File(_) => Remedy::None(FailureReason::AttachmentFailed),
        }
    }

    pub(super) fn problem(&self) -> Problem {
        match self {
            Self::Graph(error) => Problem::from_graph(error),
            Self::Store(error) => Problem::from_store(error),
            Self::File(_) | Self::Restless | Self::Unreadable => Problem {
                reason: crate::ProblemReason::Unexpected,
                details: crate::accounts::error_details(self),
            },
        }
    }
}

fn remedy(error: &GraphError) -> Remedy {
    match error.underlying().kind() {
        // Not done, and nothing to wait for: only the look before it was too long ago.
        _ if matches!(
            error.underlying(),
            GraphError::CheckAgain | GraphError::NotADraft
        ) =>
        {
            Remedy::Later(Some(Duration::ZERO))
        }
        ErrorKind::Offline => Remedy::Connection,
        ErrorKind::SignInAgain => Remedy::SignIn,
        ErrorKind::Throttled | ErrorKind::ServiceUnavailable => {
            Remedy::Later(error.underlying().retry_after())
        }
        // The keyring is locked, or could not be asked.
        _ if matches!(error.underlying(), GraphError::Token(_)) => Remedy::Later(None),
        ErrorKind::TooLarge => Remedy::None(FailureReason::TooLarge),
        ErrorKind::InvalidRecipients => Remedy::None(FailureReason::RecipientRefused),
        ErrorKind::SendingLimit | ErrorKind::QuotaExceeded | ErrorKind::AccessDenied => {
            Remedy::None(FailureReason::SendingNotAllowed)
        }
        ErrorKind::MailboxUnavailable => Remedy::None(FailureReason::SendingNotAllowed),
        // Something else was changing the draft at that moment (`ErrorIrresolvableConflict`).
        _ if matches!(
            error.underlying(),
            GraphError::Rejected(answer) if matches!(answer.status(), 409 | 412)
        ) =>
        {
            Remedy::Soon(FailureReason::Refused)
        }
        _ => Remedy::None(FailureReason::Refused),
    }
}

/// The draft another device made of ours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Other {
    pub(super) account: AccountId,
    /// `None` when it is no draft any more: it was sent.
    pub(super) id: Option<ServerId>,
    pub(super) changed_at: Option<Timestamp>,
}

/// What may be left behind on the server for this to become a new draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Leave {
    /// A copy that was sent.
    pub(super) sent: bool,
    /// One that was deleted.
    pub(super) deleted: bool,
}

impl Leave {
    /// For a draft: whatever became of the other, what is written here is kept.
    pub(super) const ALL: Self = Self {
        sent: true,
        deleted: true,
    };
}

/// What came of saving the text.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TextEnd {
    /// The server has the revision that was the newest when it began.
    Saved,
    /// The server's copy was changed or sent on another device, so this has to become a draft of its own.
    /// Nothing is done about it yet: the hub first writes down what follows from it, or a request that fails,
    /// or my-mail's end, would make it forgotten.
    Parted(Other),
    /// The message was sent already.
    WasSent { is_ours: bool },
    /// The message was deleted on another device.
    WasDeleted,
    /// The draft is gone from the store.
    Gone,
    /// The text is longer than a mail can be. The server is not given it: it would refuse it, or give it back
    /// cut (`SavedBody::read`).
    TooLong,
}

/// What came of looking at the server's copy before it is sent.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CheckEnd {
    /// It is what is here.
    Same,
    /// What is here changed meanwhile.
    Stale,
    /// Another device changed it: as [`TextEnd::Parted`].
    Parted(Other),
    /// It was sent already.
    WasSent { is_ours: bool },
    /// It was deleted on another device.
    WasDeleted,
}

/// What became of a message that may have been sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Found {
    /// It is no draft any more. `is_ours`: an attempt of ours may have done that, and what was sent is what
    /// is here; otherwise somebody sent something else, and what is here is nowhere else.
    Sent { is_ours: bool },
    /// Still a draft.
    StillDraft,
    /// Nowhere.
    Gone,
}

/// What a task says when it ends.
#[derive(Debug)]
pub(super) enum End {
    Text(Result<TextEnd, Trouble>),
    Checked(Result<CheckEnd, Trouble>),
    File {
        file: i64,
        /// To go on where it stopped.
        upload: Option<Box<AttachmentUpload>>,
        result: Result<(), Trouble>,
    },
    Sent {
        attempt: my_mail_compose::AttemptId,
        result: Result<(), GraphError>,
        /// After a refusal: what became of the message.
        found: Option<Found>,
    },
    Looked(Result<Found, Trouble>),
    /// With what another device made of it, when that was left there, and what of the mail lists changed.
    Discarded(Result<(Option<Other>, Touched), Trouble>),
}

/// What came of throwing a draft of the server's away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Thrown {
    /// It is in Deleted Items, or was no draft any more.
    Done,
    /// Somebody changed it since, at this time: it stays where it is.
    Changed(Option<Timestamp>),
}

/// What an attempt that ended with `result` says of the message. Only an answer that says so counts as
/// "not sent"; anything unclear is [`Outcome::NoAnswer`].
pub(super) fn outcome(result: &Result<(), GraphError>, now: Timestamp) -> Outcome {
    let Err(error) = result else {
        return Outcome::Accepted;
    };
    if error.kind() == ErrorKind::OutcomeUnknown {
        return Outcome::NoAnswer;
    }
    match remedy(error) {
        Remedy::Connection => Outcome::NotAccepted(Wait::Connection),
        Remedy::SignIn => Outcome::NotAccepted(Wait::SignIn),
        Remedy::Later(after) => Outcome::NotAccepted(Wait::Until(later(now, after))),
        Remedy::Soon(_) => Outcome::NotAccepted(Wait::Until(later(now, None))),
        Remedy::None(reason) => Outcome::Refused(reason),
    }
}

pub(super) fn later(now: Timestamp, after: Option<std::time::Duration>) -> Timestamp {
    let wait = after
        .and_then(|after| i64::try_from(after.as_millis()).ok())
        .unwrap_or(AGAIN_AFTER_MILLIS);
    Timestamp::from_unix_millis(now.unix_millis().saturating_add(wait))
}

/// A key for a new draft on the server.
pub(super) fn new_key() -> String {
    DraftKey::new(uuid::Uuid::new_v4().into_bytes())
        .as_str()
        .to_owned()
}

/// How the server's copy was: when it says it was last changed, and the hash of its form.
type Form = (Option<Timestamp>, [u8; 32]);

/// What the server made of a draft that was to be created.
enum Created {
    /// It has what we wrote, and this is how.
    Written(Box<SavedDraft>),
    /// There is one, which is to be written over.
    There(MessageId, Option<Form>),
}

/// Runs what takes its time on a blocking thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Trouble> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Trouble::Store(StoreError::Interrupted))
}

/// The words of a message as it was told, and the message back.
async fn words_of(
    message: MessageRecord,
    body: MessageBody,
) -> Result<(MessageRecord, MessageBody, Option<[u8; 32]>), Trouble> {
    blocking(move || {
        let words = words_there(&message, &body);
        (message, body, words)
    })
    .await
}

/// One draft's way to the server.
pub(super) struct Courier<M> {
    pub(super) store: Store,
    pub(super) client: GraphClient<M>,
    /// The clients of every account, for files that come from another account's message.
    pub(super) sources: BTreeMap<AccountId, GraphClient<M>>,
    pub(super) draft: DraftId,
    /// How long is looked for a message that is nowhere before it counts as deleted: one that is being
    /// sent is nowhere for a moment.
    pub(super) patience: std::time::Duration,
}

impl<M: Mailbox> Courier<M> {
    /// Brings the server's copy up to the newest revision, creating it when there is none. A copy that
    /// was sent or deleted elsewhere is left alone and this becomes a new draft if `leave` allows that;
    /// otherwise that is what is reported.
    pub(super) async fn save(&self, leave: Leave) -> Result<TextEnd, Trouble> {
        for _ in 0..ROUNDS {
            let Some((row, body)) = self.store.whole_draft(self.draft).await? else {
                return Ok(TextEnd::Gone);
            };
            let fields = Fields::read(&row.fields);
            if fields.is_too_long {
                return Ok(TextEnd::TooLong);
            }
            let draft = fields.for_graph(&body);
            let (draft, words) = blocking(move || {
                let words = words_sent(&draft);
                (draft, words)
            })
            .await?;
            let (id, told) = if let Some(copy) = &row.server {
                let now = compare(&self.store, &self.client, &row, false).await?;
                let id = match (now, graph_id(&copy.id)) {
                    (
                        Now::Draft {
                            is_deleted: false,
                            is_same: true,
                            ..
                        },
                        Some(id),
                    ) => id,
                    (Now::Sent, Some(id)) if !leave.sent => {
                        return Ok(TextEnd::WasSent {
                            is_ours: self.is_our_attempt(&row, &id).await?,
                        });
                    }
                    (
                        Now::Draft {
                            is_deleted: true, ..
                        },
                        _,
                    ) if !leave.deleted => return Ok(TextEnd::WasDeleted),
                    (Now::Gone, Some(id)) if !leave.deleted => {
                        return Ok(match self.find_out(&id).await? {
                            SendState::Sent => TextEnd::WasSent {
                                is_ours: self.is_our_attempt(&row, &id).await?,
                            },
                            _ => TextEnd::WasDeleted,
                        });
                    }
                    (now, _) => {
                        if let Some(other) = now.other(&row) {
                            return Ok(TextEnd::Parted(other));
                        }
                        self.part(&row).await?;
                        continue;
                    }
                };
                // From here on the server may have them, answer or not.
                self.store
                    .draft_writing(self.draft, words.into_iter().collect())
                    .await?;
                match self.client.update_draft(&id, &draft).await {
                    Ok(told) => (id, told),
                    // Sent or deleted since it was looked at? The next round says what that means.
                    Err(error)
                        if matches!(remedy(&error), Remedy::None(_) | Remedy::Soon(_))
                            && self.client.send_state(&id).await? != SendState::StillDraft =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
            } else {
                if row.files.iter().any(|file| file.server_id.is_some()) {
                    // It ended after the files were found and before the draft was written down.
                    let key = row.key.clone();
                    self.store.part_draft(self.draft, row.account, key).await?;
                    continue;
                }
                match self.create(&row, &fields, &draft, words).await? {
                    Created::Written(told) => (told.message.id.clone(), Some(*told)),
                    Created::There(id, form) => {
                        // It may have been changed, sent or deleted by now: it is looked at like any
                        // other before it is written.
                        self.note(&id, form, None).await?;
                        continue;
                    }
                }
            };
            self.settle(&id, told, words, row.revision).await?;
            return Ok(TextEnd::Saved);
        }
        Err(Trouble::Restless)
    }

    /// Writes down how the draft is after our write, for the next look to be compared with. That is what the
    /// answer `told`. A look afterwards may show somebody's change already; it counts only when it has
    /// the same words, and then for the form in which Exchange gives them back.
    async fn settle(
        &self,
        id: &MessageId,
        told: Option<SavedDraft>,
        sent: Option<[u8; 32]>,
        revision: i64,
    ) -> Result<(), Trouble> {
        let after = self.see(id).await.unwrap_or_else(|error| {
            tracing::debug!(kind = ?error.kind(), "a saved draft could not be read back");
            None
        });
        let form = |record: &MessageRecord, body: &MessageBody| -> Form {
            (body.modified_at, seen(record, body))
        };
        let (form, unconfirmed) = match (told, after) {
            (Some(told), Some((record, body))) => {
                let (was, is) = (form(&told.message, &told.body), form(&record, &body));
                let is_same = was.1 == is.1 || {
                    let (_, _, was) = words_of(told.message, told.body).await?;
                    let (_, _, is) = words_of(record, body).await?;
                    was.is_some() && was == is
                };
                (Some(if is_same { is } else { was }), None)
            }
            (Some(told), None) => {
                let was = form(&told.message, &told.body);
                // Should it be read back in another form, its words tell.
                let (_, _, words) = words_of(told.message, told.body).await?;
                (Some(was), Some(words))
            }
            (None, Some((record, body))) => {
                let is = form(&record, &body);
                let (_, _, words) = words_of(record, body).await?;
                if words.is_some() && words == sent {
                    (Some(is), None)
                } else {
                    (None, Some(None))
                }
            }
            (None, None) => (None, Some(None)),
        };
        if let Some(words) = unconfirmed {
            let words = words.into_iter().collect();
            self.store.draft_writing(self.draft, words).await?;
            self.note(id, form, Some(revision)).await
        } else {
            self.note(id, form, Some(revision)).await?;
            let sent = sent.into_iter().collect();
            Ok(self.store.draft_confirmed(self.draft, sent).await?)
        }
    }

    /// Compares the server's copy with what is here, right before it is sent. `seen` is what the hub goes
    /// by. The last thing it does is to compare: whatever takes its time in between (downloading a file that
    /// looks like one of ours, taking one out) is followed by another look.
    pub(super) async fn check(&self, seen: &DraftRow) -> Result<CheckEnd, Trouble> {
        // The files that are one of ours a second time, by their content.
        let mut doubled: HashSet<AttachmentId> = HashSet::new();
        for _ in 0..ROUNDS {
            let Some(row) = self.store.draft(self.draft).await? else {
                return Ok(CheckEnd::Stale);
            };
            let Some(copy) = &row.server else {
                return Ok(CheckEnd::Stale);
            };
            let is_whole = row
                .files
                .iter()
                .all(|file| !file.dropped && file.server_id.is_some());
            if row.dropped
                || row.revision != seen.revision
                || row.saved_revision != row.revision
                || !is_whole
            {
                return Ok(CheckEnd::Stale);
            }
            let Some(id) = graph_id(&copy.id) else {
                self.store.renew_draft(self.draft).await?;
                return Ok(CheckEnd::Stale);
            };
            let (mut is_same, by_words, changed_at, twins) =
                match compare(&self.store, &self.client, &row, true).await? {
                    Now::Sent => {
                        return Ok(CheckEnd::WasSent {
                            is_ours: self.is_our_attempt(&row, &id).await?,
                        });
                    }
                    Now::Gone => {
                        return Ok(match self.find_out(&id).await? {
                            SendState::Sent => CheckEnd::WasSent {
                                is_ours: self.is_our_attempt(&row, &id).await?,
                            },
                            _ => CheckEnd::WasDeleted,
                        });
                    }
                    Now::Draft {
                        is_deleted: true, ..
                    } => return Ok(CheckEnd::WasDeleted),
                    Now::Draft {
                        is_same,
                        by_words,
                        changed_at,
                        twins,
                        ..
                    } => (is_same, by_words, changed_at, twins),
                };
            // An upload without an answer may have arrived after all. Only its content says that it did.
            let unknown: Vec<_> = twins
                .iter()
                .filter(|(twin, _)| !doubled.contains(&twin.id))
                .collect();
            let has_unknown = !unknown.is_empty();
            for (twin, file) in unknown {
                let ours = row.files.iter().find(|one| one.id == *file);
                is_same = is_same
                    && match ours {
                        Some(file) => self.holds(&id, twin, file).await?,
                        None => false,
                    };
                doubled.insert(twin.id.clone());
            }
            if !is_same {
                return Ok(CheckEnd::Parted(Other {
                    account: row.account,
                    id: Some(copy.id.clone()),
                    changed_at,
                }));
            }
            if has_unknown {
                continue;
            }
            if let Some((form, words)) = by_words {
                // Ours, but of the last revision?
                if self.words_here().await? != Some(words) {
                    self.store.renew_draft(self.draft).await?;
                    return Ok(CheckEnd::Stale);
                }
                self.note(&id, Some(form), Some(row.revision)).await?;
                self.store.draft_confirmed(self.draft, vec![words]).await?;
            }
            if twins.is_empty() {
                return Ok(CheckEnd::Same);
            }
            for (twin, _) in twins {
                match self.client.remove_attachment(&id, &twin.id).await {
                    // The next look says what became of it.
                    Ok(()) | Err(GraphError::NotFound(_) | GraphError::NotADraft) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Err(Trouble::Restless)
    }

    /// The words of what is here.
    async fn words_here(&self) -> Result<Option<[u8; 32]>, Trouble> {
        let Some((row, body)) = self.store.whole_draft(self.draft).await? else {
            return Ok(None);
        };
        let draft = Fields::read(&row.fields).for_graph(&body);
        blocking(move || words_sent(&draft)).await
    }

    /// Whether the message that was sent as `id` went out by an attempt of ours: one had no answer, and
    /// what was sent is what is here. An attempt that was turned away sent nothing.
    async fn is_our_attempt(&self, row: &DraftRow, id: &MessageId) -> Result<bool, Trouble> {
        let was_unanswered = row.outbox.as_ref().is_some_and(|item| item.unanswered);
        Ok(was_unanswered && self.is_what_is_here(row, id).await?)
    }

    /// Whether the message `id` has the words and files that are here.
    async fn is_what_is_here(&self, row: &DraftRow, id: &MessageId) -> Result<bool, Trouble> {
        let there = tokio::try_join!(self.see(id), self.client.attachments(id));
        let (message, files) = match there {
            Ok((Some(message), files)) => (message, files),
            Ok((None, _)) | Err(GraphError::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let (_, _, words) = words_of(message.0, message.1).await?;
        if words.is_none() || words != self.words_here().await? {
            return Ok(false);
        }
        let mut taken = HashSet::new();
        for file in row.files.iter().filter(|file| !file.dropped) {
            let own = file.server_id.as_ref();
            let known = files
                .iter()
                .find(|one| own.is_some_and(|own| own.as_str() == one.id.as_str()));
            let found = match known {
                Some(known) => Some(known.id.clone()),
                None => self.recognise(id, &files, file, taken.clone()).await?,
            };
            let Some(found) = found else {
                return Ok(false);
            };
            taken.insert(found);
        }
        Ok(taken.len() == files.len())
    }

    /// Finds out whether a message that is nowhere was sent. Microsoft: "getting the message in Sent
    /// Items might not succeed immediately after sending".
    async fn find_out(&self, id: &MessageId) -> Result<SendState, Trouble> {
        match self.client.settle_send(id, self.patience).await? {
            SendState::StillDraft => Err(Trouble::Restless),
            state => Ok(state),
        }
    }

    /// Writes down which message is ours, how it was seen and which revision it has.
    async fn note(
        &self,
        id: &MessageId,
        seen: Option<Form>,
        revision: Option<i64>,
    ) -> Result<(), Trouble> {
        let Ok(server_id) = id.as_str().parse() else {
            return Err(GraphError::InvalidInput("the draft's id cannot be kept").into());
        };
        let copy = ServerCopy {
            id: server_id,
            seen_at: seen.and_then(|(at, _)| at),
            seen: seen.map(|(_, hash)| hash),
        };
        Ok(self.store.draft_saved(self.draft, copy, revision).await?)
    }

    async fn part(&self, row: &DraftRow) -> Result<(), Trouble> {
        tracing::info!("a draft was changed, sent or deleted elsewhere; it becomes a new one");
        Ok(self
            .store
            .part_draft(self.draft, row.account, new_key())
            .await?)
    }

    /// How the message on the server is now; `None` when it is gone.
    async fn see(
        &self,
        id: &MessageId,
    ) -> Result<Option<(MessageRecord, MessageBody)>, GraphError> {
        let (record, body) =
            tokio::try_join!(self.client.fetch_message(id), self.client.message_body(id))?;
        Ok(record.zip(body))
    }

    async fn create(
        &self,
        row: &DraftRow,
        fields: &Fields,
        draft: &my_mail_graph::Draft,
        words: Option<[u8; 32]>,
    ) -> Result<Created, Trouble> {
        let Some(key) = DraftKey::from_stored(&row.key) else {
            self.part(row).await?;
            return Err(Trouble::Restless);
        };
        if row.asked
            && let Some(found) = self.client.find_draft(&key).await?
        {
            return Ok(Created::There(found.message.id, None));
        }
        self.store.draft_asked(self.draft).await?;
        if let Some(answers) = &fields.answers
            // Another account's server does not have the original.
            && answers.account == row.account.to_string()
            && let Some(original) = MessageId::from_stored(&answers.server_id)
        {
            let kind = answers.kind.for_graph();
            match self.client.create_answer(&original, kind).await {
                Ok(answer) => {
                    self.adopt(row, &answer).await?;
                    // Exchange's own words, which are written over unless somebody changes them first.
                    let form = (answer.body.modified_at, seen(&answer.message, &answer.body));
                    let (message, _, words) = words_of(answer.message, answer.body).await?;
                    let words = words.into_iter().collect();
                    self.store.draft_writing(self.draft, words).await?;
                    return Ok(Created::There(message.id, Some(form)));
                }
                // The original is gone: what was written goes as a mail of its own.
                Err(GraphError::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        self.store
            .draft_writing(self.draft, words.into_iter().collect())
            .await?;
        let made = self.client.create_draft(&key, draft).await?;
        Ok(if made.is_looked_up {
            Created::There(made.message.id, None)
        } else {
            Created::Written(Box::new(made))
        })
    }

    /// Finds the files Exchange put into an answer among ours, and takes out those the user does not
    /// send: pictures of a quote that is not ours, too, or they would go along unseen.
    async fn adopt(&self, row: &DraftRow, answer: &SavedDraft) -> Result<(), Trouble> {
        let copies: Vec<&DraftFile> = row
            .files
            .iter()
            .filter(|file| file.origin.is_some() && !file.dropped)
            .collect();
        // Whether it has some is not asked: Microsoft does not count those of the text.
        let there = self.client.attachments(&answer.message.id).await?;
        let mut taken = HashSet::new();
        for file in copies {
            if let Some(attachment) = matching(&there, file, &taken) {
                taken.insert(attachment.id.clone());
                self.attached(file.id, &attachment.id, None).await?;
            }
        }
        for attachment in &there {
            if !taken.contains(&attachment.id) {
                self.client
                    .remove_attachment(&answer.message.id, &attachment.id)
                    .await?;
            }
        }
        Ok(())
    }

    /// Notes that `file` is the attachment `id` of the server's draft `of`.
    async fn attached(
        &self,
        file: i64,
        id: &AttachmentId,
        of: Option<&ServerId>,
    ) -> Result<(), Trouble> {
        let Ok(server_id) = id.as_str().parse::<ServerId>() else {
            return Err(GraphError::InvalidInput("the attachment's id cannot be kept").into());
        };
        let of = of.cloned();
        Ok(self
            .store
            .draft_file_saved(file, Some(server_id), of)
            .await?)
    }

    /// The attachment of the server's draft that `file` became, when it is there. `is_sent`: the server
    /// said a moment ago that it has it. Then the only one that can be it is; otherwise, and among
    /// several, its content tells, since another device may have added one of the same name.
    async fn find(
        &self,
        row: &DraftRow,
        draft: &MessageId,
        file: &DraftFile,
        is_sent: bool,
    ) -> Result<Option<AttachmentId>, Trouble> {
        let taken: HashSet<AttachmentId> = row
            .files
            .iter()
            .filter(|other| other.id != file.id)
            .filter_map(|other| AttachmentId::from_stored(other.server_id.as_ref()?.as_str()))
            .collect();
        let there = self.client.attachments(draft).await?;
        if is_sent && let Some(first) = matching(&there, file, &taken) {
            let mut others = taken.clone();
            others.insert(first.id.clone());
            if matching(&there, file, &others).is_none() {
                return Ok(Some(first.id.clone()));
            }
        }
        self.recognise(draft, &there, file, taken).await
    }

    /// The one of the attachments `there` that is `file` by its content, not one of `taken`.
    async fn recognise(
        &self,
        message: &MessageId,
        there: &[Attachment],
        file: &DraftFile,
        mut taken: HashSet<AttachmentId>,
    ) -> Result<Option<AttachmentId>, Trouble> {
        while let Some(one) = matching(there, file, &taken) {
            // A Content-ID of ours is on no other picture in the world.
            if file.content_id.is_some() || self.holds(message, one, file).await? {
                return Ok(Some(one.id.clone()));
            }
            taken.insert(one.id.clone());
        }
        Ok(None)
    }

    /// Whether the attachment of `message` has the content of `file`. `false` when that cannot be told, for
    /// it is kept then; an error when it can be told later.
    async fn holds(
        &self,
        message: &MessageId,
        attachment: &Attachment,
        file: &DraftFile,
    ) -> Result<bool, Trouble> {
        if attachment.kind != my_mail_graph::AttachmentKind::File {
            return Ok(false);
        }
        let own = file.server_id.as_ref();
        let ours = if let Some(stored) = file.stored.clone() {
            let store = self.store.clone();
            blocking(move || {
                let mut hash = Sha256::new();
                io::copy(
                    &mut store.open_draft_file(&stored)?,
                    &mut HashWriter(&mut hash),
                )
                .map_err(|_| Trouble::File(FileFault::Unreadable))?;
                Ok::<[u8; 32], Trouble>(hash.finalize().into())
            })
            .await
            .flatten()
            .map(Some)?
        } else if let Some(own) = own.and_then(|own| AttachmentId::from_stored(own.as_str())) {
            self.content(message, &own).await?
        } else {
            None
        };
        Ok(ours.is_some() && ours == self.content(message, &attachment.id).await?)
    }

    /// The hash of an attachment's content; `None` when it is gone, or is larger than any of ours.
    async fn content(
        &self,
        message: &MessageId,
        attachment: &AttachmentId,
    ) -> Result<Option<[u8; 32]>, Trouble> {
        let mut to = HashSink(Sha256::new());
        let read = self
            .client
            .download_attachment(message, attachment, &mut to, MAX_ATTACHMENT_BYTES, |_| {})
            .await;
        match read {
            Ok(_) => Ok(Some(to.0.finalize().into())),
            Err(DownloadError::Graph(GraphError::NotFound(_)) | DownloadError::TooLarge { .. }) => {
                Ok(None)
            }
            Err(DownloadError::Graph(error)) => Err(error.into()),
            // Nothing is written anywhere.
            Err(_) => Err(GraphError::Stalled.into()),
        }
    }

    /// Uploads a file of the draft `row`, or takes one out that the user removed. `upload` goes on
    /// where it stopped.
    pub(super) async fn file(
        &self,
        row: DraftRow,
        file: DraftFile,
        upload: Option<Box<AttachmentUpload>>,
        progress: impl FnMut(u64) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> End {
        let id = file.id;
        let mut upload = upload;
        let result = match row.server.as_ref().and_then(|copy| graph_id(&copy.id)) {
            None => Ok(()),
            Some(draft) if file.dropped => self.take_out(&row, &draft, &file).await,
            Some(draft) => {
                self.attach(&row, &draft, file, &mut upload, progress, cancel)
                    .await
            }
        };
        let result = match result {
            // Without its draft it has nowhere to go; saving the text finds out what became of that.
            Err(Trouble::Graph(GraphError::NotFound(_) | GraphError::NotADraft)) => self
                .store
                .renew_draft(self.draft)
                .await
                .map(|_| ())
                .map_err(Into::into),
            result => result,
        };
        if result.is_ok() {
            upload = None;
        }
        End::File {
            file: id,
            upload,
            result,
        }
    }

    async fn take_out(
        &self,
        row: &DraftRow,
        draft: &MessageId,
        file: &DraftFile,
    ) -> Result<(), Trouble> {
        let attachment = match &file.server_id {
            Some(id) => AttachmentId::from_stored(id.as_str()),
            // One of the same name that has another content is somebody's.
            None if file.asked => self.find(row, draft, file, false).await?,
            None => None,
        };
        if let Some(attachment) = attachment {
            match self.client.remove_attachment(draft, &attachment).await {
                Ok(()) | Err(GraphError::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(self.store.delete_draft_file(file.id).await?)
    }

    async fn attach(
        &self,
        row: &DraftRow,
        draft: &MessageId,
        mut file: DraftFile,
        upload: &mut Option<Box<AttachmentUpload>>,
        progress: impl FnMut(u64) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<(), Trouble> {
        let of = row.server.as_ref().map(|copy| &copy.id);
        // When it is not there it stays "asked": an earlier request may still arrive.
        if file.asked
            && upload.is_none()
            && let Some(found) = self.find(row, draft, &file, false).await?
        {
            return self.attached(file.id, &found, of).await;
        }
        if file.stored.is_none() {
            file = self.fetch(file).await?;
        }
        let store = self.store.clone();
        let stored = file.stored.clone().unwrap_or_default();
        let source = tokio::task::spawn_blocking(move || store.open_draft_file(&stored))
            .await
            .map_err(|_| Trouble::File(FileFault::Unreadable))?
            .map_err(|error| {
                tracing::error!(%error, "the copy of an attached file cannot be opened");
                Trouble::File(FileFault::Unreadable)
            })?;
        let mut source = tokio::fs::File::from_std(source);
        let going = match upload {
            Some(upload) => upload,
            None => upload.insert(Box::new(AttachmentUpload::new(
                draft.clone(),
                NewAttachment {
                    name: file.name.as_str().to_owned(),
                    media_type: Some(file.media_type.clone()).filter(|media| !media.is_empty()),
                    size: file.size,
                    content_id: file.content_id.clone(),
                },
            )?)),
        };
        self.store.draft_file_asked(file.id).await?;
        let end = self
            .client
            .attach(going, &mut source, progress, cancel)
            .await;
        match end {
            Ok(Some(id)) => self.attached(file.id, &id, of).await,
            // It is there, or nobody knows: the draft's list says.
            Ok(None) | Err(GraphError::OutcomeUnknown(_)) => {
                *upload = None;
                if let Some(found) = self.find(row, draft, &file, end.is_ok()).await? {
                    self.attached(file.id, &found, of).await
                } else {
                    // It may arrive yet: it is looked for again before it is sent again, and once
                    // more before the message goes ([`Courier::check`]).
                    Err(GraphError::Stalled.into())
                }
            }
            Err(GraphError::AttachmentRead(_)) => Err(Trouble::File(FileFault::Unreadable)),
            Err(error) => Err(match error.kind() {
                ErrorKind::TooLarge => Trouble::File(FileFault::TooLarge),
                _ => error.into(),
            }),
        }
    }

    /// Brings a file here that only another message has.
    async fn fetch(&self, file: DraftFile) -> Result<DraftFile, Trouble> {
        if file.origin.is_none() {
            return Err(Trouble::File(FileFault::CutOff));
        }
        let ids = file.origin.as_ref().and_then(|origin| {
            Some((
                self.sources.get(&origin.account)?,
                graph_id(&origin.message)?,
                AttachmentId::from_stored(origin.attachment.as_str())?,
            ))
        });
        let Some((source, message, attachment)) = ids else {
            return Err(Trouble::File(FileFault::Gone));
        };
        let store = self.store.clone();
        let stopped = || Trouble::File(FileFault::Unreadable);
        let (copy, to) = tokio::task::spawn_blocking(move || store.begin_draft_copy())
            .await
            .map_err(|_| stopped())??;
        let mut to = tokio::fs::File::from_std(to);
        source
            .download_attachment(&message, &attachment, &mut to, MAX_ATTACHMENT_BYTES, |_| {})
            .await
            .map_err(|error| match error {
                DownloadError::Graph(GraphError::NotFound(_)) => Trouble::File(FileFault::Gone),
                DownloadError::Graph(error) => error.into(),
                DownloadError::TooLarge { .. } => Trouble::File(FileFault::TooLarge),
                _ => Trouble::File(FileFault::DiskFull),
            })?;
        let (store, to) = (self.store.clone(), to.into_std().await);
        let copy = tokio::task::spawn_blocking(move || store.seal_draft_copy(copy, &to))
            .await
            .map_err(|_| stopped())??;
        self.store.fill_draft_file(file.id, copy).await?;
        let row = self.store.draft(self.draft).await?;
        row.into_iter()
            .flat_map(|row| row.files)
            .find(|now| now.id == file.id && now.stored.is_some())
            .ok_or_else(stopped)
    }

    /// Sends the draft. The attempt is written down already.
    ///
    /// What Graph answers when the message was sent already is not documented. A refusal of any kind is
    /// therefore looked into: only a message that is still a draft was refused.
    pub(super) async fn send(
        &self,
        message: MessageId,
        attempt: my_mail_compose::AttemptId,
    ) -> End {
        let result = self.client.send_draft(&message).await;
        let is_refused = result.as_ref().is_err_and(|error| {
            error.kind() != ErrorKind::OutcomeUnknown
                && matches!(remedy(error), Remedy::None(_) | Remedy::Soon(_))
        });
        let found = if is_refused {
            self.after_refusal(&message)
                .await
                .inspect_err(|trouble| {
                    // It counts as refused. "Send again" compares it once more before anything goes.
                    tracing::warn!(error = %trouble, "what became of a refused message is unknown");
                })
                .ok()
        } else {
            None
        };
        End::Sent {
            attempt,
            result,
            found,
        }
    }

    async fn after_refusal(&self, message: &MessageId) -> Result<Found, Trouble> {
        let state = match self.client.send_state(message).await? {
            SendState::Gone => self.client.settle_send(message, self.patience).await?,
            state => state,
        };
        Ok(match state {
            SendState::Sent => Found::Sent {
                is_ours: match self.store.draft(self.draft).await? {
                    Some(row) => self.is_our_attempt(&row, message).await?,
                    None => false,
                },
            },
            SendState::StillDraft => Found::StillDraft,
            SendState::Gone => Found::Gone,
        })
    }

    /// Finds out whether a message whose sending got no answer was sent, and whether that was ours.
    pub(super) async fn look(&self, message: MessageId) -> End {
        let found = async {
            Ok(
                match self.client.settle_send(&message, self.patience).await? {
                    SendState::Sent => Found::Sent {
                        is_ours: match self.store.draft(self.draft).await? {
                            Some(row) => self.is_what_is_here(&row, &message).await?,
                            None => false,
                        },
                    },
                    SendState::StillDraft => Found::StillDraft,
                    SendState::Gone => Found::Gone,
                },
            )
        };
        End::Looked(found.await)
    }

    /// Throws the server's copy away, if it is still a draft and as it was after our last write, and then ours.
    /// What another device made of it meanwhile was never seen here: that stays, and is said.
    pub(super) async fn discard(
        &self,
        row: &DraftRow,
    ) -> Result<(Option<Other>, Touched), Trouble> {
        let mut row = row.clone();
        if row.server.is_none()
            && row.asked
            && let Some(key) = DraftKey::from_stored(&row.key)
            && let Some(found) = self.client.find_draft(&key).await?
        {
            row.server = found.message.id.as_str().parse().ok().map(|id| ServerCopy {
                id,
                seen_at: None,
                seen: None,
            });
        }
        let mut attempt = 0;
        let mut stays = false;
        let left = loop {
            let Some(id) = row.server.as_ref().and_then(|copy| graph_id(&copy.id)) else {
                break None;
            };
            let files = async {
                match self.client.attachments(&id).await {
                    Err(GraphError::NotFound(_)) => Ok(Vec::new()),
                    files => Ok(files?),
                }
            };
            let now = compare(&self.store, &self.client, &row, false);
            let (now, files) = tokio::try_join!(now, files)?;
            let Now::Draft {
                is_deleted: false,
                is_same,
                ..
            } = now
            else {
                break None;
            };
            if !is_same || files.iter().any(|file| is_theirs(file, &row.files)) {
                stays = true;
                break now.other(&row);
            }
            let Err(error) = self.client.discard_draft(&id).await else {
                break None;
            };
            wait_to_discard(error, &mut attempt).await?;
        };
        let gone = row.server.filter(|_| !stays).map(|copy| copy.id);
        let touched = self.store.finish_discard(self.draft, gone).await?;
        Ok((left, touched))
    }
}

/// Whether an attachment of a draft that is thrown away is none of `ours`, not even one that was taken out or
/// is there without an answer.
fn is_theirs(attachment: &Attachment, ours: &[DraftFile]) -> bool {
    let is_ours = ours.iter().any(|file| match &file.server_id {
        Some(id) => id.as_str() == attachment.id.as_str(),
        None => {
            file.asked
                && matching(std::slice::from_ref(attachment), file, &HashSet::new()).is_some()
        }
    });
    !is_ours
}

/// Waits after a draft could not be thrown away; an error when that is not tried again.
async fn wait_to_discard(error: GraphError, attempt: &mut u32) -> Result<(), GraphError> {
    *attempt += 1;
    let wait = match remedy(&error) {
        Remedy::Later(after) => after.unwrap_or(Duration::from_secs(1 << *attempt)),
        _ => return Err(error),
    };
    if *attempt >= DISCARDS || wait > LONGEST_DISCARD_WAIT {
        return Err(error);
    }
    tokio::time::sleep(wait).await;
    Ok(())
}

/// Throws a draft of the server's away that is not one of ours any more and was last changed at `known`. One
/// that was sent stays in Sent Items and one that was changed again stays in Drafts, so it is looked at
/// before each attempt.
pub(super) async fn throw_away<M: Mailbox>(
    client: &GraphClient<M>,
    message: &MessageId,
    known: Option<Timestamp>,
) -> Result<Thrown, GraphError> {
    let mut attempt = 0;
    loop {
        match client.fetch_message(message).await {
            Ok(Some(now)) if now.is_draft => {
                if now.modified_at != known {
                    return Ok(Thrown::Changed(now.modified_at));
                }
            }
            Ok(_) | Err(GraphError::NotFound(_)) => return Ok(Thrown::Done),
            Err(error) => return Err(error),
        }
        let Err(error) = client.discard_draft(message).await else {
            return Ok(Thrown::Done);
        };
        wait_to_discard(error, &mut attempt).await?;
    }
}

/// Takes the hash of what is written to it.
struct HashSink(Sha256);

impl AsyncWrite for HashSink {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.0.update(bytes);
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// The same for a blocking copy.
struct HashWriter<'a>(&'a mut Sha256);

impl io::Write for HashWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How the server's copy is now.
#[derive(Debug)]
pub(super) enum Now {
    Draft {
        /// It lies in Deleted Items.
        is_deleted: bool,
        /// It is as it was after our last write, or as one of ours without an answer would have left it.
        is_same: bool,
        /// The second: its form, and the words it was recognised by.
        by_words: Option<(Form, [u8; 32])>,
        changed_at: Option<Timestamp>,
        /// Files that look like one of ours a second time, with the number of that. Either an upload
        /// without an answer arrived after all, or somebody added another of that name.
        twins: Vec<(Attachment, i64)>,
    },
    /// It is no draft any more.
    Sent,
    /// The server has no such message.
    Gone,
}

impl Now {
    /// What the user has to hear of the copy that is left behind. Nothing when it was thrown away.
    fn other(&self, row: &DraftRow) -> Option<Other> {
        let (id, changed_at) = match self {
            Self::Draft {
                is_deleted: false,
                changed_at,
                ..
            } => (row.server.as_ref().map(|copy| copy.id.clone()), *changed_at),
            Self::Sent => (None, None),
            Self::Draft { .. } | Self::Gone => return None,
        };
        Some(Other {
            account: row.account,
            id,
            changed_at,
        })
    }
}

/// Compares the server's copy of `row` with how it was after our last write, by what it says: its date
/// has only seconds. `with_files` compares its files with those of `row`, too, which all have to be
/// there.
pub(super) async fn compare<M: Mailbox>(
    store: &Store,
    client: &GraphClient<M>,
    row: &DraftRow,
    with_files: bool,
) -> Result<Now, Trouble> {
    let Some((copy, id)) = row
        .server
        .as_ref()
        .and_then(|copy| Some((copy, graph_id(&copy.id)?)))
    else {
        return Ok(Now::Gone);
    };
    let files = async {
        if with_files {
            client.attachments(&id).await.map(Some)
        } else {
            Ok(None)
        }
    };
    let now = tokio::try_join!(client.fetch_message(&id), client.message_body(&id), files);
    let (record, body, there) = match now {
        Ok((Some(record), Some(body), there)) => (record, body, there),
        Ok(_) | Err(GraphError::NotFound(_)) => return Ok(Now::Gone),
        Err(error) => return Err(error.into()),
    };
    if !record.is_draft {
        return Ok(Now::Sent);
    }
    let is_deleted = match &record.folder_id {
        Some(folder) => is_in_bin(store, client, row.account, folder).await?,
        None => false,
    };
    let twins = there.map_or_else(|| Some(Vec::new()), |there| twins(there, &row.files));
    let changed_at = record.modified_at;
    let form = seen(&record, &body);
    let is_exact = copy.seen == Some(form);
    let by_words = if is_exact {
        None
    } else {
        let at = body.modified_at;
        let (_, _, words) = words_of(record, body).await?;
        words
            .filter(|words| row.written.contains(words))
            .map(|words| ((at, form), words))
    };
    Ok(Now::Draft {
        is_deleted,
        is_same: twins.is_some() && (is_exact || by_words.is_some()),
        by_words,
        changed_at,
        twins: twins.unwrap_or_default(),
    })
}

/// Compares the attachments of a draft with our files, which are all there as far as we know. `None`
/// when one is missing or somebody added one; otherwise those that look like one of ours, with its number.
fn twins(there: Vec<Attachment>, ours: &[DraftFile]) -> Option<Vec<(Attachment, i64)>> {
    let file_of = |attachment: &Attachment| {
        ours.iter().filter(|file| !file.dropped).find(|file| {
            let id = file.server_id.as_ref();
            id.is_some_and(|id| id.as_str() == attachment.id.as_str())
        })
    };
    let known = ours
        .iter()
        .filter(|file| !file.dropped && file.server_id.is_some())
        .count();
    let (own, others): (Vec<_>, Vec<_>) = there
        .into_iter()
        .partition(|attachment| file_of(attachment).is_some());
    if own.len() != known {
        return None;
    }
    others
        .into_iter()
        .map(|other| {
            let like = own.iter().find(|one| {
                (one.kind, &one.name, one.size, &one.content_id)
                    == (other.kind, &other.name, other.size, &other.content_id)
            })?;
            let file = file_of(like)?.id;
            Some((other, file))
        })
        .collect()
}

/// How deep folders are followed upwards.
const MAX_DEPTH: usize = 64;

/// Whether `folder` is Deleted Items or lies in it, or is where Exchange keeps what was deleted from
/// there. The folders of this computer say so; one that is not among them is looked for on the server.
pub(super) async fn is_in_bin<M: Mailbox>(
    store: &Store,
    client: &GraphClient<M>,
    account: AccountId,
    folder: &FolderId,
) -> Result<bool, Trouble> {
    let known = store.folders(account).await?;
    let find = |id: &str| known.iter().find(|one| one.server_id.as_str() == id);
    if known.iter().any(|one| one.role == FolderRole::DeletedItems)
        && let Some(mut at) = find(folder.as_str())
    {
        for _ in 0..MAX_DEPTH {
            if at.role == FolderRole::DeletedItems {
                return Ok(true);
            }
            // The top of the tree is no folder of ours.
            let Some(parent) = at.parent.as_ref().and_then(|id| find(id.as_str())) else {
                return Ok(false);
            };
            at = parent;
        }
        return Ok(false);
    }
    let bin = client
        .well_known_folder(WellKnownFolder::DeletedItems)
        .await?;
    let recoverable = client
        .well_known_folder(WellKnownFolder::RecoverableItemsDeletions)
        .await?;
    let mut at = Some(folder.clone());
    for _ in 0..MAX_DEPTH {
        let Some(folder) = at else {
            return Ok(false);
        };
        if bin.as_ref() == Some(&folder) || recoverable.as_ref() == Some(&folder) {
            return Ok(true);
        }
        at = client
            .fetch_folder(&folder)
            .await?
            .and_then(|record| record.parent_id);
    }
    Ok(false)
}

/// The attachment that is `file`, not one of `taken`: by its Content-ID, or by its name and, among
/// several, the nearest size (Exchange counts a little more than the file has).
fn matching<'a>(
    there: &'a [Attachment],
    file: &DraftFile,
    taken: &HashSet<AttachmentId>,
) -> Option<&'a Attachment> {
    let free = there
        .iter()
        .filter(|attachment| !taken.contains(&attachment.id));
    if let Some(content_id) = &file.content_id {
        return free
            .into_iter()
            .find(|attachment| attachment.content_id.as_ref() == Some(content_id));
    }
    let stem = |name: &str| {
        name.rsplit_once('.')
            .map_or(name, |(stem, _)| stem)
            .to_owned()
    };
    free.filter(|attachment| {
        let name = attachment.file_name();
        // An attached message has a title here and a file name there.
        name == file.name
            || attachment.kind == my_mail_graph::AttachmentKind::Item
                && stem(name.as_str()) == stem(file.name.as_str())
    })
    .filter(|attachment| attachment.size.abs_diff(file.size) <= 64 * 1024 + file.size / 2)
    .min_by_key(|attachment| attachment.size.abs_diff(file.size))
}

/// Saves a mail with Microsoft that this computer has no room for, over the copy `before` that was made of it
/// a moment ago.
pub(super) async fn save_past_store<M: Mailbox>(
    client: &GraphClient<M>,
    before: Option<&MessageId>,
    draft: &my_mail_graph::Draft,
) -> Result<SavedDraft, GraphError> {
    if let Some(before) = before
        && client.send_state(before).await? == SendState::StillDraft
        && let Some(saved) = client.update_draft(before, draft).await?
    {
        return Ok(saved);
    }
    let key = DraftKey::new(uuid::Uuid::new_v4().into_bytes());
    client.create_draft(&key, draft).await
}
