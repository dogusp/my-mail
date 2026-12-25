//! Reading one message: its body from the store or from the server, made safe and shown as soon as
//! there is something to show, with its attachments, the pictures inside it and its invitation.
//!
//! Each reading is a task of its own that reports to the hub as it goes. The hub starts it with a number
//! and drops what comes under an older one, so an answer that is late changes nothing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use futures_util::{StreamExt as _, stream};
use my_mail_model::{Account, AccountKind, MessageId, ServerId};
use my_mail_pictures::{MAX_PICTURE_BYTES, Picture, PictureRoom};
use my_mail_provider::{Body, Client, ErrorKind, ProviderError};
use my_mail_sanitize::{Policy, RemoteContent, Sanitized, draws, sanitize};
use my_mail_store::{
    AttachmentKind, AttachmentRecord, BodyKind, Keeping, KeptBody, MessageToRead, Store, StoreError,
};
use tokio::sync::mpsc;

use super::files::is_program;
use super::meeting::by_mail::{self, ByMail, Found, Held};
use super::meeting::{self, Meeting};
use super::plain;
use super::view::{
    AttachedFile, Attachments, Availability, BodyState, FileId, FileKind, HtmlBody, Problem,
    ProblemReason, RemotePictures,
};
use crate::mail::Mailbox;

/// The most bytes of inline pictures one message shows.
const MAX_PARTS_BYTES: usize = 64 * 1024 * 1024;

/// How many pictures of a message are fetched at a time; the client holds the limit for its mailbox.
const PICTURES_AT_A_TIME: usize = 4;
/// The same for a message that nobody looks at yet: the others are for the one that is opened meanwhile.
const PICTURES_AHEAD_AT_A_TIME: usize = 1;

/// What a reading says to the hub.
pub(super) enum Told {
    Body(BodyState),
    Attachments(Attachments),
    /// The body that is shown, to use again without reading it again.
    Loaded(Known),
    Meeting(Meeting, Availability),
    /// So many different invitations, which have no card.
    Several(usize),
    /// It is over.
    End(End),
}

/// How a reading ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum End {
    /// Everything there is was told.
    Done,
    /// The message is gone.
    Gone,
    /// The newest state could not be had. What was kept, if anything, is shown.
    Failed(Problem),
}

/// A body that was read, and why its attachments are not known.
#[derive(Clone)]
pub(super) struct Known {
    pub(super) body: Arc<KeptBody>,
    pub(super) problem: Option<Problem>,
}

/// A message to be read.
pub(super) struct Job {
    pub(super) message: MessageToRead,
    /// Its body, when it was read a moment ago.
    pub(super) known: Option<Known>,
    pub(super) remote: RemoteContent,
}

/// A body and each of its pictures are fetched once, also when they are asked for twice at a time: by the user
/// and by what keeps mail on this computer. Each has its own lock, so that a picture waits for nothing but itself.
#[derive(Clone, Default)]
pub(crate) struct Locks(Arc<Mutex<HashMap<Locked, Weak<tokio::sync::Mutex<()>>>>>);

/// A message's body, or a part of it.
type Locked = (MessageId, Option<ServerId>);

impl Locks {
    pub(super) fn body(&self, id: MessageId) -> Arc<tokio::sync::Mutex<()>> {
        self.of((id, None))
    }

    pub(super) fn part(&self, id: MessageId, part: &ServerId) -> Arc<tokio::sync::Mutex<()>> {
        self.of((id, Some(part.clone())))
    }

    fn of(&self, what: Locked) -> Arc<tokio::sync::Mutex<()>> {
        // Nothing panics while it is held.
        let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(&what).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        locks.insert(what, Arc::downgrade(&lock));
        lock
    }
}

/// Reads messages of one account.
pub(super) struct Reader<M> {
    pub(super) store: Store,
    pub(super) client: Client<M>,
    pub(super) mailbox: M,
    pub(super) locks: Locks,
    /// Where it reports; `None` when a message is only fetched ahead.
    pub(super) hub: Option<mpsc::UnboundedSender<(MessageId, u64, Told)>>,
    pub(super) number: u64,
    /// [`ReadingConfig::pictures_patience`](super::ReadingConfig::pictures_patience).
    pub(super) pictures_patience: Duration,
}

enum Fetched {
    /// The body, and why its attachments are not known.
    Body(Arc<KeptBody>, Option<Problem>),
    Gone,
}

enum Failure {
    Provider(ProviderError),
    Store(StoreError),
}

impl From<ProviderError> for Failure {
    fn from(error: ProviderError) -> Self {
        Self::Provider(error)
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl Failure {
    fn problem(&self) -> Problem {
        match self {
            Self::Provider(error) => Problem::from_provider(error),
            Self::Store(error) => Problem::from_store(error),
        }
    }
}

impl<M: Mailbox> Reader<M> {
    fn tell(&self, id: MessageId, told: Told) {
        if let Some(hub) = &self.hub {
            // The hub stops before its readers only when the core does.
            let _ = hub.send((id, self.number, told));
        }
    }

    /// Reads a message to the end.
    pub(super) async fn read(self, job: Job) -> End {
        let id = job.message.message.id;
        let end = self.read_all(&job).await;
        self.tell(id, Told::End(end.clone()));
        end
    }

    async fn read_all(&self, job: &Job) -> End {
        let id = job.message.message.id;
        let kept = match &job.known {
            Some(known) => Some((Arc::clone(&known.body), true)),
            None => match self.store.body(id).await {
                Ok(kept) => kept.map(|(body, current)| (Arc::new(body), current)),
                Err(error) => {
                    // The server may still have it.
                    tracing::warn!(%error, "a kept body could not be read");
                    None
                }
            },
        };
        let old = kept
            .as_ref()
            .and_then(|(body, _)| Meeting::read(body.meeting.as_deref()?));
        if let Some(old) = &old {
            self.tell(id, Told::Meeting(old.clone(), Availability::Unknown));
        }
        let (body, new) = tokio::join!(self.body(job, kept), self.meeting(job, old));
        if let Some(new) = new.as_ref().and_then(Meeting::write)
            && let Err(error) = self.store.keep_meeting(id, new).await
        {
            tracing::warn!(%error, "an invitation could not be kept");
        }
        body
    }

    /// Shows the body that is kept and, unless it is current, the one the server has.
    async fn body(&self, job: &Job, kept: Option<(Arc<KeptBody>, bool)>) -> End {
        let id = job.message.message.id;
        if let Some((body, current)) = &kept {
            let problem = job.known.as_ref().and_then(|known| known.problem.clone());
            tokio::join!(self.show(job, body, problem), self.judge(job, body));
            if *current {
                return End::Done;
            }
        } else {
            self.tell(id, Told::Body(BodyState::Loading));
        }
        match self.fetch(&job.message).await {
            Ok(Fetched::Body(body, problem)) => {
                let old = kept.as_ref().map(|(old, _)| old);
                let same = old.is_some_and(|old| {
                    (old.kind, &old.content, &old.attachments)
                        == (body.kind, &body.content, &body.attachments)
                });
                let show = async {
                    if !same || problem.is_some() {
                        self.show(job, &body, problem).await;
                    }
                };
                let judge = async {
                    if old.is_none_or(|old| old.meeting != body.meeting) {
                        self.judge(job, &body).await;
                    }
                };
                tokio::join!(show, judge);
                End::Done
            }
            Ok(Fetched::Gone) => {
                self.tell(id, Told::Body(BodyState::Gone));
                End::Gone
            }
            Err(failure) => {
                let problem = failure.problem();
                if let Failure::Provider(error) = &failure
                    && problem.reason == ProblemReason::SignInAgain
                {
                    // The account's row says so at once, with what the next sign-in has to ask for.
                    self.mailbox.refused(error.claims().map(str::to_owned));
                }
                tracing::debug!(reason = ?problem.reason, "a message's body could not be fetched");
                if kept.is_none() {
                    self.tell(
                        id,
                        Told::Body(if problem.reason == ProblemReason::Offline {
                            BodyState::Offline
                        } else {
                            BodyState::Error(problem.clone())
                        }),
                    );
                }
                End::Failed(problem)
            }
        }
    }

    /// Fetches the body and the list of its attachments, and keeps them.
    async fn fetch(&self, message: &MessageToRead) -> Result<Fetched, Failure> {
        let id = message.message.id;
        let lock = self.locks.body(id);
        let _one_at_a_time = lock.lock().await;
        // Whoever had the lock may have fetched it.
        if let Some((body, true)) = self.store.body(id).await? {
            return Ok(Fetched::Body(Arc::new(body), None));
        }
        // The revision from before the request: news that comes meanwhile makes the answer old.
        let Some(now) = self.store.message_to_read(id).await? else {
            return Ok(Fetched::Gone);
        };
        let server_id = &now.message.server_id;
        // The files are asked for whatever the message says: Microsoft does not count those that call
        // themselves part of the text, and the text need not show them. What is kept as "no files"
        // has none, for a forward and for "Save all" too.
        let (answer, attachments) = tokio::join!(
            self.client.body(server_id),
            self.client.attachments(server_id)
        );
        let Some(answer) = answer? else {
            return Ok(Fetched::Gone);
        };
        let (attachments, problem) = match attachments {
            Ok(attachments) => (attachments, None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Fetched::Gone),
            Err(error) => (Vec::new(), Some(Problem::from_provider(&error))),
        };
        if let Some(meeting) = answer.meeting
            && let Err(error) = self.store.mark_meeting(id, meeting).await
        {
            tracing::warn!(%error, "that a message has to do with a meeting could not be kept");
        }
        let has_invitation = answer
            .invitation
            .as_ref()
            .is_none_or(|found| found.is_whole);
        let is_whole = answer.is_whole && has_invitation;
        let body = Arc::new(put_together(answer, attachments).await?);
        // Without its attachments, its invitation or the rest of its text it is not whole: it is shown, and asked for again next time.
        if problem.is_none() && is_whole {
            match self
                .store
                .keep_body(id, now.revision, Arc::clone(&body))
                .await
            {
                Ok(Keeping::Kept) => {}
                Ok(Keeping::Gone) => return Ok(Fetched::Gone),
                // A full disk is no reason not to show it.
                Err(error) => tracing::warn!(%error, "a body could not be kept"),
            }
        }
        Ok(Fetched::Body(body, problem))
    }

    /// Tells what the invitation in a body comes to, where the mail is all that says it.
    async fn judge(&self, job: &Job, body: &Arc<KeptBody>) {
        if self.hub.is_none() || body.meeting.is_none() {
            return;
        }
        let reading = by_mail::Reading::of(&job.message);
        let body = Arc::clone(body);
        let judged = tokio::task::spawn_blocking(move || {
            let mail = ByMail::read(body.meeting.as_deref()?)?;
            Some(mail.judge(&reading, Held::NotAsked))
        });
        let id = job.message.message.id;
        match judged.await {
            Ok(Some(Found::Card(card))) => {
                self.tell(id, Told::Meeting(card, Availability::Unknown));
            }
            Ok(Some(Found::Several(count))) => self.tell(id, Told::Several(count)),
            Ok(Some(Found::Nothing) | None) => {}
            Err(error) => tracing::error!(%error, "an invitation could not be judged"),
        }
    }

    /// Shows a body: made safe first, then with its pictures.
    async fn show(&self, job: &Job, body: &Arc<KeptBody>, problem: Option<Problem>) {
        let id = job.message.message.id;
        self.tell(
            id,
            Told::Loaded(Known {
                body: Arc::clone(body),
                problem: problem.clone(),
            }),
        );
        let message = match prepare(Arc::clone(body), job.remote).await {
            Ok(message) => Arc::new(message),
            Err(ready) => {
                let is_text = matches!(ready, BodyState::Text(_));
                self.tell(id, Told::Body(ready));
                if is_text {
                    self.tell_files(id, body, &HashSet::new(), problem);
                }
                return;
            }
        };
        let wanted = parts_of(&message, &body.attachments);
        let mut inside: HashSet<ServerId> = wanted
            .iter()
            .map(|(_, record)| record.server_id.clone())
            .collect();
        self.tell_files(id, body, &inside, problem.clone());
        let page = |parts: &HashMap<String, Picture>, parts_left_out: bool| {
            let found = message.report().remote.pictures > 0;
            Told::Body(BodyState::Html(HtmlBody {
                message: Arc::clone(&message),
                remote: job.remote,
                parts: Arc::new(parts.clone()),
                pictures: match job.remote {
                    _ if !found => RemotePictures::None,
                    RemoteContent::Block => RemotePictures::Blocked,
                    RemoteContent::Allow => RemotePictures::Allowed,
                },
                parts_left_out,
            }))
        };
        let mut parts = HashMap::new();
        let mut missing = Vec::new();
        let mut left_out = false;
        let mut room = MAX_PARTS_BYTES;
        let mut space = PictureRoom::beside(message.report().data_pixels);
        for (content_id, record) in wanted {
            match self.store.part(id, record.server_id.clone()).await {
                Ok(Some(bytes)) => {
                    room = room.saturating_sub(bytes.len());
                    match read(bytes).await {
                        Some(picture) if fits(&picture, &mut space) => {
                            parts.insert(content_id, picture);
                        }
                        Some(_) => left_out = true,
                        None => {}
                    }
                }
                Ok(None) => missing.push((content_id, record)),
                Err(error) => {
                    tracing::warn!(%error, "a kept picture could not be read");
                    missing.push((content_id, record));
                }
            }
        }
        if !missing.is_empty() {
            let kept = parts.clone();
            let mut fetching =
                std::pin::pin!(self.fetch_parts(job, missing, (room, space), &mut parts));
            let in_time = tokio::time::timeout(self.pictures_patience, &mut fetching).await;
            if let Ok(others) = in_time {
                left_out |= others;
            } else {
                self.tell(id, page(&kept, left_out));
                left_out |= fetching.await;
            }
        }
        self.tell(id, page(&parts, left_out));
        // What could not be shown inside the text is a file like any other: nothing is lost.
        let shown = |record: &AttachmentRecord| {
            record
                .content_id
                .as_ref()
                .is_some_and(|content_id| parts.contains_key(content_id))
        };
        let before = inside.len();
        inside.retain(|server_id| {
            let record = body.attachments.iter().find(|a| a.server_id == *server_id);
            record.is_some_and(shown)
        });
        if inside.len() != before {
            self.tell_files(id, body, &inside, problem);
        }
    }

    /// Fetches the pictures that are not kept, and keeps those that are pictures. Whether there was no
    /// room for some.
    async fn fetch_parts(
        &self,
        job: &Job,
        missing: Vec<(String, AttachmentRecord)>,
        (mut room, mut space): (usize, PictureRoom),
        parts: &mut HashMap<String, Picture>,
    ) -> bool {
        let id = job.message.message.id;
        let message = &job.message.message.server_id;
        let mut left_out = false;
        let at_a_time = if self.hub.is_some() {
            PICTURES_AT_A_TIME
        } else {
            PICTURES_AHEAD_AT_A_TIME
        };
        let mut fetching = stream::iter(missing)
            .map(|(content_id, record)| async move {
                let alone = self.locks.part(id, &record.server_id).lock_owned().await;
                // Whoever had the lock may have fetched it. That a kept one could not be read is said already.
                let kept = self.store.part(id, record.server_id.clone()).await;
                let (bytes, fetched) = match kept.ok().flatten() {
                    Some(bytes) => (bytes, false),
                    None => (self.fetch_part(message, &record).await?, true),
                };
                let to_keep = Arc::new(bytes.clone());
                let picture = read(bytes).await?;
                Some((
                    content_id,
                    record,
                    to_keep,
                    picture,
                    fetched.then_some(alone),
                ))
            })
            .buffer_unordered(at_a_time);
        while let Some(got) = fetching.next().await {
            let Some((content_id, record, bytes, picture, fetched)) = got else {
                continue;
            };
            if bytes.len() > room || !fits(&picture, &mut space) {
                left_out = true;
                continue;
            }
            room -= bytes.len();
            parts.insert(content_id, picture);
            // It is let go when the picture is kept.
            let Some(_alone) = fetched else { continue };
            if let Err(error) = self.store.keep_part(id, record.server_id, bytes).await {
                tracing::warn!(%error, "a picture could not be kept");
            }
        }
        left_out
    }

    async fn fetch_part(&self, message: &ServerId, record: &AttachmentRecord) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let limit = MAX_PICTURE_BYTES as u64;
        let got = self
            .client
            .download(message, Some(&record.server_id), &mut bytes, limit, |_| {})
            .await;
        match got {
            Ok(_) => Some(bytes),
            Err(error) => {
                tracing::debug!(%error, "a picture inside a message could not be fetched");
                None
            }
        }
    }

    fn tell_files(
        &self,
        id: MessageId,
        body: &KeptBody,
        inside: &HashSet<ServerId>,
        problem: Option<Problem>,
    ) {
        let files = files_of(id, body, inside);
        self.tell(id, Told::Attachments(Attachments { files, problem }));
    }

    /// Asks the calendar about the message's meeting; what is new to keep, if anything.
    async fn meeting(&self, job: &Job, old: Option<Meeting>) -> Option<Meeting> {
        let message = &job.message.message;
        // Somebody's answer may propose another time, which only its own properties say.
        message.meeting?;
        let server_id = my_mail_graph::MessageId::from_stored(message.server_id.as_str())?;
        let calendar = self.client.calendar()?;
        let answer = match calendar.meeting_message(&server_id).await {
            Ok(answer) => answer?,
            Err(error) => {
                tracing::debug!(kind = ?error.kind(), "an invitation could not be read");
                return None;
            }
        };
        let new = Meeting::of(&answer, message.subject.as_str())?.following(old.as_ref());
        // Microsoft has proposals for accounts of work and school only.
        let account = self.store.account(message.account).await;
        let without = |account: Account| account.kind() != AccountKind::WorkOrSchool;
        let new = if account.ok().flatten().is_none_or(without) {
            new.without_proposals()
        } else {
            new
        };
        if self.hub.is_some() {
            let availability = meeting::availability(calendar, &new).await;
            self.tell(message.id, Told::Meeting(new.clone(), availability));
        }
        (old.as_ref() != Some(&new)).then_some(new)
    }
}

/// Makes `body` safe to show, off the runtime. `Err` is what shows as it is: a plain text, unless it is
/// too much for a view of text or draws, or that
/// it could not be done.
async fn prepare(body: Arc<KeptBody>, remote: RemoteContent) -> Result<Sanitized, BodyState> {
    let made = tokio::task::spawn_blocking(move || {
        let policy = Policy {
            remote_content: remote,
            ..Policy::default()
        };
        match body.kind {
            BodyKind::Text => {
                let text = plain::read(&body.content);
                if plain::is_light(&text) && !draws(&text.text) {
                    Err(BodyState::Text(text))
                } else {
                    Ok(sanitize(&plain::as_html(&text, &body.content), &policy))
                }
            }
            BodyKind::Html => Ok(sanitize(&body.content, &policy)),
        }
    });
    made.await.unwrap_or_else(|error| {
        tracing::error!(panicked = error.is_panic(), "a body could not be made safe");
        Err(BodyState::Error(Problem {
            reason: ProblemReason::Unexpected,
            details: "The message could not be prepared for showing.".to_owned(),
        }))
    })
}

/// The pictures the page shows from the message's own parts, by their Content-ID.
fn parts_of(
    message: &Sanitized,
    attachments: &[AttachmentRecord],
) -> Vec<(String, AttachmentRecord)> {
    let shown = &message.report().inline_parts;
    shown
        .iter()
        .filter_map(|content_id| {
            let record = attachments.iter().find(|attachment| {
                attachment.kind == AttachmentKind::File
                    && attachment.content_id.as_ref() == Some(content_id)
            })?;
            Some((content_id.clone(), record.clone()))
        })
        .collect()
}

/// The attachments the page shows as pictures, as far as they are kept: these are not files for the
/// user.
pub(super) async fn inside(store: &Store, id: MessageId, body: Arc<KeptBody>) -> HashSet<ServerId> {
    let mut inside = HashSet::new();
    let Ok(message) = prepare(Arc::clone(&body), RemoteContent::Block).await else {
        return inside;
    };
    let mut space = PictureRoom::beside(message.report().data_pixels);
    for (_, record) in parts_of(&message, &body.attachments) {
        if let Ok(Some(bytes)) = store.part(id, record.server_id.clone()).await
            && picture(bytes, &mut space).await.is_some()
        {
            inside.insert(record.server_id);
        }
    }
    inside
}

/// The files of a message, without those shown inside its text.
pub(super) fn files_of(
    message: MessageId,
    body: &KeptBody,
    inside: &HashSet<ServerId>,
) -> Vec<AttachedFile> {
    body.attachments
        .iter()
        .filter(|attachment| !inside.contains(&attachment.server_id))
        .map(|attachment| AttachedFile {
            id: FileId {
                message,
                attachment: attachment.server_id.clone(),
            },
            name: attachment.file_name.clone(),
            size: attachment.size,
            kind: match attachment.kind {
                AttachmentKind::Link => FileKind::CloudLink,
                _ if is_program(&attachment.file_name) => FileKind::Program,
                _ => FileKind::File,
            },
        })
        .collect()
}

/// Reads a picture for which the message's others leave room.
async fn picture(bytes: Vec<u8>, space: &mut PictureRoom) -> Option<Picture> {
    read(bytes).await.filter(|picture| fits(picture, space))
}

/// Takes the room of a picture. One that has none stays a file of the message.
fn fits(picture: &Picture, space: &mut PictureRoom) -> bool {
    space
        .take(picture)
        .inspect_err(|error| tracing::debug!(%error, "a part of a message is not shown"))
        .is_ok()
}

/// Reads a picture away from the runtime's threads.
async fn read(bytes: Vec<u8>) -> Option<Picture> {
    let read = tokio::task::spawn_blocking(move || Picture::read(bytes)).await;
    match read.ok()? {
        Ok(picture) => Some(picture),
        Err(error) => {
            tracing::debug!(%error, "a part of a message is not shown as a picture");
            None
        }
    }
}

/// Stands above a text of which the server gives only the beginning, in words of ours.
const NOT_ALL: &str =
    "[The mail server sent only part of this message. Open it again to try once more.]";

/// The same, with the files of several invitations and what is kept of one: that takes time in proportion to them.
async fn put_together(
    answer: Body,
    attachments: Vec<AttachmentRecord>,
) -> Result<KeptBody, Failure> {
    if answer.invitation.is_none() {
        return Ok(to_show(answer, attachments));
    }
    let work = move || {
        let mut attachments = attachments;
        let more = answer.invitation.as_ref().map(by_mail::files);
        for file in more.unwrap_or_default() {
            if !attachments
                .iter()
                .any(|known| known.server_id == file.server_id)
            {
                attachments.push(file);
            }
        }
        to_show(answer, attachments)
    };
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| Failure::Provider(ProviderError::Interrupted))
}

/// What a provider answered, as it is shown and kept.
fn to_show(answer: Body, attachments: Vec<AttachmentRecord>) -> KeptBody {
    let meeting = ByMail::of(&answer).and_then(ByMail::write);
    let content = match answer.kind {
        _ if answer.is_whole => answer.content,
        // Above it: what a text that ends in the middle leaves open would swallow anything below.
        BodyKind::Html => format!("<p>{NOT_ALL}</p>{}", answer.content),
        BodyKind::Text => format!("{NOT_ALL}\n\n{}", answer.content),
    };
    KeptBody {
        kind: answer.kind,
        content,
        reply_to: answer.reply_to,
        bcc: answer.bcc,
        web_link: answer.web_link,
        attachments,
        meeting,
    }
}

#[cfg(test)]
mod tests {
    use my_mail_gmail::fake::FakeGmail;
    use my_mail_gmail::{GmailClient, GmailConfig};
    use my_mail_model::{FolderRole, MeetingMessage};
    use my_mail_provider::gmail::{AnyTokens, GmailMailbox};

    use super::*;
    use crate::reading::tests::{Tokens, add_account, add_folder, put, remote};

    /// Gmail's list of messages doesn't say which are invitations, their text does.
    #[tokio::test]
    async fn what_the_text_says_of_a_meeting_is_kept_with_the_message() {
        let gmail = FakeGmail::start().await;
        let raw = "From: ada@example.com\r\nTo: bob@example.com\r\nSubject: Lunch\r\nMIME-Version: 1.0\r\n\
             Content-Type: text/calendar; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";
        let sent = gmail.deliver(raw.as_bytes(), &["INBOX"]);
        let config = GmailConfig::default().with_endpoint(gmail.endpoint());
        let client = GmailClient::new(config, AnyTokens::new(gmail.tokens())).unwrap();

        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().join("data")).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "inbox", FolderRole::Inbox).await;
        let id = put(&store, inbox, remote(sent.as_str(), 1000)).await;
        let message = async || store.message_to_read(id).await.unwrap().unwrap();
        assert_eq!(message().await.message.meeting, None);
        let reader = Reader {
            store: store.clone(),
            client: GmailMailbox::new(client).into(),
            mailbox: Tokens::default(),
            locks: Locks::default(),
            hub: None,
            number: 0,
            pictures_patience: Duration::ZERO,
        };
        let job = Job {
            message: message().await,
            known: None,
            remote: RemoteContent::Block,
        };
        assert_eq!(Box::pin(reader.read(job)).await, End::Done);
        let now = message().await.message.meeting;
        assert_eq!(now, Some(MeetingMessage::Request));
        // The text is kept as current all the same.
        assert!(store.body(id).await.unwrap().unwrap().1);
    }

    #[test]
    fn a_text_that_is_not_all_says_so_above() {
        let shown = |kind, content: &str, is_whole| {
            let answer = Body {
                kind,
                content: content.to_owned(),
                reply_to: Vec::new(),
                bcc: Vec::new(),
                names: None,
                web_link: None,
                meeting: None,
                invitation: None,
                is_whole,
            };
            to_show(answer, Vec::new()).content
        };
        assert_eq!(shown(BodyKind::Text, "Words", true), "Words");
        assert_eq!(
            shown(BodyKind::Text, "Words", false),
            format!("{NOT_ALL}\n\nWords")
        );
        assert_eq!(
            shown(BodyKind::Html, "<div style=\"", false),
            format!("<p>{NOT_ALL}</p><div style=\"")
        );
    }
}
