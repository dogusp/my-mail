//! The hub's other half: what is stored on its way to the server.
//!
//! Each stored draft with something to do has a [`Parcel`]. What is done for it next follows from what
//! is stored and from nothing else, so it does not matter where my-mail ended before
//! ([`Hub::advance_all`]):
//!
//! 1. one that was thrown away is deleted on the server once "Undo" is over;
//! 2. one that may have been sent is looked for; then the user is asked ([`looking`]: at a mail server for some minutes);
//! 3. its text is saved when the server has an older one, which also finds out whether that still is the draft
//!    it was (where the server gets each version whole: [`saving`]);
//! 4. then its files are uploaded or taken out, one at a time, and beside a text that is written meanwhile. One that names people in Bcc
//!    ([`DraftFile::asks`]) stays here until the user has said what becomes of them: the server knows nothing of that question, so whoever
//!    opened the draft from there would send the file unasked;
//! 5. when the server has all of it, that is compared with what is here ([`server_draft::Courier::check`]);
//! 6. only when both are the same, and right after that, it is sent.
//!
//! **An attempt is written down before it is made**, and not made when that fails. One that got no
//! answer is only ever looked at. Whether the server says that it is still a draft or that it is gone
//! makes no difference: only "it was sent" is believed, everything else the user decides. The same goes
//! for a message that was sent or deleted on another device while it waited.

mod copying;
mod giving_back;
mod handing;
mod looking;
mod saving;

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::{Evidence, FailureReason, OutboxItem, Outcome, State, UndoWindow, Wait};
use my_mail_graph::{AttachmentUpload, GraphError};
use my_mail_model::{AccountId, DraftId, SafeFileName, ServerId, Timestamp};
use my_mail_provider::gmail_post::{GmailPost, GmailTakenBack};
use my_mail_provider::{Client, ProviderError};
use my_mail_store::{
    Agreed, DraftFile, DraftRow, OutboxRow, OwnKeyId, ParcelEnd, ParcelState, Protection,
    StoreError, Touched, Withheld,
};
use tokio::sync::oneshot;
use tokio::task::{AbortHandle, Id, JoinSet};
use tokio::time::Instant;

use self::copying::Copying;
pub(super) use self::copying::Filed;
pub(super) use self::giving_back::{GivenBack, GivingBack};
use self::handing::Handing;
use self::looking::Search;
pub(super) use self::looking::Sought;
use self::saving::Saving;
use super::closed_for;
use super::copies::damaged;
use super::courier::{Courier, Errand, Way};
use super::fetching::Sources;
use super::hub::{DISCARDED, Hub, Mail, Report, SAVED, SENT};
use super::meeting::Order;
use super::protecting::{Sealing, Takes, closer_of};
use super::record::{Fields, graph_id, read_outbox, reason_of, reason_word, write_outbox};
use super::seal::{NotSealed, Then, seal_and_keep};
use super::server_draft::{
    self, CheckEnd, Cleared, Discarded, End, Found, Leave, Left, Other, Remedy, TextEnd, Thrown,
    Trouble, later, new_key, outcome, throw_away,
};
use super::versions;
use super::view::{
    AboutMeeting, Closed, ComposeId, FileFault, FileProgress, Notice, OutboxMessage, OutboxState,
    OutboxTask, WritingEvent,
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

/// Where the user was told that a version of a draft was gone from its server, since my-mail began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToldGone {
    Nowhere,
    /// While the mail was not open.
    InPassing,
    /// While it was.
    InWindow,
}

/// How often a mail is sealed again when the program that encrypts does not run, before the user is told.
const HELPER_TRIES: usize = 2;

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
    /// The message is made, whole, for the outgoing server.
    Seal,
    /// Something for the copy in Sent of one that was sent.
    Copy,
}

/// Something that runs for a draft.
struct Work {
    task: AbortHandle,
    /// Closed when the task is over, however it ended.
    over: oneshot::Receiver<()>,
}

impl Work {
    /// Runs `work`, which can be waited for when it is stopped.
    fn begin<R: Send + 'static>(
        tasks: &mut JoinSet<R>,
        work: impl Future<Output = R> + Send + 'static,
    ) -> Self {
        let (running, over) = oneshot::channel::<()>();
        let task = tasks.spawn(async move {
            // It goes after everything `work` holds.
            let _running = running;
            work.await
        });
        Self { task, over }
    }

    fn id(&self) -> Id {
        self.task.id()
    }

    /// Asks it to end, which it does at its next pause: until then it may still write something down.
    fn abort(&self) {
        self.task.abort();
    }

    /// Ends it, and returns when nothing more comes of it. What it handed to the store was handed over by then, so
    /// whatever is asked of the store from here on comes after that.
    async fn stop(self) {
        self.task.abort();
        // Nobody sends anything: the other end goes with the task.
        let _ = self.over.await;
    }
}

struct Job<M> {
    what: What,
    work: Work,
    /// Of a [`What::Send`] by which bytes of ours leave.
    handing: Option<Handing<M>>,
}

impl<M> Job<M> {
    const fn new(what: What, work: Work) -> Self {
        Self {
            what,
            work,
            handing: None,
        }
    }
}

struct FileJob {
    file: i64,
    sent: u64,
    work: Work,
    /// Dropping it stops the upload.
    cancel: Option<oneshot::Sender<()>>,
}

/// A stored draft and what is done for it.
pub(super) struct Parcel<M> {
    pub(super) row: DraftRow,
    /// How it leaves the account it is written from.
    way: Way,
    fields: Fields,
    pub(super) item: Option<OutboxItem>,
    /// What the user agreed to send, while there is an `item`: written down with it, always.
    agreed: Option<Agreed>,
    queued_at: Timestamp,
    /// When "Undo" ends.
    hold: Option<Instant>,
    /// Whether it was put in the outbox before this start: nothing is said of the time to undo.
    quiet: bool,
    job: Option<Job<M>>,
    file: Option<FileJob>,
    /// Uploads that stopped half way, with the server's draft they belong to.
    uploads: HashMap<i64, (ServerId, Box<AttachmentUpload>)>,
    pub(super) faults: HashMap<i64, FileFault>,
    /// Files whose place is there while they are still being copied into the open mail.
    pub(super) copying: HashSet<i64>,
    trouble: Option<Problem>,
    pause: Pause,
    tries: usize,
    /// When it is sealed again after the disk refused that, and how often it did.
    seal_again: Option<(Instant, Timestamp)>,
    seal_tries: usize,
    /// This key of ours can't be opened now. It goes on by itself, and the user sees what it waits for.
    pub(super) locked: Option<(FailureReason, OwnKeyId)>,
    /// It was looked whether it was sent, and the user is asked.
    looked: bool,
    /// How far the looking is, for one that left through an outgoing server.
    search: Option<Search>,
    /// When it was looked for right before it is to go once more. That holds for one attempt.
    looked_at: Option<Instant>,
    /// How far its copy in Sent is, once it was sent through an outgoing server.
    filing: Option<Copying>,
    /// What the user wants left behind: a copy that may be out, or one that was deleted (whoever opens
    /// it in Deleted Items and presses Send wants it sent).
    leave: Leave,
    /// The server's copy was compared a moment ago and is what is here.
    cleared: Option<Box<Cleared<M>>>,
    /// How often it became a draft of its own since the user pressed Send.
    partings: usize,
    /// The version of another device, until the user chose one.
    other: Option<Other>,
    /// When it is deleted on the server.
    discard_at: Option<Instant>,
    /// It was thrown away, and there is something to say of it that nobody would see any more: my-mail is ending.
    waits_for_start: bool,
    /// What the user heard already of one that was thrown away, while the store refuses to delete it.
    told_left: Option<Left>,
    /// Where it was said that a version of it was gone.
    told_gone: ToldGone,
    /// Since when the server's copy of one that was thrown away is looked for, which may not be made yet.
    missing_since: Option<Instant>,
    /// When it is written down once more what became of it in the outbox, which the store refused. Without an `item`
    /// that is that it was taken out again. Nothing is sent meanwhile that was sealed here.
    unwritten: Option<Instant>,
    /// How far its versions at the server are, when its mail leaves from here.
    saving: Saving,
    /// What became of its parcels, which goes with the next writing of the outbox.
    ends: Vec<(i64, ParcelEnd)>,
    told: Option<Notice>,
    /// The window it was written in last.
    pub(super) written_in: Option<ComposeId>,
    /// What is said of it, when it is a mail about a meeting.
    pub(super) about: Option<AboutMeeting>,
}

/// The note for a message whose files could not be left out ([`Hub::withhold`]): after a restart it is still known
/// that none of them is to go. Next to the words for a [`FailureReason`].
const WITHOUT_FILES: &str = "without_files";

/// The same for one of its files, whose number follows.
const WITHOUT_ONE: &str = "f";

fn is_of_files(note: &str) -> bool {
    let file = note.strip_prefix(WITHOUT_ONE);
    note == WITHOUT_FILES || file.is_some_and(|file| file.parse::<i64>().is_ok())
}

/// Whether there is no content of a file any more: my-mail ended while it was being copied.
const fn is_nowhere(file: &DraftFile) -> bool {
    file.server_id.is_none() && file.stored.is_none() && file.origin.is_none()
}

impl<M> Parcel<M> {
    /// One that is stored, and waits in the outbox when that is stored too.
    pub(super) fn new(row: DraftRow, way: Way) -> Self {
        let mut parcel = Self {
            fields: Fields::read(&row.fields),
            item: None,
            agreed: None,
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
            seal_again: None,
            seal_tries: 0,
            looked: false,
            search: None,
            looked_at: None,
            filing: None,
            leave: Leave::default(),
            cleared: None,
            partings: 0,
            other: None,
            discard_at: row.dropped.then(Instant::now),
            waits_for_start: false,
            told_left: None,
            told_gone: ToldGone::Nowhere,
            missing_since: None,
            unwritten: None,
            saving: Saving::default(),
            ends: Vec::new(),
            told: None,
            written_in: None,
            about: row
                .meeting
                .as_deref()
                .and_then(Order::read)
                .map(|order| order.about()),
            way: way.of(&row),
            locked: None,
            row,
        };
        if let Some(outbox) = parcel.row.outbox.clone() {
            let item = read_outbox(&outbox, &parcel.row.parcels);
            // The wait was for sending it; throwing it away does not wait for that.
            if let State::Queued(Wait::Until(at)) = item.state()
                && !parcel.row.dropped
            {
                let now = Timestamp::now();
                let wait = at.unix_millis().saturating_sub(now.unix_millis());
                let wait = Duration::from_millis(u64::try_from(wait).unwrap_or_default())
                    .min(LONGEST_REST);
                parcel.pause = Pause::Until(Instant::now() + wait, later(now, Some(wait)));
            }
            parcel.queued_at = outbox.queued_at;
            parcel.agreed = Some(outbox.agreed);
            if matches!(item.state(), State::Failed(FailureReason::AttachmentFailed)) {
                // Which file it was is not written down; one that is nowhere is one of those.
                let files = parcel.row.files.iter();
                let nowhere = files.filter(|file| !file.dropped && is_nowhere(file));
                parcel.faults = nowhere.map(|file| (file.id, FileFault::CutOff)).collect();
            }
            // The user was told of it already.
            parcel.looked = matches!(item.state(), State::Failed(_));
            parcel.item = Some(item);
            parcel.quiet = true;
        }
        parcel
    }

    /// What is stored of it now.
    pub(super) fn renew(&mut self, row: DraftRow, way: Way) {
        self.fields = Fields::read(&row.fields);
        let on_server = row.server.as_ref().map(|copy| &copy.id);
        self.uploads
            .retain(|_, (draft, _)| Some(&*draft) == on_server);
        self.faults
            .retain(|file, _| row.files.iter().any(|one| one.id == *file && !one.dropped));
        self.copying
            .retain(|file| row.files.iter().any(|one| one.id == *file));
        self.way = way.of(&row);
        self.row = row;
    }

    /// Its account may be somewhere else now.
    pub(super) fn goes(&mut self, way: Way) {
        self.way = way.of(&self.row);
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
        self.unwritten = self.unwritten.map(|_| now);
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
        self.seal_again = None;
        self.seal_tries = 0;
        self.locked = None;
        self.saving.go_on();
    }

    /// There is something new to save: what the server refused before may do now.
    pub(super) fn changed(&mut self) {
        if self.trouble.take().is_some() && matches!(self.pause, Pause::Until(..)) {
            self.lift();
        }
    }

    /// Whether this is what was left behind of the draft `id` and it is not known yet what became of it on the
    /// server, which `is_there` says can be asked. It is waited for that as long as asking again soon may help:
    /// not until somebody signs in to an account that they may have left for good.
    fn holds_up(&self, id: DraftId, is_there: bool, pauses: usize) -> bool {
        self.row.left_for == Some(id)
            && self.row.dropped
            && is_there
            && self.missing_since.is_none()
            && self.pause != Pause::SignIn
            && self.tries < pauses
    }

    /// What the server said to something else puts no discard off: a text it refused is not wanted any more, and
    /// a pause it asked for is kept by the mailbox's client.
    pub(super) fn is_thrown_away(&mut self) {
        if self.row.dropped && matches!(self.pause, Pause::Until(..)) {
            self.lift();
            self.tries = 0;
        }
    }

    /// Whether it is the bytes it was sealed as that go, and they are what is agreed to. One that was refused goes once more only when it was
    /// made ready for that ([`Store::send_parcels_again`]); otherwise it is damaged, and is sealed anew. At the server's own draft there
    /// is nothing to seal.
    fn is_made(&self) -> bool {
        let parcels = &self.row.parcels;
        self.way == Way::ServerDraft
            || !parcels.is_empty()
                && parcels.iter().all(|one| {
                    // Once a part of it is out, the others go as they were sealed or not at all.
                    let is_done_with = one.state == ParcelState::Refused
                        && one.is_certainly_here()
                        && !self.is_partly_sent();
                    !is_done_with && Some(&one.made_of) == self.agreed.as_ref()
                })
    }

    /// Something else is agreed to, or nothing: what is being sealed is not wanted any more.
    fn end_seal(&mut self) {
        if let Some(job) = self.job.take_if(|job| job.what == What::Seal) {
            job.work.abort();
        }
        self.seal_again = None;
        self.seal_tries = 0;
        self.locked = None;
    }

    /// It is a draft again, and not on its way.
    fn is_out(&mut self) {
        self.end_seal();
        (self.item, self.agreed) = (None, None);
        (self.hold, self.told, self.unwritten) = (None, None, None);
        self.search = None;
        // The store has them no more, nor their files.
        self.row.parcels.clear();
        self.ends.clear();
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

    /// Whether nothing is being done for it, here or at a server.
    pub(super) const fn is_idle(&self) -> bool {
        self.job.is_none() && self.file.is_none()
    }

    /// Whether the user can still have it: what was thrown away comes back with Undo until its time is over.
    pub(super) fn can_be_had(&self, now: Instant) -> bool {
        !self.row.dropped || self.discard_at.is_some_and(|at| at > now)
    }

    /// Whether it is out. What is here of it goes in a moment.
    pub(super) fn is_sent(&self) -> bool {
        self.item.map(|item| item.state()) == Some(State::Sent)
    }

    /// Whether it stays on this computer, as its server has no place for it or takes none like it.
    pub(super) fn is_only_here(&self) -> bool {
        self.saving.is_only_here(self.row.revision)
    }

    pub(super) fn is_saving(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.what == What::Text)
    }

    pub(super) fn needs_text(&self) -> bool {
        match self.way {
            Way::ServerDraft => {
                self.row.server.is_none() || self.row.saved_revision < self.row.revision
            }
            Way::Parcel => !versions::is_saved(&self.row),
        }
    }

    /// Whether the content of a file is in the draft at the server and needed nowhere else: the draft is only open, or as it is there.
    fn stays_there(&self, file: &DraftFile) -> bool {
        self.way == Way::Parcel
            && self.item.is_none()
            && versions::is_only_there(&self.row, file)
            && !self.needs_text()
    }

    /// Whether a file stays here until the user has answered: no server has it, though its content is here.
    fn waits_for_answer(&self, file: &DraftFile) -> bool {
        let is_at_server = self.way == Way::ServerDraft && self.way.is_there(file);
        file.asks() && file.stored.is_some() && !is_at_server
    }

    /// The first file something has to be done for.
    fn next_file(&self) -> Option<&DraftFile> {
        self.row.files.iter().find(|file| {
            let is_held = self.faults.contains_key(&file.id)
                || self.copying.contains(&file.id)
                || self.waits_for_answer(file);
            file.dropped || (!self.way.is_there(file) && !is_held && !self.stays_there(file))
        })
    }

    fn waits_for_files(&self) -> bool {
        let mut files = self.row.files.iter();
        files.any(|file| file.dropped || !(self.way.is_there(file) || self.stays_there(file)))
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
        if self.waits_for_answer(row) {
            return FileProgress::Held;
        }
        if self.way.is_there(row) || self.stays_there(row) {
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

    fn unsent_files(&self) -> Vec<SafeFileName> {
        self.file_names(|file| !self.way.is_there(file))
    }

    /// The files that are still there although the user did not want them to go along any more.
    fn refused_files(&self) -> Vec<i64> {
        let Some(agreed) = &self.agreed else {
            return Vec::new();
        };
        let mut files = self.row.as_it_is().files;
        files.retain(|file| !agreed.files.contains(file));
        files
    }

    /// The pictures that a waiting message goes without, for its text does not show them: my-mail ended before they
    /// were deleted. None when anything else is there that was not agreed to, which the user is asked about.
    fn unused_pictures(&self) -> Vec<i64> {
        let refused = self.refused_files();
        let is_unused = |id: &i64| {
            let file = self.row.files.iter().find(|file| file.id == *id);
            let picture = file.and_then(|file| file.content_id.as_deref());
            picture.is_some_and(|picture| !self.row.fields.contains(picture))
        };
        if refused.iter().all(is_unused) {
            refused
        } else {
            Vec::new()
        }
    }

    /// The files its failure is about, by name.
    fn files_of(&self, reason: FailureReason) -> Vec<SafeFileName> {
        if reason == FailureReason::FileDamaged {
            self.file_names(|file| self.is_damaged(file.id))
        } else {
            self.file_names(|file| self.is_not_to_go(file))
        }
    }

    fn is_damaged(&self, file: i64) -> bool {
        self.faults.get(&file) == Some(&FileFault::Damaged)
    }

    /// Whether it failed for a damaged file, and nobody knows which one.
    fn misses_damaged(&self) -> bool {
        let state = self.item.map(|item| item.state());
        state == Some(State::Failed(FailureReason::FileDamaged))
            && !self.row.files.iter().any(|file| self.is_damaged(file.id))
    }

    /// Whether the user did not want it to go along any more, or it is not where it has to be.
    fn is_not_to_go(&self, file: &DraftFile) -> bool {
        !self.way.is_there(file)
            || self.is_damaged(file.id)
            || self.refused_files().contains(&file.id)
    }

    /// Whether "Send without the files" may still be said.
    fn may_leave_out(&self) -> bool {
        let item = self.item.filter(|_| !self.row.dropped);
        match item.map(|item| item.state()) {
            Some(State::Failed(reason)) => reason != FailureReason::SentElsewhere,
            Some(State::Held { .. } | State::Queued(_)) => true,
            _ => false,
        }
    }

    /// What "Send without the files" leaves out: the files that were `named` when the user said so, or all of
    /// them, those that are there already too. That it failed or goes on since changes nothing. A picture the
    /// text shows is one of all only while it is not there.
    fn left_out(&self, named: &[SafeFileName]) -> Vec<i64> {
        let files = self.row.files.iter().filter(|file| !file.dropped);
        // What was refused before stays so.
        let mut left_out = self.refused_files();
        if named.is_empty() {
            let files = files.filter(|file| {
                !left_out.contains(&file.id)
                    && (!self.way.is_there(file) || file.content_id.is_none())
            });
            let files: Vec<_> = files.map(|file| file.id).collect();
            left_out.extend(files);
            left_out.sort_unstable();
            return left_out;
        }
        // Of two with the same name, the one it was said of comes first.
        let (mut first, others): (Vec<_>, Vec<_>) = files.partition(|file| self.is_not_to_go(file));
        first.extend(others);
        let mut said = Vec::new();
        for name in named {
            let of_name = |file: &&&DraftFile| file.name == *name && !said.contains(&file.id);
            if let Some(file) = first.iter().find(of_name) {
                said.push(file.id);
            }
        }
        left_out.retain(|file| !said.contains(file));
        left_out.extend(said);
        left_out
    }

    /// Whether the draft is what was agreed to, however it is to be protected.
    fn is_as_agreed(&self) -> bool {
        self.agreed.as_ref().is_some_and(|agreed| {
            let there = Agreed {
                protection: agreed.protection,
                ..self.row.as_it_is()
            };
            there == *agreed
        })
    }

    /// What is agreed to when it goes without `files`.
    fn agreed_without(&self, files: &[i64]) -> Agreed {
        let mut agreed = self.row.as_it_is();
        agreed.files.retain(|file| !files.contains(file));
        if let Some(before) = &self.agreed {
            agreed.protection = before.protection;
        }
        agreed
    }

    /// What is noted when the store refuses to write down that it is not to be sent, or not with every file.
    fn notes(&self) -> Vec<String> {
        if self.item.is_none() {
            // It was taken out, and is a draft: after a restart it waits for the user, as one that was not sent.
            return vec![reason_word(FailureReason::Refused).to_owned()];
        }
        let Some(State::Failed(reason)) = self.item.map(|item| item.state()) else {
            return Vec::new();
        };
        let refused = self.refused_files();
        // One word for all of them, however many there are: that always has room.
        let are_all = !refused.is_empty() && refused == self.left_out(&[]);
        let mut words = Vec::new();
        if !are_all || reason != FailureReason::AttachmentFailed {
            words.push(reason_word(reason).to_owned());
        }
        if are_all {
            words.push(WITHOUT_FILES.to_owned());
        } else {
            words.extend(refused.iter().map(|file| format!("{WITHOUT_ONE}{file}")));
        }
        words
    }

    /// Takes up what [`Self::notes`] said of files.
    fn is_noted(&mut self, word: &str) {
        let files = if word == WITHOUT_FILES {
            self.left_out(&[])
        } else {
            let file = word.strip_prefix(WITHOUT_ONE);
            file.and_then(|file| file.parse().ok())
                .into_iter()
                .collect()
        };
        if let Some(agreed) = &mut self.agreed {
            agreed.files.retain(|file| !files.contains(file));
        }
    }

    fn outbox_row(&self) -> Option<OutboxRow> {
        let agreed = self.agreed.clone()?;
        Some(write_outbox(&self.item?, self.queued_at, agreed))
    }

    /// Whether anything is left to do or to show.
    fn is_done(&self) -> bool {
        self.item.is_none()
            && self.unwritten.is_none()
            && !self.row.dropped
            && self.job.is_none()
            && self.file.is_none()
            && !self.needs_text()
            && !self.waits_for_files()
            && !versions::is_untidy(&self.row)
            // The user has to hear of it first.
            && !self.row.held_back
            // Whoever wants to remove a key hears of it only by what is known here.
            && !closed_for::has_closed(&self.row)
    }

    /// The server has what is here. What the user wanted left behind is.
    fn is_saved(&mut self) {
        self.tries = 0;
        self.trouble = None;
        self.leave = Leave::default();
    }

    /// Whether nothing of it has left, so that it can still be taken back.
    pub(super) fn can_be_taken_back(&self) -> bool {
        !self.row.dropped
            && !self.may_be_out()
            && !self.is_partly_sent()
            && self.item.is_some_and(|item| item.can_take_back())
    }

    /// It was put into the outbox a moment ago, as `item`.
    pub(super) fn begins_to_wait(&mut self, item: OutboxItem, time_to_undo: Duration) {
        self.item = Some(item);
        self.quiet = false;
        self.hold =
            matches!(item.state(), State::Held { .. }).then(|| Instant::now() + time_to_undo);
    }

    fn stop_file(&mut self) {
        if let Some(job) = &mut self.file {
            job.cancel = None;
        }
    }

    /// Ends what runs, but never a sending that may have come through: its answer is wanted whatever happens.
    ///
    /// It is over when this returns. A save that still wrote down which message it made, after the draft had gone to
    /// another account, would make that message the new draft's: it is thrown away in the old account, and would be
    /// taken for one that somebody else deleted.
    pub(super) async fn halt(&mut self) {
        self.stop_handing();
        let job = self
            .job
            .take_if(|job| !matches!(job.what, What::Send(_)))
            .map(|job| job.work);
        let file = self.file.take().map(|job| job.work);
        for work in [job, file].into_iter().flatten() {
            work.stop().await;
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
        let seal = self.seal_again.map(|(at, _)| at);
        let (look, copy) = (self.looks_at(), self.copies_at());
        [
            tick,
            pause,
            seal,
            look,
            copy,
            self.discard_at,
            self.unwritten,
        ]
        .into_iter()
        .flatten()
        .chain(self.saving.wakes())
        .filter(|at| *at > now)
        .min()
    }

    /// Tries it again after `after`, or after the next of `pauses`.
    fn put_off(&mut self, now: Instant, after: Option<Duration>, pauses: &[Duration; 4]) {
        let wait = after.unwrap_or(pauses[self.tries.min(pauses.len() - 1)]);
        self.tries = self.tries.saturating_add(1);
        self.pause = Pause::Until(now + wait, later(Timestamp::now(), Some(wait)));
    }

    /// Seals it again after the next of `pauses`.
    fn seal_later(&mut self, now: Instant, pauses: &[Duration; 4]) {
        let wait = pauses[self.seal_tries.min(pauses.len() - 1)];
        self.seal_tries = self.seal_tries.saturating_add(1);
        self.seal_again = Some((now + wait, later(Timestamp::now(), Some(wait))));
    }

    fn notice(&self, offline: bool, now: Instant) -> Option<Notice> {
        let item = self.item.as_ref()?;
        let draft = self.row.id;
        if self.quiet || self.row.dropped || self.locked.is_some() {
            return None;
        }
        let is_held = matches!(item.state(), State::Held { .. });
        if !is_held && !matches!(item.state(), State::Queued(_)) {
            return None;
        }
        if offline || self.waits_for_connection() {
            return Some(if self.is_order() {
                Notice::MeetingWaits { draft }
            } else {
                Notice::WaitsForConnection { draft }
            });
        }
        if item.uploads_pending() {
            let files = self.unsent_files();
            // None: those that do not go along are being taken out.
            return (!files.is_empty()).then_some(Notice::WaitsForFiles { draft, files });
        }
        let left = self.left(now);
        is_held.then(|| {
            if self.is_order() {
                let about = self.about_meeting();
                return Notice::MeetingSending { draft, about, left };
            }
            Notice::Sending {
                draft,
                subject: self.fields.subject.clone(),
                left,
            }
        })
    }

    pub(super) fn outbox_state(&self, offline: bool) -> Option<OutboxState> {
        let item = self.item.as_ref().filter(|_| !self.row.dropped)?;
        Some(match item.state() {
            State::Sent if self.is_copy_missing() => OutboxState::CopyMissing,
            State::Sent | State::TakenBack => return None,
            // Without a connection nobody looks, and the user need not wait for it.
            State::Unknown(_) | State::Failed(_)
                if self.is_in_doubt() && !self.looked && !offline =>
            {
                OutboxState::Checking
            }
            State::Unknown(_) => match &self.job {
                Some(job) if job.what == What::Look && self.way == Way::ServerDraft => {
                    OutboxState::Checking
                }
                _ => OutboxState::Unsure,
            },
            State::Sending(_) => OutboxState::Sending,
            State::Failed(FailureReason::SentElsewhere) => OutboxState::AlreadySent,
            State::Failed(FailureReason::DeletedElsewhere) => OutboxState::DeletedElsewhere,
            State::Failed(FailureReason::GoneFromServer) => OutboxState::GoneFromServer,
            State::Failed(reason) if self.is_in_doubt() => OutboxState::NotSentAgain { reason },
            State::Failed(reason) if self.is_partly_sent() => {
                let (got, missed) = self.who_has_it();
                let is_bcc = missed.iter().all(|one| self.fields.is_only_in_bcc(one));
                OutboxState::PartlySent {
                    reason,
                    got,
                    missed,
                    is_bcc,
                }
            }
            State::Failed(reason) => OutboxState::Failed {
                reason,
                files: self.files_of(reason),
            },
            State::Held { .. } | State::Queued(_) if let Some((reason, _)) = self.locked => {
                OutboxState::Failed {
                    reason,
                    files: Vec::new(),
                }
            }
            State::Held { .. } | State::Queued(_) => match self.pause {
                Pause::SignIn => OutboxState::SignIn,
                _ if offline => OutboxState::Offline,
                Pause::Connection(_) => OutboxState::Offline,
                _ if item.uploads_pending() && !self.unsent_files().is_empty() => {
                    let (sent, total) = self.uploaded();
                    OutboxState::Files { sent, total }
                }
                _ if let Some((_, at)) = self.seal_again => OutboxState::Later { at },
                _ if matches!(item.state(), State::Held { .. }) => OutboxState::Held,
                Pause::Until(_, at) => OutboxState::Later { at },
                Pause::Nothing => OutboxState::Waiting,
            },
        })
    }
}

/// Deletes what another device made of a draft, unless it is something else by now. For good if the draft `is_secret`.
async fn drop_version<M: Mailbox>(
    client: &Client<M>,
    server_id: &ServerId,
    known: &Other,
    is_secret: bool,
) -> Result<Thrown, Trouble> {
    match client {
        Client::Graph(client) => {
            let invalid = GraphError::InvalidInput("the message's id is none");
            let message = graph_id(server_id).ok_or(invalid)?;
            Ok(throw_away(client, &message, known, is_secret).await?)
        }
        Client::Gmail(mailbox) => {
            // It is known by its message, which every change makes another one: that is then no version the user saw, and stays.
            let taken = GmailPost::new(mailbox).delete_version(server_id).await?;
            Ok(match taken {
                GmailTakenBack::Deleted | GmailTakenBack::Gone => Thrown::Done,
                GmailTakenBack::NotYet | GmailTakenBack::Kept { .. } => Thrown::Changed {
                    at: None,
                    files: Vec::new(),
                },
            })
        }
        // There it is a message of its own, and nobody was asked to choose.
        Client::Imap(_) => Err(Trouble::Server(ProviderError::Unsupported(
            client.server_name(),
        ))),
    }
}

impl<M: Mailbox> Hub<M> {
    // ----- What is next -----

    pub(super) async fn advance_all(&mut self, now: Instant) {
        self.end_sending(now);
        let mut done = HashSet::new();
        loop {
            // What is left behind of one is a draft of its own, and has its turn too.
            let ids = self.parcels.keys().filter(|id| !done.contains(*id));
            let ids: Vec<DraftId> = ids.copied().collect();
            if ids.is_empty() {
                break;
            }
            for id in ids {
                done.insert(id);
                self.advance(id, now).await;
            }
        }
        let windows = &self.windows;
        self.parcels.retain(|id, parcel| {
            !parcel.is_done() || windows.values().any(|window| window.id == Some(*id))
        });
        if self.is_restored && self.unwritten_orders() != self.withheld.orders {
            self.withhold().await;
        }
    }

    pub(super) fn time_to_undo(&self, undo: UndoWindow) -> Duration {
        let seconds = u32::try_from(undo.duration().as_secs()).unwrap_or_default();
        self.config.undo_second * seconds
    }

    async fn advance(&mut self, id: DraftId, now: Instant) {
        let was_gone = |parcel: &Parcel<M>| parcel.row.was_gone && !parcel.row.dropped;
        if self.parcels.get(&id).is_some_and(was_gone) {
            // Before anything else, or it would go out unasked.
            self.say_gone(id).await;
        }
        let (offline, stopping) = (self.is_offline(), self.stop_at.is_some());
        let undo = if stopping {
            UndoWindow::Off
        } else {
            self.undo_window()
        };
        let time_to_undo = self.time_to_undo(undo);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if let Pause::Connection(at) | Pause::Until(at, _) = parcel.pause
            && at <= now
        {
            parcel.lift();
        }
        let mut write = false;
        if parcel.unwritten.is_some_and(|at| at <= now) {
            parcel.unwritten = Some(now + STORE_AGAIN);
            write = true;
        }
        let is_made = parcel.is_made();
        if let Some(item) = &mut parcel.item {
            // What is not made yet when the time is over can be taken back until it is.
            if parcel.hold.is_some_and(|at| at <= now) && is_made {
                parcel.hold = None;
                write |= item.end_hold().is_ok();
            }
            // The time to undo begins when the last file is there.
            let is_waiting = matches!(item.state(), State::Held { .. } | State::Queued(_));
            if is_waiting && item.uploads_pending() && parcel.way.has_all(&parcel.row.files) {
                if matches!(item.state(), State::Held { .. }) {
                    *item = OutboxItem::new(Timestamp::now(), undo, false);
                    parcel.hold =
                        matches!(item.state(), State::Held { .. }).then(|| now + time_to_undo);
                } else {
                    item.set_uploads_pending(false);
                }
                write = true;
            }
        }
        if write {
            // Should this fail, the next start sends it, when that is what the user wants.
            let _ = self.write_item(id).await;
        }
        self.begin_next(id, now, offline).await;
    }

    #[allow(
        clippy::too_many_lines,
        reason = "every way a mail can go, side by side"
    )]
    async fn begin_next(&mut self, id: DraftId, now: Instant, offline: bool) {
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        // It counts for this round only: later the server may have something else.
        let cleared = parcel.cleared.take();
        if parcel.job.is_some() || self.closed_for.is_at(id) {
            return;
        }
        let state = parcel.item.map(|item| item.state());
        if state == Some(State::Sent) && !parcel.row.dropped {
            let is_free = parcel.pause == Pause::Nothing && parcel.unwritten.is_none();
            if is_free && self.leave_versions(id, now).await {
                self.copy_next(id, now, offline).await;
            }
            return;
        }
        let account = parcel.row.account;
        if self.own(account).is_none() {
            return;
        }
        let is_needed = self.is_fetched_from(id);
        let wanted = self.wanted_of(id);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_paused = offline || parcel.pause != Pause::Nothing;
        if parcel.row.dropped {
            let is_due = !parcel.waits_for_start && parcel.discard_at.is_none_or(|at| at <= now);
            // No server knows of it, so none is asked. What the store refused is tried again after a pause.
            let is_only_here = parcel.way == Way::Parcel
                && parcel.row.server.is_none()
                && parcel.row.copies.is_empty();
            if is_needed {
                // A file of the draft that took its place is nowhere else.
            } else if parcel.file.is_some() {
                parcel.stop_file();
            } else if is_only_here && !parcel.row.asked {
                if is_due && !matches!(parcel.pause, Pause::Until(..)) {
                    self.finish_discard(id, None, now).await;
                }
            } else if !is_paused && is_due {
                self.begin(id, What::Discard);
            }
            return;
        }
        match state {
            Some(State::Unknown(_) | State::Failed(_)) if parcel.is_in_doubt() => {
                return self.begin_search(id, now, offline);
            }
            Some(State::Unknown(_)) => return self.begin_look(id, is_paused),
            Some(State::Failed(_) | State::Sending(_) | State::TakenBack | State::Sent) => {
                parcel.stop_file();
                return;
            }
            Some(State::Held { .. } | State::Queued(_)) | None => {}
        }
        if parcel.way == Way::Parcel && parcel.item.is_some() {
            return self.begin_next_of_parcel(id, now, is_paused).await;
        }
        let is_encrypted = parcel.row.protection == Protection::Encrypted
            && wanted.is_none_or(|wanted| wanted == Protection::Encrypted);
        if is_encrypted {
            return self.begin_next_version(id, now, is_paused);
        }
        let is_to_be_protected = wanted.is_some_and(|wanted| wanted != Protection::None);
        if parcel.row.protection != Protection::None || is_to_be_protected {
            // It is saved here alone when it is only signed, and while it is being written down in another way. Its files come here, too.
            if !is_paused && parcel.file.is_none() && parcel.next_file().is_some() {
                self.begin_file(id);
            }
            return;
        }
        if parcel.way == Way::Parcel {
            return self.begin_next_version(id, now, is_paused);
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
            if self.is_held_up_by_another(id) {
                return;
            }
            let Some(parcel) = self.parcels.get_mut(&id) else {
                return;
            };
            let before = item;
            let Ok(attempt) = item.begin(Timestamp::now()) else {
                return;
            };
            let Some(cleared) = cleared else {
                self.begin(id, What::Check);
                return;
            };
            parcel.item = Some(item);
            let unwritten = parcel.unwritten;
            if self.write_item(id).await.is_ok() {
                self.begin_with(id, What::Send(attempt), Some(cleared));
            } else if let Some(parcel) = self.parcels.get_mut(&id) {
                // Nothing goes out that is not written down.
                parcel.item = Some(before);
                parcel.unwritten = unwritten;
                parcel.put_off(now, Some(STORE_AGAIN), &pauses);
            }
        }
    }

    /// What is next for a mail of which nobody knows whether it was sent.
    fn begin_look(&mut self, id: DraftId, is_paused: bool) {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.stop_file();
        if !parcel.looked && !is_paused {
            self.begin(id, What::Look);
        }
    }

    /// What is next for a mail in the outbox that leaves through an outgoing server. Its draft is saved nowhere meanwhile: another device
    /// could send that. Everything up to the sealed message is done here, without a connection too, unless a file has to be fetched.
    async fn begin_next_of_parcel(&mut self, id: DraftId, now: Instant, is_paused: bool) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        if parcel.unwritten.is_some() {
            // What is agreed to may be something else than what is stored.
            return;
        }
        if parcel.file.is_some() {
            return;
        }
        if let Some(file) = parcel.next_file() {
            if file.dropped || !is_paused {
                self.begin_file(id);
            }
            return;
        }
        if parcel.waits_for_files() {
            return;
        }
        if !parcel.is_made() {
            if parcel.seal_again.is_none_or(|(at, _)| at <= now) {
                self.begin(id, What::Seal);
            }
            return;
        }
        let is_ready = parcel
            .item
            .is_some_and(|item| item.is_ready(Timestamp::now()));
        if is_ready && !is_paused {
            if parcel.has_to_stand(now, self.config.look_holds) {
                return self.begin(id, What::Check);
            }
            self.begin_handing(id, now).await;
        }
    }

    /// Writes down where a message of the outbox is. What the store refuses is offered to it again until it takes it,
    /// whoever asked; a caller that takes the state back on an error takes that back, too.
    async fn write_item(&mut self, id: DraftId) -> Result<(), Problem> {
        let Some(row) = self.parcels.get(&id).and_then(Parcel::outbox_row) else {
            let parcel = self.parcels.get(&id);
            let is_out =
                parcel.is_some_and(|parcel| parcel.item.is_none() && parcel.unwritten.is_some());
            if is_out {
                self.take_out(id).await;
            }
            return Ok(());
        };
        let ends = self.parcels.get(&id).map(|parcel| parcel.ends.clone());
        let ends = ends.unwrap_or_default();
        let is_settled = !ends.is_empty();
        let written = if is_settled {
            self.store.settle_parcels(id, row, ends).await
        } else {
            self.store.write_outbox(id, row).await
        };
        match written {
            Ok(is_there) => {
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.unwritten = None;
                    parcel.ends.clear();
                }
                if is_settled {
                    self.reload(id).await;
                }
                is_there.then_some(()).ok_or_else(Problem::not_found)
            }
            Err(error) => {
                tracing::error!(%error, "the outbox could not be written");
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.unwritten = Some(Instant::now() + STORE_AGAIN);
                }
                Err(Problem::from_store(&error))
            }
        }
    }

    /// Whether it is still looked up what became of this message's copy in the account it was moved from: another
    /// device may have sent that, and nobody is to get it twice unasked.
    fn is_held_up_by_another(&self, id: DraftId) -> bool {
        let pauses = self.config.pauses.len();
        self.parcels.values().any(|parcel| {
            let is_there = self.own(parcel.row.account).is_some();
            parcel.holds_up(id, is_there, pauses)
        })
    }

    // ----- What must not be sent although it is written down so -----

    /// The messages that are not to be sent and could not be written down as such, each with why.
    fn unwritten_orders(&self) -> Vec<(DraftId, String)> {
        let unwritten = self
            .parcels
            .iter()
            .filter(|(_, one)| one.unwritten.is_some());
        let mut orders: Vec<_> = unwritten
            .flat_map(|(id, parcel)| parcel.notes().into_iter().map(|word| (*id, word)))
            .collect();
        orders.sort_unstable();
        orders
    }

    /// Before something is put into the outbox, while there is room for the note.
    pub(super) async fn prepare_to_withhold(&mut self) {
        if !self.withheld.is_prepared && self.is_restored {
            self.withhold().await;
        }
    }

    /// Notes beside the database which orders count no more: after a restart the outbox would send them.
    async fn withhold(&mut self) {
        let mut orders = self.unwritten_orders();
        if !self.is_restored {
            // What was noted before this start is not taken up yet, and stays.
            match self.store.withheld().await {
                Ok(known) => {
                    let is_new = |id| !orders.iter().any(|(of, _)| *of == id);
                    let known = known.orders.into_iter().filter(|(id, _)| is_new(*id));
                    let known: Vec<_> = known.collect();
                    orders.extend(known);
                }
                Err(error) => {
                    return tracing::error!(%error, "it is not known which orders count no more");
                }
            }
            orders.sort_unstable();
        }
        match self.store.withhold(orders.clone()).await {
            Ok(()) => {
                self.withheld = Withheld {
                    orders,
                    is_prepared: true,
                }
            }
            // It is tried again as long as my-mail runs, and so is the outbox itself.
            Err(error) => tracing::error!(%error, "it cannot be noted which orders count no more"),
        }
    }

    /// The orders that counted no more when my-mail ended: they are not sent.
    pub(super) async fn withhold_known(&mut self, withheld: Withheld) {
        let mut refused = BTreeMap::new();
        // All of them before the first is written down: the note is of all that are not.
        let (of_files, reasons): (Vec<_>, Vec<_>) = withheld
            .orders
            .iter()
            .partition(|(_, word)| is_of_files(word));
        for (id, word) in reasons.into_iter().chain(of_files) {
            let is_of_files = is_of_files(word);
            let reason = match reason_of(word) {
                Some(reason) => reason,
                None if is_of_files => FailureReason::AttachmentFailed,
                None => FailureReason::Refused,
            };
            let was_waiting = self.is_waiting(*id) && self.refuse(*id, reason);
            if was_waiting {
                refused.insert(*id, Some(reason));
            }
            if is_of_files
                && let Some(parcel) = self.parcels.get_mut(id)
                && parcel.may_leave_out()
            {
                parcel.is_noted(word);
                // The store may know that it failed, and not this.
                parcel.unwritten = Some(Instant::now() + STORE_AGAIN);
                refused.entry(*id).or_insert(None);
            }
        }
        self.withheld = withheld;
        for (id, reason) in refused {
            let _ = self.write_item(id).await;
            if let Some(reason) = reason {
                self.tell_failure(id, reason);
            }
        }
    }

    /// `None`: its account is gone. An error: nothing can be done for it now.
    fn courier(&self, id: DraftId) -> Option<Result<Courier<M>, ProviderError>> {
        let account = self.parcels.get(&id)?.row.account;
        let client = match self.client(account)? {
            Ok(Client::Graph(client)) => client,
            // Only Microsoft keeps the draft whose mail goes; the others are asked by `versions`.
            Ok(other) => return Some(Err(ProviderError::Unsupported(other.server_name()))),
            Err(error) => return Some(Err(error)),
        };
        Some(Ok(Courier::ServerDraft(server_draft::Courier {
            store: self.store.clone(),
            client,
            sources: self.sources(account),
            draft: id,
            account,
            patience: self.config.send_patience,
            look_holds: self.config.look_holds,
            #[cfg(test)]
            save_gate: Arc::clone(&self.config.save_gate),
        })))
    }

    /// Every mailbox a file may come from, for a draft of `account`.
    pub(super) fn sources(&self, account: AccountId) -> Sources<M> {
        let closer = self.closer(account);
        let clients = self
            .accounts
            .iter()
            .filter_map(|own| Some((own.id, self.client(own.id)?.ok()?)));
        Sources {
            store: self.store.clone(),
            clients: clients.collect(),
            closer,
        }
    }

    fn begin_seal(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        let account = parcel.row.account;
        let Some(own) = self.own(account) else {
            return;
        };
        let (from, takes) = (own.sender.clone(), Takes::of(&own.mailbox));
        let sealing = Sealing {
            closer: self.closer(account),
            takes,
        };
        let store = self.store.clone();
        #[cfg(test)]
        let gate = Arc::clone(&self.config.seal_gate);
        let work = Work::begin(&mut self.tasks, async move {
            #[cfg(test)]
            gate.pass().await;
            Report::Ended(
                id,
                End::Sealed(seal_and_keep(&store, id, from, &sealing).await),
            )
        });
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.seal_again = None;
            parcel.job = Some(Job::new(What::Seal, work));
        }
    }

    fn begin(&mut self, id: DraftId, what: What) {
        self.begin_with(id, what, None);
    }

    /// Only [`What::Send`] needs `cleared`.
    fn begin_with(&mut self, id: DraftId, what: What, cleared: Option<Box<Cleared<M>>>) {
        if what == What::Seal {
            // That asks no server.
            return self.begin_seal(id);
        }
        if self
            .parcels
            .get(&id)
            .is_some_and(|one| one.way == Way::Parcel)
        {
            return self.begin_version(id, what);
        }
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
        let late_patience = self.config.late_patience;
        let is_last = parcel
            .missing_since
            .is_some_and(|since| since.elapsed() >= late_patience);
        let leave = if parcel.item.is_none() {
            Leave::ALL
        } else {
            parcel.leave
        };
        let errand = match (what, cleared) {
            (What::Text, _) => Errand::Text(leave),
            (What::Send(attempt), Some(cleared)) => Errand::Send(cleared, attempt),
            // Nothing is sent that was not compared.
            (What::Check | What::Send(_) | What::Seal | What::Copy, _) => Errand::Check,
            (What::Discard, _) => Errand::Discard { is_last },
            (What::Look, _) => Errand::Look,
        };
        let work = Work::begin(&mut self.tasks, async move {
            Report::Ended(id, courier.run(errand, row).await)
        });
        parcel.job = Some(Job::new(what, work));
    }

    /// No request could even be made.
    fn not_begun(&mut self, id: DraftId, what: What, error: &ProviderError) {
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
        parcel.trouble = Some(Problem::from_provider(error));
        parcel.put_off(Instant::now(), None, &pauses);
    }

    fn begin_file(&mut self, id: DraftId) {
        if self
            .parcels
            .get(&id)
            .is_some_and(|one| one.way == Way::Parcel)
        {
            return self.begin_fetch(id);
        }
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
        let work = Work::begin(&mut self.tasks, async move {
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

    /// The same for a mail that leaves from here: the file has to be here, and that is all.
    fn begin_fetch(&mut self, id: DraftId) {
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return;
        };
        let sources = self.sources(account);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(file) = parcel.next_file().cloned() else {
            return;
        };
        let number = file.id;
        let (cancel, cancelled) = oneshot::channel::<()>();
        let work = Work::begin(&mut self.tasks, async move {
            let result = tokio::select! {
                result = sources.settle(id, file) => result,
                // It is known by then that nobody wants it, and what came of it is not asked.
                _ = cancelled => Ok(()),
            };
            Report::Ended(
                id,
                End::File {
                    file: number,
                    upload: None,
                    result,
                },
            )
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
                let job = parcel.job.take();
                if let Some(handing) = job.and_then(|job| job.handing) {
                    return self.handing_lost(id, attempt, &handing, now).await;
                }
                if let Some(item) = &mut parcel.item {
                    let _ = item.finish(attempt, Outcome::NoAnswer);
                }
                let _ = self.write_item(id).await;
            }
            Some(What::Look) if parcel.way == Way::Parcel => {
                parcel.job = None;
                self.sought(id, Sought::NoAnswer, now).await;
            }
            Some(What::Copy) => {
                parcel.job = None;
                self.filed(id, Filed::Nothing, now).await;
            }
            // It does not wait for a server, so not for its pauses either.
            Some(What::Seal) => {
                parcel.job = None;
                parcel.seal_later(now, &pauses);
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

    pub(super) async fn ended(&mut self, id: DraftId, task: Id, end: End<M>) {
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
        let Some(job) = parcel.job.take_if(|job| job.work.id() == task) else {
            return;
        };
        match end {
            End::Text(result) => self.text_ended(id, result, now).await,
            End::Checked(result) => self.check_ended(id, result, now).await,
            End::Stood(result) => self.stood(id, result, now).await,
            End::Sent {
                attempt,
                result,
                found,
                message,
                contents,
            } => {
                let is_accepted = result.is_ok();
                // Asked for before the draft is gone from here.
                let courier = self.courier(id);
                let subject = self
                    .parcels
                    .get(&id)
                    .map(|parcel| parcel.fields.subject.clone());
                self.send_ended(id, attempt, result, found, now).await;
                if is_accepted && let Some(Ok(courier)) = courier {
                    self.tasks.spawn(async move {
                        let is_other = courier.went_otherwise(&message, &contents).await;
                        Report::Went(id, subject, is_other)
                    });
                }
            }
            End::Handed { attempt, laid } => {
                if laid.is_other_kept {
                    self.other_kept(id, false, None, Mail::None).await;
                }
                let subject = self
                    .parcels
                    .get(&id)
                    .map(|parcel| parcel.fields.subject.clone());
                let account = self.parcels.get(&id).map(|parcel| parcel.row.account);
                if let Some(handing) = &job.handing {
                    self.handed(id, attempt, handing, laid.handed, now).await;
                }
                if let Some(account) = account {
                    // The server may have said something new of itself.
                    self.read_what_it_takes(account).await;
                }
                if let Some(went) = laid.went {
                    self.tasks.spawn(async move {
                        let is_other = went.otherwise().await;
                        Report::Went(id, subject, is_other)
                    });
                }
            }
            End::Looked(result) => self.look_ended(id, result, now).await,
            End::Sought(sought) => self.sought(id, sought, now).await,
            End::Filed(filed) => self.filed(id, *filed, now).await,
            End::Sealed(result) => self.seal_ended(id, result, now).await,
            End::Discarded(Ok(discarded)) => self.discarded(id, discarded, now).await,
            End::Discarded(Err(trouble)) => {
                // What it saw there is written down by now, and the next try has to know it: one that was there and isn't any more was
                // taken away, and doesn't come later.
                self.reload(id).await;
                self.not_discarded(id, &trouble, now).await;
            }
            End::File { .. } => {}
        }
    }

    async fn not_discarded(&mut self, id: DraftId, trouble: &Trouble, now: Instant) {
        match trouble {
            Trouble::NotMadeYet => {
                let pauses = self.config.pauses;
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.missing_since.get_or_insert(now);
                    parcel.put_off(now, None, &pauses);
                }
            }
            trouble => self.troubled(id, trouble, now).await,
        }
    }

    /// The draft was thrown away on the server. What the user has to hear is said before the last trace of it is
    /// given up here, once. While my-mail ends there is no window to say it in: the trace stays, and the next start
    /// looks again and says it.
    async fn discarded(&mut self, id: DraftId, discarded: Discarded, now: Instant) {
        let Discarded {
            left,
            touched,
            gone,
        } = discarded;
        if let Some(touched) = touched {
            self.lists_changed(touched);
            self.parcels.remove(&id);
            return;
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_told = parcel.told_left.as_ref() == Some(&left);
        if self.stop_at.is_some() && !is_told {
            let is_in_outbox = match left {
                Left::SentBefore(next) => {
                    self.sent_before(id, next, true).await;
                    self.was_sent_elsewhere(next)
                }
                // It is said at the next start.
                Left::GoneBefore(Some(next)) => {
                    matches!(self.is_gone_before(next).await, Ok(true))
                }
                _ => false,
            };
            let Some(parcel) = self.parcels.get_mut(&id) else {
                return;
            };
            if !is_in_outbox {
                parcel.waits_for_start = true;
                return;
            }
            return self.finish_discard(id, gone, now).await;
        }
        let account = parcel.row.account;
        parcel.told_left = Some(left.clone());
        match left {
            Left::SentBefore(next) => self.sent_before(id, next, is_told).await,
            // What took its place is out, or thrown away.
            Left::GoneBefore(None) if !is_told => self.tell_earlier_gone(id, id),
            Left::GoneBefore(Some(next)) if !is_told => match self.is_gone_before(next).await {
                Ok(true) => {}
                Ok(false) => self.tell_earlier_gone(next, id),
                Err(error) => {
                    if let Some(parcel) = self.parcels.get_mut(&id) {
                        parcel.told_left = None;
                    }
                    return self.troubled(id, &Trouble::from(error), now).await;
                }
            },
            Left::Other(other) if !is_told => {
                // Nothing took its place.
                let was_sent = other.id.is_none();
                self.other_kept(id, was_sent, other.changed_at, Mail::None)
                    .await;
            }
            Left::Sent if !is_told => {
                self.wrote(account, SENT);
                self.emit(WritingEvent::Notice(Notice::Sent { draft: id }));
            }
            Left::Nothing | Left::Other(_) | Left::GoneBefore(_) | Left::Sent => {}
        }
        self.finish_discard(id, gone, now).await;
    }

    async fn finish_discard(&mut self, id: DraftId, gone: Option<ServerId>, now: Instant) {
        match self.store.finish_discard(id, gone).await {
            Ok(touched) => {
                self.giving_back.soon();
                self.lists_changed(touched);
                self.parcels.remove(&id);
            }
            Err(error) => self.troubled(id, &Trouble::from(error), now).await,
        }
    }

    /// Whether the outbox says that it was sent from another device.
    fn was_sent_elsewhere(&self, id: DraftId) -> bool {
        let item = self.parcels.get(&id).and_then(|parcel| parcel.item);
        item.map(|item| item.state()) == Some(State::Failed(FailureReason::SentElsewhere))
    }

    /// What was left behind of the draft `next` was sent from another device, and nobody is to get it twice unasked.
    /// `next` is kept from going. What there is to say of it alone is said once (`is_told`).
    async fn sent_before(&mut self, id: DraftId, next: DraftId, is_told: bool) {
        let is_known = self.was_sent_elsewhere(next);
        if self.is_waiting(next) {
            self.failed(next, FailureReason::SentElsewhere).await;
        } else if self.sending_window(next).is_some() {
            // Said of the mail that is open: its window stays.
            let subject = self
                .parcels
                .get(&next)
                .map(|one| one.fields.subject.clone());
            let notice = Notice::ChangedElsewhere {
                draft: next,
                subject: subject.unwrap_or_default(),
                still_draft: false,
                changed_at: None,
            };
            self.tell_of_another(notice, Mail::Draft(next)).await;
        } else if !is_known && !is_told {
            self.other_kept(id, true, None, Mail::Draft(next)).await;
        }
    }

    /// What was left behind of the draft `next` is gone, not through us. That is written down of `next`, and said from there. `false` when
    /// there is no `next` any more.
    async fn is_gone_before(&mut self, next: DraftId) -> Result<bool, StoreError> {
        if self.store.draft(next).await?.is_none_or(|row| row.dropped) {
            return Ok(false);
        }
        self.store.draft_was_gone(next).await?;
        // Its window may be closed long since, and nothing be left to do for it: whoever says it needs it all the same.
        self.take_on(next).await;
        Ok(true)
    }

    /// An earlier version of `draft`, which is no draft any more, is gone; `known` still has its subject.
    fn tell_earlier_gone(&self, draft: DraftId, known: DraftId) {
        let subject = self.parcels.get(&known).map(|one| &one.fields.subject);
        self.emit(WritingEvent::Notice(Notice::EarlierGone {
            draft,
            subject: subject.cloned().unwrap_or_default(),
        }));
    }

    /// A version of the draft at a server was gone, and nobody can say whether another device sent it ([`DraftRow::was_gone`]). One that is
    /// on its way out waits for an answer. Of any other it is said, and it stays known until it was said where the mail is open: whoever sends
    /// it has read that. While my-mail ends there is nobody to say it to; the next start does.
    pub(super) async fn say_gone(&mut self, id: DraftId) {
        if self.is_waiting(id) {
            return self.failed(id, FailureReason::GoneFromServer).await;
        }
        let is_open = self.is_open(id);
        let is_ending = self.stop_at.is_some();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if is_ending {
            return;
        }
        if let Some(item) = parcel.item {
            // It may be out already, or is: that is no question any more. While it goes it is said at the end of that ([`Hub::forget_sent`]).
            let is_over = matches!(item.state(), State::Unknown(_) | State::Sent);
            if is_over && parcel.told_gone == ToldGone::Nowhere {
                parcel.told_gone = ToldGone::InPassing;
                self.tell_earlier_gone(id, id);
            }
            return;
        }
        let is_new = match parcel.told_gone {
            ToldGone::Nowhere => true,
            ToldGone::InPassing => is_open,
            ToldGone::InWindow => false,
        };
        if is_new {
            parcel.told_gone = if is_open {
                ToldGone::InWindow
            } else {
                ToldGone::InPassing
            };
            let notice = Notice::ChangedElsewhere {
                draft: id,
                subject: parcel.fields.subject.clone(),
                still_draft: false,
                changed_at: None,
            };
            self.tell_of_another(notice, Mail::Draft(id)).await;
        }
        let is_said = |one: &Parcel<M>| one.told_gone == ToldGone::InWindow;
        if self.parcels.get(&id).is_some_and(is_said)
            && let Err(error) = self.gone_is_known(id).await
        {
            // It is said once more after the next start.
            tracing::warn!(%error, "it could not be written down that the user was told");
        }
    }

    /// The user knows that a version of this draft was gone.
    async fn gone_is_known(&mut self, id: DraftId) -> Result<(), StoreError> {
        self.store.draft_gone_was_told(id).await?;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.told_gone = ToldGone::Nowhere;
        }
        self.reload(id).await;
        Ok(())
    }

    async fn text_ended(&mut self, id: DraftId, result: Result<TextEnd, Trouble>, now: Instant) {
        self.reload(id).await;
        self.gave_way(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        match result {
            Ok(end @ (TextEnd::Saved | TextEnd::Gone | TextEnd::TooLong | TextEnd::OnlyHere)) => {
                parcel.is_saved();
                if parcel.way == Way::Parcel {
                    self.version_saved(id, &end, now);
                }
            }
            Ok(TextEnd::Parted(other)) => {
                // The user, who is not told, said that another copy is to go beside the one that is out.
                let is_out = other.id.is_none();
                let is_wanted = is_out && parcel.leave.sent;
                let is_queued = parcel.item.is_some();
                if is_out && is_queued && !is_wanted {
                    // Send was pressed while it was being found out, so without knowing it.
                    return self.failed(id, FailureReason::SentElsewhere).await;
                }
                if !self.part(id, Vec::new(), now).await || is_wanted {
                    return;
                }
                self.parted(id, other).await;
            }
            Ok(TextEnd::WasSent { is_ours }) => self.sent_already(id, is_ours, now).await,
            Ok(TextEnd::WasDeleted) => self.failed(id, FailureReason::DeletedElsewhere).await,
            Err(trouble) => self.troubled(id, &trouble, now).await,
        }
    }

    async fn check_ended(
        &mut self,
        id: DraftId,
        result: Result<CheckEnd<M>, Trouble>,
        now: Instant,
    ) {
        self.reload(id).await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        match result {
            Ok(CheckEnd::Same(cleared)) => parcel.cleared = Some(cleared),
            // What there is to do first is worked out from what is stored.
            Ok(CheckEnd::Stale) => {}
            Ok(CheckEnd::Parted(other)) => {
                if self.part(id, Vec::new(), now).await {
                    self.parted(id, other).await;
                }
            }
            Ok(CheckEnd::WasSent { is_ours }) => self.sent_already(id, is_ours, now).await,
            Ok(CheckEnd::WasDeleted) => self.failed(id, FailureReason::DeletedElsewhere).await,
            Ok(CheckEnd::NotAgreed) => {
                tracing::error!("a message is not what was agreed to, and is not sent");
                self.failed(id, FailureReason::NotAsAgreed).await;
            }
            Err(trouble) => self.troubled(id, &trouble, now).await,
        }
    }

    /// The mail is sealed, or not. Nothing was said to a server yet, and nothing here is a try to send it.
    async fn seal_ended(&mut self, id: DraftId, result: Result<(), NotSealed>, now: Instant) {
        self.reload(id).await;
        self.giving_back.soon();
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Err(problem) = result else {
            parcel.seal_tries = 0;
            parcel.locked = None;
            return;
        };
        tracing::warn!(error = %problem, "a mail is not sealed");
        let was_locked = parcel.locked.take();
        match problem.then() {
            Then::Locked(reason, key) => {
                parcel.seal_later(now, &pauses);
                parcel.locked = Some((reason, key));
                if was_locked != Some((reason, key)) {
                    self.tell_failure(id, reason);
                }
            }
            Then::AgainOr(_) if parcel.seal_tries < HELPER_TRIES => {
                parcel.seal_later(now, &pauses);
            }
            Then::AgainOr(reason) | Then::Failed(reason) => self.failed(id, reason).await,
            Then::Damaged(files) => {
                let faults = files.into_iter().map(|file| (file, FileFault::Damaged));
                parcel.faults.extend(faults);
                self.failed(id, FailureReason::FileDamaged).await;
            }
            Then::LeaveOut(files) => self.leave_behind_unused(id, files).await,
            // Nothing is under way that would change either: what is there is not what the user wanted to go.
            Then::LookAgain if !parcel.is_as_agreed() => {
                tracing::error!("a message is not what was agreed to, and is not sent");
                self.failed(id, FailureReason::NotAsAgreed).await;
            }
            Then::LookAgain | Then::Later => {
                parcel.seal_later(now, &pauses);
            }
        }
    }

    /// Makes it a draft of its own, which the server does not have yet. When that cannot be written down, the
    /// server's copy is looked at again later. `copies` are versions that are in the other one if they are anywhere.
    async fn part(&mut self, id: DraftId, copies: Vec<i64>, now: Instant) -> bool {
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return false;
        };
        tracing::info!("a draft was changed or sent elsewhere; it becomes a new one");
        let parted = self.store.part_draft_from(id, account, new_key(), copies);
        if let Err(error) = parted.await {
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
        self.tell_of_another(notice, Mail::Draft(id)).await;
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
        let parcel = self.parcels.get(&id);
        let is_secret = parcel.is_some_and(|parcel| parcel.row.protection == Protection::Encrypted);
        let other = parcel.and_then(|parcel| parcel.other.clone());
        let refuse = |hub: &Self, problem| {
            hub.emit(WritingEvent::Notice(Notice::OtherNotDeleted {
                draft: id,
                problem,
            }));
        };
        let Some((other, server_id)) = other.and_then(|other| Some((other.clone(), other.id?)))
        else {
            return refuse(self, Problem::not_found());
        };
        let account = other.account;
        let client = match self.client(account) {
            Some(Ok(client)) => client,
            Some(Err(error)) => return refuse(self, Problem::from_provider(&error)),
            None => return refuse(self, Problem::no_account()),
        };
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.other = None;
        }
        self.tasks.spawn(async move {
            let thrown = drop_version(&client, &server_id, &other, is_secret).await;
            Report::OtherDropped(id, other, thrown)
        });
    }

    /// The other version is deleted, or it could not be, or it is another one by now: then the user is asked
    /// again.
    pub(super) async fn other_dropped(
        &mut self,
        id: DraftId,
        other: Other,
        result: Result<Thrown, Trouble>,
    ) {
        match result {
            Ok(Thrown::Done) => {
                self.wrote(other.account, DISCARDED);
                self.answer(id, OutboxTask::DropOtherVersion, Ok(()));
            }
            Ok(Thrown::Sent) => self.other_kept(id, true, None, Mail::Draft(id)).await,
            Ok(Thrown::Changed {
                at: changed_at,
                files,
            }) => {
                let Some(parcel) = self.parcels.get_mut(&id) else {
                    // The draft was thrown away meanwhile, and there is nothing to choose any more.
                    return self.other_kept(id, false, changed_at, Mail::None).await;
                };
                let notice = Notice::ChangedElsewhere {
                    draft: id,
                    subject: parcel.fields.subject.clone(),
                    still_draft: true,
                    changed_at,
                };
                parcel.other = Some(Other {
                    changed_at,
                    files: Some(files),
                    ..other
                });
                self.emit(WritingEvent::Notice(notice));
            }
            Err(error) => {
                tracing::info!(%error, "the other version of a draft could not be deleted");
                self.emit(WritingEvent::Notice(Notice::OtherNotDeleted {
                    draft: id,
                    problem: error.problem(),
                }));
            }
        }
    }

    /// What another device made of `id`, or of its other version, stays there. `mail` is what is written here beside it.
    async fn other_kept(
        &mut self,
        id: DraftId,
        was_sent: bool,
        changed_at: Option<Timestamp>,
        mail: Mail,
    ) {
        let fields = self.parcels.get(&id).map(|parcel| &parcel.fields);
        let subject = fields.map(|fields| fields.subject.clone());
        let subject = subject.unwrap_or_default();
        let notice = if fields.is_some_and(|fields| fields.is_past) {
            Notice::CopyKept {
                subject,
                was_sent,
                changed_at,
            }
        } else {
            Notice::OtherKept {
                draft: id,
                subject,
                was_sent,
                changed_at,
            }
        };
        self.tell_of_another(notice, mail).await;
    }

    async fn file_ended(&mut self, id: DraftId, end: End<M>, was_stopped: bool, now: Instant) {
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
        if matches!(trouble, Trouble::MayArrive) {
            return self.leave_behind(id, now).await;
        }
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
            if parcel.item.is_some() && matches!(trouble.remedy(), Remedy::None(_)) {
                return self.failed(id, FailureReason::Refused).await;
            }
            return self.troubled(id, &trouble, now).await;
        }
        parcel.uploads.remove(&file);
        parcel.faults.insert(file, fault);
        if parcel.item.is_some() {
            let reason = match fault {
                FileFault::TooLarge => FailureReason::TooLarge,
                FileFault::Damaged => FailureReason::FileDamaged,
                _ => FailureReason::AttachmentFailed,
            };
            self.failed(id, reason).await;
        }
    }

    /// A file that does not go along may still arrive in the server's copy, and nothing could stop it then: ours
    /// becomes a new draft, and that copy is thrown away with whatever comes.
    async fn leave_behind(&mut self, id: DraftId, now: Instant) {
        self.halt_work(id).await;
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return;
        };
        match self.store.move_draft(id, account, new_key()).await {
            Ok(left) => {
                if let Some(left) = left {
                    self.take_on(left).await;
                }
                self.reload(id).await;
            }
            Err(error) => self.troubled(id, &Trouble::from(error), now).await,
        }
    }

    /// Whether a message is in the outbox and nothing was asked for yet that sends it.
    pub(super) fn is_waiting(&self, id: DraftId) -> bool {
        let item = self.parcels.get(&id).and_then(|parcel| parcel.item);
        matches!(
            item.map(|item| item.state()),
            Some(State::Held { .. } | State::Queued(_))
        )
    }

    /// Ends what is done for a draft, for the server's copy is not its own any more.
    async fn halt_work(&mut self, id: DraftId) {
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.halt().await;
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
        if self.tell_of_order(id, None) {
            return;
        }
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
                if parcel.row.dropped {
                    parcel.tries = pauses.len();
                }
                if parcel.item.is_some() && !parcel.row.dropped {
                    self.failed(id, reason).await;
                }
            }
        }
    }

    /// Nothing sends it any more while my-mail runs, and it is to be written down. `false` when it is too late.
    fn refuse(&mut self, id: DraftId, reason: FailureReason) -> bool {
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return false;
        };
        let is_refused = parcel
            .item
            .as_mut()
            .is_some_and(|item| item.fail(reason).is_ok());
        if is_refused {
            parcel.end_seal();
            parcel.hold = None;
            parcel.pause = Pause::Nothing;
            parcel.unwritten = Some(Instant::now() + STORE_AGAIN);
        }
        is_refused
    }

    /// A message cannot be sent without the user.
    pub(super) async fn failed(&mut self, id: DraftId, reason: FailureReason) {
        if !self.refuse(id, reason) {
            return;
        }
        if self.write_item(id).await.is_err() {
            // The outbox still says that it is to be sent.
            self.withhold().await;
        }
        self.tell_failure(id, reason);
        self.look_for_damage(id);
    }

    /// Finds out which file a mail failed for when that is not known, as after a restart: only the reason is written down.
    pub(super) fn look_for_damage(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id).filter(|one| one.misses_damaged()) else {
            return;
        };
        let (store, files) = (self.store.clone(), parcel.row.files.clone());
        self.tasks.spawn(async move {
            let found = tokio::task::spawn_blocking(move || damaged(&store, &files)).await;
            Report::Damaged(id, found.unwrap_or_default())
        });
    }

    /// These files of a mail that failed for one are damaged.
    pub(super) fn damage_found(&mut self, id: DraftId, files: Vec<i64>) {
        if let Some(parcel) = self.parcels.get_mut(&id).filter(|one| one.misses_damaged()) {
            let there: Vec<_> = parcel.row.files.iter().map(|file| file.id).collect();
            let faults = files.into_iter().filter(|file| there.contains(file));
            parcel
                .faults
                .extend(faults.map(|file| (file, FileFault::Damaged)));
        }
    }

    fn tell_failure(&self, id: DraftId, reason: FailureReason) {
        if self.tell_of_order(id, Some(reason)) {
            return;
        }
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
                    files: parcel.files_of(reason),
                    missed: if parcel.is_partly_sent() {
                        parcel.who_has_it().1
                    } else {
                        Vec::new()
                    },
                },
            }));
        }
    }

    /// The message is out.
    async fn sent(&mut self, id: DraftId, now: Instant) {
        if let Some(parcel) = self.parcels.get(&id) {
            self.wrote(parcel.row.account, SENT);
        }
        if self.parcels.get(&id).is_none_or(|one| !one.is_order()) {
            self.emit(WritingEvent::Notice(Notice::Sent { draft: id }));
        }
        if self
            .parcels
            .get(&id)
            .is_some_and(|one| one.way == Way::Parcel)
        {
            // Where its copy is comes next, which is nothing the user waits for.
            return;
        }
        self.forget_sent(id, now).await;
    }

    async fn forget_sent(&mut self, id: DraftId, now: Instant) {
        let pauses = self.config.pauses;
        let parcel = self.parcels.get(&id);
        if parcel.is_some_and(|parcel| parcel.unwritten.is_some()) {
            // First that it was sent, and only then the last trace of it goes.
            return;
        }
        match self.store.delete_draft(id).await {
            Ok(()) => {
                let is_unsaid =
                    |one: &Parcel<M>| one.row.was_gone && one.told_gone == ToldGone::Nowhere;
                if self.parcels.get(&id).is_some_and(is_unsaid) {
                    self.tell_earlier_gone(id, id);
                }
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
                let way = self.way(row.account);
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.renew(row, way);
                }
            }
            Ok(None) => {
                if let Some(mut parcel) = self.parcels.remove(&id) {
                    parcel.halt().await;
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
                let way = self.way(row.account);
                self.parcels.insert(id, Parcel::new(row, way));
            }
            Ok(None) => {}
            Err(error) => tracing::error!(%error, "a draft of this computer cannot be read"),
        }
    }

    /// Ends what is done for a draft that goes to another account.
    pub(super) async fn halt(&mut self, id: DraftId) {
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.halt().await;
            parcel.go_on();
            parcel.lift();
        }
    }

    pub(super) async fn halt_account(&mut self, account: AccountId) {
        for parcel in self.parcels.values_mut() {
            if parcel.row.account == account {
                parcel.halt().await;
            }
        }
    }

    /// The account has another sign-in, or is at another server.
    pub(super) fn signed_in(&mut self, account: AccountId) {
        self.refused_outlets.remove(&account);
        self.giving_back.soon();
        for parcel in self.parcels.values_mut() {
            if parcel.row.account != account {
                continue;
            }
            parcel.stop_handing();
            if parcel.way == Way::Parcel && parcel.item.is_some() {
                // Whatever it waited for was said by the server there was.
                parcel.tries = 0;
                parcel.lift();
            }
            if parcel.pause == Pause::SignIn {
                parcel.lift();
                parcel.trouble = None;
            }
        }
    }

    /// The connection is back.
    pub(super) fn connected(&mut self) {
        let now = Instant::now();
        self.giving_back.soon();
        for parcel in self.parcels.values_mut() {
            parcel.look_soon(now);
            parcel.copy_soon(now);
            if parcel.waits_for_connection() || parcel.waits_since_reached() {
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
        self.is_hidden(id, touched, at).await;
        Ok(())
    }

    /// The draft `id` is written down as one that was thrown away, which `touched` the lists, and is deleted at `at`.
    pub(super) async fn is_hidden(&mut self, id: DraftId, touched: Touched, at: Instant) {
        self.lists_changed(touched);
        self.take_on(id).await;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.end_seal();
            parcel.discard_at = Some(at);
            parcel.go_on();
        }
    }

    pub(super) async fn undo_discard(&mut self, id: DraftId, compose: Option<ComposeId>) {
        let result = self.bring_back(id).await;
        let is_draft = self
            .parcels
            .get(&id)
            .is_some_and(|parcel| parcel.item.is_none());
        match (compose, result) {
            (Some(compose), Ok(())) if is_draft => self.open_draft(compose, id),
            (Some(compose), Err(problem)) => {
                self.emit(WritingEvent::NotOpened { compose, problem });
            }
            (Some(compose), Ok(())) => {
                // It is back in the outbox, which has no window.
                let how = Closed::Nothing;
                self.emit(WritingEvent::Closed { compose, how });
            }
            (None, result) => self.answer(id, OutboxTask::UndoDiscard, result),
        }
    }

    async fn bring_back(&mut self, id: DraftId) -> Result<(), Problem> {
        let is_there = self.parcels.get(&id).is_some_and(|parcel| {
            let job = parcel.job.as_ref();
            parcel.row.dropped && job.is_none_or(|job| job.what != What::Discard)
        });
        if !is_there {
            return Err(Problem::not_found());
        }
        let back = self.store.drop_draft(id, false).await;
        let touched = back.map_err(|error| match error {
            // The people hear of it from another mail, or the user left it at that: this one stays away.
            StoreError::Overtaken { .. } => Problem::not_found(),
            error => Problem::from_store(&error),
        })?;
        self.lists_changed(touched);
        self.reload(id).await;
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        // Also when it could not be read again: it would be deleted.
        parcel.row.dropped = false;
        parcel.discard_at = None;
        Ok(())
    }

    /// Tells what became of a command that no window hears of.
    pub(super) fn answer(&self, draft: DraftId, to: OutboxTask, result: Result<(), Problem>) {
        if let Err(problem) = &result {
            tracing::warn!(?to, reason = ?problem.reason, "a command about a message was not done");
        }
        self.emit(WritingEvent::Answered { draft, to, result });
    }

    // ----- The outbox -----

    /// The user pressed Send, and the draft is stored. It goes without the files that are `unused`.
    pub(super) async fn put_in_outbox(
        &mut self,
        id: DraftId,
        unused: &[i64],
    ) -> Result<(), Problem> {
        let undo = self.undo_window();
        let time_to_undo = self.time_to_undo(undo);
        self.prepare_to_withhold().await;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return Err(Problem::not_found());
        };
        let waits = parcel.waits_for_files();
        let now = Timestamp::now();
        let item = OutboxItem::new(now, undo, waits);
        parcel.item = Some(item);
        parcel.agreed = Some(parcel.agreed_without(unused));
        parcel.queued_at = now;
        let unwritten = parcel.unwritten;
        parcel.quiet = false;
        parcel.looked = false;
        parcel.leave.sent = false;
        parcel.partings = 0;
        parcel.told = None;
        #[cfg(test)]
        self.config.outbox_gate.pass().await;
        if let Err(problem) = self.write_item(id).await {
            if let Some(parcel) = self.parcels.get_mut(&id) {
                (parcel.item, parcel.agreed) = (None, None);
                parcel.unwritten = unwritten;
            }
            return Err(problem);
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.go_on();
            parcel.hold = (!waits && matches!(item.state(), State::Held { .. }))
                .then(|| Instant::now() + time_to_undo);
        }
        Ok(())
    }

    /// Something came for a mail that was just put in the outbox: it is a draft again. What the store refuses is
    /// offered to it again, and noted beside it until then.
    pub(super) async fn take_out(&mut self, id: DraftId) {
        let result = self.store.leave_outbox(id).await;
        self.giving_back.soon();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.is_out();
        if let Err(error) = result {
            tracing::error!(%error, "a mail could not be taken out of the outbox again");
            parcel.unwritten = Some(Instant::now() + STORE_AGAIN);
            self.withhold().await;
        }
    }

    /// The pictures `files` of a message that has just been put in the outbox are not in its text. They were not
    /// agreed to, so it does not go with them whatever happens here.
    pub(super) async fn leave_behind_unused(&mut self, id: DraftId, files: Vec<i64>) {
        for file in &files {
            self.stop_file(id, *file);
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let (Some(mut item), Some(mut agreed)) = (parcel.item, parcel.agreed.clone()) else {
            return;
        };
        agreed.files.retain(|file| !files.contains(file));
        // The time to undo begins when they are gone.
        item.set_uploads_pending(true);
        let row = write_outbox(&item, parcel.queued_at, agreed.clone());
        if let Err(error) = self.store.write_outbox_without(id, row, files).await {
            tracing::error!(%error, "the unused pictures could not be taken out of a message");
            return self.failed(id, FailureReason::NotAsAgreed).await;
        }
        (parcel.item, parcel.agreed, parcel.hold) = (Some(item), Some(agreed), None);
        self.reload(id).await;
    }

    /// The same for the messages that wait since before this start, when my-mail ended before it was done.
    pub(super) async fn leave_behind_known(&mut self) {
        let ids: Vec<_> = self.parcels.keys().copied().collect();
        for id in ids {
            let parcel = self.parcels.get(&id);
            let files = parcel.map(Parcel::unused_pictures).unwrap_or_default();
            if self.is_waiting(id) && !files.is_empty() {
                self.leave_behind_unused(id, files).await;
            }
        }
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
        if parcel.is_order() {
            // Nobody wrote it, so there is nothing to write on.
            return self.emit(not_opened(Problem::not_found()));
        }
        let Some(mut item) = parcel.item else {
            return self.open_draft(compose, id);
        };
        let (account, way) = (parcel.row.account, parcel.way);
        if self.own(account).is_none() {
            // It could not be opened, and would be a draft without the user having seen it.
            return self.emit(not_opened(Problem::no_account()));
        }
        let state = item.state();
        // What was sealed can go no more, and what was written is all there is. It becomes another message, which the user was told.
        let is_lost = state == State::Failed(FailureReason::NotAsAgreed) && parcel.is_in_doubt();
        // Somebody has it already: the rest goes too, or is deleted.
        if parcel.is_partly_sent() || item.take_back().is_err() {
            return self.emit(WritingEvent::Notice(Notice::TooLate { draft: id }));
        }
        if let Err(problem) = self.settled(id).await {
            return self.emit(not_opened(problem));
        }
        let left = if is_lost {
            let parted = self.store.part_from_outbox(id, new_key()).await;
            parted.map(|_| ())
        } else {
            self.store.leave_outbox(id).await
        };
        self.giving_back.soon();
        if let Err(error) = left {
            tracing::error!(%error, "a message could not be taken out of the outbox");
            return self.emit(not_opened(Problem::from_store(&error)));
        }
        if state == State::Failed(FailureReason::GoneFromServer) {
            // The user has seen that. Its other versions are its own, and go with it.
            if let Err(error) = self.gone_is_known(id).await {
                // It is said once more.
                tracing::error!(%error, "it could not be written down that the user was told");
            }
        } else if way == Way::ServerDraft
            && matches!(
                state,
                State::Failed(FailureReason::SentElsewhere | FailureReason::DeletedElsewhere)
            )
        {
            // The user has seen what became of the other: this is a new draft from here on. Where every version is a message of its own,
            // those that are there are this draft's.
            if let Err(error) = self.store.part_draft(id, account, new_key()).await {
                // It is parted when it is saved, too.
                tracing::error!(%error, "a draft could not be parted from the one it was");
            }
            self.reload(id).await;
        } else if is_lost {
            self.reload(id).await;
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.end_look();
            parcel.is_out();
        }
        self.open_draft(compose, id);
    }

    pub(super) fn look_again(&mut self, id: DraftId) {
        if self.parcels.get(&id).is_some_and(Parcel::is_in_doubt) {
            let result = self.search_again(id);
            return self.answer(id, OutboxTask::Look, result);
        }
        let unsure = self.parcels.get_mut(&id).filter(|parcel| {
            matches!(
                parcel.item.map(|item| item.state()),
                Some(State::Unknown(_))
            )
        });
        let result = match unsure {
            Some(parcel) => {
                parcel.looked = false;
                parcel.go_on();
                Ok(())
            }
            None => Err(Problem::not_found()),
        };
        self.answer(id, OutboxTask::Look, result);
    }

    pub(super) async fn send_again(&mut self, id: DraftId) {
        let result = self.again(id).await;
        self.answer(id, OutboxTask::SendAgain, result);
    }

    async fn again(&mut self, id: DraftId) -> Result<(), Problem> {
        self.settled(id).await?;
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        // The text or a file may still be on its way from before the failure; that goes on beside it.
        let mut item = parcel.item.ok_or_else(Problem::not_found)?;
        if parcel.locked.is_some() {
            // It waits, and is tried at once.
            parcel.go_on();
            return Ok(());
        }
        let leave = match item.state() {
            // The user was told that it may arrive twice.
            State::Unknown(_) => Leave::ALL,
            State::Failed(FailureReason::DeletedElsewhere) => Leave {
                sent: false,
                deleted: true,
            },
            _ => Leave::default(),
        };
        // The user was told that the draft is not there any more.
        let was_gone = item.state() == State::Failed(FailureReason::GoneFromServer);
        // What was sealed is not what was written down any more.
        let is_damaged = item.state() == State::Failed(FailureReason::NotAsAgreed);
        if is_damaged && (parcel.may_be_out() || parcel.is_partly_sent()) {
            // Another one would be a mail of its own.
            return Err(Problem::from_store(&StoreError::MayBeOut { draft: id }));
        }
        if parcel.row.dropped || item.send_again().is_err() || !parcel.end_look() {
            return Err(Problem::not_found());
        }
        if was_gone {
            // The versions that are gone are forgotten already. Others go with the draft once it is sent.
            if let Err(error) = self.gone_is_known(id).await {
                if let Some(parcel) = self.parcels.get_mut(&id) {
                    parcel.looked = false;
                }
                return Err(Problem::from_store(&error));
            }
        }
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        // What the server has is compared once more before anything is sent. What was sealed here goes as it is.
        if parcel.way == Way::ServerDraft
            && let Err(error) = self.store.renew_draft(id).await
        {
            parcel.looked = false;
            return Err(Problem::from_store(&error));
        }
        self.reload(id).await;
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        // It goes as it was agreed to: files the user did not want along are taken out now.
        let files = parcel.refused_files();
        item.set_uploads_pending(parcel.waits_for_files() || !files.is_empty());
        let agreed = parcel.agreed_without(&files);
        let row = write_outbox(&item, parcel.queued_at, agreed.clone());
        let parcels = &parcel.row.parcels;
        // Its parcels go once more; of something else there will be others.
        let is_sealed = !is_damaged
            && files.is_empty()
            && !parcels.is_empty()
            && parcels.iter().all(|one| one.made_of == agreed);
        if !is_sealed && parcel.is_partly_sent() {
            // What is left of it could only go as another mail.
            return Err(Problem::from_store(&StoreError::MayBeOut { draft: id }));
        }
        let written = if is_sealed {
            self.store.send_parcels_again(id, row).await
        } else {
            self.store.write_outbox_without(id, row, files).await
        };
        match written {
            Ok(true) => {}
            Ok(false) => return Err(Problem::not_found()),
            Err(error) => {
                tracing::error!(%error, "the outbox could not be written");
                parcel.looked = false;
                return Err(Problem::from_store(&error));
            }
        }
        (parcel.item, parcel.agreed) = (Some(item), Some(agreed));
        parcel.unwritten = None;
        parcel.faults.clear();
        self.reload(id).await;
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        parcel.leave = leave;
        parcel.partings = 0;
        parcel.quiet = false;
        (parcel.search, parcel.looked_at) = (None, None);
        parcel.go_on();
        Ok(())
    }

    pub(super) async fn was_sent(&mut self, id: DraftId) {
        let result = self.take_as_sent(id).await;
        self.answer(id, OutboxTask::WasSent, result);
    }

    async fn take_as_sent(&mut self, id: DraftId) -> Result<(), Problem> {
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        let mut item = parcel.item.ok_or_else(Problem::not_found)?;
        if item.state() == State::Failed(FailureReason::SentElsewhere) {
            // A draft of its own that was made of it meanwhile goes too; the sent one stays.
            return self.throw_away(id, Instant::now()).await;
        }
        let is_asked = parcel.is_in_doubt() || matches!(item.state(), State::Unknown(_));
        if parcel.row.dropped || !is_asked || item.dismiss().is_err() || !parcel.end_look() {
            return Err(Problem::not_found());
        }
        if !parcel.row.parcels.is_empty() {
            return self.take_sealed_as_sent(id, item).await;
        }
        if let Err(error) = self.store.delete_draft(id).await {
            parcel.looked = false;
            return Err(Problem::from_store(&error));
        }
        self.parcels.remove(&id);
        Ok(())
    }

    /// The files are taken off the server's copy, too, and only then does the check before the sending find it as
    /// it is here ([`server_draft::Courier::check`]). When that cannot be done nothing goes, and the user is told.
    pub(super) async fn send_without_files(&mut self, id: DraftId, named: &[SafeFileName]) {
        let too_late = WritingEvent::Notice(Notice::TooLate { draft: id });
        let Some(parcel) = self.parcels.get_mut(&id) else {
            // It has just gone.
            return self.emit(too_late);
        };
        let Some(mut item) = parcel.item else {
            return self.answer(id, OutboxTask::SendWithoutFiles, Err(Problem::not_found()));
        };
        if !parcel.may_leave_out() {
            return self.emit(too_late);
        }
        if parcel.may_be_out() || parcel.is_partly_sent() {
            // With its files. Another one beside it would be a mail of its own.
            let problem = Problem::from_store(&StoreError::MayBeOut { draft: id });
            return self.answer(id, OutboxTask::SendWithoutFiles, Err(problem));
        }
        parcel.end_seal();
        let is_failed = matches!(item.state(), State::Failed(_));
        let files = parcel.left_out(named);
        let agreed = parcel.agreed_without(&files);
        if !is_failed {
            // The time to undo begins when they are gone.
            item.set_uploads_pending(true);
        }
        let row = write_outbox(&item, parcel.queued_at, agreed.clone());
        if let Err(error) = self.store.write_outbox_without(id, row, files).await {
            tracing::error!(%error, "the files could not be taken out of a message");
            // That they are not to go is agreed all the same, and written down as soon as that can be done.
            parcel.agreed = Some(agreed);
            if is_failed {
                parcel.unwritten = Some(Instant::now() + STORE_AGAIN);
                self.withhold().await;
                let problem = Problem::from_store(&error);
                return self.answer(id, OutboxTask::SendWithoutFiles, Err(problem));
            }
            // It would go with them, and says that it failed.
            return self.failed(id, FailureReason::AttachmentFailed).await;
        }
        (parcel.item, parcel.agreed) = (Some(item), Some(agreed));
        parcel.unwritten = None;
        self.reload(id).await;
        if is_failed {
            let result = self.again(id).await;
            return self.answer(id, OutboxTask::SendWithoutFiles, result);
        }
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.stop_file();
            parcel.hold = None;
            parcel.cleared = None;
            parcel.go_on();
        }
        self.answer(id, OutboxTask::SendWithoutFiles, Ok(()));
    }

    pub(super) async fn delete_unsent(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id) else {
            // It has just gone.
            return self.emit(WritingEvent::Notice(Notice::TooLate { draft: id }));
        };
        let state = parcel.item.map(|item| item.state());
        let is_sending = matches!(
            parcel.job,
            Some(Job {
                what: What::Send(_),
                ..
            })
        );
        let is_gone = matches!(state, None | Some(State::Sending(_) | State::Sent));
        if is_sending || (is_gone && !parcel.is_copy_missing()) {
            self.emit(WritingEvent::Notice(Notice::TooLate { draft: id }));
            return;
        }
        let until = Instant::now() + self.config.undo_discard;
        let result = self.throw_away(id, until).await;
        self.answer(id, OutboxTask::DeleteUnsent, result);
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
                    is_about_meeting: parcel.is_order(),
                })
            })
            // Nobody wrote one about a meeting: it is there when somebody has to do something about it.
            .filter(|message| !message.is_about_meeting || message.needs_you())
            .collect();
        messages.sort_by_key(|message| (!message.needs_you(), message.queued_at, message.draft));
        messages
    }

    /// Says how long a message can be taken back, and what it waits for.
    pub(super) fn tell_notices(&mut self, now: Instant) {
        let offline = self.is_offline();
        let mut notices = Vec::new();
        for parcel in self.parcels.values_mut() {
            let mut notice = parcel.notice(offline, now);
            if notice.is_none() && !parcel.row.dropped && parcel.item.is_some() {
                notice = parcel.told.as_ref().and_then(Notice::at_the_end);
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

impl<M: Mailbox> Hub<M> {
    /// What encrypts the drafts of `account`.
    pub(super) fn closer(&self, account: AccountId) -> Option<super::closing::Closer> {
        let address = self.own(account)?.sender.address.address().to_string();
        closer_of(&self.store, self.protects.as_ref(), address)
    }

    /// Whether a mail waits to be signed or encrypted, for which our key is needed.
    pub(super) fn is_sealing_protected(&self) -> bool {
        self.parcels.values().any(|parcel| {
            parcel.item.is_some_and(|item| item.is_open())
                && parcel.row.protection != Protection::None
                && !parcel.is_made()
        })
    }

    /// Whether an encrypted draft still has to go to its server, for which our key is needed. Not while the server was found to take none.
    pub(super) fn is_saving_encrypted(&self) -> bool {
        self.parcels.values().any(|parcel| {
            parcel.row.protection == Protection::Encrypted
                && parcel.item.is_none()
                && !parcel.row.dropped
                && !parcel.is_only_here()
                && parcel.needs_text()
        })
    }

    /// Something about our keys changed, or one was opened: whatever waits for that is tried at once.
    pub(super) fn keys_changed(&mut self) {
        self.closed_for.has_news();
        for parcel in self.parcels.values_mut() {
            if parcel.locked.is_some() {
                parcel.go_on();
            }
            if parcel.row.protection == Protection::Encrypted && parcel.item.is_none() {
                parcel.saving.go_on();
            }
        }
    }
}
