//! The files of Microsoft's events.
//!
//! Attaching tells nobody, and the invited get a file only with the next update of the event. So files go up **before** anybody is
//! invited or told of anything, and whoever is invited already gets an update afterwards, even when nothing but the files changed.
//!
//! What the server refuses leaves nothing behind: a new event goes again, unless somebody is invited or works with it by then, and one
//! that was there keeps the files it had. So files are taken off **last**, once everything else is written; the invited hear of that with
//! one more update.
//!
//! Nothing is remembered of an upload that was cut off. What is there is asked for before each one: a file with the same name and the same
//! bytes is the same file. So a call can be made again at any point, and also after the user changed it.

use std::collections::HashSet;
use std::pin::Pin;
use std::task::{Context, Poll};

use my_mail_graph::{
    AccessTokens, Attachment, AttachmentId, AttachmentKind, AttachmentUpload, CalendarPlace,
    ChangeOutcome, DownloadError as GraphDownloadError, DownloadProgress as GraphProgress,
    EventChanges, EventDeletion, EventDraft, EventId, EventRecord as Record, GraphError, Invitee,
    NewAttachment, TransactionId,
};
use my_mail_model::{
    EventFile, EventOutcome, EventSeen, FileAt, FilesWish, Kept, OccurrenceKey, RemoteId,
    SafeFileName, Told, WholeLosses,
};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWrite;

use super::cut::is_ours;
use super::{Microsoft, place, told};
use crate::calendar::Attempt;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::files::{Carried, named};
use crate::error::ErrorKind;
use crate::reading::{DownloadError, DownloadProgress};

/// Where a server stopped taking files.
enum Stopped {
    /// It will never take one of them.
    ForGood(Refusal),
    /// Anything else: the call is made again.
    ForNow(CalendarError),
}

impl From<GraphError> for Stopped {
    fn from(error: GraphError) -> Self {
        Self::ForGood(match error {
            GraphError::AttachmentRead(_) => Refusal::FileGone,
            GraphError::TooLarge(_) | GraphError::AttachmentTooLarge { .. } => Refusal::TooLarge,
            GraphError::QuotaExceeded(_) => Refusal::QuotaExceeded,
            GraphError::AccessDenied(_) | GraphError::Rejected(_) | GraphError::InvalidInput(_) => {
                Refusal::FileRefused
            }
            other => return Self::ForNow(other.into()),
        })
    }
}

impl From<Stopped> for CalendarError {
    fn from(stopped: Stopped) -> Self {
        match stopped {
            Stopped::ForGood(refusal) => refusal.into(),
            Stopped::ForNow(error) => error,
        }
    }
}

/// Whether the server refused this very step, so that what was done for it is taken back. A step nobody knows the outcome of is none: it is
/// looked at again.
pub(super) fn ends_it(error: &CalendarError) -> bool {
    error.is_about_the_call() && error.kind() != ErrorKind::OutcomeUnknown
}

/// What refusing to look at something, or to take it back, comes to: it is still there, so that must not be told as if nothing had been made.
pub(super) fn in_doubt(error: impl Into<CalendarError>) -> CalendarError {
    let error = error.into();
    if ends_it(&error) {
        CalendarError::NotSeen
    } else {
        error
    }
}

/// What came of attaching files.
#[derive(Default)]
struct Attached {
    /// What was there before.
    before: Vec<Attachment>,
    /// Those of them that are the wished files, by id: an earlier try attached them, or somebody had.
    wished: HashSet<String>,
    /// The names of those that were attached now.
    new: Vec<SafeFileName>,
}

impl Attached {
    fn is_wished(&self, there: &Attachment) -> bool {
        self.wished.contains(there.id.as_str())
    }
}

/// The files that are to go from an event.
struct Leaving {
    ids: Vec<AttachmentId>,
    /// Every file the user took out is among them, or is gone.
    is_all: bool,
}

/// A change with files on its way.
struct Round<'a> {
    place: &'a CalendarPlace,
    id: &'a EventId,
    wish: &'a FilesWish,
    attached: Attached,
    leaving: Leaving,
    /// People are invited.
    is_heard_of: bool,
    is_again: bool,
}

/// How far a change with files is, once what is to change besides them was written or there was nothing.
#[derive(Clone, Copy)]
struct Stage {
    /// The change is in the event.
    is_written: bool,
    /// It was written after the files came, and everybody got them with it.
    has_told_of_files: bool,
    is_as_wished: bool,
}

impl Stage {
    /// Nothing was written now: there was nothing to write, or `is_written` by an earlier try.
    const fn of(is_written: bool) -> Self {
        Self {
            is_written,
            has_told_of_files: false,
            is_as_wished: true,
        }
    }
}

enum Written {
    Done(Stage),
    Stopped(EventOutcome),
}

/// Where a file is in a series that was taken out of the list of one of its meetings.
enum Found<'a> {
    At(&'a Attachment),
    /// It looks as if an earlier try took it off.
    Removed,
    /// The series has none that is certainly this one.
    Nowhere,
}

/// Looks for a file by its name, its size and its place among those like it, where there are as many of them as at the meeting.
fn found<'a>(wish: &FilesWish, id: &RemoteId, attached: &'a Attached, is_again: bool) -> Found<'a> {
    let Some(file) = wish.known.iter().find(|file| file.id == *id) else {
        return Found::Nowhere;
    };
    let is_like = |there: &&Attachment| {
        let there = Some(*there)
            .filter(|there| !there.is_inline)
            .and_then(shown);
        there.is_some_and(|there| there.name.as_str() == file.name && there.size == file.size)
    };
    let all: Vec<&Attachment> = attached.before.iter().filter(is_like).collect();
    // What an earlier try attached is not what the user saw.
    let old: Vec<&Attachment> = all
        .iter()
        .copied()
        .filter(|there| !attached.is_wished(there))
        .collect();
    let leaving = wish.remove.iter().filter(|id| {
        let one = wish.known.iter().find(|known| known.id == **id);
        one.is_some_and(|one| one.is_like(file))
    });
    let at = |files: &[&'a Attachment]| files.get(file.place).copied();
    if old.len() == file.of {
        at(&old).map_or(Found::Nowhere, Found::At)
    } else if is_again && old.len() + leaving.count() == file.of {
        Found::Removed
    } else if all.len() == file.of {
        at(&all).map_or(Found::Nowhere, Found::At)
    } else {
        Found::Nowhere
    }
}

/// Takes bytes and keeps only their sum.
#[derive(Default)]
struct Sum(Sha256);

impl AsyncWrite for Sum {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.0.update(bytes);
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

/// An attachment as the user sees it. One Outlook has beside the file, a message or a meeting, is only named.
fn shown(one: &Attachment) -> Option<EventFile> {
    Some(EventFile {
        id: one.id.as_str().parse().ok()?,
        name: if one.name.trim().is_empty() {
            named(&one.name)
        } else {
            one.file_name()
        },
        size: Some(one.size),
        at: match one.kind {
            AttachmentKind::File => FileAt::There,
            AttachmentKind::Item | AttachmentKind::Link | AttachmentKind::Other => {
                FileAt::Elsewhere
            }
        },
    })
}

impl<M: AccessTokens> Microsoft<M> {
    /// The event whose files are meant. `None` when the series has no such occurrence.
    async fn with_files(
        &self,
        place: &CalendarPlace,
        seen: &EventSeen,
        kept: Option<&Kept>,
    ) -> Result<Option<EventId>, CalendarError> {
        let id = EventId::from_stored(seen.id.as_str()).ok_or(Refusal::Kept)?;
        let Some(key) = seen.occurrence else {
            return Ok(Some(id));
        };
        let known = kept.and_then(|kept| Record::from_stored(kept.as_str()).ok());
        if known.is_some_and(|known| {
            known.event.id == id && known.event.kind != my_mail_graph::EventKind::Series
        }) {
            return Ok(Some(id));
        }
        let one = self.occurrence_of(place, &id, key).await?;
        Ok(one.map(|one| one.event.id))
    }

    pub(in crate::calendar) async fn files(
        &self,
        calendar: &RemoteId,
        seen: &EventSeen,
        kept: Option<&Kept>,
    ) -> Result<Vec<EventFile>, CalendarError> {
        let place = place(calendar)?;
        let Some(event) = self.with_files(&place, seen, kept).await? else {
            return Ok(Vec::new());
        };
        let all = self.client.event_attachments(&place, &event).await?;
        Ok(all
            .iter()
            .filter(|one| !one.is_inline)
            .filter_map(shown)
            .collect())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "as `Calendars::save_event_file` has them"
    )]
    pub(in crate::calendar) async fn save_file<W: AsyncWrite + Unpin + Send>(
        &self,
        calendar: &RemoteId,
        seen: &EventSeen,
        kept: Option<&Kept>,
        file: &RemoteId,
        to: &mut W,
        limit: u64,
        mut progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<Option<u64>, DownloadError> {
        let (Ok(place), Some(file)) = (place(calendar), AttachmentId::from_stored(file.as_str()))
        else {
            return Ok(None);
        };
        let event = match self.with_files(&place, seen, kept).await {
            Ok(Some(event)) => event,
            Err(CalendarError::Graph(error)) => return Err(DownloadError::Provider(error.into())),
            // What was kept of it, or its name, makes no sense here.
            Ok(None) | Err(_) => return Ok(None),
        };
        let told = |now: GraphProgress| {
            progress(DownloadProgress {
                received: now.received,
                total: now.total,
            });
        };
        let saved = self
            .client
            .download_event_attachment(&place, &event, &file, to, limit, told)
            .await;
        match saved {
            Ok(size) => Ok(Some(size)),
            Err(GraphDownloadError::Graph(error))
                if ErrorKind::from(error.kind()) == ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(GraphDownloadError::Graph(error)) => Err(DownloadError::Provider(error.into())),
            Err(GraphDownloadError::TooLarge { limit }) => Err(DownloadError::TooLarge { limit }),
            Err(GraphDownloadError::Write(error)) => Err(DownloadError::Write(error)),
            // The crate may add reasons.
            Err(other) => Err(DownloadError::Write(std::io::Error::other(other))),
        }
    }

    /// Whether `there` is this file, by its bytes. One that is gone meanwhile is not.
    async fn is_it(
        &self,
        place: &CalendarPlace,
        event: &EventId,
        there: &Attachment,
        file: &Carried,
    ) -> Result<bool, GraphError> {
        let mut sum = Sum::default();
        let read = self.client.download_event_attachment(
            place,
            event,
            &there.id,
            &mut sum,
            file.file.size,
            |_| {},
        );
        match read.await {
            Ok(size) => {
                Ok(size == file.file.size && sum.0.finalize().as_slice() == file.file.sha256)
            }
            Err(GraphDownloadError::Graph(error))
                if ErrorKind::from(error.kind()) != ErrorKind::NotFound =>
            {
                Err(error)
            }
            // It is longer, or gone.
            Err(_) => Ok(false),
        }
    }

    /// Sees to it that an event has these files. When one is refused for good, those attached here are taken off again.
    async fn attach_files(
        &self,
        place: &CalendarPlace,
        event: &EventId,
        files: &[Carried],
    ) -> Result<Attached, Stopped> {
        if files.is_empty() {
            return Ok(Attached::default());
        }
        let mut attached = Attached {
            before: self.client.event_attachments(place, event).await?,
            ..Attached::default()
        };
        let mut missing = Vec::new();
        for file in files {
            let name = SafeFileName::new(&file.file.name);
            let mut is_there = false;
            for there in &attached.before {
                if there.kind == AttachmentKind::File
                    && !attached.is_wished(there)
                    && there.file_name() == name
                    && self.is_it(place, event, there, file).await?
                {
                    attached.wished.insert(there.id.as_str().to_owned());
                    is_there = true;
                    break;
                }
            }
            if !is_there {
                attached.new.push(name);
                missing.push(file);
            }
        }
        for file in missing {
            if let Err(stopped) = self.attach(event, file).await {
                if matches!(stopped, Stopped::ForGood(_)) {
                    // What is left on it has to go before anybody hears that it failed.
                    let taken = self.take_off(place, event, &attached).await;
                    if let Err(error) = taken.map_err(CalendarError::from) {
                        // One that has to stay changes nothing about why this one can't come.
                        let is_over = ends_it(&error) && error.kind() != ErrorKind::NotFound;
                        if !is_over {
                            return Err(Stopped::ForNow(error));
                        }
                    }
                }
                return Err(stopped);
            }
        }
        Ok(attached)
    }

    async fn attach(&self, event: &EventId, one: &Carried) -> Result<(), Stopped> {
        let new = NewAttachment {
            name: one.file.name.clone(),
            media_type: None,
            size: one.file.size,
            content_id: None,
        };
        let mut upload = AttachmentUpload::for_event(event.clone(), new)?;
        let mut source = tokio::fs::File::open(&one.from)
            .await
            .map_err(|_| Stopped::ForGood(Refusal::FileGone))?;
        let attached = self
            .client
            .attach(&mut upload, &mut source, |_| {}, std::future::pending());
        attached.await?;
        Ok(())
    }

    /// Takes off what was attached just now.
    async fn take_off(
        &self,
        place: &CalendarPlace,
        event: &EventId,
        attached: &Attached,
    ) -> Result<(), GraphError> {
        if attached.new.is_empty() {
            return Ok(());
        }
        for there in self.client.event_attachments(place, event).await? {
            let is_new = !attached.before.iter().any(|known| known.id == there.id);
            if is_new && attached.new.contains(&there.file_name()) {
                self.client
                    .remove_event_attachment(event, &there.id)
                    .await?;
            }
        }
        Ok(())
    }

    /// Gives a new event, which has nobody yet, its files, and then invites its people.
    pub(super) async fn attach_and_invite(
        &self,
        place: &CalendarPlace,
        event: &EventId,
        files: &[Carried],
        people: &[Invitee],
    ) -> Result<Record, CalendarError> {
        self.attach_files(place, event, files).await?;
        let gone = || CalendarError::from(GraphError::CheckAgain);
        let now = self.client.whole_event(place, event).await?;
        let now = now.ok_or_else(gone)?;
        let invites = EventChanges {
            people: Some(people.to_vec()),
            ..EventChanges::default()
        };
        if people.is_empty() || invites.are_in(&now) {
            return Ok(now);
        }
        match self.client.change_event(place, &now, &invites).await? {
            ChangeOutcome::Changed(now) => Ok(*now),
            ChangeOutcome::ChangedElsewhere(_) | ChangeOutcome::Gone => Err(gone()),
        }
    }

    /// A new event with files: it is made without its people, gets the files, and then they are invited.
    pub(super) async fn create_with_files(
        &self,
        place: &CalendarPlace,
        (new, changes): (&EventDraft, &EventChanges),
        transaction: &TransactionId,
        files: &[Carried],
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let quiet = new.without_people();
        let there = match attempt {
            Attempt::First => None,
            Attempt::Again => {
                self.client
                    .settle_new_event(place, &quiet, transaction)
                    .await?
            }
        };
        let was_there = there.is_some();
        let made = match there {
            Some(there) => there,
            None => self.client.create_event(place, &quiet, transaction).await?,
        };
        let is_told = told(!new.people.is_empty());
        let invites = EventChanges {
            people: Some(new.people.clone()),
            ..EventChanges::default()
        };
        if !new.people.is_empty() && invites.are_in(&made) {
            // An earlier try did all of it: they are invited last.
            return Ok(self.done(&made, is_told, changes.are_in(&made)));
        }
        let id = &made.event.id;
        match self.attach_and_invite(place, id, files, &new.people).await {
            Ok(now) => Ok(self.done(&now, is_told, changes.are_in(&now))),
            Err(error) if ends_it(&error) => {
                self.give_up_new(place, (new, changes), id, was_there, error)
                    .await
            }
            Err(error) => Err(error),
        }
    }

    /// Something of a new event was refused for good. It is deleted again, and that is told, when it is still what was made and has nobody.
    /// Otherwise it stays: an earlier try can have invited its people without hearing of it, and somebody can work with it already. They would
    /// get a cancellation, or lose what they did.
    async fn give_up_new(
        &self,
        place: &CalendarPlace,
        (new, changes): (&EventDraft, &EventChanges),
        id: &EventId,
        was_there: bool,
        refused: CalendarError,
    ) -> Result<EventOutcome, CalendarError> {
        let now = self.client.whole_event(place, id).await;
        let Some(now) = now.map_err(in_doubt)? else {
            return Err(refused);
        };
        let is_free = !now.has_people() && (!was_there || is_ours(&new.without_people(), &now));
        if is_free && self.delete_uninvited(place, id).await.map_err(in_doubt)? {
            return Err(refused);
        }
        // Who was invited by which try, nobody can say: that is all there is to say of its guests. A file that was refused is missing.
        let told = if new.people.is_empty() {
            Told::Nobody
        } else {
            Told::Unknown
        };
        // Whatever else is not as it was made was written by somebody else: a later change of the user's must not go over that unasked.
        let wished = EventChanges {
            people: None,
            ..changes.clone()
        };
        let is_as_wished = refused.refusal().is_none() && wished.are_in(&now);
        Ok(self.done(&now, told, is_as_wished))
    }

    /// Deletes an event nobody is invited to. False when somebody is by now: then nothing was done.
    async fn delete_uninvited(
        &self,
        place: &CalendarPlace,
        id: &EventId,
    ) -> Result<bool, GraphError> {
        let deletion = match self.client.delete_event(place, id).await? {
            EventDeletion::NotKnown => self.client.delete_series_anyway(place, id).await?,
            deletion => deletion,
        };
        Ok(matches!(deletion, EventDeletion::Deleted))
    }

    /// A change that is about files too. The new ones come first, then the rest is written, and only once that is in go those the user took
    /// out: whatever is refused, the event has its old files. `is_heard_of`: people are invited, who get the files with an update.
    pub(super) async fn change_with_files(
        &self,
        place: &CalendarPlace,
        known: &Record,
        changes: EventChanges,
        (wish, files, agreed): (&FilesWish, &[Carried], &WholeLosses),
        is_heard_of: bool,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        let id = &known.event.id;
        let Some(now) = self.client.whole_event(place, id).await? else {
            return Ok(EventOutcome::Gone);
        };
        let is_there = !changes.is_empty() && changes.are_in(&now);
        // That it has files, or none any more, can be an earlier try's doing.
        let mut like_known = now.clone();
        like_known.has_attachments = known.has_attachments;
        let is_same = known.change_key.is_some() && known.change_key == now.change_key;
        if !is_same && !is_there && known.was_changed_in(&like_known) {
            return Ok(EventOutcome::ChangedElsewhere(self.news(&now)));
        }
        if !is_there
            && known.event.kind == my_mail_graph::EventKind::Series
            && (changes.time.is_some() || changes.rule.is_some())
            && let Some(news) = Box::pin(self.unseen_losses(place, known, agreed)).await?
        {
            return Ok(EventOutcome::WouldLose(news));
        }
        let mut attached = match self.attach_files(place, id, files).await {
            Ok(attached) => attached,
            Err(Stopped::ForNow(error)) if error.kind() == ErrorKind::NotFound => {
                return Ok(EventOutcome::Gone);
            }
            Err(stopped) => return Err(stopped.into()),
        };
        if files.is_empty() && !wish.remove.is_empty() {
            attached.before = self.client.event_attachments(place, id).await?;
        }
        let is_again = attempt == Attempt::Again;
        let leaving = self.leaving(place, id, wish, &attached, is_again).await?;
        let round = Round {
            place,
            id,
            wish,
            attached,
            leaving,
            is_heard_of,
            is_again,
        };
        if changes.is_empty() || is_there {
            return self.finish_files(&round, Stage::of(is_there)).await;
        }
        match self.write_beside_files(&round, changes).await? {
            Written::Done(stage) => self.finish_files(&round, stage).await,
            Written::Stopped(outcome) => Ok(outcome),
        }
    }

    /// Which files of an event are to go. Those the user saw at one meeting of a series are looked for among the series' own.
    async fn leaving(
        &self,
        place: &CalendarPlace,
        event: &EventId,
        wish: &FilesWish,
        attached: &Attached,
        is_again: bool,
    ) -> Result<Leaving, CalendarError> {
        let mut leaving = Leaving {
            ids: Vec::new(),
            is_all: true,
        };
        for id in &wish.remove {
            let there = attached
                .before
                .iter()
                .find(|there| there.id.as_str() == id.as_str());
            let there = match (there, wish.seen_at) {
                (Some(there), _) => there,
                // It is gone already.
                (None, None) => continue,
                (None, Some(key)) => match found(wish, id, attached, is_again) {
                    Found::At(there) => there,
                    Found::Removed => {
                        // An earlier try did it, unless the series never had one like it.
                        let has_lost = self.has_lost(place, event, key, id).await?;
                        leaving.is_all &= has_lost;
                        continue;
                    }
                    Found::Nowhere => {
                        leaving.is_all = false;
                        continue;
                    }
                },
            };
            // One like it comes with the same change: then it stays.
            if !attached.is_wished(there) && !leaving.ids.contains(&there.id) {
                leaving.ids.push(there.id.clone());
            }
        }
        Ok(leaving)
    }

    /// Whether this meeting of a series is there without this file.
    async fn has_lost(
        &self,
        place: &CalendarPlace,
        series: &EventId,
        key: OccurrenceKey,
        file: &RemoteId,
    ) -> Result<bool, CalendarError> {
        let one = match self.occurrence_of(place, series, key).await {
            Ok(Some(one)) => one,
            // It has another time since, or cannot be read: then nobody can say.
            Ok(None) | Err(CalendarError::Refused(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        let all = self.client.event_attachments(place, &one.event.id).await?;
        Ok(!all.iter().any(|there| there.id.as_str() == file.as_str()))
    }

    /// Writes what is to change besides the files. When that is refused, what was attached for it goes again.
    async fn write_beside_files(
        &self,
        round: &Round<'_>,
        mut changes: EventChanges,
    ) -> Result<Written, CalendarError> {
        let Some(now) = self.client.whole_event(round.place, round.id).await? else {
            return Ok(Written::Stopped(EventOutcome::Gone));
        };
        if round.is_heard_of && round.leaving.ids.is_empty() && changes.subject.is_none() {
            // An update goes to those who were invited before only when something is written that they see. Where files go too, they get
            // it after that.
            changes.subject = Some(now.event.subject.clone());
        }
        let stage = |is_as_wished| Stage {
            is_written: true,
            has_told_of_files: changes.subject.is_some(),
            is_as_wished,
        };
        let written = self.client.change_event(round.place, &now, &changes).await;
        match written.map_err(CalendarError::from) {
            Ok(ChangeOutcome::Changed(now)) => Ok(Written::Done(stage(changes.are_in(&now)))),
            Ok(ChangeOutcome::ChangedElsewhere(now)) if changes.are_in(&now) => {
                Ok(Written::Done(stage(true)))
            }
            Ok(ChangeOutcome::ChangedElsewhere(now)) => {
                self.take_off(round.place, round.id, &round.attached)
                    .await?;
                let news = self.news(&now);
                Ok(Written::Stopped(EventOutcome::ChangedElsewhere(news)))
            }
            Ok(ChangeOutcome::Gone) => Ok(Written::Stopped(EventOutcome::Gone)),
            Err(error) => {
                if ends_it(&error) {
                    self.take_off(round.place, round.id, &round.attached)
                        .await?;
                }
                Err(error)
            }
        }
    }

    /// Takes off what is to go, and sees to it that everybody gets the files as they are then.
    async fn finish_files(
        &self,
        round: &Round<'_>,
        stage: Stage,
    ) -> Result<EventOutcome, CalendarError> {
        let (place, id) = (round.place, round.id);
        let (removed, refused) = self.remove_files(id, &round.leaving.ids).await?;
        let is_only_attached = !stage.is_written && removed == 0;
        let mut is_as_wished = stage.is_as_wished && round.leaving.is_all;
        if let Some(error) = refused {
            if is_only_attached {
                self.take_off(place, id, &round.attached).await?;
                return Err(error);
            }
            is_as_wished = false;
        }
        let Some(now) = self.client.whole_event(place, id).await? else {
            return Ok(EventOutcome::Gone);
        };
        let has_new = !round.attached.new.is_empty() && !stage.has_told_of_files;
        // Whether an earlier try got as far as this, nobody can tell. One update too many is better than a file nobody gets, or one
        // everybody keeps.
        let may_be_owed = round.is_again && (!stage.is_written || !round.wish.remove.is_empty());
        if !round.is_heard_of || !(removed > 0 || has_new || may_be_owed) {
            let is_told = round.is_heard_of && stage.is_written;
            return Ok(self.done(&now, told(is_told), is_as_wished));
        }
        // An earlier try left files on it, or took some off.
        let may_have_begun =
            round.is_again && !(round.attached.wished.is_empty() && round.wish.remove.is_empty());
        let update = EventChanges {
            subject: Some(now.event.subject.clone()),
            ..EventChanges::default()
        };
        let updated = self.client.change_event(place, &now, &update).await;
        match updated.map_err(CalendarError::from) {
            Ok(ChangeOutcome::Changed(now)) => Ok(self.done(&now, told(true), is_as_wished)),
            // Nothing was sent.
            Ok(ChangeOutcome::ChangedElsewhere(_)) => Err(GraphError::CheckAgain.into()),
            Ok(ChangeOutcome::Gone) => Ok(EventOutcome::Gone),
            Err(error) if !ends_it(&error) => Err(error),
            Err(error) if is_only_attached && !may_have_begun => {
                self.take_off(place, id, &round.attached).await?;
                Err(error)
            }
            // The event is changed, and that nobody got the files is said.
            Err(_) => Ok(self.done(&now, told(stage.is_written), false)),
        }
    }

    /// Takes these files off an event. Says how many went, and why another one did not.
    async fn remove_files(
        &self,
        event: &EventId,
        files: &[AttachmentId],
    ) -> Result<(usize, Option<CalendarError>), CalendarError> {
        let (mut removed, mut refused) = (0, None);
        for file in files {
            let gone = self.client.remove_event_attachment(event, file).await;
            match gone.map_err(CalendarError::from) {
                Ok(()) => removed += 1,
                Err(error) if ends_it(&error) => refused = Some(error),
                Err(error) => return Err(error),
            }
        }
        Ok((removed, refused))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files by id, name and size.
    fn there(files: &[(&str, &str, u64)]) -> Vec<Attachment> {
        let there = files.iter().map(|&(id, name, size)| Attachment {
            id: AttachmentId::from_stored(id).unwrap(),
            kind: AttachmentKind::File,
            name: name.to_owned(),
            media_type: String::new(),
            size,
            is_inline: false,
            content_id: None,
        });
        there.collect()
    }

    /// A wish without these of the files a meeting has.
    fn without(at_meeting: &[(&str, &str, u64)], ids: &[&str]) -> FilesWish {
        let all: Vec<EventFile> = there(at_meeting).iter().filter_map(shown).collect();
        let remove: Vec<RemoteId> = ids.iter().map(|id| id.parse().unwrap()).collect();
        FilesWish {
            known: remove
                .iter()
                .filter_map(|id| my_mail_model::SeenFile::among(&all, id))
                .collect(),
            remove,
            ..FilesWish::default()
        }
    }

    /// Where the first of those that are to go is, by its id; "removed" or "nowhere" else.
    fn finds(
        wish: &FilesWish,
        series: &[(&str, &str, u64)],
        wished: &[&str],
        is_again: bool,
    ) -> String {
        let attached = Attached {
            before: there(series),
            wished: wished.iter().map(|&id| id.to_owned()).collect(),
            new: Vec::new(),
        };
        match found(wish, &wish.remove[0], &attached, is_again) {
            Found::At(there) => there.id.as_str().to_owned(),
            Found::Removed => "removed".to_owned(),
            Found::Nowhere => "nowhere".to_owned(),
        }
    }

    #[test]
    fn a_file_of_one_meeting_is_found_in_its_series_or_not_at_all() {
        let (plan, costs) = (("m1", "Plan.pdf", 7), ("m2", "Costs.pdf", 7));
        let one = without(&[plan, costs], &["m1"]);
        let series = [("s2", "Costs.pdf", 7), ("s1", "Plan.pdf", 7)];
        assert_eq!(finds(&one, &series, &[], false), "s1");
        // Another size is another file, and one more like it leaves it open which is meant.
        let other = [("s1", "Plan.pdf", 8)];
        assert_eq!(finds(&one, &other, &[], false), "nowhere");
        let more = [("s1", "Plan.pdf", 7), ("s3", "Plan.pdf", 7)];
        assert_eq!(finds(&one, &more, &[], false), "nowhere");
        // It is not there: only a try before this one can have taken it off.
        assert_eq!(finds(&one, &series[..1], &[], false), "nowhere");
        assert_eq!(finds(&one, &series[..1], &[], true), "removed");
        // Another one of the same name and size came with the change.
        assert_eq!(finds(&one, &more, &["s3"], true), "s1");
        assert_eq!(finds(&one, &more[1..], &["s3"], true), "removed");
        // The same one was attached again: it is found, and is one that stays.
        assert_eq!(finds(&one, &more[..1], &["s1"], false), "s1");
        // Nothing is known of it but its id.
        let unknown = FilesWish {
            known: Vec::new(),
            ..one
        };
        assert_eq!(finds(&unknown, &series, &[], false), "nowhere");
    }

    #[test]
    fn of_two_files_that_look_the_same_the_place_tells() {
        let twins = [("m1", "Plan.pdf", 7), ("m2", "Plan.pdf", 7)];
        let series = [("s1", "Plan.pdf", 7), ("s2", "Plan.pdf", 7)];
        for (id, expected) in [("m1", "s1"), ("m2", "s2")] {
            let wish = without(&twins, &[id]);
            assert_eq!(finds(&wish, &series, &[], false), expected);
        }
        let both = without(&twins, &["m2", "m1"]);
        assert_eq!(finds(&both, &series, &[], false), "s2");
        assert_eq!(finds(&both, &series[..1], &[], true), "nowhere");
        assert_eq!(finds(&both, &[], &[], true), "removed");
    }

    #[test]
    fn what_cannot_be_looked_at_is_no_refusal() {
        let refused = in_doubt(GraphError::InvalidInput("no such thing"));
        assert!(matches!(refused, CalendarError::NotSeen));
        // What passes is asked again as it is.
        let busy = in_doubt(GraphError::CheckAgain);
        assert!(matches!(busy, CalendarError::Graph(GraphError::CheckAgain)));
    }

    #[test]
    fn only_an_answer_about_the_step_itself_takes_it_back() {
        assert!(ends_it(&Refusal::FileRefused.into()));
        for error in [GraphError::CheckAgain, GraphError::Cancelled] {
            assert!(!ends_it(&error.into()));
        }
        // Looking again may show that it was done.
        assert!(!ends_it(&CalendarError::Unsettled));
        assert!(!ends_it(&CalendarError::NotSeen));
    }

    fn stopped(error: GraphError) -> Option<Refusal> {
        match Stopped::from(error) {
            Stopped::ForGood(refusal) => Some(refusal),
            Stopped::ForNow(_) => None,
        }
    }

    #[test]
    fn only_what_no_later_try_changes_ends_it() {
        let unreadable = std::io::Error::other("gone");
        assert_eq!(
            stopped(GraphError::AttachmentRead(unreadable)),
            Some(Refusal::FileGone)
        );
        assert_eq!(
            stopped(GraphError::InvalidInput("a name without a letter")),
            Some(Refusal::FileRefused)
        );
        // An answer nobody understands says nothing of the file.
        for error in [
            GraphError::CheckAgain,
            GraphError::Cancelled,
            GraphError::EndlessRound,
        ] {
            assert_eq!(stopped(error), None);
        }
    }
}
