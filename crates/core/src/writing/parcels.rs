//! The hub's other half: what is stored on its way to the server.
//!
//! Each stored draft with something to do has a [`Parcel`]. What is done for it next follows from what
//! is stored and from nothing else, so it does not matter where my-mail ended before
//! ([`Hub::advance_all`]):
//!
//! 1. one that was thrown away is deleted on the server once "Undo" is over;
//! 2. one that may have been sent is looked for, once; then the user is asked;
//! 3. its text is saved when the server has an older one, which also finds out whether that still is the draft
//!    it was;
//! 4. then its files are uploaded or taken out, one at a time, and beside a text that is written meanwhile;
//! 5. when the server has all of it, that is compared with what is here ([`Courier::check`]);
//! 6. only when both are the same, and right after that, it is sent.
//!
//! **An attempt is written down before it is made**, and not made when that fails. One that got no
//! answer is only ever looked at. Whether the server says that it is still a draft or that it is gone
//! makes no difference: only "it was sent" is believed, everything else the user decides. The same goes
//! for a message that was sent or deleted on another device while it waited.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use my_mail_compose::{Evidence, FailureReason, OutboxItem, Outcome, State, UndoWindow, Wait};
use my_mail_graph::{AttachmentUpload, GraphError};
use my_mail_model::{AccountId, DraftId, SafeFileName, ServerId, Timestamp};
use my_mail_store::{DraftFile, DraftRow};
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, Id};
use tokio::time::Instant;

use super::courier::{
    CheckEnd, Courier, End, Found, Leave, Other, Remedy, TextEnd, Thrown, Trouble, later, new_key,
    outcome, throw_away,
};
use super::hub::{DISCARDED, Hub, Report, SAVED, SENT};
use super::record::{Fields, graph_id, read_outbox, write_outbox};
use super::view::{
    ComposeId, FileFault, FileProgress, Notice, OutboxMessage, OutboxState, WritingEvent,
};
use crate::mail::Mailbox;
use crate::reading::Problem;

/// How long after a refusal a draft is offered to the server again, when nobody changed it.
const AFTER_REFUSAL: Duration = Duration::from_mins(5);

/// How soon something that could not be written down is tried again.
const STORE_AGAIN: Duration = Duration::from_secs(5);

/// The longest a pause from before the start still lasts: it was written down as a time of day, and the
/// clock may have been set since. Microsoft says it again when it wants more.
const LONGEST_REST: Duration = Duration::from_mins(5);

/// How often a message becomes a draft of its own because the server's copy is another one, before
/// that is given up.
const MAX_PARTINGS: usize = 3;

/// What a parcel waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    Nothing,
    Connection(Instant),
    SignIn,
    Until(Instant, Timestamp),
}

/// The one thing that is done for it (beside a file).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Text,
    Check,
    Send(my_mail_compose::AttemptId),
    Look,
    Discard,
}

struct Job {
    what: What,
    work: AbortHandle,
}

struct FileJob {
    file: i64,
    sent: u64,
    work: AbortHandle,
    /// Dropping it stops the upload.
    cancel: Option<oneshot::Sender<()>>,
}

/// A stored draft and what is done for it.
pub(super) struct Parcel {
    pub(super) row: DraftRow,
    fields: Fields,
    pub(super) item: Option<OutboxItem>,
    queued_at: Timestamp,
    /// When "Undo" ends.
    hold: Option<Instant>,
    /// Whether it was put in the outbox before this start: nothing is said of the time to undo.
    quiet: bool,
    job: Option<Job>,
    file: Option<FileJob>,
    /// Uploads that stopped half way, with the server's draft they belong to.
    uploads: HashMap<i64, (ServerId, Box<AttachmentUpload>)>,
    pub(super) faults: HashMap<i64, FileFault>,
    /// Files whose place is there while they are still being copied into the open mail.
    pub(super) copying: HashSet<i64>,
    trouble: Option<Problem>,
    pause: Pause,
    tries: usize,
    /// Somebody looked whether it was sent.
    looked: bool,
    /// What the user wants left behind: a copy that may be out, or one that was deleted (whoever opens
    /// it in Deleted Items and presses Send wants it sent).
    leave: Leave,
    /// The server's copy was compared a moment ago and is what is here.
    checked: bool,
    /// How often it became a draft of its own since the user pressed Send.
    partings: usize,
    /// The version of another device, until the user chose one.
    other: Option<Other>,
    /// When it is deleted on the server.
    discard_at: Option<Instant>,
    told: Option<Notice>,
}

/// Whether there is no content of a file any more: my-mail ended while it was being copied.
const fn is_nowhere(file: &DraftFile) -> bool {
    file.server_id.is_none() && file.stored.is_none() && file.origin.is_none()
}

impl Parcel {
    /// One that is stored, and waits in the outbox when that is stored too.
    pub(super) fn new(row: DraftRow) -> Self {
        let mut parcel = Self {
            fields: Fields::read(&row.fields),
            item: None,
            queued_at: row.changed_at,
            hold: None,
            quiet: false,
            job: None,
            file: None,
            uploads: HashMap::new(),
            faults: HashMap::new(),
            copying: HashSet::new(),
            trouble: None,
            pause: Pause::Nothing,
            tries: 0,
            looked: false,
            leave: Leave::default(),
            checked: false,
            partings: 0,
            other: None,
            discard_at: row.dropped.then(Instant::now),
            told: None,
            row,
        };
        if let Some(outbox) = parcel.row.outbox.clone() {
            let item = read_outbox(&outbox);
            if let State::Queued(Wait::Until(at)) = item.state() {
                let now = Timestamp::now();
                let wait = at.unix_millis().saturating_sub(now.unix_millis());
                let wait = Duration::from_millis(u64::try_from(wait).unwrap_or_default())
                    .min(LONGEST_REST);
                parcel.pause = Pause::Until(Instant::now() + wait, later(now, Some(wait)));
            }
            parcel.queued_at = outbox.queued_at;
            if matches!(item.state(), State::Failed(FailureReason::AttachmentFailed)) {
                // Which file it was is not written down; one that is nowhere is one of those.
                let files = parcel.row.files.iter();
                let nowhere = files.filter(|file| !file.dropped && is_nowhere(file));
                parcel.faults = nowhere.map(|file| (file.id, FileFault::CutOff)).collect();
            }
            parcel.item = Some(item);
            parcel.quiet = true;
        }
        parcel
    }

    /// What is stored of it now.
    pub(super) fn renew(&mut self, row: DraftRow) {
        self.fields = Fields::read(&row.fields);
        let on_server = row.server.as_ref().map(|copy| &copy.id);
        self.uploads
            .retain(|_, (draft, _)| Some(&*draft) == on_server);
        self.faults
            .retain(|file, _| row.files.iter().any(|one| one.id == *file && !one.dropped));
        self.copying
            .retain(|file| row.files.iter().any(|one| one.id == *file));
        self.row = row;
    }

    pub(super) fn progressed(&mut self, file: i64, sent: u64) {
        if let Some(job) = &mut self.file
            && job.file == file
        {
            job.sent = sent;
        }
    }

    /// The user opened it, from Deleted Items or not.
    pub(super) const fn opened(&mut self, in_bin: bool) {
        self.leave = Leave {
            sent: false,
            deleted: in_bin,
        };
    }

    /// my-mail ends: what waits only for the user goes.
    pub(super) fn hurry(&mut self, now: Instant) {
        self.hold = self.hold.map(|_| now);
        self.discard_at = self.discard_at.map(|_| now);
    }

    /// The user answers what is being looked up: the looking ends. `false` when it is being sent.
    fn end_look(&mut self) -> bool {
        match &self.job {
            Some(job) if matches!(job.what, What::Send(_)) => return false,
            Some(job) if job.what == What::Look => job.work.abort(),
            _ => return true,
        }
        self.job = None;
        true
    }

    /// Tries at once what was put off, unless it waits for a sign-in.
    pub(super) fn go_on(&mut self) {
        if self.pause != Pause::SignIn {
            self.lift();
        }
        self.tries = 0;
        self.trouble = None;
    }

    /// There is something new to save: what the server refused before may do now.
    pub(super) fn changed(&mut self) {
        if self.trouble.take().is_some() && matches!(self.pause, Pause::Until(..)) {
            self.lift();
        }
    }

    fn lift(&mut self) {
        self.pause = Pause::Nothing;
        if let Some(item) = &mut self.item
            && matches!(item.state(), State::Queued(_))
        {
            // It is queued: this cannot be refused.
            let _ = item.wait_for(Wait::Nothing);
        }
    }

    pub(super) fn needs_text(&self) -> bool {
        self.row.server.is_none() || self.row.saved_revision < self.row.revision
    }

    /// The first file something has to be done for.
    fn next_file(&self) -> Option<&DraftFile> {
        self.row.files.iter().find(|file| {
            let is_held = self.faults.contains_key(&file.id) || self.copying.contains(&file.id);
            file.dropped || (file.server_id.is_none() && !is_held)
        })
    }

    fn waits_for_files(&self) -> bool {
        self.row
            .files
            .iter()
            .any(|file| file.dropped || file.server_id.is_none())
    }

    pub(super) fn waits_for_connection(&self) -> bool {
        matches!(self.pause, Pause::Connection(_))
    }

    pub(super) fn is_held_up(&self) -> bool {
        self.pause != Pause::Nothing
    }

    pub(super) fn warning(&self) -> Option<Problem> {
        self.trouble
            .clone()
            .filter(|_| !self.waits_for_connection())
    }

    pub(super) fn progress(&self, file: i64) -> FileProgress {
        let Some(row) = self.row.files.iter().find(|one| one.id == file) else {
            // Not written down yet: it is where it comes from.
            return FileProgress::Ready;
        };
        if let Some(fault) = self.faults.get(&file) {
            return FileProgress::Failed(*fault);
        }
        if row.server_id.is_some() {
            return FileProgress::Ready;
        }
        match &self.file {
            Some(job) if job.file == file => FileProgress::Uploading { sent: job.sent },
            // Said at once, not when its turn comes: without a connection that may be never.
            _ if is_nowhere(row) && !self.copying.contains(&file) => {
                FileProgress::Failed(FileFault::CutOff)
            }
            _ => FileProgress::Waiting,
        }
    }

    fn uploaded(&self) -> (u64, u64) {
        let (mut sent, mut total) = (0_u64, 0_u64);
        for file in self.row.files.iter().filter(|file| !file.dropped) {
            total = total.saturating_add(file.size);
            sent = sent.saturating_add(match self.progress(file.id) {
                FileProgress::Ready => file.size,
                FileProgress::Uploading { sent } => sent.min(file.size),
                _ => 0,
            });
        }
        (sent, total)
    }

    fn file_names(&self, which: impl Fn(&DraftFile) -> bool) -> Vec<SafeFileName> {
        self.row
            .files
            .iter()
            .filter(|file| !file.dropped && which(file))
            .map(|file| file.name.clone())
            .collect()
    }

    /// Whether anything is left to do or to show.
    fn is_done(&self) -> bool {
        self.item.is_none()
            && !self.row.dropped
            && self.job.is_none()
            && self.file.is_none()
            && !self.needs_text()
            && !self.waits_for_files()
    }

    /// The server has what is here. What the user wanted left behind is.
    fn is_saved(&mut self) {
        self.tries = 0;
        self.trouble = None;
        self.leave = Leave::default();
    }

    fn stop_file(&mut self) {
        if let Some(job) = &mut self.file {
            job.cancel = None;
        }
    }

    /// Ends what runs, but never the sending: its answer is wanted whatever happens.
    pub(super) fn halt(&mut self) {
        if let Some(job) = self.job.take_if(|job| !matches!(job.what, What::Send(_))) {
            job.work.abort();
        }
        if let Some(job) = self.file.take() {
            job.work.abort();
        }
    }

    /// The seconds left to undo.
    fn left(&self, now: Instant) -> u64 {
        self.hold.map_or(0, |at| {
            let left = at.saturating_duration_since(now);
            left.as_secs() + u64::from(left.subsec_nanos() > 0)
        })
    }

    /// When something is due by the clock.
    pub(super) fn wake(&self, now: Instant) -> Option<Instant> {
        let tick = self.hold.and_then(|at| {
            let rest = Duration::from_secs(self.left(now).saturating_sub(1));
            at.checked_sub(rest)
        });
        let pause = match self.pause {
            Pause::Connection(at) | Pause::Until(at, _) => Some(at),
            Pause::Nothing | Pause::SignIn => None,
        };
        [tick, pause, self.discard_at]
            .into_iter()
            .flatten()
            .filter(|at| *at > now)
            .min()
    }

    /// Tries it again after `after`, or after the next of `pauses`.
    fn put_off(&mut self, now: Instant, after: Option<Duration>, pauses: &[Duration; 4]) {
        let wait = after.unwrap_or(pauses[self.tries.min(pauses.len() - 1)]);
        self.tries = self.tries.saturating_add(1);
        self.pause = Pause::Until(now + wait, later(Timestamp::now(), Some(wait)));
    }

    fn notice(&self, offline: bool, now: Instant) -> Option<Notice> {
        let item = self.item.as_ref()?;
        let draft = self.row.id;
        if self.quiet || self.row.dropped {
            return None;
        }
        let is_held = matches!(item.state(), State::Held { .. });
        if !is_held && !matches!(item.state(), State::Queued(_)) {
            return None;
        }
        if offline || self.waits_for_connection() {
            return Some(Notice::WaitsForConnection { draft });
        }
        if item.uploads_pending() {
            return Some(Notice::WaitsForFiles {
                draft,
                files: self.file_names(|file| file.server_id.is_none()),
            });
        }
        is_held.then(|| Notice::Sending {
            draft,
            subject: self.fields.subject.clone(),
            left: self.left(now),
        })
    }

    fn outbox_state(&self, offline: bool) -> Option<OutboxState> {
        let item = self.item.as_ref().filter(|_| !self.row.dropped)?;
        Some(match item.state() {
            State::Sent | State::TakenBack => return None,
            State::Unknown(_) => match &self.job {
                Some(job) if job.what == What::Look => OutboxState::Checking,
                _ => OutboxState::Unsure,
            },
            State::Sending(_) => OutboxState::Sending,
            State::Failed(FailureReason::SentElsewhere) => OutboxState::AlreadySent,
            State::Failed(FailureReason::DeletedElsewhere) => OutboxState::DeletedElsewhere,
            State::Failed(reason) => OutboxState::Failed {
                reason,
                files: self.file_names(|file| self.faults.contains_key(&file.id)),
            },
            State::Held { .. } | State::Queued(_) => match self.pause {
                Pause::SignIn => OutboxState::SignIn,
                _ if offline => OutboxState::Offline,
                Pause::Connection(_) => OutboxState::Offline,
                _ if item.uploads_pending() => {
                    let (sent, total) = self.uploaded();
                    OutboxState::Files { sent, total }
                }
                _ if matches!(item.state(), State::Held { .. }) => OutboxState::Held,
                Pause::Until(_, at) => OutboxState::Later { at },
                Pause::Nothing => OutboxState::Waiting,
            },
        })
    }
}

impl<M: Mailbox> Hub<M> {
    // ----- What is next -----

    pub(super) async fn advance_all(&mut self, now: Instant) {
        let ids: Vec<DraftId> = self.parcels.keys().copied().collect();
        for id in ids {
            self.advance(id, now).await;
        }
        let windows = &self.windows;
        self.parcels.retain(|id, parcel| {
            !parcel.is_done() || windows.values().any(|window| window.id == Some(*id))
        });
    }

    async fn advance(&mut self, id: DraftId, now: Instant) {
        let (offline, stopping) = (self.is_offline(), self.stop_at.is_some());
        let undo = if stopping {
            UndoWindow::Off
        } else {
            self.undo_window()
        };
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if let Pause::Connection(at) | Pause::Until(at, _) = parcel.pause
            && at <= now
        {
            parcel.lift();
        }
        let mut write = false;
        if let Some(item) = &mut parcel.item {
            if parcel.hold.is_some_and(|at| at <= now) {
                parcel.hold = None;
                write |= item.end_hold().is_ok();
            }
            // The time to undo begins when the last file is there.
            let is_waiting = matches!(item.state(), State::Held { .. } | State::Queued(_));
            let files = parcel.row.files.iter();
            if is_waiting
                && item.uploads_pending()
                && !files
                    .clone()
                    .any(|file| file.dropped || file.server_id.is_none())
            {
                if matches!(item.state(), State::Held { .. }) {
                    *item = OutboxItem::new(Timestamp::now(), undo, false);
                    parcel.hold =
                        matches!(item.state(), State::Held { .. }).then(|| now + undo.duration());
                } else {
                    item.set_uploads_pending(false);
                }
                write = true;
            }
        }
        if write {
            // Should this fail, the next start sends it: it is written down that the user wants that.
            let _ = self.write_item(id).await;
        }
        self.begin_next(id, now, offline).await;
    }

    async fn begin_next(&mut self, id: DraftId, now: Instant, offline: bool) {
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        // It counts for this round only: later the server may have something else.
        let is_checked = std::mem::take(&mut parcel.checked);
        if parcel.job.is_some() {
            return;
        }
        let state = parcel.item.map(|item| item.state());
        if state == Some(State::Sent) {
            if parcel.pause == Pause::Nothing {
                self.forget_sent(id, now).await;
            }
            return;
        }
        let account = parcel.row.account;
        if self.own(account).is_none() {
            return;
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_paused = offline || parcel.pause != Pause::Nothing;
        if parcel.row.dropped {
            if parcel.file.is_some() {
                parcel.stop_file();
            } else if !is_paused && parcel.discard_at.is_none_or(|at| at <= now) {
                self.begin(id, What::Discard);
            }
            return;
        }
        match state {
            Some(State::Unknown(_)) => {
                parcel.stop_file();
                if !parcel.looked && !is_paused {
                    self.begin(id, What::Look);
                }
                return;
            }
            Some(State::Failed(_) | State::Sending(_) | State::TakenBack | State::Sent) => {
                parcel.stop_file();
                return;
            }
            Some(State::Held { .. } | State::Queued(_)) | None => {}
        }
        if is_paused {
            return;
        }
        if parcel.needs_text() {
            if !parcel.fields.is_too_long {
                self.begin(id, What::Text);
            }
            return;
        }
        // After the text: a draft that was changed or sent elsewhere is known as such by then.
        if parcel.file.is_none() && parcel.next_file().is_some() {
            self.begin_file(id);
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_whole = parcel.file.is_none() && !parcel.waits_for_files();
        if is_whole && let Some(mut item) = parcel.item {
            let before = item;
            let Ok(attempt) = item.begin(Timestamp::now()) else {
                return;
            };
            if !is_checked {
                self.begin(id, What::Check);
                return;
            }
            parcel.item = Some(item);
            if self.write_item(id).await.is_ok() {
                self.begin(id, What::Send(attempt));
            } else if let Some(parcel) = self.parcels.get_mut(&id) {
                // Nothing goes out that is not written down.
                parcel.item = Some(before);
                parcel.put_off(now, Some(STORE_AGAIN), &pauses);
            }
        }
    }

    /// Writes down where a message of the outbox is.
    async fn write_item(&mut self, id: DraftId) -> Result<(), Problem> {
        let Some((item, queued_at)) = self
            .parcels
            .get(&id)
            .and_then(|parcel| Some((parcel.item?, parcel.queued_at)))
        else {
            return Ok(());
        };
        match self
            .store
            .write_outbox(id, write_outbox(&item, queued_at))
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(Problem::not_found()),
            Err(error) => {
                tracing::error!(%error, "the outbox could not be written");
                Err(Problem::from_store(&error))
            }
        }
    }

    fn courier(&self, id: DraftId) -> Option<Result<Courier<M>, GraphError>> {
        let account = self.parcels.get(&id)?.row.account;
        let client = match self.client(account)? {
            Ok(client) => client,
            Err(error) => return Some(Err(error)),
        };
        let sources = self
            .accounts
            .iter()
            .filter_map(|own| Some((own.id, self.client(own.id)?.ok()?)))
            .collect();
        Some(Ok(Courier {
            store: self.store.clone(),
            client,
            sources,
            draft: id,
            patience: self.config.send_patience,
        }))
    }

    fn begin(&mut self, id: DraftId, what: What) {
        let courier = match self.courier(id) {
            Some(Ok(courier)) => courier,
            Some(Err(error)) => {
                self.not_begun(id, what, &error);
                return;
            }
            None => return,
        };
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let row = parcel.row.clone();
        let leave = if parcel.item.is_none() {
            Leave::ALL
        } else {
            parcel.leave
        };
        let message = row.server.as_ref().and_then(|copy| graph_id(&copy.id));
        let work = self.tasks.spawn(async move {
            let end = match (what, message) {
                (What::Text, _) => End::Text(courier.save(leave).await),
                (What::Check, _) => End::Checked(courier.check(&row).await),
                (What::Discard, _) => End::Discarded(courier.discard(&row).await),
                (What::Send(attempt), Some(message)) => courier.send(message, attempt).await,
                (What::Look, Some(message)) => courier.look(message).await,
                // It was never saved, so it was never sent.
                (What::Send(attempt), None) => End::Sent {
                    attempt,
                    result: Err(GraphError::InvalidInput("the message is not on the server")),
                    found: None,
                },
                (What::Look, None) => End::Looked(Ok(Found::Gone)),
            };
            Report::Ended(id, end)
        });
        parcel.job = Some(Job { what, work });
    }

    /// No request could even be made.
    fn not_begun(&mut self, id: DraftId, what: What, error: &GraphError) {
        let pauses = self.config.pauses;
        tracing::error!(%error, "the mailbox cannot be reached");
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if let What::Send(attempt) = what
            && let Some(item) = &mut parcel.item
        {
            let _ = item.finish(attempt, Outcome::NotAccepted(Wait::Nothing));
        }
        parcel.trouble = Some(Problem::from_graph(error));
        parcel.put_off(Instant::now(), None, &pauses);
    }

    fn begin_file(&mut self, id: DraftId) {
        let Some(Ok(courier)) = self.courier(id) else {
            // The text's saving says so.
            return;
        };
        let told = self.progress.clone();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(file) = parcel.next_file().cloned() else {
            return;
        };
        let number = file.id;
        let upload = parcel.uploads.remove(&number).map(|(_, upload)| upload);
        let (cancel, cancelled) = oneshot::channel::<()>();
        let row = parcel.row.clone();
        let work = self.tasks.spawn(async move {
            let progress = move |sent| {
                let _ = told.send((id, number, sent));
            };
            let cancelled = async move {
                let _ = cancelled.await;
            };
            let end = courier.file(row, file, upload, progress, cancelled).await;
            Report::Ended(id, end)
        });
        parcel.file = Some(FileJob {
            file: number,
            sent: 0,
            work,
            cancel: Some(cancel),
        });
    }

    // ----- What came of it -----

    /// A task ended without a word: it panicked, or was stopped.
    pub(super) async fn lost(&mut self, task: Id) {
        let pauses = self.config.pauses;
        let now = Instant::now();
        let found = self.parcels.iter().find_map(|(id, parcel)| {
            let job = parcel.job.as_ref().filter(|job| job.work.id() == task);
            let is_file = parcel
                .file
                .as_ref()
                .is_some_and(|job| job.work.id() == task);
            (job.is_some() || is_file).then(|| (*id, job.map(|job| job.what)))
        });
        let Some((id, what)) = found else {
            return;
        };
        tracing::error!("a step on the way to the server failed");
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        match what {
            // Nobody knows how far it came.
            Some(What::Send(attempt)) => {
                parcel.job = None;
                if let Some(item) = &mut parcel.item {
                    let _ = item.finish(attempt, Outcome::NoAnswer);
                }
                let _ = self.write_item(id).await;
            }
            Some(_) => {
                parcel.job = None;
                parcel.put_off(now, None, &pauses);
            }
            None => {
                parcel.file = None;
                parcel.put_off(now, None, &pauses);
            }
        }
    }

    pub(super) async fn ended(&mut self, id: DraftId, task: Id, end: End) {
        let now = Instant::now();
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return;
        };
        match &end {
            End::Text(Ok(_)) | End::File { result: Ok(()), .. } => self.wrote(account, SAVED),
            End::Discarded(Ok(_)) => self.wrote(account, DISCARDED),
            _ => {}
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if matches!(end, End::File { .. }) {
            let Some(job) = parcel.file.take_if(|job| job.work.id() == task) else {
                return;
            };
            return self.file_ended(id, end, job.cancel.is_none(), now).await;
        }
        // One that was stopped had its say already.
        if parcel.job.take_if(|job| job.work.id() == task).is_none() {
            return;
        }
        match end {
            End::Text(result) => self.text_ended(id, result, now).await,
            End::Checked(result) => self.check_ended(id, result, now).await,
            End::Sent {
                attempt,
                result,
                found,
            } => self.send_ended(id, attempt, result, found, now).await,
            End::Looked(result) => self.look_ended(id, result, now).await,
            End::Discarded(Ok((left, touched))) => {
                self.lists_changed(touched);
                let parcel = self.parcels.remove(&id);
                if let Some((parcel, other)) = parcel.zip(left) {
                    self.emit(WritingEvent::Notice(Notice::OtherKept {
                        draft: id,
                        subject: parcel.fields.subject,
                        changed_at: other.changed_at,
                    }));
                }
            }
            End::Discarded(Err(trouble)) => self.troubled(id, &trouble, now).await,
            End::File { .. } => {}
        }
    }

    async fn text_ended(&mut self, id: DraftId, result: Result<TextEnd, Trouble>, now: Instant) {
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        match result {
            Ok(TextEnd::Saved | TextEnd::Gone | TextEnd::TooLong) => parcel.is_saved(),
            Ok(TextEnd::Parted(other)) => {
                // The user, who is not told, said that another copy is to go beside the one that is out.
                let is_out = other.id.is_none();
                let is_wanted = is_out && parcel.leave.sent;
                let is_queued = parcel.item.is_some();
                if is_out && is_queued && !is_wanted {
                    // Send was pressed while it was being found out, so without knowing it.
                    return self.failed(id, FailureReason::SentElsewhere).await;
                }
                if !self.part(id, now).await || is_wanted {
                    return;
                }
                self.parted(id, other).await;
                if is_out {
                    // The same, and the window still waits for something.
                    self.send_no_more(id).await;
                }
            }
            Ok(TextEnd::WasSent { is_ours }) => self.sent_already(id, is_ours, now).await,
            Ok(TextEnd::WasDeleted) => self.failed(id, FailureReason::DeletedElsewhere).await,
            Err(trouble) => self.troubled(id, &trouble, now).await,
        }
    }

    async fn check_ended(&mut self, id: DraftId, result: Result<CheckEnd, Trouble>, now: Instant) {
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        match result {
            Ok(CheckEnd::Same) => parcel.checked = true,
            // What there is to do first is worked out from what is stored.
            Ok(CheckEnd::Stale) => {}
            Ok(CheckEnd::Parted(other)) => {
                if self.part(id, now).await {
                    self.parted(id, other).await;
                }
            }
            Ok(CheckEnd::WasSent { is_ours }) => self.sent_already(id, is_ours, now).await,
            Ok(CheckEnd::WasDeleted) => self.failed(id, FailureReason::DeletedElsewhere).await,
            Err(trouble) => self.troubled(id, &trouble, now).await,
        }
    }

    /// Makes it a draft of its own, which the server does not have yet. When that cannot be written down, the
    /// server's copy is looked at again later.
    async fn part(&mut self, id: DraftId, now: Instant) -> bool {
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return false;
        };
        tracing::info!("a draft was changed or sent elsewhere; it becomes a new one");
        if let Err(error) = self.store.part_draft(id, account, new_key()).await {
            self.troubled(id, &Trouble::from(error), now).await;
            return false;
        }
        self.reload(id).await;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.is_saved();
        }
        true
    }

    /// It is a draft of its own now, beside what another device made of it.
    async fn parted(&mut self, id: DraftId, other: Other) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.stop_file();
        parcel.partings += 1;
        let is_restless = parcel.item.is_some() && parcel.partings > MAX_PARTINGS;
        let notice = Notice::ChangedElsewhere {
            draft: id,
            subject: parcel.fields.subject.clone(),
            still_draft: other.id.is_some(),
            changed_at: other.changed_at,
        };
        parcel.other = Some(other).filter(|other| other.id.is_some());
        self.emit(WritingEvent::Notice(notice));
        if is_restless {
            // Each time leaves a draft behind; that must not go on for ever.
            self.failed(id, FailureReason::TriedTooOften).await;
        }
    }

    /// The message is among the sent ones, without an answer to an attempt of ours that says so.
    /// `is_ours`: one of them had none, and what was sent is what is here.
    async fn sent_already(&mut self, id: DraftId, is_ours: bool, now: Instant) {
        let Some(item) = self
            .parcels
            .get_mut(&id)
            .and_then(|parcel| parcel.item.as_mut())
        else {
            return;
        };
        let last = my_mail_compose::AttemptId::from_raw(item.record().attempts);
        if is_ours && item.finish(last, Outcome::Accepted).is_ok() {
            // An attempt of ours arrived after all.
            self.sent(id, now).await;
        } else {
            // Somebody sent it from another device, or with another text: what is here stays.
            self.failed(id, FailureReason::SentElsewhere).await;
        }
    }

    /// What another device made of this draft, while the user has not chosen between the two.
    pub(super) fn other_version(&self, id: DraftId) -> Option<(AccountId, ServerId)> {
        let other = self.parcels.get(&id)?.other.as_ref()?;
        Some((other.account, other.id.clone()?))
    }

    /// "Keep this one": the other version is deleted, as a draft is in Outlook.
    pub(super) fn drop_other_version(&mut self, id: DraftId) {
        let other = self
            .parcels
            .get(&id)
            .and_then(|parcel| parcel.other.clone());
        let Some((other, server_id)) = other.and_then(|other| Some((other.clone(), other.id?)))
        else {
            return;
        };
        let account = other.account;
        let refuse = |hub: &Self, problem| {
            hub.emit(WritingEvent::Notice(Notice::OtherNotDeleted {
                draft: id,
                problem,
            }));
        };
        let client = match self.client(account) {
            Some(Ok(client)) => client,
            Some(Err(error)) => return refuse(self, Problem::from_graph(&error)),
            None => return refuse(self, Problem::no_account()),
        };
        let Some(message) = graph_id(&server_id) else {
            return refuse(self, Problem::not_found());
        };
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.other = None;
        }
        self.tasks.spawn(async move {
            let thrown = throw_away(&client, &message, other.changed_at).await;
            Report::OtherDropped(id, other, thrown)
        });
    }

    /// The other version is deleted, or it could not be, or it is another one by now: then the user is asked
    /// again.
    pub(super) fn other_dropped(
        &mut self,
        id: DraftId,
        other: Other,
        result: Result<Thrown, GraphError>,
    ) {
        match result {
            Ok(Thrown::Done) => self.wrote(other.account, DISCARDED),
            Ok(Thrown::Changed(changed_at)) => {
                let Some(parcel) = self.parcels.get_mut(&id) else {
                    return;
                };
                let notice = Notice::ChangedElsewhere {
                    draft: id,
                    subject: parcel.fields.subject.clone(),
                    still_draft: true,
                    changed_at,
                };
                parcel.other = Some(Other {
                    changed_at,
                    ..other
                });
                self.emit(WritingEvent::Notice(notice));
            }
            Err(error) => {
                tracing::info!(kind = ?error.kind(), "the other version of a draft could not be deleted");
                self.emit(WritingEvent::Notice(Notice::OtherNotDeleted {
                    draft: id,
                    problem: Problem::from_graph(&error),
                }));
            }
        }
    }

    async fn file_ended(&mut self, id: DraftId, end: End, was_stopped: bool, now: Instant) {
        let End::File {
            file,
            upload,
            result,
        } = end
        else {
            return;
        };
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if let Some((upload, copy)) = upload.zip(parcel.row.server.as_ref())
            && !was_stopped
        {
            parcel.uploads.insert(file, (copy.id.clone(), upload));
        }
        let trouble = match result {
            Ok(()) => {
                parcel.tries = 0;
                return;
            }
            Err(_) if was_stopped => return,
            Err(trouble) => trouble,
        };
        tracing::warn!(error = %trouble, "a file of a draft is not uploaded");
        let is_tried = parcel.tries >= self.config.pauses.len();
        let fault = match (&trouble, trouble.remedy()) {
            (Trouble::File(fault), _) => *fault,
            (_, Remedy::None(FailureReason::TooLarge)) => FileFault::TooLarge,
            (_, Remedy::None(_)) => FileFault::Refused,
            (_, Remedy::Soon(_)) if is_tried => FileFault::Refused,
            _ => return self.troubled(id, &trouble, now).await,
        };
        if parcel
            .row
            .files
            .iter()
            .any(|one| one.id == file && one.dropped)
        {
            // Taking it out was refused; without that the draft must not go.
            return self.troubled(id, &trouble, now).await;
        }
        parcel.uploads.remove(&file);
        parcel.faults.insert(file, fault);
        if parcel.item.is_some() {
            let reason = match fault {
                FileFault::TooLarge => FailureReason::TooLarge,
                _ => FailureReason::AttachmentFailed,
            };
            self.failed(id, reason).await;
        }
    }

    async fn send_ended(
        &mut self,
        id: DraftId,
        attempt: my_mail_compose::AttemptId,
        result: Result<(), GraphError>,
        found: Option<Found>,
        now: Instant,
    ) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(item) = &mut parcel.item else {
            return;
        };
        let outcome = match found {
            // An earlier attempt arrived after all.
            Some(Found::Sent { is_ours: true }) => Outcome::Accepted,
            Some(Found::Sent { is_ours: false }) => Outcome::Refused(FailureReason::SentElsewhere),
            Some(Found::Gone) => Outcome::Refused(FailureReason::DeletedElsewhere),
            Some(Found::StillDraft) | None => outcome(&result, Timestamp::now()),
        };
        if let Err(error) = &result {
            tracing::warn!(kind = ?error.kind(), %error, "a message was not sent, or nobody knows");
        }
        if let Err(error) = item.finish(attempt, outcome) {
            tracing::error!(%error, "the answer to a sending fits no attempt");
        }
        parcel.looked = false;
        match item.state() {
            State::Sent => self.sent(id, now).await,
            State::Failed(reason) => {
                let _ = self.write_item(id).await;
                self.tell_failure(id, reason);
            }
            _ => {
                let _ = self.write_item(id).await;
                if let Err(error) = result
                    && !matches!(outcome, Outcome::NoAnswer)
                {
                    self.troubled(id, &Trouble::Graph(error), now).await;
                }
            }
        }
    }

    async fn look_ended(&mut self, id: DraftId, result: Result<Found, Trouble>, now: Instant) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(item) = &mut parcel.item else {
            return;
        };
        match result {
            Ok(Found::Sent { is_ours: true }) => {
                if item.verified(Evidence::Sent).is_ok() {
                    self.sent(id, now).await;
                }
            }
            // The attempt came too late: what is here is not what went out.
            Ok(Found::Sent { is_ours: false }) => {
                let reason = FailureReason::SentElsewhere;
                if let State::Unknown(attempt) = item.state()
                    && item.finish(attempt, Outcome::Refused(reason)).is_ok()
                {
                    let _ = self.write_item(id).await;
                    self.tell_failure(id, reason);
                }
            }
            // Still a draft, or gone: neither proves that the request is not under way any more.
            Ok(Found::StillDraft | Found::Gone) => self.unsure(id).await,
            Err(trouble) => {
                if matches!(trouble.remedy(), Remedy::None(_)) {
                    self.unsure(id).await;
                } else {
                    self.troubled(id, &trouble, now).await;
                }
            }
        }
    }

    async fn unsure(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.looked = true;
        let subject = parcel.fields.subject.clone();
        // After a crash the store still says "being sent". Should this fail, that is read the same way.
        let _ = self.write_item(id).await;
        self.emit(WritingEvent::Notice(Notice::Unsure { draft: id, subject }));
    }

    /// Something was not done: waits for what helps.
    async fn troubled(&mut self, id: DraftId, trouble: &Trouble, now: Instant) {
        let pauses = self.config.pauses;
        let remedy = trouble.remedy();
        tracing::warn!(error = %trouble, ?remedy, "a draft's way to the server is held up");
        let retry = now + self.config.retry_after;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.trouble = Some(trouble.problem());
        match remedy {
            Remedy::Connection => parcel.pause = Pause::Connection(retry),
            Remedy::SignIn => {
                parcel.pause = Pause::SignIn;
                let account = parcel.row.account;
                let claims = match trouble {
                    Trouble::Graph(error) => error.underlying().claims().map(str::to_owned),
                    _ => None,
                };
                if let Some(own) = self.own(account) {
                    own.mailbox.refused(claims);
                }
            }
            Remedy::Later(after) => parcel.put_off(now, after, &pauses),
            Remedy::Soon(_) if parcel.tries < pauses.len() => parcel.put_off(now, None, &pauses),
            Remedy::Soon(reason) | Remedy::None(reason) => {
                parcel.put_off(now, Some(AFTER_REFUSAL), &pauses);
                if parcel.item.is_some() && !parcel.row.dropped {
                    self.failed(id, reason).await;
                }
            }
        }
    }

    /// A message cannot be sent without the user.
    pub(super) async fn failed(&mut self, id: DraftId, reason: FailureReason) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(item) = &mut parcel.item else {
            return;
        };
        if item.fail(reason).is_err() {
            return;
        }
        parcel.hold = None;
        parcel.pause = Pause::Nothing;
        let _ = self.write_item(id).await;
        self.tell_failure(id, reason);
    }

    fn tell_failure(&self, id: DraftId, reason: FailureReason) {
        if let Some(parcel) = self.parcels.get(&id) {
            let subject = parcel.fields.subject.clone();
            self.emit(WritingEvent::Notice(match reason {
                FailureReason::SentElsewhere => Notice::AlreadySent { draft: id, subject },
                FailureReason::DeletedElsewhere => Notice::DeletedElsewhere { draft: id, subject },
                reason => Notice::Failed {
                    draft: id,
                    subject,
                    account: parcel.row.account,
                    reason,
                },
            }));
        }
    }

    /// The message is out.
    async fn sent(&mut self, id: DraftId, now: Instant) {
        if let Some(parcel) = self.parcels.get(&id) {
            self.wrote(parcel.row.account, SENT);
        }
        self.emit(WritingEvent::Notice(Notice::Sent { draft: id }));
        self.forget_sent(id, now).await;
    }

    async fn forget_sent(&mut self, id: DraftId, now: Instant) {
        let pauses = self.config.pauses;
        match self.store.delete_draft(id).await {
            Ok(()) => {
                self.parcels.remove(&id);
            }
            Err(error) => {
                // What is stored says "it may have been sent", which sends nothing.
                tracing::error!(%error, "a sent message could not be taken out of the outbox");
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.put_off(now, None, &pauses);
                }
            }
        }
    }

    // ----- Drafts -----

    /// Reads what is stored of a draft again.
    pub(super) async fn reload(&mut self, id: DraftId) {
        match self.store.draft(id).await {
            Ok(Some(row)) => {
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.renew(row);
                }
            }
            Ok(None) => {
                if let Some(mut parcel) = self.parcels.remove(&id) {
                    parcel.halt();
                    self.orphaned(&parcel.row);
                }
            }
            Err(error) => tracing::error!(%error, "a draft of this computer cannot be read"),
        }
    }

    /// Has a stored draft among those something is done for.
    pub(super) async fn take_on(&mut self, id: DraftId) {
        if self.parcels.contains_key(&id) {
            return self.reload(id).await;
        }
        match self.store.draft(id).await {
            Ok(Some(row)) => {
                self.parcels.insert(id, Parcel::new(row));
            }
            Ok(None) => {}
            Err(error) => tracing::error!(%error, "a draft of this computer cannot be read"),
        }
    }

    /// Ends what is done for a draft that goes to another account.
    pub(super) fn halt(&mut self, id: DraftId) {
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.halt();
            parcel.go_on();
            parcel.lift();
        }
    }

    pub(super) fn halt_account(&mut self, account: AccountId) {
        for parcel in self.parcels.values_mut() {
            if parcel.row.account == account {
                parcel.halt();
            }
        }
    }

    /// The account has another sign-in.
    pub(super) fn signed_in(&mut self, account: AccountId) {
        for parcel in self.parcels.values_mut() {
            if parcel.row.account == account && parcel.pause == Pause::SignIn {
                parcel.lift();
                parcel.trouble = None;
            }
        }
    }

    /// The connection is back.
    pub(super) fn connected(&mut self) {
        for parcel in self.parcels.values_mut() {
            if parcel.waits_for_connection() {
                parcel.lift();
                parcel.trouble = None;
            }
        }
    }

    pub(super) fn stop_file(&mut self, id: DraftId, file: i64) {
        if let Some(parcel) = self.parcels.get_mut(&id)
            && parcel.file.as_ref().is_some_and(|job| job.file == file)
        {
            parcel.stop_file();
        }
    }

    /// Hides a draft and deletes it at `at`.
    pub(super) async fn throw_away(&mut self, id: DraftId, at: Instant) -> Result<(), Problem> {
        let touched = self
            .store
            .drop_draft(id, true)
            .await
            .map_err(|error| Problem::from_store(&error))?;
        self.lists_changed(touched);
        self.take_on(id).await;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.discard_at = Some(at);
            parcel.go_on();
        }
        Ok(())
    }

    pub(super) async fn undo_discard(&mut self, id: DraftId, compose: Option<ComposeId>) {
        let refuse = |hub: &Self, problem| {
            if let Some(compose) = compose {
                hub.emit(WritingEvent::NotOpened { compose, problem });
            }
        };
        let is_there = self.parcels.get(&id).is_some_and(|parcel| {
            let job = parcel.job.as_ref();
            parcel.row.dropped && job.is_none_or(|job| job.what != What::Discard)
        });
        if !is_there {
            return refuse(self, Problem::not_found());
        }
        match self.store.drop_draft(id, false).await {
            Ok(touched) => self.lists_changed(touched),
            Err(error) => return refuse(self, Problem::from_store(&error)),
        }
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return refuse(self, Problem::not_found());
        };
        parcel.discard_at = None;
        if parcel.item.is_none()
            && let Some(compose) = compose
        {
            self.open_draft(compose, id);
        }
    }

    // ----- The outbox -----

    /// The user pressed Send, and the draft is stored.
    pub(super) async fn put_in_outbox(&mut self, id: DraftId) -> Result<(), Problem> {
        let undo = self.undo_window();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return Err(Problem::not_found());
        };
        let waits = parcel.waits_for_files();
        let now = Timestamp::now();
        let item = OutboxItem::new(now, undo, waits);
        parcel.item = Some(item);
        parcel.queued_at = now;
        parcel.quiet = false;
        parcel.looked = false;
        parcel.leave.sent = false;
        parcel.partings = 0;
        parcel.told = None;
        if let Err(problem) = self.write_item(id).await {
            if let Some(parcel) = self.parcels.get_mut(&id) {
                parcel.item = None;
            }
            return Err(problem);
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.go_on();
            parcel.hold = (!waits && matches!(item.state(), State::Held { .. }))
                .then(|| Instant::now() + undo.duration());
        }
        Ok(())
    }

    /// The files `rows` of a message in the outbox were still being copied when my-mail ended.
    pub(super) async fn cut_off(&mut self, id: DraftId, rows: Vec<i64>) {
        if let Some(parcel) = self.parcels.get_mut(&id) {
            let missing = rows.into_iter().map(|row| (row, FileFault::CutOff));
            parcel.faults.extend(missing);
        }
        self.failed(id, FailureReason::AttachmentFailed).await;
    }

    pub(super) async fn take_back(&mut self, id: DraftId, compose: ComposeId) {
        let not_opened = |problem| WritingEvent::NotOpened { compose, problem };
        let Some(parcel) = self.parcels.get(&id).filter(|parcel| !parcel.row.dropped) else {
            return self.emit(not_opened(Problem::not_found()));
        };
        let Some(mut item) = parcel.item else {
            return self.open_draft(compose, id);
        };
        if self.own(parcel.row.account).is_none() {
            // It could not be opened, and would be a draft without the user having seen it.
            return self.emit(not_opened(Problem::no_account()));
        }
        let state = item.state();
        if item.take_back().is_err() {
            self.emit(WritingEvent::Notice(Notice::TooLate { draft: id }));
            return self.emit(not_opened(Problem::not_found()));
        }
        if let Err(error) = self.store.leave_outbox(id).await {
            tracing::error!(%error, "a message could not be taken out of the outbox");
            return self.emit(not_opened(Problem::from_store(&error)));
        }
        if matches!(
            state,
            State::Failed(FailureReason::SentElsewhere | FailureReason::DeletedElsewhere)
        ) {
            // The user has seen what became of the other: this is a new draft from here on.
            let account = parcel.row.account;
            if let Err(error) = self.store.part_draft(id, account, new_key()).await {
                // It is parted when it is saved, too.
                tracing::error!(%error, "a draft could not be parted from the one it was");
            }
            self.reload(id).await;
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.item = None;
            parcel.hold = None;
            parcel.told = None;
        }
        self.open_draft(compose, id);
    }

    pub(super) fn look_again(&mut self, id: DraftId) {
        if let Some(parcel) = self.parcels.get_mut(&id)
            && matches!(
                parcel.item.map(|item| item.state()),
                Some(State::Unknown(_))
            )
        {
            parcel.looked = false;
            parcel.go_on();
        }
    }

    pub(super) async fn send_again(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        // The text or a file may still be on its way from before the failure; that goes on beside it.
        let Some(mut item) = parcel.item else {
            return;
        };
        let leave = match item.state() {
            // The user was told that it may arrive twice.
            State::Unknown(_) => Leave::ALL,
            State::Failed(FailureReason::DeletedElsewhere) => Leave {
                sent: false,
                deleted: true,
            },
            _ => Leave::default(),
        };
        if item.send_again().is_err() || !parcel.end_look() {
            return;
        }
        parcel.faults.clear();
        item.set_uploads_pending(parcel.waits_for_files());
        // What the server has is compared once more before anything is sent.
        if let Err(error) = self.store.renew_draft(id).await {
            tracing::error!(%error, "a message could not be made ready to be sent again");
            return;
        }
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let before = parcel.item.replace(item);
        if self.write_item(id).await.is_err() {
            if let Some(parcel) = self.parcels.get_mut(&id) {
                parcel.item = before;
            }
            return;
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.leave = leave;
            parcel.partings = 0;
            parcel.quiet = false;
            parcel.go_on();
        }
    }

    pub(super) async fn was_sent(&mut self, id: DraftId) {
        let elsewhere = State::Failed(FailureReason::SentElsewhere);
        let parcel = self.parcels.get(&id);
        if parcel.is_some_and(|parcel| parcel.item.is_some_and(|item| item.state() == elsewhere)) {
            // A draft of its own that was made of it meanwhile goes too; the sent one stays.
            if let Err(problem) = self.throw_away(id, Instant::now()).await {
                tracing::error!(reason = ?problem.reason, "a message of the outbox stays there");
            }
            return;
        }
        let dismissed = self.parcels.get_mut(&id).is_some_and(|parcel| {
            parcel.end_look()
                && parcel
                    .item
                    .as_mut()
                    .is_some_and(|item| item.dismiss().is_ok())
        });
        if dismissed {
            self.forget_sent(id, Instant::now()).await;
        }
    }

    pub(super) async fn send_without_files(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        if !matches!(parcel.item.map(|item| item.state()), Some(State::Failed(_))) {
            return;
        }
        let files: Vec<i64> = parcel.faults.keys().copied().collect();
        for file in files {
            if let Err(error) = self.store.drop_draft_file(file).await {
                tracing::error!(%error, "a file could not be taken out of a message");
                return;
            }
        }
        self.reload(id).await;
        self.send_again(id).await;
    }

    pub(super) async fn delete_unsent(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        let state = parcel.item.map(|item| item.state());
        let is_sending = matches!(
            parcel.job,
            Some(Job {
                what: What::Send(_),
                ..
            })
        );
        if is_sending || matches!(state, None | Some(State::Sending(_) | State::Sent)) {
            self.emit(WritingEvent::Notice(Notice::TooLate { draft: id }));
            return;
        }
        let until = Instant::now() + self.config.undo_discard;
        if let Err(problem) = self.throw_away(id, until).await {
            tracing::error!(reason = ?problem.reason, "a message of the outbox stays there");
        }
    }

    /// What waits to go out, those that need the user first, then the oldest.
    pub(super) fn outbox(&self) -> Vec<OutboxMessage> {
        let offline = self.is_offline();
        let mut messages: Vec<_> = self
            .parcels
            .values()
            .filter(|parcel| self.own(parcel.row.account).is_some())
            .filter_map(|parcel| {
                Some(OutboxMessage {
                    draft: parcel.row.id,
                    account: parcel.row.account,
                    people: parcel.fields.people(),
                    subject: parcel.fields.subject.clone(),
                    queued_at: parcel.queued_at,
                    state: parcel.outbox_state(offline)?,
                })
            })
            .collect();
        messages.sort_by_key(|message| (!message.needs_you(), message.queued_at, message.draft));
        messages
    }

    /// Says how long a message can be taken back, and what it waits for.
    pub(super) fn tell_notices(&mut self, now: Instant) {
        let offline = self.is_offline();
        let mut notices = Vec::new();
        for (id, parcel) in &mut self.parcels {
            let mut notice = parcel.notice(offline, now);
            if notice.is_none()
                && let Some(Notice::Sending { subject, left, .. }) = &parcel.told
                && *left > 0
                && !parcel.row.dropped
                && parcel.item.is_some()
            {
                notice = Some(Notice::Sending {
                    draft: *id,
                    subject: subject.clone(),
                    left: 0,
                });
            }
            if notice.is_some() && notice != parcel.told {
                notices.extend(notice.clone());
                parcel.told = notice;
            }
        }
        for notice in notices {
            self.emit(WritingEvent::Notice(notice));
        }
    }
}
