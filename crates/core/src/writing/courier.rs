//! What is done on the server for one draft: saving its text, its files, sending it, looking
//! whether it was sent, and throwing it away.
//!
//! Each is a task that **works from what is stored** and writes down what came of it before it ends; the
//! hub starts it again when it was stopped anywhere. So every step is one of these:
//!
//! - harmless when it is done twice (writing the text over itself, removing a file);
//! - looked up before it is done again, because the store says it was begun (`asked`): creating the
//!   draft, by its key, and attaching a file, by the draft's list;
//! - **sending, which is never done again** by itself. The hub writes the attempt down before
//!   [`Courier::send`], and what has no answer is only ever looked at ([`Courier::look`]).
//!
//! **Changed on another device.** Graph's `PATCH` has no "only if unchanged", so the draft is read
//! before it is written and compared with how it was after our last write. When it says something
//! else, ours becomes a draft of its own and the other stays as it is: nothing of either is lost. A
//! change that comes in the moment between the look and the write is still written over; Graph offers no
//! way to close that gap.

use std::collections::{BTreeMap, HashSet};
use std::future::Future;

use my_mail_compose::{FailureReason, Outcome, Wait};
use my_mail_graph::{
    Attachment, AttachmentId, AttachmentUpload, DownloadError, DraftKey, ErrorKind, GraphClient,
    GraphError, MAX_ATTACHMENT_BYTES, MessageId, NewAttachment, SavedDraft, SendState,
};
use my_mail_model::{AccountId, DraftId, ServerId, Timestamp};
use my_mail_store::{DraftFile, DraftRow, ServerCopy, Store, StoreError};

use super::record::{Fields, graph_id, seen};
use super::view::FileFault;
use crate::mail::Mailbox;
use crate::reading::Problem;

/// How often one saving starts over because the server's copy turned out to be another one.
const ROUNDS: usize = 3;

/// The wait before a message is tried again when the server does not say how long.
const AGAIN_AFTER_MILLIS: i64 = 60_000;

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
    /// Nothing by itself.
    None(FailureReason),
}

impl Trouble {
    pub(super) fn remedy(&self) -> Remedy {
        match self {
            Self::Graph(error) => remedy(error),
            Self::Store(_) | Self::Restless => Remedy::Later(None),
            Self::File(FileFault::TooLarge) => Remedy::None(FailureReason::TooLarge),
            Self::File(_) => Remedy::None(FailureReason::AttachmentFailed),
        }
    }

    pub(super) fn problem(&self) -> Problem {
        match self {
            Self::Graph(error) => Problem::from_graph(error),
            Self::Store(error) => Problem::from_store(error),
            Self::File(_) | Self::Restless => Problem {
                reason: crate::ProblemReason::Unexpected,
                details: crate::accounts::error_details(self),
            },
        }
    }
}

fn remedy(error: &GraphError) -> Remedy {
    match error.underlying().kind() {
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
        _ => Remedy::None(FailureReason::Refused),
    }
}

/// What came of saving the text.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TextEnd {
    /// The server has the revision that was the newest when it began.
    Saved,
    /// The same, as a draft of its own: the old one was changed or sent on another device.
    Parted,
    /// The message was sent already.
    WasSent,
    /// The draft is gone from the store.
    Gone,
}

/// What a task says when it ends.
#[derive(Debug)]
pub(super) enum End {
    Text(Result<TextEnd, Trouble>),
    File {
        file: i64,
        /// To go on where it stopped.
        upload: Option<Box<AttachmentUpload>>,
        result: Result<(), Trouble>,
    },
    Sent {
        attempt: my_mail_compose::AttemptId,
        result: Result<(), GraphError>,
    },
    Looked(Result<SendState, GraphError>),
    Discarded(Result<(), Trouble>),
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

/// What the server made of a draft that was to be created.
struct Created {
    message: MessageId,
    is_draft: bool,
    /// Whether it says what we wrote.
    is_ours: bool,
}

/// One draft's way to the server.
pub(super) struct Courier<M> {
    pub(super) store: Store,
    pub(super) client: GraphClient<M>,
    /// The clients of every account, for files that come from another account's message.
    pub(super) sources: BTreeMap<AccountId, GraphClient<M>>,
    pub(super) draft: DraftId,
}

impl<M: Mailbox> Courier<M> {
    /// Brings the server's copy up to the newest revision, creating it when there is none. With
    /// `may_part` a copy that was sent from another device is left alone and this becomes a new draft;
    /// without, that is what is reported.
    pub(super) async fn save(&self, may_part: bool) -> Result<TextEnd, Trouble> {
        let mut parted = false;
        for _ in 0..ROUNDS {
            let Some((row, body)) = self.store.whole_draft(self.draft).await? else {
                return Ok(TextEnd::Gone);
            };
            let fields = Fields::read(&row.fields);
            let (id, is_ours) = if let Some(copy) = &row.server {
                let Some(id) = graph_id(&copy.id) else {
                    self.part(&row).await?;
                    continue;
                };
                match compare(&self.client, &id, copy).await? {
                    Compared::Same => (id, false),
                    Compared::Sent if !may_part => return Ok(TextEnd::WasSent),
                    Compared::Gone => {
                        self.part(&row).await?;
                        continue;
                    }
                    Compared::Sent | Compared::Other => {
                        self.part(&row).await?;
                        parted = true;
                        continue;
                    }
                }
            } else {
                if row.files.iter().any(|file| file.server_id.is_some()) {
                    // It ended after the files were found and before the draft was written down.
                    let key = row.key.clone();
                    self.store.part_draft(self.draft, row.account, key).await?;
                    continue;
                }
                let created = self.create(&row, &fields, &body).await?;
                let id = created.message;
                self.note(&id, None, None).await?;
                if !created.is_draft {
                    if !may_part {
                        return Ok(TextEnd::WasSent);
                    }
                    self.part(&row).await?;
                    parted = true;
                    continue;
                }
                (id, created.is_ours)
            };
            if !is_ours {
                match self
                    .client
                    .update_draft(&id, &fields.for_graph(&body))
                    .await
                {
                    Ok(()) => {}
                    Err(GraphError::NotFound(_)) => {
                        self.part(&row).await?;
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            // How it is now is what the next look is compared with. Without it the next one is not.
            let seen = match self.see(&id).await {
                Ok(seen) => seen,
                Err(error) => {
                    tracing::debug!(kind = ?error.kind(), "a saved draft could not be read back");
                    None
                }
            };
            self.note(&id, seen, Some(row.revision)).await?;
            return Ok(if parted {
                TextEnd::Parted
            } else {
                TextEnd::Saved
            });
        }
        Err(Trouble::Restless)
    }

    /// Writes down which message is ours, how it was seen and which revision it has.
    async fn note(
        &self,
        id: &MessageId,
        seen: Option<(Option<Timestamp>, [u8; 32])>,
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

    /// How the draft on the server is now; `None` when it is gone.
    async fn see(
        &self,
        id: &MessageId,
    ) -> Result<Option<(Option<Timestamp>, [u8; 32])>, GraphError> {
        let (record, body) =
            tokio::try_join!(self.client.fetch_message(id), self.client.message_body(id))?;
        Ok(record
            .zip(body)
            .map(|(record, body)| (body.modified_at, seen(&record, &body))))
    }

    async fn create(
        &self,
        row: &DraftRow,
        fields: &Fields,
        body: &str,
    ) -> Result<Created, Trouble> {
        let Some(key) = DraftKey::from_stored(&row.key) else {
            self.part(row).await?;
            return Err(Trouble::Restless);
        };
        if row.asked
            && let Some(found) = self.client.find_draft(&key).await?
        {
            return Ok(created(&found, false));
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
                    return Ok(created(&answer, false));
                }
                // The original is gone: what was written goes as a mail of its own.
                Err(GraphError::NotFound(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        let draft = fields.for_graph(body);
        Ok(created(
            &self.client.create_draft(&key, &draft).await?,
            true,
        ))
    }

    /// Finds the files Exchange put into an answer among ours, and takes out those the user does not
    /// send.
    async fn adopt(&self, row: &DraftRow, answer: &SavedDraft) -> Result<(), Trouble> {
        let copies: Vec<&DraftFile> = row
            .files
            .iter()
            .filter(|file| file.origin.is_some() && !file.dropped)
            .collect();
        if copies.is_empty() && !answer.body.has_attachments && !answer.message.has_attachments {
            return Ok(());
        }
        let there = self.client.attachments(&answer.message.id).await?;
        let mut taken = HashSet::new();
        for file in copies {
            if let Some(attachment) = matching(&there, file, &taken) {
                taken.insert(attachment.id.clone());
                self.attached(file.id, &attachment.id, None).await?;
            }
        }
        for attachment in &there {
            if !attachment.is_inline && !taken.contains(&attachment.id) {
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

    /// The attachment of the server's draft that is `file`, when it is there already.
    async fn find(
        &self,
        row: &DraftRow,
        draft: &MessageId,
        file: &DraftFile,
    ) -> Result<Option<AttachmentId>, GraphError> {
        let taken = row
            .files
            .iter()
            .filter(|other| other.id != file.id)
            .filter_map(|other| AttachmentId::from_stored(other.server_id.as_ref()?.as_str()))
            .collect();
        let there = self.client.attachments(draft).await?;
        Ok(matching(&there, file, &taken).map(|found| found.id.clone()))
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
            // Without its draft it has nowhere to go; saving the text finds that out.
            Err(Trouble::Graph(GraphError::NotFound(_))) => self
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
            None => self.find(row, draft, file).await?,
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
        if file.asked && upload.is_none() {
            if let Some(found) = self.find(row, draft, &file).await? {
                return self.attached(file.id, &found, of).await;
            }
            self.store
                .draft_file_saved(file.id, None, of.cloned())
                .await?;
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
        match self
            .client
            .attach(going, &mut source, progress, cancel)
            .await
        {
            Ok(Some(id)) => self.attached(file.id, &id, of).await,
            // It is there, or nobody knows: the draft's list says.
            Ok(None) | Err(GraphError::OutcomeUnknown(_)) => {
                *upload = None;
                if let Some(found) = self.find(row, draft, &file).await? {
                    self.attached(file.id, &found, of).await
                } else {
                    self.store
                        .draft_file_saved(file.id, None, of.cloned())
                        .await?;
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
    pub(super) async fn send(
        &self,
        message: MessageId,
        attempt: my_mail_compose::AttemptId,
    ) -> End {
        End::Sent {
            attempt,
            result: self.client.send_draft(&message).await,
        }
    }

    /// Finds out whether a message whose sending got no answer was sent.
    pub(super) async fn look(&self, message: MessageId, patience: std::time::Duration) -> End {
        End::Looked(self.client.settle_send(&message, patience).await)
    }

    /// Throws the server's copy away, if it is still a draft, and then ours.
    pub(super) async fn discard(&self, row: &DraftRow) -> Result<(), Trouble> {
        let message = match &row.server {
            Some(copy) => graph_id(&copy.id),
            None if row.asked => match DraftKey::from_stored(&row.key) {
                Some(key) => self
                    .client
                    .find_draft(&key)
                    .await?
                    .map(|found| found.message.id),
                None => None,
            },
            None => None,
        };
        if let Some(message) = message
            // One that was sent stays in Sent Items.
            && self.client.send_state(&message).await? == SendState::StillDraft
        {
            self.client.discard_draft(&message).await?;
        }
        Ok(self.store.delete_draft(self.draft).await?)
    }
}

/// How the server's copy compares with the one we wrote.
enum Compared {
    Same,
    /// Somebody changed it.
    Other,
    /// It is no draft any more.
    Sent,
    Gone,
}

/// Compares the draft on the server with how it was after our last write.
async fn compare<M: Mailbox>(
    client: &GraphClient<M>,
    id: &MessageId,
    copy: &ServerCopy,
) -> Result<Compared, GraphError> {
    let Some(record) = client.fetch_message(id).await? else {
        return Ok(Compared::Gone);
    };
    if !record.is_draft {
        return Ok(Compared::Sent);
    }
    let Some(before) = copy.seen else {
        return Ok(Compared::Same);
    };
    if record.modified_at.is_some() && record.modified_at == copy.seen_at {
        return Ok(Compared::Same);
    }
    let Some(body) = client.message_body(id).await? else {
        return Ok(Compared::Gone);
    };
    Ok(if seen(&record, &body) == before {
        Compared::Same
    } else {
        Compared::Other
    })
}

/// Whether the draft on the server is not the one that is here any more.
pub(super) async fn is_changed<M: Mailbox>(
    client: &GraphClient<M>,
    copy: &ServerCopy,
) -> Result<bool, GraphError> {
    match graph_id(&copy.id) {
        Some(id) => Ok(!matches!(compare(client, &id, copy).await?, Compared::Same)),
        None => Ok(true),
    }
}

fn created(saved: &SavedDraft, is_ours: bool) -> Created {
    Created {
        message: saved.message.id.clone(),
        is_draft: saved.message.is_draft,
        is_ours,
    }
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

/// Saves a mail with Microsoft that this computer has no room for.
pub(super) async fn save_past_store<M: Mailbox>(
    client: &GraphClient<M>,
    draft: &my_mail_graph::Draft,
) -> Result<(), GraphError> {
    let key = DraftKey::new(uuid::Uuid::new_v4().into_bytes());
    client.create_draft(&key, draft).await.map(|_| ())
}
