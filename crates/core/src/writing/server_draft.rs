//! What is done for a mail whose draft is on the server, which is told to send it (Microsoft): saving its text, its files, sending it, looking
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

use std::collections::HashSet;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use my_mail_compose::{FailureReason, Outcome, State, Wait};
use my_mail_graph::{
    Attachment, AttachmentId, AttachmentUpload, DownloadError, DraftKey, ErrorKind, FolderId,
    GraphClient, GraphError, MAX_ATTACHMENT_BYTES, MessageBody, MessageId, MessageRecord,
    NewAttachment, SavedDraft, SendState, WellKnownFolder,
};
use my_mail_model::{AccountId, DraftId, FolderRole, ServerId, Timestamp};
use my_mail_provider::gmail_post::GmailPostError;
use my_mail_provider::{ErrorKind as Kind, ProviderError};
use my_mail_store::{DraftFile, DraftRow, ServerCopy, Store, StoreError, Touched};

use sha2::{Digest as _, Sha256};
use tokio::io::AsyncWrite;
use tokio::time::Instant;

use super::copies::{HashWriter, is_damaged};
use super::fetching::Sources;
use super::laying::Laid;
use super::parcels::{Filed, Sought};
use super::record::{AnswerWord, Fields, graph_id, read_outbox, seen, words_sent, words_there};
use super::seal::NotSealed;
use super::versions::Stands;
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
    /// The server was asked to make a draft that is thrown away, and has none yet.
    #[error("the server may still make a draft that is not wanted")]
    NotMadeYet,
    /// The server does not remove a version that nobody wants any more, for now.
    #[error("a version of a draft is still on the server")]
    StillThere,
    /// A file that does not go along was asked for without an answer: it is not there, and may still come.
    #[error("a file that was taken out may still arrive")]
    MayArrive,
    /// It is encrypted, and can't be opened now.
    #[error(transparent)]
    Closed(crate::protection::NotProtected),
    /// What is stored of a draft cannot be read whole.
    #[error("the draft on this computer cannot be read whole")]
    Unreadable,
    /// Another program encrypted it: opened here, the next version would take its place without what is in it.
    #[error("the draft was encrypted by another program")]
    Encrypted,
    /// A provider other than Microsoft, or the way to it.
    #[error(transparent)]
    Provider(ProviderError),
    /// The server of the draft's own account, which is not Microsoft's.
    #[error(transparent)]
    Server(ProviderError),
    /// Gmail, about a draft of ours.
    #[error(transparent)]
    AtGmail(GmailPostError),
    /// The draft could not be written as a message.
    #[error(transparent)]
    Unmade(NotSealed),
    /// The server ended the text of a message early.
    #[error("the server sent only part of the message")]
    Partial,
}

impl From<ProviderError> for Trouble {
    fn from(error: ProviderError) -> Self {
        match error {
            ProviderError::Graph(error) => Self::Graph(error),
            error => Self::Provider(error),
        }
    }
}

impl From<GmailPostError> for Trouble {
    fn from(error: GmailPostError) -> Self {
        match error {
            GmailPostError::Gmail(error) => Self::Server(error.into()),
            error => Self::AtGmail(error),
        }
    }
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
            Self::Server(error) => server_remedy(error),
            Self::AtGmail(GmailPostError::NotMarked(_) | GmailPostError::Stopped)
            | Self::Unmade(NotSealed::Disk(_) | NotSealed::Store(_) | NotSealed::Stopped) => {
                Remedy::Later(None)
            }
            Self::Unmade(NotSealed::Damaged(_)) | Self::File(FileFault::Damaged) => {
                Remedy::None(FailureReason::FileDamaged)
            }
            Self::AtGmail(_) | Self::Unmade(_) => Remedy::None(FailureReason::Refused),
            Self::Store(_)
            | Self::Restless
            | Self::NotMadeYet
            | Self::StillThere
            | Self::MayArrive
            | Self::Unreadable
            | Self::Encrypted
            | Self::Closed(_)
            | Self::Provider(_)
            | Self::Partial => Remedy::Later(None),
            Self::File(FileFault::TooLarge) => Remedy::None(FailureReason::TooLarge),
            Self::File(_) => Remedy::None(FailureReason::AttachmentFailed),
        }
    }

    pub(super) fn problem(&self) -> Problem {
        match self {
            Self::Graph(error) => Problem::from_graph(error),
            Self::Store(error) | Self::Unmade(NotSealed::Store(error)) => {
                Problem::from_store(error)
            }
            Self::Provider(error) | Self::Server(error) => Problem::from_provider(error),
            Self::Partial => Problem {
                reason: crate::ProblemReason::NoAnswer,
                details: crate::accounts::error_details(self),
            },
            Self::Closed(error) => closed_problem(error),
            Self::Encrypted => Problem {
                reason: crate::ProblemReason::EncryptedElsewhere,
                details: crate::accounts::error_details(self),
            },
            Self::File(_)
            | Self::AtGmail(_)
            | Self::Unmade(_)
            | Self::Restless
            | Self::NotMadeYet
            | Self::StillThere
            | Self::MayArrive
            | Self::Unreadable => Problem {
                reason: crate::ProblemReason::Unexpected,
                details: crate::accounts::error_details(self),
            },
        }
    }
}

/// The same for a server that is not Microsoft's.
fn server_remedy(error: &ProviderError) -> Remedy {
    match error.kind() {
        Kind::Offline => Remedy::Connection,
        Kind::SignInAgain => Remedy::SignIn,
        Kind::TooLarge => Remedy::None(FailureReason::TooLarge),
        Kind::QuotaExceeded | Kind::AccessDenied => Remedy::None(FailureReason::SendingNotAllowed),
        _ => Remedy::Later(error.retry_after()),
    }
}

/// Why an encrypted draft can't be opened, for the user.
pub(super) fn closed_problem(error: &crate::protection::NotProtected) -> Problem {
    use crate::ProblemReason;
    use crate::keys::{NoPassphrase, NoStore};
    use crate::protection::NotProtected;
    Problem {
        reason: match error {
            NotProtected::Locked(_, NoPassphrase::Ask | NoPassphrase::Store(NoStore::Locked)) => {
                ProblemReason::KeyringLocked
            }
            _ => ProblemReason::Unexpected,
        },
        details: error.to_string(),
    }
}

pub(super) fn remedy(error: &GraphError) -> Remedy {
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
    /// Its files, when they were looked at: one that is added changes no date.
    pub(super) files: Option<Vec<AttachmentId>>,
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
    /// The server has no place for drafts, or this one may not be there: it stays on this computer.
    OnlyHere,
}

/// What a message has: its words, when they can be told, and the names of its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Contents {
    words: Option<[u8; 32]>,
    files: Vec<String>,
}

/// The server's copy was what is here a moment ago, and all that sending it needs is there. Dropping it gives
/// the mailbox its request back.
#[derive(Debug)]
pub(super) struct Cleared<M> {
    client: GraphClient<M>,
    message: MessageId,
    /// The sending leaves by then or not at all.
    latest: Instant,
    contents: Contents,
}

/// What came of looking at the server's copy before it is sent.
#[derive(Debug)]
pub(super) enum CheckEnd<M> {
    /// It is what is here.
    Same(Box<Cleared<M>>),
    /// What is here changed meanwhile.
    Stale,
    /// Another device changed it: as [`TextEnd::Parted`].
    Parted(Other),
    /// It was sent already.
    WasSent { is_ours: bool },
    /// It was deleted on another device.
    WasDeleted,
    /// What is here is not what the user agreed to send.
    NotAgreed,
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
pub(super) enum End<M> {
    Text(Result<TextEnd, Trouble>),
    Checked(Result<CheckEnd<M>, Trouble>),
    /// The same of one whose mail leaves from here.
    Stood(Result<Stands, Trouble>),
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
        /// The message, and what it had right before.
        message: MessageId,
        contents: Contents,
    },
    /// The same of one that was sealed here.
    Handed {
        attempt: my_mail_compose::AttemptId,
        laid: Laid,
    },
    Looked(Result<Found, Trouble>),
    /// The same of one that was sealed here.
    Sought(Sought),
    /// What came of a step for its copy in Sent.
    Filed(Box<Filed>),
    /// It is whole, in a file of its own, and stored so.
    Sealed(Result<(), NotSealed>),
    /// With what became of it on the server that the user has to hear, and what of the mail lists changed.
    Discarded(Result<Discarded, Trouble>),
}

/// What is left on the server of a draft that is thrown away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Left {
    /// Nothing, or nothing the user does not know of.
    Nothing,
    /// What another device made of it.
    Other(Other),
    /// Another device sent it, and this draft took its place. Its row is still there.
    SentBefore(DraftId),
    /// It was there and is gone, not through us, and this draft took its place: `None` when that is out by now, or was thrown away. Nobody
    /// can say whether another device sent it.
    GoneBefore(Option<DraftId>),
    /// It was sent after all, by an attempt of ours that had no answer.
    Sent,
}

/// A draft that was thrown away on the server.
#[derive(Debug)]
pub(super) struct Discarded {
    pub(super) left: Left,
    /// What of the lists it touched that its row is gone. `None` while the row is there: the hub says first what is
    /// left, and only then the last trace here is given up, for my-mail may end in between.
    pub(super) touched: Option<Touched>,
    /// Its message on the server, unless that stays in Drafts.
    pub(super) gone: Option<ServerId>,
}

/// What came of throwing a draft of the server's away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Thrown {
    /// It is in Deleted Items, or nowhere.
    Done,
    /// It is no draft any more: it stays in Sent Items.
    Sent,
    /// Somebody changed it since: it stays where it is.
    Changed {
        at: Option<Timestamp>,
        files: Vec<AttachmentId>,
    },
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
    /// It has what we wrote, and this is how. Its id is written down.
    Written(Box<SavedDraft>),
    /// There is one, which is to be written over.
    There(MessageId, Option<Form>),
    /// There is one, and it was opened from the list and written in there meanwhile: it is that draft's.
    Taken,
}

/// How the draft `id` is after our write, and the words it is known by when that is not certain: what
/// [`Courier::settle`] writes down.
async fn after_writing<M: Mailbox>(
    client: &GraphClient<M>,
    id: &MessageId,
    told: Option<SavedDraft>,
    sent: Option<[u8; 32]>,
) -> Result<(Option<Form>, Option<Option<[u8; 32]>>), Trouble> {
    let after = client.whole_message(id).await.unwrap_or_else(|error| {
        tracing::debug!(kind = ?error.kind(), "a saved draft could not be read back");
        None
    });
    let form = |record: &MessageRecord, body: &MessageBody| -> Form {
        (body.modified_at, seen(record, body))
    };
    Ok(match (told, after) {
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
    })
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

/// One draft's way to the server and out from there.
pub(super) struct Courier<M> {
    pub(super) store: Store,
    pub(super) client: GraphClient<M>,
    /// The clients of every account, for files that come from another account's message.
    pub(super) sources: Sources<M>,
    pub(super) draft: DraftId,
    pub(super) account: AccountId,
    /// How long is looked for a message that is nowhere before it counts as deleted: one that is being
    /// sent is nowhere for a moment.
    pub(super) patience: std::time::Duration,
    /// How long a look holds ([`super::WritingConfig::look_holds`]).
    pub(super) look_holds: Duration,
    /// Where a test holds a save that is about to write down what the server has.
    #[cfg(test)]
    pub(super) save_gate: std::sync::Arc<super::tests::StepGate>,
}

impl<M: Mailbox> Courier<M> {
    /// Brings the server's copy up to the newest revision, creating it when there is none. A copy that
    /// was sent or deleted elsewhere is left alone and this becomes a new draft if `leave` allows that;
    /// otherwise that is what is reported.
    pub(super) async fn save(&self, leave: Leave) -> Result<TextEnd, Trouble> {
        let mut may_adopt = true;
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
                // What the writing needs is there before the look, or a change that comes while a token is
                // renewed would be written over.
                let ready = self.client.in_hand().await?;
                let now = compare(&self.store, &ready, &row, false).await?;
                let ready = now.is_clear().then_some(ready);
                if let Some(form) = now.form(copy)
                    && std::mem::take(&mut may_adopt)
                    && is_half_made(&row)
                {
                    drop(ready);
                    self.adopt_late(&row, copy, form).await?;
                    continue;
                }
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
                            return Ok(TextEnd::Parted(self.with_files(other).await));
                        }
                        self.part(&row).await?;
                        continue;
                    }
                };
                // From here on the server may have them, answer or not.
                self.store
                    .draft_writing(self.draft, words.into_iter().collect())
                    .await?;
                let client = ready.as_ref().unwrap_or(&self.client);
                let written = client.update_draft(&id, &draft).await;
                drop(ready);
                match written {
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
                match self.create(&row, &fields, &draft, words).await? {
                    Created::Written(told) => (told.message.id.clone(), Some(*told)),
                    Created::Taken => {
                        self.part(&row).await?;
                        continue;
                    }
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
        let (form, unconfirmed) = after_writing(&self.client, id, told, sent).await?;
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
    /// looks like one of ours, taking one out) is followed by another look. So is a look that took long
    /// itself, once: on a slow connection the next takes as long.
    ///
    /// What the sending needs is got before each look ([`GraphClient::in_hand`]).
    pub(super) async fn check(&self, seen: &DraftRow) -> Result<CheckEnd<M>, Trouble> {
        let mut was_slow = false;
        // The files that are one of ours a second time, by their content.
        let mut doubled: HashSet<AttachmentId> = HashSet::new();
        for _ in 0..ROUNDS {
            let Some(row) = self.store.draft(self.draft).await? else {
                return Ok(CheckEnd::Stale);
            };
            let Some(copy) = row.server.as_ref().filter(|_| is_ready(&row, seen)) else {
                return Ok(CheckEnd::Stale);
            };
            // The one gate every message goes through: nothing else is cleared for sending.
            if row.outbox.as_ref().map(|item| &item.agreed) != Some(&row.as_it_is()) {
                return Ok(CheckEnd::NotAgreed);
            }
            let Some(id) = graph_id(&copy.id) else {
                self.store.renew_draft(self.draft).await?;
                return Ok(CheckEnd::Stale);
            };
            let ready = self.client.in_hand().await?;
            let began = Instant::now();
            let now = compare(&self.store, &ready, &row, true).await?;
            let latest = Instant::now() + self.look_holds;
            let is_slow = began.elapsed() > self.look_holds;
            // Nothing else may be asked for while its request is kept, or this could wait for itself.
            let ready = now.is_clear().then_some(ready);
            let (mut is_same, by_words, changed_at, twins, contents, there) = match now {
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
                    contents,
                    there,
                    ..
                } => (is_same, by_words, changed_at, twins, contents, there),
            };
            // An upload without an answer may have arrived after all. Only its content says that it did.
            let known = doubled.len();
            is_same &= self.are_ours(&id, &row, &twins, &mut doubled).await?;
            let has_unknown = doubled.len() > known;
            if !is_same {
                return Ok(CheckEnd::Parted(Other {
                    account: row.account,
                    id: Some(copy.id.clone()),
                    changed_at,
                    files: there,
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
            if let Some(client) = ready {
                if is_slow && !was_slow {
                    was_slow = true;
                    continue;
                }
                return Ok(CheckEnd::Same(Box::new(Cleared {
                    client,
                    message: id,
                    latest,
                    contents: *contents,
                })));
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

    /// The version of another device with the files it has, for the user may have it thrown away. When they
    /// cannot be told now, that is asked for again before.
    async fn with_files(&self, mut other: Other) -> Other {
        if other.files.is_none()
            && let Some(id) = other.id.as_ref().and_then(graph_id)
        {
            match self.client.attachments(&id).await {
                Ok(files) => other.files = Some(ids_of(&files)),
                Err(error) => {
                    tracing::info!(kind = ?error.kind(), "the files of another version are not known");
                }
            }
        }
        other
    }

    /// Whether those of the `twins` that are not among `doubled` yet have the content of our files, too. They are
    /// among them then.
    async fn are_ours(
        &self,
        message: &MessageId,
        row: &DraftRow,
        twins: &[(Attachment, i64)],
        doubled: &mut HashSet<AttachmentId>,
    ) -> Result<bool, Trouble> {
        let mut are_ours = true;
        for (twin, file) in twins {
            if !doubled.insert(twin.id.clone()) {
                continue;
            }
            let ours = row.files.iter().find(|one| one.id == *file);
            are_ours = are_ours
                && match ours {
                    Some(file) => self.holds(message, twin, file).await?,
                    None => false,
                };
        }
        Ok(are_ours)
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
        let there = tokio::try_join!(self.client.whole_message(id), self.client.attachments(id));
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
        #[cfg(test)]
        if revision.is_some() {
            self.save_gate.pass();
        }
        Ok(self.store.draft_saved(self.draft, copy, revision).await?)
    }

    async fn part(&self, row: &DraftRow) -> Result<(), Trouble> {
        tracing::info!("a draft was changed, sent or deleted elsewhere; it becomes a new one");
        Ok(self
            .store
            .part_draft(self.draft, row.account, new_key())
            .await?)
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
            return self.found(found.message.id, None).await;
        }
        self.store.draft_asked(self.draft).await?;
        if let Some(original) = original_of(row, fields)
            && let Some(answers) = &fields.answers
        {
            let kind = answers.kind.for_graph();
            match self.client.create_answer(&original, kind).await {
                Ok(answer) => {
                    let id = answer.message.id.clone();
                    let (at, hash) = (answer.body.modified_at, seen(&answer.message, &answer.body));
                    // Exchange's own words, which are written over unless somebody changes them first.
                    let (_, _, words) = words_of(answer.message, answer.body).await?;
                    let words = words.into_iter().collect();
                    self.store.draft_writing(self.draft, words).await?;
                    if !self.claim(&id).await? {
                        return Ok(Created::Taken);
                    }
                    // Before anything else is asked for: it has no key, so whoever does not know its id makes
                    // another one. Without its date it is known as half made ([`is_half_made`]).
                    self.note(&id, Some((None, hash)), None).await?;
                    self.adopt(row, &id, false).await?;
                    return Ok(Created::There(id, Some((at, hash))));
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
        if made.is_looked_up {
            self.found(made.message.id, None).await
        } else if self.claim(&made.message.id).await? {
            // Before it is read back: until then nobody could tell that the draft the list brings is this one.
            let form = (made.body.modified_at, seen(&made.message, &made.body));
            self.note(&made.message.id, Some(form), None).await?;
            Ok(Created::Written(Box::new(made)))
        } else {
            Ok(Created::Taken)
        }
    }

    async fn found(&self, id: MessageId, form: Option<Form>) -> Result<Created, Trouble> {
        Ok(if self.claim(&id).await? {
            Created::There(id, form)
        } else {
            Created::Taken
        })
    }

    /// Makes sure that no other draft of this computer is the message `id` the server made for this one: the list
    /// may have brought it, and the user opened it from there, before its id was known here. That one gives way
    /// when nothing was written in it; `false` when something was.
    async fn claim(&self, id: &MessageId) -> Result<bool, Trouble> {
        let Ok(server_id) = id.as_str().parse() else {
            return Err(GraphError::InvalidInput("the draft's id cannot be kept").into());
        };
        let other = self.store.draft_of_message(self.account, server_id).await?;
        let Some(other) = other.filter(|other| *other != self.draft) else {
            return Ok(true);
        };
        tracing::info!("a new draft was opened from the list before it was known here");
        Ok(match self.store.draft(other).await? {
            None => true,
            Some(row) => row.revision == 1 && self.store.give_way(&row).await?,
        })
    }

    /// Finds the files Exchange put into the answer `id` among ours, and takes out those the user does not
    /// send: pictures of a quote that is not ours, too, or they would go along unseen.
    ///
    /// Somebody may have added a file since it was made, so only those that the original has, too, are taken out.
    /// `is_late`: that is not done right after it was made, and nothing but their content tells.
    async fn adopt(&self, row: &DraftRow, id: &MessageId, is_late: bool) -> Result<(), Trouble> {
        let Ok(server_id) = id.as_str().parse::<ServerId>() else {
            return Err(GraphError::InvalidInput("the draft's id cannot be kept").into());
        };
        let copies: Vec<&DraftFile> = row
            .files
            .iter()
            .filter(|file| file.origin.is_some() && !file.dropped)
            .collect();
        // Whether it has some is not asked: Microsoft does not count those of the text.
        let mut there = self.client.attachments(id).await?;
        let mut taken = HashSet::new();
        let mut found = Vec::new();
        for file in copies {
            if let Some(attachment) = self.copy_of(id, &there, file, &taken).await? {
                taken.insert(attachment.clone());
                self.attached(file.id, &attachment, Some(&server_id))
                    .await?;
                found.push((file.id, attachment));
            }
        }
        if there.len() > taken.len() {
            there = self.of_original(row, id, there, &taken, is_late).await?;
        } else {
            there.clear();
        }
        let mut to_remove: Vec<_> = there.into_iter().map(|one| one.id).collect();
        // The user may have taken one out since `row` was read, and then nothing here says any more that the
        // server has it.
        let now = self.store.draft(self.draft).await?;
        let is_this = |now: &DraftRow| now.server.as_ref().is_some_and(|copy| copy.id == server_id);
        if let Some(now) = now.filter(is_this) {
            let is_gone = |file: &i64| now.files.iter().all(|one| one.id != *file);
            let gone = found.into_iter().filter(|(file, _)| is_gone(file));
            to_remove.extend(gone.map(|(_, attachment)| attachment));
        }
        for attachment in &to_remove {
            self.client.remove_attachment(id, attachment).await?;
        }
        Ok(())
    }

    /// Goes on with an answer whose files were not looked through when it was made, and is `form` now.
    async fn adopt_late(
        &self,
        row: &DraftRow,
        copy: &ServerCopy,
        form: Form,
    ) -> Result<(), Trouble> {
        if let Some(id) = graph_id(&copy.id) {
            self.adopt(row, &id, true).await?;
            self.note(&id, Some(form), None).await?;
        }
        Ok(())
    }

    /// The attachment of the answer `id` that Exchange made of `file`. Among several that look like it, its content
    /// tells: another device may have added one of the same name since.
    async fn copy_of(
        &self,
        id: &MessageId,
        there: &[Attachment],
        file: &DraftFile,
        taken: &HashSet<AttachmentId>,
    ) -> Result<Option<AttachmentId>, Trouble> {
        let Some(first) = matching(there, file, taken) else {
            return Ok(None);
        };
        let mut others = taken.clone();
        others.insert(first.id.clone());
        let found = if matching(there, file, &others).is_some() {
            self.recognise(id, there, file, taken.clone()).await?
        } else {
            None
        };
        // An attached message has no content to compare.
        Ok(Some(found.unwrap_or_else(|| first.id.clone())))
    }

    /// Those of the attachments `there` of the answer `id`, but for the ones that are `taken`, that its original has,
    /// too. They are by their name, unless it `is_late` or there are more of that name than the original has: another device may have added
    /// one the moment the answer was there. Exchange puts every file of the original into a forward and none into a reply, so there a file is always by its
    /// content.
    async fn of_original(
        &self,
        row: &DraftRow,
        id: &MessageId,
        there: Vec<Attachment>,
        taken: &HashSet<AttachmentId>,
        is_late: bool,
    ) -> Result<Vec<Attachment>, Trouble> {
        let fields = Fields::read(&row.fields);
        let Some(original) = original_of(row, &fields) else {
            return Ok(Vec::new());
        };
        let is_forward = fields
            .answers
            .is_some_and(|answers| matches!(answers.kind, AnswerWord::Forward));
        let given = match self.client.attachments(&original).await {
            Err(GraphError::NotFound(_)) => return Ok(Vec::new()),
            given => given?,
        };
        let mut same = Vec::new();
        let count = |files: &[Attachment], name: &str| {
            let of_name = files.iter().filter(|one| one.name == name);
            of_name.count()
        };
        for attachment in there.iter().filter(|one| !taken.contains(&one.id)) {
            let name = &attachment.name;
            if count(&given, name) == 0 {
                continue;
            }
            let is_file = attachment.kind == my_mail_graph::AttachmentKind::File;
            if (is_forward || !is_file) && !is_late && count(&there, name) <= count(&given, name) {
                same.push(attachment.clone());
                continue;
            }
            // Exchange counts a copy as it counted the original, or nearly so: one of another size is not read.
            let may_be = |one: &&Attachment| {
                one.name == attachment.name
                    && one.size.abs_diff(attachment.size) <= 64 * 1024 + one.size / 2
            };
            for one in given.iter().filter(may_be) {
                let content = self.content(&original, &one.id).await?;
                if content.is_some() && content == self.content(id, &attachment.id).await? {
                    same.push(attachment.clone());
                    break;
                }
            }
        }
        Ok(same)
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
                let damaged = || Trouble::File(FileFault::Damaged);
                let mut copy = store.open_draft_file(&stored).map_err(|_| damaged())?;
                io::copy(&mut copy, &mut HashWriter(&mut hash)).map_err(|_| damaged())?;
                Ok::<[u8; 32], Trouble>(hash.finalize().into())
            })
            .await
            .flatten()
            .map(Some)?
        } else if let Some(own) = own.and_then(|own| AttachmentId::from_stored(own.as_str())) {
            self.content(message, &own).await?
        } else if let Some(origin) = &file.origin
            && origin.account == self.account
            && let Some((message, attachment)) =
                graph_id(&origin.message).zip(AttachmentId::from_stored(origin.attachment.as_str()))
        {
            self.content(&message, &attachment).await?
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
    ) -> End<M> {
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
            None if file.asked => match self.find(row, draft, file, false).await? {
                Some(attachment) => Some(attachment),
                None => return Err(Trouble::MayArrive),
            },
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
        let was_asked = file.asked;
        if file.asked
            && upload.is_none()
            && let Some(found) = self.find(row, draft, &file, false).await?
        {
            return self.attached(file.id, &found, of).await;
        }
        if file.stored.is_none() {
            file = self.sources.fetch(self.draft, file).await?;
        }
        let store = self.store.clone();
        let (copy, is_new) = (file.clone(), upload.is_none());
        let source = blocking(move || {
            // Other bytes in the place of what was attached do not go. What goes on was compared when it began.
            if is_new && is_damaged(&store, &copy) {
                return None;
            }
            store.open_draft_file(&copy.stored.unwrap_or_default()).ok()
        })
        .await?;
        let source = source.ok_or(Trouble::File(FileFault::Damaged))?;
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
        let is_not_there = match &end {
            Err(error) => !matches!(
                error,
                GraphError::OutcomeUnknown(_) | GraphError::NotFound(_) | GraphError::NotADraft
            ),
            Ok(_) => false,
        };
        if is_not_there && !was_asked {
            // Whoever takes it out has nothing to wait for.
            self.store
                .draft_file_saved(file.id, None, of.cloned())
                .await?;
        }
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
            Err(GraphError::AttachmentRead(_)) => Err(Trouble::File(FileFault::Damaged)),
            Err(error) => Err(match error.kind() {
                ErrorKind::TooLarge => Trouble::File(FileFault::TooLarge),
                _ => error.into(),
            }),
        }
    }

    /// Sends the draft. The attempt is written down already.
    ///
    /// What Graph answers when the message was sent already is not documented. A refusal of any kind is
    /// therefore looked into: only a message that is still a draft was refused.
    pub(super) async fn send(
        &self,
        cleared: Cleared<M>,
        attempt: my_mail_compose::AttemptId,
    ) -> End<M> {
        let Cleared {
            client,
            message,
            latest,
            contents,
        } = cleared;
        let result = client.send_draft(&message, latest).await;
        drop(client);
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
            message,
            contents,
        }
    }

    /// Whether what was sent has something else than it had right before. `/send` sends what the server has at
    /// that moment, and Graph takes no condition along: a change of another device in the moment between can
    /// only be found out afterwards. `false` when it cannot be told.
    pub(super) async fn went_otherwise(&self, message: &MessageId, had: &Contents) -> bool {
        let look = async {
            if self.client.settle_send(message, self.patience).await? != SendState::Sent {
                return Ok(None);
            }
            let there = tokio::try_join!(
                self.client.whole_message(message),
                self.client.attachments(message)
            )?;
            let (Some((record, body)), files) = there else {
                return Ok(None);
            };
            let (_, _, words) = words_of(record, body).await?;
            Ok::<_, Trouble>(Some(Contents::new(words, &files)))
        };
        match look.await {
            Ok(Some(has)) => {
                has.files != had.files
                    || (has.words != had.words && has.words.is_some() && had.words.is_some())
            }
            Ok(None) => false,
            Err(trouble) => {
                tracing::debug!(error = %trouble, "what was sent could not be read");
                false
            }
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
    pub(super) async fn look(&self, message: MessageId) -> End<M> {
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
    ///
    /// One the server was asked for and does not have may still be made: that is [`Trouble::NotMadeYet`], unless
    /// `is_last`.
    #[allow(clippy::too_many_lines, reason = "one step after the other")]
    pub(super) async fn discard(
        &self,
        row: &DraftRow,
        is_last: bool,
    ) -> Result<Discarded, Trouble> {
        let mut row = row.clone();
        if row.server.is_none()
            && row.asked
            && let Some(key) = DraftKey::from_stored(&row.key)
        {
            let found = self.client.find_draft(&key).await?;
            if found.is_none() && !is_last {
                return Err(Trouble::NotMadeYet);
            }
            let id = found.and_then(|found| found.message.id.as_str().parse().ok());
            row.server = id.map(|id| ServerCopy {
                id,
                seen_at: None,
                seen: None,
            });
        }
        let mut attempt = 0;
        let mut stays = false;
        let mut is_adopted = !is_half_made(&row);
        let mut late = HashSet::new();
        let left = loop {
            let Some(id) = row.server.as_ref().and_then(|copy| graph_id(&copy.id)) else {
                break Left::Nothing;
            };
            // As for a sending: nothing lies between the look and the move.
            let ready = self.client.in_hand().await?;
            let files = async {
                match ready.attachments(&id).await {
                    Err(GraphError::NotFound(_)) => Ok(Vec::new()),
                    files => Ok(files?),
                }
            };
            let now = compare(&self.store, &ready, &row, false);
            let (now, files) = tokio::try_join!(now, files)?;
            let (is_deleted, is_same) = match &now {
                Now::Draft {
                    is_deleted,
                    is_same,
                    ..
                } => (*is_deleted, *is_same),
                Now::Sent | Now::Gone => {
                    drop(ready);
                    break self.left_of(&row, &id, &now).await?;
                }
            };
            if is_deleted && !(is_same && row.erase) {
                // Whoever put it into Deleted Items did what was to be done. One that must not stay readable goes from there, too.
                drop(ready);
                break self.left_of(&row, &id, &now).await?;
            }
            if is_same && !is_adopted {
                // Which of its files are Exchange's is found out first, and the rest is somebody's.
                drop(ready);
                self.adopt(&row, &id, true).await?;
                is_adopted = true;
                if let Some(now) = self.store.draft(self.draft).await? {
                    row.files = now.files;
                }
                continue;
            }
            // One that is there without an answer has the name of ours, and so may somebody's.
            let unknown = files.iter().find(|one| {
                let id = one.id.as_str();
                let mut known = row.files.iter().filter_map(|file| file.server_id.as_ref());
                !late.contains(&one.id) && !known.any(|own| own.as_str() == id)
            });
            if is_same
                && let Some(unknown) = unknown
                && self.is_late(&row, &id, unknown).await?
            {
                // It took a while to tell: everything is looked at once more.
                late.insert(unknown.id.clone());
                continue;
            }
            if is_deleted && unknown.is_some() {
                // Somebody else's file is in it, and it is where they put it.
                drop(ready);
                break self.left_of(&row, &id, &now).await?;
            }
            if !is_same || unknown.is_some() {
                stays = true;
                break now.other(&row).map_or(Left::Nothing, Left::Other);
            }
            let thrown = if row.erase {
                ready.erase_draft(&id).await
            } else {
                ready.discard_draft(&id).await
            };
            let Err(error) = thrown else {
                break Left::Nothing;
            };
            drop(ready);
            wait_to_discard(error, &mut attempt).await?;
        };
        // The hub keeps the one that took its place from going first.
        let left = match (left, row.left_for) {
            (Left::Other(Other { id: None, .. }), Some(next)) => Left::SentBefore(next),
            (left, _) => left,
        };
        let gone = row.server.filter(|_| !stays).map(|copy| copy.id);
        let touched = if left == Left::Nothing {
            let gone = gone.clone();
            Some(self.store.finish_discard(self.draft, gone).await?)
        } else {
            None
        };
        Ok(Discarded {
            left,
            touched,
            gone,
        })
    }

    /// Whether an attachment is one of ours, even one that was taken out, whose upload had no answer.
    async fn is_late(
        &self,
        row: &DraftRow,
        message: &MessageId,
        attachment: &Attachment,
    ) -> Result<bool, Trouble> {
        let there = std::slice::from_ref(attachment);
        for file in &row.files {
            if file.asked
                && file.server_id.is_none()
                && self
                    .recognise(message, there, file, HashSet::new())
                    .await?
                    .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What the user has to hear of `row`, which is thrown away and is no draft in Drafts any more. One that
    /// waited in the outbox may have been sent, and nobody who throws it away expects that.
    async fn left_of(&self, row: &DraftRow, id: &MessageId, now: &Now) -> Result<Left, Trouble> {
        let state = row
            .outbox
            .as_ref()
            .map(|item| read_outbox(item, &row.parcels).state());
        let is_known = matches!(
            state,
            Some(State::Sent | State::Failed(FailureReason::SentElsewhere))
        );
        let is_sent = match now {
            Now::Sent => true,
            // One that is being sent is nowhere for a moment.
            Now::Gone if (state.is_some() || row.left_for.is_some()) && !is_known => {
                self.find_out(id).await? == SendState::Sent
            }
            _ => false,
        };
        if !is_sent || is_known {
            return Ok(Left::Nothing);
        }
        if self.is_our_attempt(row, id).await? {
            return Ok(Left::Sent);
        }
        Ok(Now::Sent.other(row).map_or(Left::Nothing, Left::Other))
    }
}

/// The message a draft answers, when the server of its account has that.
fn original_of(row: &DraftRow, fields: &Fields) -> Option<MessageId> {
    let answers = fields.answers.as_ref()?;
    (answers.account == row.account.to_string())
        .then(|| MessageId::from_stored(&answers.server_id))
        .flatten()
}

/// Whether the server made the answer `row` and its files were not looked through yet
/// ([`Courier::adopt`]): it is known how it was, but not when, and nothing of ours is in it.
fn is_half_made(row: &DraftRow) -> bool {
    row.saved_revision == 0
        && row
            .server
            .as_ref()
            .is_some_and(|copy| copy.seen.is_some() && copy.seen_at.is_none())
        && original_of(row, &Fields::read(&row.fields)).is_some()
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

/// Throws a draft of the server's away that is not one of ours any more and was `known` as it is. One that was
/// sent stays in Sent Items and one that was changed again stays in Drafts, so it is looked at before each
/// attempt. For good if the draft here `is_secret`: nobody finds it readable in Deleted Items.
pub(super) async fn throw_away<M: Mailbox>(
    client: &GraphClient<M>,
    message: &MessageId,
    known: &Other,
    is_secret: bool,
) -> Result<Thrown, GraphError> {
    let mut attempt = 0;
    loop {
        let ready = client.in_hand().await?;
        match tokio::try_join!(ready.fetch_message(message), ready.attachments(message)) {
            Ok((Some(now), files)) if now.is_draft => {
                let files = ids_of(&files);
                if now.modified_at != known.changed_at || known.files.as_ref() != Some(&files) {
                    return Ok(Thrown::Changed {
                        at: now.modified_at,
                        files,
                    });
                }
            }
            Ok((Some(_), _)) => return Ok(Thrown::Sent),
            Ok((None, _)) | Err(GraphError::NotFound(_)) => return Ok(Thrown::Done),
            Err(error) => return Err(error),
        }
        let thrown = if is_secret {
            ready.erase_draft(message).await
        } else {
            ready.discard_draft(message).await
        };
        let Err(error) = thrown else {
            return Ok(Thrown::Done);
        };
        drop(ready);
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
        /// What it has. Its files only when they were looked at.
        contents: Box<Contents>,
        /// The same files by their ids.
        there: Option<Vec<AttachmentId>>,
    },
    /// It is no draft any more.
    Sent,
    /// The server has no such message.
    Gone,
}

impl Contents {
    fn new(words: Option<[u8; 32]>, files: &[Attachment]) -> Self {
        let mut files: Vec<_> = files.iter().map(|file| file.name.clone()).collect();
        files.sort_unstable();
        Self { words, files }
    }
}

impl Now {
    /// It is what is here, and there is nothing to find out or to do about it.
    fn is_clear(&self) -> bool {
        matches!(self, Self::Draft { is_deleted: false, is_same: true, twins, .. } if twins.is_empty())
    }

    /// How it is, when it is as it was after our last write, which left `copy`, and lies among the drafts.
    fn form(&self, copy: &ServerCopy) -> Option<Form> {
        match self {
            Self::Draft {
                is_deleted: false,
                is_same: true,
                by_words,
                changed_at,
                ..
            } => match by_words {
                Some((form, _)) => Some(*form),
                None => copy.seen.map(|seen| (*changed_at, seen)),
            },
            _ => None,
        }
    }

    /// What the user has to hear of the copy that is left behind. Nothing when it was thrown away.
    fn other(&self, row: &DraftRow) -> Option<Other> {
        let (id, changed_at, files) = match self {
            Self::Draft {
                is_deleted: false,
                changed_at,
                there,
                ..
            } => (
                row.server.as_ref().map(|copy| copy.id.clone()),
                *changed_at,
                there.clone(),
            ),
            Self::Sent => (None, None, None),
            Self::Draft { .. } | Self::Gone => return None,
        };
        Some(Other {
            account: row.account,
            id,
            changed_at,
            files,
        })
    }
}

/// The ids of `files`, in an order that does not depend on that of the server.
fn ids_of(files: &[Attachment]) -> Vec<AttachmentId> {
    let mut ids: Vec<_> = files.iter().map(|file| file.id.clone()).collect();
    ids.sort_unstable_by(|one, other| one.as_str().cmp(other.as_str()));
    ids
}

/// Whether `row` is in the outbox as the hub `seen` it, and all of it is with the server.
fn is_ready(row: &DraftRow, seen: &DraftRow) -> bool {
    let mut files = row.files.iter();
    row.outbox.is_some()
        && !row.dropped
        && row.revision == seen.revision
        && row.saved_revision == row.revision
        && files.all(|file| !file.dropped && file.server_id.is_some())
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
    let now = tokio::try_join!(client.whole_message(&id), files);
    let (record, body, there) = match now {
        Ok((Some((record, body)), there)) => (record, body, there),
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
    let ids = there.as_deref().map(ids_of);
    let files = there.unwrap_or_default();
    let names = Contents::new(None, &files);
    let twins = if with_files {
        twins(files, &row.files)
    } else {
        Some(Vec::new())
    };
    let changed_at = record.modified_at;
    let form = seen(&record, &body);
    let is_exact = copy.seen == Some(form);
    let at = body.modified_at;
    let (_, _, words) = words_of(record, body).await?;
    let by_words = words
        .filter(|words| !is_exact && row.written.contains(words))
        .map(|words| ((at, form), words));
    Ok(Now::Draft {
        is_deleted,
        is_same: twins.is_some() && (is_exact || by_words.is_some()),
        by_words,
        changed_at,
        twins: twins.unwrap_or_default(),
        contents: Box::new(Contents { words, ..names }),
        there: ids,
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

/// A copy of a mail that was made with Microsoft because this computer had no room for it. Nothing of it is
/// in the store.
#[derive(Debug, Clone)]
pub(super) struct Past {
    pub(super) account: AccountId,
    id: MessageId,
    /// How our write left it, as for a stored draft.
    form: Option<Form>,
    words: Vec<[u8; 32]>,
}

/// What another device made of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PastChange {
    pub(super) was_sent: bool,
    pub(super) changed_at: Option<Timestamp>,
}

enum PastNow {
    Same,
    /// It is nowhere, or was thrown away.
    Gone,
    Changed(PastChange),
}

impl Past {
    /// The copy as a draft of this computer has it, and the words that tell that nobody else changed it.
    pub(super) fn as_kept(&self) -> Option<(ServerCopy, Vec<[u8; 32]>)> {
        let copy = ServerCopy {
            id: self.id.as_str().parse().ok()?,
            seen_at: self.form.and_then(|(at, _)| at),
            seen: self.form.map(|(_, hash)| hash),
        };
        Some((copy, self.words.clone()))
    }

    async fn new<M: Mailbox>(
        client: &GraphClient<M>,
        account: AccountId,
        id: MessageId,
        told: Option<SavedDraft>,
        sent: Option<[u8; 32]>,
    ) -> Result<Self, Trouble> {
        let (form, unconfirmed) = after_writing(client, &id, told, sent).await?;
        Ok(Self {
            account,
            id,
            form,
            words: sent.into_iter().chain(unconfirmed.flatten()).collect(),
        })
    }

    /// Compares it with how our write left it.
    async fn compare<M: Mailbox>(
        &self,
        store: &Store,
        client: &GraphClient<M>,
    ) -> Result<PastNow, Trouble> {
        let there = tokio::try_join!(client.whole_message(&self.id), client.attachments(&self.id));
        let ((record, body), files) = match there {
            Ok((Some(message), files)) => (message, files),
            Ok((None, _)) | Err(GraphError::NotFound(_)) => return Ok(PastNow::Gone),
            Err(error) => return Err(error.into()),
        };
        if !record.is_draft {
            return Ok(PastNow::Changed(PastChange {
                was_sent: true,
                changed_at: None,
            }));
        }
        if let Some(folder) = &record.folder_id
            && is_in_bin(store, client, self.account, folder).await?
        {
            return Ok(PastNow::Gone);
        }
        let changed_at = record.modified_at;
        let is_exact = self
            .form
            .is_some_and(|(_, hash)| hash == seen(&record, &body));
        let (_, _, words) = words_of(record, body).await?;
        // We never put a file there.
        Ok(
            if files.is_empty()
                && (is_exact || words.is_some_and(|words| self.words.contains(&words)))
            {
                PastNow::Same
            } else {
                PastNow::Changed(PastChange {
                    was_sent: false,
                    changed_at,
                })
            },
        )
    }

    /// Throws it away, unless another device made something of it. For good if it `is_second`: a draft here has all of it, which may be
    /// encrypted by now.
    pub(super) async fn throw_away<M: Mailbox>(
        &self,
        store: &Store,
        client: &GraphClient<M>,
        is_second: bool,
    ) -> Result<Option<PastChange>, Trouble> {
        let mut attempt = 0;
        loop {
            let ready = client.in_hand().await?;
            match self.compare(store, &ready).await? {
                PastNow::Same => {}
                PastNow::Gone => return Ok(None),
                PastNow::Changed(change) => return Ok(Some(change)),
            }
            let thrown = if is_second {
                ready.erase_draft(&self.id).await
            } else {
                ready.discard_draft(&self.id).await
            };
            let Err(error) = thrown else {
                return Ok(None);
            };
            drop(ready);
            wait_to_discard(error, &mut attempt).await?;
        }
    }
}

/// Saves a mail with Microsoft that this computer has no room for, over the copy `before` that was made of it
/// a moment ago. What another device made of that one meanwhile stays, and this becomes another; it is said
/// with it.
pub(super) async fn save_past_store<M: Mailbox>(
    store: &Store,
    client: &GraphClient<M>,
    account: AccountId,
    before: Option<&Past>,
    draft: my_mail_graph::Draft,
) -> Result<(Past, Option<PastChange>), Trouble> {
    let (draft, words) = blocking(move || {
        let words = words_sent(&draft);
        (draft, words)
    })
    .await?;
    let mut change = None;
    if let Some(before) = before {
        let ready = client.in_hand().await?;
        match before.compare(store, &ready).await? {
            PastNow::Same => {
                let told = ready.update_draft(&before.id, &draft).await?;
                drop(ready);
                let id = before.id.clone();
                let past = Past::new(client, account, id, told, words).await?;
                return Ok((past, None));
            }
            PastNow::Gone => {}
            PastNow::Changed(made) => change = Some(made),
        }
    }
    let key = DraftKey::new(uuid::Uuid::new_v4().into_bytes());
    let made = client.create_draft(&key, &draft).await?;
    let id = made.message.id.clone();
    // One that was looked up may have been changed since it was made: only its words say that it is ours.
    let told = (!made.is_looked_up).then_some(made);
    Ok((Past::new(client, account, id, told, words).await?, change))
}
