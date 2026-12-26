//! Reading one message: its body from the store or from the server, made safe and shown as soon as
//! there is something to show, with its attachments, the pictures inside it and its invitation.
//!
//! Each reading is a task of its own that reports to the hub as it goes. The hub starts it with a number
//! and drops what comes under an older one, so an answer that is late changes nothing.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use futures_util::{StreamExt as _, stream};
use my_mail_graph::CalendarAbilities;
use my_mail_model::{Account, AccountId, MessageId, MessageProtection, ServerId};
use my_mail_pictures::{MAX_PICTURE_BYTES, Picture, PictureRoom};
use my_mail_provider::{Body, Client, DownloadError, ErrorKind, ProviderError};
use my_mail_sanitize::{Policy, RemoteContent, Sanitized, draws, sanitize};
use my_mail_store::{
    AttachmentKind, AttachmentRecord, BodyKind, Keeping, KeptBody, MessageToRead, OpenedNote,
    OpenedTexts, Store, StoreError, Touched,
};
use tokio::sync::mpsc;

use super::calendars::{Calendars, Judged, Side};
use super::files::{host_of, is_program};
use super::from_file::is_from_file;
use super::meeting::by_mail::{self, ByMail, Found, Held, MeetingKey};
use super::meeting::{self, Meeting};
use super::plain;
use super::view::{
    AttachedFile, Attachments, Availability, BodyState, FileId, FileKind, HtmlBody, Problem,
    ProblemReason, RemotePictures,
};
use crate::mail::{self, Mailbox};
use crate::protection::{
    self, Asked, Opened, Opens, ProtectionView, SubjectInside, ToKeep, Trying,
};

/// The most bytes of inline pictures one message shows.
pub(super) const MAX_PARTS_BYTES: usize = 64 * 1024 * 1024;

/// How many pictures of a message are fetched at a time; the client holds the limit for its mailbox.
const PICTURES_AT_A_TIME: usize = 4;
/// The same for a message that nobody looks at yet: the others are for the one that is opened meanwhile.
const PICTURES_AHEAD_AT_A_TIME: usize = 1;

/// What a reading says to the hub.
pub(super) enum Told {
    /// What of it is signed or encrypted.
    Protection(ProtectionView),
    /// Something changed that may open what is closed: it is to be read again.
    Reopen,
    /// What a message is about, as it says inside, before anything is said of its signature: the one outside may never stand beside a
    /// good one. The lists hear it from the store.
    Subject(SubjectInside),
    Body(BodyState),
    Attachments(Attachments),
    /// The body that is shown, to use again without reading it again.
    Loaded(Known),
    Meeting(Meeting, Availability),
    /// An invitation judged from the mail, what an answer to it is one to, and what the calendar has to do with it.
    ByMail(Meeting, Option<MeetingKey>, Box<Side>),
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
    /// As the server has it.
    pub(super) body: Arc<KeptBody>,
    pub(super) problem: Option<Problem>,
    /// What was signed or encrypted in it. **This is where its decrypted text is, and it is written nowhere.**
    pub(super) opened: Option<Arc<Opened>>,
}

impl Known {
    /// What the user sees of it.
    pub(super) fn shown(&self) -> &Arc<KeptBody> {
        let inside = self.opened.as_ref().and_then(|opened| opened.body.as_ref());
        inside.unwrap_or(&self.body)
    }
}

/// A protected message as it came.
#[derive(Clone, PartialEq, Eq)]
enum Source {
    /// Nothing in it is protected, as far as anybody said.
    None,
    Here(Arc<Vec<u8>>),
    /// It has more bytes than my-mail opens.
    TooLarge,
}

/// A message to be read.
pub(super) struct Job {
    pub(super) message: MessageToRead,
    /// Its body, when it was read a moment ago.
    pub(super) known: Option<Known>,
    pub(super) remote: RemoteContent,
    /// The key the user chose for it in this showing.
    pub(super) trying: Option<Trying>,
    /// The encrypted texts in it that the user wants to see.
    pub(super) wanted: Vec<String>,
}

impl Job {
    /// To have it here, shown or not.
    pub(super) const fn ahead(message: MessageToRead) -> Self {
        Self {
            message,
            known: None,
            remote: RemoteContent::Block,
            trying: None,
            wanted: Vec::new(),
        }
    }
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
    /// Opens what is protected. A message that is only fetched ahead stays closed.
    pub(super) protection: Option<Arc<dyn Opens>>,
    /// Hears that a list has to show another subject now.
    pub(super) lists: Option<mpsc::UnboundedSender<mail::Input>>,
    /// Where it reports; `None` when a message is only fetched ahead.
    pub(super) hub: Option<mpsc::UnboundedSender<(MessageId, u64, Told)>>,
    /// The calendars, for the invitations that are judged here. Without them such a card says nothing of a calendar.
    pub(super) calendars: Option<Calendars<M>>,
    pub(super) number: u64,
    /// [`ReadingConfig::pictures_patience`](super::ReadingConfig::pictures_patience).
    pub(super) pictures_patience: Duration,
}

enum Fetched {
    /// The body, the message it is of if that is protected, and why its attachments are not known.
    Body(Arc<KeptBody>, Source, Option<Problem>),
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
        // An encrypted one of which only the server's text is here would be shown empty.
        let kept = match kept {
            Some((body, current)) if job.known.is_none() => {
                let source = self.kept_source(id).await;
                match (protected(&body), &source) {
                    (Some(MessageProtection::Encrypted), Source::None) => None,
                    (Some(_), Source::None) => Some((body, source, false)),
                    _ => Some((body, source, current)),
                }
            }
            kept => kept.map(|(body, current)| (body, Source::None, current)),
        };
        if let Some((body, source, current)) = &kept {
            let problem = job.known.as_ref().and_then(|known| known.problem.clone());
            tokio::join!(self.show(job, body, source, problem), self.judge(job, body));
            if *current {
                return End::Done;
            }
        } else {
            self.tell(id, Told::Body(BodyState::Loading));
        }
        match self.fetch(&job.message).await {
            Ok(Fetched::Body(body, source, problem)) => {
                let old = kept.as_ref().map(|(old, ..)| old);
                let same = kept.as_ref().is_some_and(|(old, before, _)| {
                    (old.kind, &old.content, &old.attachments, before)
                        == (body.kind, &body.content, &body.attachments, &source)
                });
                let show = async {
                    if !same || problem.is_some() {
                        self.show(job, &body, &source, problem).await;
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
            let source = self.kept_source(id).await;
            if source != Source::None || protected(&body).is_none() {
                return Ok(Fetched::Body(Arc::new(body), source, None));
            }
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
        let is_protected = answer.is_protected;
        let body = Arc::new(put_together(answer, attachments).await?);
        let source = if is_protected || protected(&body).is_some() {
            // Without it nobody could say what of it is protected, so it is not shown as if nothing were.
            self.fetch_source(&now).await?
        } else if body
            .attachments
            .iter()
            .any(|file| is_named_closed(&file.name))
        {
            // It may only be called so.
            match self.fetch_source(&now).await? {
                Source::TooLarge => Source::None,
                source => source,
            }
        } else {
            Source::None
        };
        // Without its attachments, its invitation or the rest of its text it is not whole: it is shown, and asked for again next time.
        if problem.is_none() && is_whole {
            let (revision, kept) = (now.revision, Arc::clone(&body));
            let keeping = match &source {
                Source::Here(source) => {
                    let source = Arc::clone(source);
                    self.store
                        .keep_protected_body(id, revision, kept, source)
                        .await
                }
                Source::None | Source::TooLarge => self.store.keep_body(id, revision, kept).await,
            };
            match keeping {
                Ok(Keeping::Kept) => {}
                Ok(Keeping::Gone) => return Ok(Fetched::Gone),
                // A full disk is no reason not to show it.
                Err(error) => tracing::warn!(%error, "a body could not be kept"),
            }
        }
        Ok(Fetched::Body(body, source, problem))
    }

    /// The message as it came, if it is kept.
    async fn kept_source(&self, id: MessageId) -> Source {
        match self.store.source(id).await {
            Ok(source) => source.map_or(Source::None, |source| Source::Here(Arc::new(source))),
            Err(error) => {
                // The server may still have it.
                tracing::warn!(%error, "a kept message could not be read");
                Source::None
            }
        }
    }

    /// Fetches the message as it came. Nothing of it is written: it goes to the store as a whole.
    async fn fetch_source(&self, message: &MessageToRead) -> Result<Source, Failure> {
        let limit = my_mail_seal::MESSAGE as u64;
        if message.message.size.is_some_and(|size| size > limit) {
            return Ok(Source::TooLarge);
        }
        let mut bytes = Vec::new();
        let got = self
            .client
            .download(&message.message.server_id, None, &mut bytes, limit, |_| {})
            .await;
        match got {
            Ok(_) => Ok(Source::Here(Arc::new(bytes))),
            Err(DownloadError::TooLarge { .. }) => Ok(Source::TooLarge),
            Err(DownloadError::Provider(error)) => Err(error.into()),
            // Memory takes everything.
            Err(DownloadError::Write(_)) => Err(ProviderError::Interrupted.into()),
        }
    }

    /// What of the message is signed or encrypted, and what is in it. `None` when nothing is.
    async fn look(&self, job: &Job, body: &Arc<KeptBody>, source: &Source) -> Option<Arc<Opened>> {
        if let Some(known) = &job.known {
            return known.opened.clone();
        }
        // Fetched ahead, it stays closed.
        self.hub.as_ref()?;
        let opens = self.protection.as_ref()?;
        let source = match source {
            Source::Here(source) => Some(Arc::clone(source)),
            Source::TooLarge => return Some(Arc::new(protection::too_large(protected(body)))),
            Source::None if protection::has_written(body) => None,
            Source::None => return None,
        };
        let message = &job.message.message;
        let id = message.id;
        let account = self.store.account(message.account).await.ok().flatten();
        let chosen = self.store.chosen_keys(id).await.unwrap_or_else(|error| {
            tracing::warn!(%error, "which key was chosen for a message could not be read");
            Vec::new()
        });
        let asked = Asked {
            message: id,
            source,
            outer: Arc::clone(body),
            arrived: message.received_at,
            account: account.map_or_else(String::new, |account| account.address.to_string()),
            shown_from: message
                .from
                .as_ref()
                .map(|from| from.address.as_str().to_owned()),
            chosen,
            trying: job.trying.clone(),
            wanted: job.wanted.clone(),
        };
        let (opened, keep) = opens.open(asked).await?;
        let opened = Arc::new(opened);
        let key = keep.key.clone();
        if let Some(subject) = &keep.subject {
            self.tell(id, Told::Subject(subject.clone()));
        }
        self.note(id, message.account, keep).await;
        self.keep_words(id, key, &opened, &**opens).await;
        Some(opened)
    }

    /// Keeps the words of a message that is open, where the user wants to find encrypted mail by them. Not those of a key that was removed while
    /// it was being opened: its words had gone before these came.
    async fn keep_words(
        &self,
        id: MessageId,
        key: Option<Vec<u8>>,
        opened: &Arc<Opened>,
        opens: &dyn Opens,
    ) {
        match self.store.opened_texts().await {
            Ok(OpenedTexts::Kept) => {}
            Ok(OpenedTexts::NotKept | OpenedTexts::Leaving) => return,
            Err(error) => {
                tracing::warn!(%error, "whether opened messages are to be found by their words could not be read");
                return;
            }
        }
        let opened_by = key.clone();
        // A part that was opened by itself may have another key than the rest.
        let key = key.filter(|_| !opened.has_open_frames());
        let read = Arc::clone(opened);
        let words = match tokio::task::spawn_blocking(move || read.words()).await {
            Ok(Some(words)) => words,
            Ok(None) => return,
            Err(error) => {
                return tracing::error!(%error, "the words of a message could not be read");
            }
        };
        match self.store.keep_opened_text(id, key, words).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                return tracing::warn!(%error, "an opened message will not be found by its words");
            }
        }
        if let Some(name) = opened_by
            && !opens.has_key(name.clone()).await
            && let Err(error) = self.store.forget_opened_texts_of(name).await
        {
            tracing::error!(%error, "words of a message are left whose key is gone");
        }
    }

    /// Keeps what opening it told. Its text and files aren't among that.
    async fn note(&self, id: MessageId, account: AccountId, keep: ToKeep) {
        for (part, key) in keep.chosen {
            if let Err(error) = self.store.choose_key_for(id, part, key).await {
                tracing::warn!(%error, "which key opens a message could not be kept");
            }
        }
        let note = noted(keep.protection, keep.subject, keep.key);
        keep_note(&self.store, self.lists.as_ref(), (id, account), note).await;
    }

    /// A picture that lies in the message, if it is on this computer. What was decrypted never touches the store.
    async fn part(
        &self,
        id: MessageId,
        opened: Option<&Arc<Opened>>,
        record: &AttachmentRecord,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        match opened {
            Some(opened) if opened.has(&record.server_id) => {
                Ok(inside_file(opened, &record.server_id).await)
            }
            _ => self.store.part(id, record.server_id.clone()).await,
        }
    }

    /// Tells what the invitation in a body comes to, where the mail is all that says it.
    pub(super) async fn judge(&self, job: &Job, body: &Arc<KeptBody>) {
        if body.meeting.is_none() || (self.hub.is_none() && self.calendars.is_none()) {
            return;
        }
        let id = job.message.message.id;
        let reading = by_mail::Reading::of(&job.message);
        let body = Arc::clone(body);
        // A mail that is a file belongs to no account that could answer it.
        let can_answer = !is_from_file(id);
        if let Some(calendars) = self.calendars.as_ref().filter(|_| can_answer) {
            // While nobody looks at the card, no server is asked for it.
            let mailbox = self.hub.is_some().then_some(&self.mailbox);
            let about = (job.message.message.account, id);
            let judged = calendars.judge(about, reading, body, mailbox).await;
            if let Some(Judged { found, key, side }) = judged {
                self.tell_found(id, found, key, side);
            }
            return;
        }
        let judged = tokio::task::spawn_blocking(move || {
            let mail = ByMail::read(body.meeting.as_deref()?)?;
            let key = can_answer.then(|| mail.key(&reading)).flatten();
            Some((mail.judge(&reading, Held::NotAsked), key))
        });
        match judged.await {
            Ok(Some((found, key))) => self.tell_found(id, found, key, Side::without()),
            Ok(None) => {}
            Err(error) => tracing::error!(%error, "an invitation could not be judged"),
        }
    }

    fn tell_found(&self, id: MessageId, found: Found, key: Option<MeetingKey>, side: Side) {
        match found {
            Found::Card(card) => self.tell(id, Told::ByMail(card, key, Box::new(side))),
            Found::Several(count) => self.tell(id, Told::Several(count)),
            Found::Nothing => {}
        }
    }

    /// Shows a body: made safe first, then with its pictures.
    async fn show(
        &self,
        job: &Job,
        outer: &Arc<KeptBody>,
        source: &Source,
        problem: Option<Problem>,
    ) {
        let id = job.message.message.id;
        let opened = self.look(job, outer, source).await;
        let known = Known {
            body: Arc::clone(outer),
            problem: problem.clone(),
            opened: opened.clone(),
        };
        let body = &Arc::clone(known.shown());
        if tell_opened(known, job.known.is_none(), |told| self.tell(id, told)) {
            return;
        }
        let remote = remote_of(opened.as_ref(), job.remote);
        let is_encrypted = opened.as_ref().is_some_and(|opened| opened.is_encrypted());
        let message = match prepare(Arc::clone(body), remote.0).await {
            Ok(message) => Arc::new(message),
            Err(ready) => {
                let is_text = matches!(ready, BodyState::Text(_));
                self.tell(id, Told::Body(ready));
                if is_text {
                    self.tell_files(id, body, (&HashSet::new(), is_encrypted), problem);
                }
                return;
            }
        };
        let wanted = parts_of(&message, &body.attachments);
        let mut inside: HashSet<ServerId> = wanted
            .iter()
            .map(|(_, record)| record.server_id.clone())
            .collect();
        self.tell_files(id, body, (&inside, is_encrypted), problem.clone());
        let page = |parts: &HashMap<String, Picture>, parts_left_out: bool| {
            page(&message, remote, parts, parts_left_out)
        };
        let room = (
            MAX_PARTS_BYTES,
            PictureRoom::beside(message.report().data_pixels),
        );
        let here = self.parts_here(id, opened.as_ref(), wanted, room).await;
        let (mut parts, mut left_out) = (here.parts, here.left_out);
        if !here.missing.is_empty() {
            let kept = parts.clone();
            let mut fetching =
                std::pin::pin!(self.fetch_parts(job, here.missing, here.room, &mut parts));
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
            self.tell_files(id, body, (&inside, is_encrypted), problem);
        }
    }

    /// The pictures of a text that are here: kept, or out of the message.
    async fn parts_here(
        &self,
        id: MessageId,
        opened: Option<&Arc<Opened>>,
        wanted: Vec<(String, AttachmentRecord)>,
        (mut room, mut space): (usize, PictureRoom),
    ) -> PartsHere {
        let mut parts = HashMap::new();
        let mut missing = Vec::new();
        let mut left_out = false;
        for (content_id, record) in wanted {
            match self.part(id, opened, &record).await {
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
                // No server has a file by itself that came out of a message.
                Ok(None) if protection::is_inside(&record.server_id) => {}
                Ok(None) => missing.push((content_id, record)),
                Err(error) => {
                    tracing::warn!(%error, "a kept picture could not be read");
                    missing.push((content_id, record));
                }
            }
        }
        PartsHere {
            parts,
            missing,
            left_out,
            room: (room, space),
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
        (inside, is_encrypted): (&HashSet<ServerId>, bool),
        problem: Option<Problem>,
    ) {
        let files = files_of(id, body, inside, is_encrypted);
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
        let account = self.store.account(message.account).await;
        let proposes = |account: Account| CalendarAbilities::of(account.kind()).propose_time;
        let new = if account.ok().flatten().is_some_and(proposes) {
            new
        } else {
            new.without_proposals()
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
pub(super) async fn prepare(
    body: Arc<KeptBody>,
    remote: RemoteContent,
) -> Result<Sanitized, BodyState> {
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

/// Tells what came of looking at a message, before its text. `true` when it stays closed: then there is nothing more to show.
/// `is_new`: it was looked at now, and isn't what is shown already in another way.
pub(super) fn tell_opened(known: Known, is_new: bool, tell: impl Fn(Told)) -> bool {
    let view = known.opened.as_ref().map(|opened| opened.view.clone());
    let view = view.unwrap_or_default();
    let is_closed = view.is_closed;
    tell(Told::Loaded(known));
    if is_new {
        tell(Told::Protection(view));
    }
    if is_closed {
        tell(Told::Attachments(Attachments {
            files: Vec::new(),
            problem: None,
        }));
        tell(Told::Body(BodyState::Closed));
    }
    is_closed
}

/// What is kept of a message that is open.
pub(super) fn noted(
    protection: MessageProtection,
    subject: Option<SubjectInside>,
    key: Option<Vec<u8>>,
) -> OpenedNote {
    OpenedNote {
        protection,
        hides_subject: subject.as_ref().is_some_and(|inside| inside.is_hidden),
        subject: subject.map(|inside| inside.subject),
        key,
    }
}

/// Keeps what is known of a message now that it is open, and tells the lists if they have to show something else.
pub(super) async fn keep_note(
    store: &Store,
    lists: Option<&mpsc::UnboundedSender<mail::Input>>,
    (id, account): (MessageId, AccountId),
    note: OpenedNote,
) {
    match store.note_opened(id, note).await {
        Ok(true) => {
            if let Some(lists) = lists {
                // It stops before the lists do only when the core does.
                let _ = lists.send(mail::Input::Touched(Touched {
                    messages: [id].into(),
                    accounts: [account].into(),
                    ..Touched::default()
                }));
            }
        }
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "what a message hid could not be kept"),
    }
}

/// What [`Reader::parts_here`] found.
struct PartsHere {
    parts: HashMap<String, Picture>,
    /// What has to be fetched.
    missing: Vec<(String, AttachmentRecord)>,
    /// Whether there was no room for some.
    left_out: bool,
    /// The bytes and the pixels that are left for the others.
    room: (usize, PictureRoom),
}

/// How the pictures from the internet are shown, and whether they never may be: an address can carry the text of an encrypted message away.
pub(super) fn remote_of(
    opened: Option<&Arc<Opened>>,
    wanted: RemoteContent,
) -> (RemoteContent, bool) {
    if opened.is_some_and(|opened| opened.rules.is_offline) {
        (RemoteContent::Block, true)
    } else {
        (wanted, false)
    }
}

/// The page of a message with the pictures of its own that there are. `remote` as [`remote_of`] has it.
pub(super) fn page(
    message: &Arc<Sanitized>,
    (remote, is_offline): (RemoteContent, bool),
    parts: &HashMap<String, Picture>,
    parts_left_out: bool,
) -> Told {
    let found = message.report().remote.pictures > 0;
    Told::Body(BodyState::Html(HtmlBody {
        message: Arc::clone(message),
        remote,
        parts: Arc::new(parts.clone()),
        pictures: match remote {
            _ if !found => RemotePictures::None,
            _ if is_offline => RemotePictures::Never,
            RemoteContent::Block => RemotePictures::Blocked,
            RemoteContent::Allow => RemotePictures::Allowed,
        },
        parts_left_out,
    }))
}

/// The pictures the page shows from the message's own parts, by their Content-ID.
pub(super) fn parts_of(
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
pub(super) async fn inside(
    store: &Store,
    id: MessageId,
    body: Arc<KeptBody>,
    opened: Option<&Arc<Opened>>,
) -> HashSet<ServerId> {
    let mut inside = HashSet::new();
    let Ok(message) = prepare(Arc::clone(&body), RemoteContent::Block).await else {
        return inside;
    };
    let mut space = PictureRoom::beside(message.report().data_pixels);
    for (_, record) in parts_of(&message, &body.attachments) {
        let bytes = match opened {
            Some(opened) if opened.has(&record.server_id) => {
                inside_file(opened, &record.server_id).await
            }
            _ => store
                .part(id, record.server_id.clone())
                .await
                .ok()
                .flatten(),
        };
        if let Some(bytes) = bytes
            && picture(bytes, &mut space).await.is_some()
        {
            inside.insert(record.server_id);
        }
    }
    inside
}

/// Which way a message is protected, as far as the files the server gives of it show that. `None`: not at all.
fn protected(body: &KeptBody) -> Option<MessageProtection> {
    let files = body.attachments.iter();
    protected_by(files.map(|file| (&*file.media_type, &*file.name)))
}

/// The same by the type and the name of each file.
pub(crate) fn protected_by<'a>(
    files: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<MessageProtection> {
    let files: Vec<_> = files.collect();
    let is = |types: &[&str]| {
        files.iter().any(|(media, _)| {
            let media = media.split(';').next().unwrap_or_default().trim();
            types.iter().any(|one| media.eq_ignore_ascii_case(one))
        })
    };
    // Exchange gives some of them without saying what they are.
    let is_envelope = |(_, name): &(&str, &str)| name.eq_ignore_ascii_case("smime.p7m");
    if is(&[
        "multipart/signed",
        SIGNED_SMIME,
        "application/x-pkcs7-signature",
        SIGNED_PGP,
    ]) {
        Some(MessageProtection::Signed)
    } else if is(&[
        "application/pkcs7-mime",
        "application/x-pkcs7-mime",
        ENCRYPTED_PGP,
    ]) || files.iter().any(is_envelope)
    {
        Some(MessageProtection::Encrypted)
    } else {
        None
    }
}

/// Whether a file is called what every program calls the closed part of a message encrypted with `OpenPGP`. Exchange gives it without
/// saying what it is. Anybody can call a file so: only the whole message says for certain.
pub(crate) fn is_named_closed(name: &str) -> bool {
    name.eq_ignore_ascii_case("encrypted.asc")
}

const SIGNED_SMIME: &str = "application/pkcs7-signature";
const SIGNED_PGP: &str = "application/pgp-signature";
const ENCRYPTED_PGP: &str = "application/pgp-encrypted";

/// A file out of an opened message, off the runtime: it is decoded.
pub(super) async fn inside_file(opened: &Arc<Opened>, file: &ServerId) -> Option<Vec<u8>> {
    let (opened, file) = (Arc::clone(opened), file.clone());
    let read = tokio::task::spawn_blocking(move || opened.file(&file)).await;
    read.unwrap_or_else(|error| {
        tracing::error!(%error, "a file in a protected message could not be read");
        None
    })
}

/// One file as it is shown. `web_link` is where the message is on the web, which is what a link to a file opens.
pub(crate) fn attached_file(
    message: MessageId,
    file: &AttachmentRecord,
    web_link: Option<&str>,
    is_encrypted: bool,
) -> AttachedFile {
    let web_link = web_link.filter(|_| file.kind == AttachmentKind::Link);
    AttachedFile {
        id: FileId {
            message,
            attachment: file.server_id.clone(),
        },
        name: file.file_name.clone(),
        size: file.size,
        kind: match file.kind {
            AttachmentKind::Link => FileKind::CloudLink,
            _ if is_program(&file.file_name) => FileKind::Program,
            _ => FileKind::File,
        },
        is_encrypted,
        link_host: web_link.and_then(host_of),
    }
}

/// The files of a message, without those shown inside its text.
pub(super) fn files_of(
    message: MessageId,
    body: &KeptBody,
    inside: &HashSet<ServerId>,
    is_encrypted: bool,
) -> Vec<AttachedFile> {
    body.attachments
        .iter()
        .filter(|attachment| !inside.contains(&attachment.server_id))
        .map(|file| attached_file(message, file, body.web_link.as_deref(), is_encrypted))
        .collect()
}

/// Reads a picture for which the message's others leave room.
async fn picture(bytes: Vec<u8>, space: &mut PictureRoom) -> Option<Picture> {
    read(bytes).await.filter(|picture| fits(picture, space))
}

/// Takes the room of a picture. One that has none stays a file of the message.
pub(super) fn fits(picture: &Picture, space: &mut PictureRoom) -> bool {
    space
        .take(picture)
        .inspect_err(|error| tracing::debug!(%error, "a part of a message is not shown"))
        .is_ok()
}

/// Reads a picture away from the runtime's threads.
pub(super) async fn read(bytes: Vec<u8>) -> Option<Picture> {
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
pub(super) fn to_show(answer: Body, attachments: Vec<AttachmentRecord>) -> KeptBody {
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
            protection: None,
            lists: None,
            hub: None,
            calendars: None,
            number: 0,
            pictures_patience: Duration::ZERO,
        };
        let job = Job::ahead(message().await);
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
                is_protected: false,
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
