//! The files of events: those of an event that is looked at or changed, opened and saved, and those that are copied for one that is written.
//!
//! **A server is asked for the files of an event only when somebody wants to see them**: in the window of an event and on its page, and in the
//! form where some can be taken out. What it said counts until the event is another one. Nobody waits for it: until it answers the files are
//! not known, and it is asked again after a while when it can't.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_model::{
    EventFile, EventSeen, FileAt, Kept, MAX_EVENT_FILE_BYTES, NewEventFile, OccurrenceKey, RemoteId,
};
use my_mail_provider::DownloadProgress;
use my_mail_provider::calendar::{CalendarError, whose};
use my_mail_store::{Copied, CopyError, ShownCalendar};
use tokio::sync::mpsc;

use super::super::allowed::Edits;
use super::super::files::{FileAct, ToCopy};
use super::super::view::{CalendarEvent, Key};
use super::forms::FormError;
use super::{
    AccountId, Answered, Clock, Duration, EventId, Hub, Instant, Mailbox, Store, StoreError,
};
use crate::ParentWindow;
use crate::calendar::clients::Client;
use crate::reading::files::{
    Copies, Place, Source, is_program, most_bytes, open_copy, opened, save_from,
};
use crate::reading::{Desktop, FileProblem, FileState, Problem};
use crate::writing::attached::{WithoutBcc, is_message, regular};
use crate::writing::{FileFault, FileProgress};

/// A server that could not say what the files are is asked again after this long.
const ASK_AGAIN: Duration = Duration::from_secs(45);
/// How far a copy is is told at most this often.
const TELL_EVERY: Duration = Duration::from_millis(100);

/// Whose files they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Of {
    /// The event of this look.
    Look(u64),
    /// The event of this form.
    Form(u64),
}

/// Where an event is, and as what it was read.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct At {
    account: AccountId,
    calendar: RemoteId,
    seen: EventSeen,
    kept: Option<Kept>,
}

/// What is known of the files of one event.
struct List {
    at: At,
    files: Option<Vec<EventFile>>,
    is_asked: bool,
    /// Not before this, as it failed.
    again_at: Option<Instant>,
    /// They were told.
    is_told: bool,
}

/// A file that somebody wants to open or to save.
struct Wanted {
    look: u64,
    at: At,
    file: EventFile,
    act: Purpose,
}

/// What for.
enum Purpose {
    Open(ParentWindow),
    Save(PathBuf),
}

/// One that is on its way. What the user wants of it besides comes after it.
struct Running {
    look: u64,
    file: RemoteId,
    opens: bool,
    next: Option<Wanted>,
}

/// The files of the events that are open.
pub(super) struct Files {
    lists: BTreeMap<Of, List>,
    /// The looks whose files somebody wants to see.
    wanted: BTreeSet<u64>,
    running: Vec<Running>,
    copies: Copies,
    /// What was opened, and where the copy is.
    opened: Vec<(At, RemoteId, PathBuf)>,
    /// Copies for forms may be there that nothing needs any more.
    pub(super) is_untidy: bool,
}

/// How it goes with something about files that is done beside the hub.
pub(super) enum FileNews {
    /// What a server said about the files of an event.
    Listed(Of, Box<At>, Result<Vec<EventFile>, CalendarError>),
    /// So much of a file arrived.
    Arrives {
        look: u64,
        file: RemoteId,
        received: u64,
        total: u64,
    },
    /// It was opened or saved, or was not. With it comes the copy that was opened.
    Over {
        look: u64,
        at: Box<At>,
        file: RemoteId,
        done: Result<FileState, FileProblem>,
        copy: Option<PathBuf>,
    },
    /// So much of a file for a form is copied.
    Copying {
        form: u64,
        file: i64,
        size: u64,
        sent: u64,
    },
    /// It is copied, or can't be.
    Copied {
        form: u64,
        file: i64,
        copy: Result<Copied, FileProgress>,
    },
}

impl Files {
    pub(super) fn new(cache: Option<PathBuf>) -> Self {
        Self {
            lists: BTreeMap::new(),
            wanted: BTreeSet::new(),
            running: Vec::new(),
            copies: Copies::new(cache),
            opened: Vec::new(),
            is_untidy: false,
        }
    }

    /// Something else is looked at, or nothing.
    pub(super) fn looks_elsewhere(&mut self, look: u64) {
        self.wanted.remove(&look);
        self.lists.remove(&Of::Look(look));
    }

    pub(super) fn form_ended(&mut self, form: u64) {
        self.lists.remove(&Of::Form(form));
    }

    /// The account can be asked again.
    pub(super) fn asks_again(&mut self, account: AccountId) {
        for list in self.lists.values_mut() {
            if list.at.account == account {
                list.again_at = None;
            }
        }
    }

    /// The accounts are these. What was opened of others goes from the disk.
    pub(super) fn follow(&mut self, order: &[AccountId]) {
        let is_gone = |at: &At| !order.contains(&at.account);
        self.lists.retain(|_, list| !is_gone(&list.at));
        let gone = self.opened.extract_if(.., |(at, ..)| is_gone(at));
        let gone: Vec<PathBuf> = gone.map(|(.., copy)| copy).collect();
        self.forget(gone);
    }

    fn forget(&self, gone: Vec<PathBuf>) {
        if !gone.is_empty() {
            let copies = self.copies.clone();
            tokio::spawn(async move { copies.forget(gone).await });
        }
    }

    /// The copy of a file that was opened before, as it still is.
    fn copy_of(&self, wanted: &Wanted) -> Option<PathBuf> {
        let mut opened = self.opened.iter();
        let is_it =
            |(at, file, _): &&(At, RemoteId, PathBuf)| *at == wanted.at && *file == wanted.file.id;
        opened.find(is_it).map(|(.., copy)| copy.clone())
    }
}

/// A file of an event, and who is asked for it.
struct OfEvent<M: Mailbox> {
    client: Client<M>,
    at: At,
    file: EventFile,
}

impl<M: Mailbox> Source for OfEvent<M> {
    fn size(&self) -> u64 {
        self.file.size.unwrap_or(0)
    }

    async fn write_to(
        &self,
        file: &mut tokio::fs::File,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<(), FileProblem> {
        let At {
            calendar,
            seen,
            kept,
            ..
        } = &self.at;
        let limit = most_bytes(self.file.size.unwrap_or(MAX_EVENT_FILE_BYTES));
        let id = &self.file.id;
        let saved =
            self.client
                .save_event_file(calendar, seen, kept.as_ref(), id, file, limit, progress);
        match saved.await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(FileProblem::Fetch(Problem::not_found())),
            Err(error) => Err(FileProblem::from_download(&error)),
        }
    }
}

/// Whether files can be attached to events in this calendar, as far as that depends on the calendar: nobody attaches one in a colleague's.
pub(super) fn can_take(calendar: Option<&ShownCalendar>) -> bool {
    calendar.is_none_or(|one| whose(&one.record.calendar.id).is_none())
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    // ----- The files an event has -----

    /// Does what the user does with the files of an event that is looked at.
    pub(super) fn file(&mut self, look: u64, act: &FileAct) {
        let (id, act) = match act {
            FileAct::List => {
                if self.looks.contains_key(&look) {
                    self.files.wanted.insert(look);
                    if let Some(list) = self.files.lists.get_mut(&Of::Look(look)) {
                        list.is_told = false;
                    }
                    self.reads_again = true;
                    self.rests_until = Instant::now();
                }
                return;
            }
            FileAct::Open { file, window } => (file, Purpose::Open(window.clone())),
            FileAct::Save { file, to } => (file, Purpose::Save(to.clone())),
        };
        let list = self.files.lists.get(&Of::Look(look));
        let found = list.and_then(|list| {
            let mut files = list.files.iter().flatten();
            let file = files.find(|file| file.id == *id)?;
            Some((list.at.clone(), file.clone()))
        });
        let Some((at, file)) = found else {
            // It went a moment ago.
            let problem = FileProblem::Fetch(Problem::not_found());
            self.tell_file(look, id.clone(), FileState::Failed(problem));
            return;
        };
        self.want_file(Wanted {
            look,
            at,
            file,
            act,
        });
    }

    fn tell_file(&self, look: u64, file: RemoteId, state: FileState) {
        self.emit(CalendarEvent::File { look, file, state });
    }

    /// Opens or saves a file, once what is done with it already is over.
    fn want_file(&mut self, wanted: Wanted) {
        let opens = matches!(wanted.act, Purpose::Open(_));
        let mut running = self.files.running.iter_mut();
        let is_it = |one: &&mut Running| one.look == wanted.look && one.file == wanted.file.id;
        if let Some(running) = running.find(is_it) {
            // A second click opens nothing twice.
            if !(opens && running.opens) {
                running.next = Some(wanted);
            }
            return;
        }
        let problem = match (&wanted.file.at, &wanted.act) {
            (_, Purpose::Open(_)) if is_program(&wanted.file.name) => Some(FileProblem::Program),
            (FileAt::Elsewhere, _) | (FileAt::Link(_), Purpose::Save(_)) => {
                Some(FileProblem::NothingToSave)
            }
            _ => None,
        };
        let client = self.client_of(wanted.at.account);
        let problem = problem.or_else(|| {
            let needs_one = matches!(wanted.file.at, FileAt::There);
            (needs_one && client.is_none()).then(|| FileProblem::Fetch(Problem::no_account()))
        });
        let (look, id) = (wanted.look, wanted.file.id.clone());
        if let Some(problem) = problem {
            self.tell_file(look, id, FileState::Failed(problem));
            return;
        }
        self.files.running.push(Running {
            look,
            file: id,
            opens,
            next: None,
        });
        let known = self.files.copy_of(&wanted);
        let (copies, desktop) = (self.files.copies.clone(), Arc::clone(&self.desktop));
        let answers = self.answers.clone();
        tokio::spawn(async move {
            let Wanted {
                look,
                at,
                file,
                act,
            } = wanted;
            let source = client.map(|client| OfEvent {
                client,
                at: at.clone(),
                file: file.clone(),
            });
            let arrives = arrives(&answers, look, &file);
            let (done, copy) = match act {
                Purpose::Open(window) => {
                    hand_over(&*desktop, &copies, source, &file, known, window, arrives).await
                }
                Purpose::Save(to) => match source {
                    Some(source) => {
                        let saved = save_from(&source, Place::At(to), arrives).await;
                        (saved.map(FileState::Saved), None)
                    }
                    None => (Err(FileProblem::Fetch(Problem::no_account())), None),
                },
            };
            let _ = answers.send(Answered::Files(FileNews::Over {
                look,
                at: Box::new(at),
                file: file.id,
                done,
                copy,
            }));
        });
    }

    /// Something about files that was done beside the hub got on.
    pub(super) async fn file_news(&mut self, news: FileNews) {
        match news {
            FileNews::Listed(of, at, files) => self.files_came(of, &at, files).await,
            FileNews::Arrives {
                look,
                file,
                received,
                total,
            } => self.tell_file(look, file, FileState::Downloading { received, total }),
            FileNews::Over {
                look,
                at,
                file,
                done,
                copy,
            } => {
                let state = done.unwrap_or_else(FileState::Failed);
                self.tell_file(look, file.clone(), state);
                if let Some(copy) = copy {
                    let is_known = self.files.opened.iter().any(|(.., known)| *known == copy);
                    if !self.order.contains(&at.account) {
                        self.files.forget(vec![copy]);
                    } else if !is_known {
                        self.files.opened.push((*at, file.clone(), copy));
                    }
                }
                let mut running = self.files.running.iter();
                let place = running.position(|one| one.look == look && one.file == file);
                let next = place.and_then(|place| self.files.running.remove(place).next);
                if let Some(next) = next {
                    self.want_file(next);
                }
            }
            FileNews::Copying {
                form,
                file,
                size,
                sent,
            } => {
                let progress = FileProgress::Uploading { sent };
                let open = self.forms.open.get_mut(&form);
                if open.is_some_and(|form| form.tray.stands(file, Some(size), progress)) {
                    let here = self.here().await;
                    self.tell_form(form, &here);
                }
            }
            FileNews::Copied { form, file, copy } => self.was_copied(form, file, copy).await,
        }
    }

    async fn files_came(&mut self, of: Of, at: &At, files: Result<Vec<EventFile>, CalendarError>) {
        let list = self.files.lists.get_mut(&of);
        let Some(list) = list.filter(|list| list.at == *at) else {
            // The event is another one by now, or nobody looks at it any more.
            return;
        };
        list.is_asked = false;
        match files {
            Ok(files) => {
                list.is_told &= list.files.as_ref() == Some(&files);
                list.files = Some(files);
            }
            Err(error) => {
                tracing::debug!(%error, "the files of an event cannot be read");
                list.again_at = Some(Instant::now() + ASK_AGAIN);
            }
        }
        self.tell_files(of);
        if let Of::Form(form) = of {
            let here = self.here().await;
            self.tell_form(form, &here);
        }
    }

    /// Finds out what files the events have whose files somebody wants to see, and tells those that are others.
    pub(super) async fn follow_files(&mut self) -> Result<(), StoreError> {
        let mut events: Vec<(Of, EventId, Option<OccurrenceKey>)> = Vec::new();
        for look in &self.files.wanted {
            if let Some((Key::Stored { event, occurrence }, _)) = self.looks.get(look) {
                events.push((Of::Look(*look), *event, *occurrence));
            }
        }
        for (number, form) in &self.forms.open {
            // Where no file can be taken out, those the event has are none of the form's business.
            if let Some(Key::Stored { event, occurrence }) = form.key()
                && self.offers(form).files
            {
                events.push((Of::Form(*number), event, occurrence));
            }
        }
        self.files
            .lists
            .retain(|of, _| events.iter().any(|(one, ..)| one == of));
        for (of, event, occurrence) in events {
            let Some(open) = self.store.open_event(event, occurrence).await? else {
                continue;
            };
            let Some(record) = self.record(Some(open.calendar)) else {
                continue;
            };
            let at = At {
                account: record.account,
                calendar: record.record.calendar.id.clone(),
                seen: EventSeen {
                    id: open.event.id.clone(),
                    occurrence,
                },
                kept: open.kept,
            };
            self.look_for_files(of, at, open.event.has_files);
            self.tell_files(of);
        }
        Ok(())
    }

    /// Asks for the files of an event unless they are known, or are being asked for.
    fn look_for_files(&mut self, of: Of, at: At, has_files: bool) {
        let client = self.client_of(at.account);
        let list = self.files.lists.entry(of).or_insert_with(|| List {
            at: at.clone(),
            files: None,
            is_asked: false,
            again_at: None,
            is_told: false,
        });
        if list.at != at {
            // What was known is shown until it is known better.
            if list.at.seen != at.seen {
                (list.files, list.is_told) = (None, false);
            }
            (list.at, list.is_asked, list.again_at) = (at.clone(), false, None);
        } else {
            let is_known = has_files && list.files.is_some() && list.again_at.is_none();
            if list.is_asked || is_known {
                return;
            }
        }
        // One that is not at its server yet has none there.
        if !has_files || at.kept.is_none() {
            list.is_told &= list.files.as_ref().is_some_and(Vec::is_empty);
            list.files = Some(Vec::new());
            return;
        }
        if list.again_at.is_some_and(|again| Instant::now() < again) {
            return;
        }
        let Some(client) = client else {
            list.again_at = Some(Instant::now() + ASK_AGAIN);
            return;
        };
        (list.is_asked, list.again_at) = (true, None);
        let answers = self.answers.clone();
        tokio::spawn(async move {
            let files = client
                .event_files(&at.calendar, &at.seen, at.kept.as_ref())
                .await;
            let _ = answers.send(Answered::Files(FileNews::Listed(of, Box::new(at), files)));
        });
    }

    /// Tells the files of an event that is looked at when they are others, and puts those of a form into it.
    fn tell_files(&mut self, of: Of) {
        let Some(list) = self.files.lists.get_mut(&of) else {
            return;
        };
        let Some(files) = list.files.clone() else {
            return;
        };
        let was_told = std::mem::replace(&mut list.is_told, true);
        match of {
            Of::Look(look) => {
                if !was_told {
                    self.emit(CalendarEvent::Files { look, files });
                }
            }
            Of::Form(form) => {
                if let Some(form) = self.forms.open.get_mut(&form) {
                    form.tray.has(files);
                }
            }
        }
    }

    // ----- The files of a form -----

    /// The user attaches files to what they write.
    pub(super) fn attach(&mut self, number: u64, files: &[PathBuf]) {
        let Some(form) = self.forms.open.get(&number) else {
            return;
        };
        let offers = self.offers(form);
        // Nobody knows yet what the server takes: then they are copied, and it is said later that they can't go along.
        let is_taken = form.takes_files() && (offers.files || !offers.is_known);
        let Some(form) = self.forms.open.get_mut(&number) else {
            return;
        };
        if !is_taken {
            form.told = None;
            return;
        }
        let chosen: Vec<ToCopy> = files
            .iter()
            .map(|path| form.tray.chooses(path.clone()))
            .collect();
        form.files_changed();
        for file in chosen {
            self.copy(number, file);
        }
    }

    pub(super) fn detach(&mut self, number: u64, file: i64) {
        let Some(form) = self.forms.open.get_mut(&number) else {
            return;
        };
        if !form.takes_files() || !form.tray.takes_out(file) {
            form.told = None;
            return;
        }
        form.files_changed();
        // It can have been a copy.
        self.files.is_untidy = true;
    }

    pub(super) fn try_file_again(&mut self, number: u64, file: i64) {
        let Some(form) = self.forms.open.get_mut(&number) else {
            return;
        };
        let again = if form.takes_files() {
            form.tray.tries_again(file)
        } else {
            None
        };
        match again {
            Some(again) => self.copy(number, again),
            None => form.told = None,
        }
    }

    /// Copies a file, beside everything else.
    fn copy(&self, form: u64, file: ToCopy) {
        let (store, answers) = (self.store.clone(), self.answers.clone());
        tokio::task::spawn_blocking(move || {
            let ToCopy { id, from, goes_on } = file;
            let tell = |size, sent| {
                let _ = answers.send(Answered::Files(FileNews::Copying {
                    form,
                    file: id,
                    size,
                    sent,
                }));
            };
            let copy = copy_in(&store, &from, &goes_on, &tell);
            let _ = answers.send(Answered::Files(FileNews::Copied {
                form,
                file: id,
                copy,
            }));
        });
    }

    /// A file for a form was copied, or could not be.
    async fn was_copied(&mut self, number: u64, file: i64, copy: Result<Copied, FileProgress>) {
        let here = self.here().await;
        let Some(form) = self.forms.open.get_mut(&number) else {
            // It was closed. A copy goes with `copy`.
            return;
        };
        let Some((name, from)) = form.tray.awaits(file) else {
            return;
        };
        let stands = match copy {
            // What stands there is being sent without it.
            _ if form.is_held => Err(FileProgress::Failed(FileFault::Unreadable)),
            Err(progress) => Err(progress),
            Ok(copy) => match copy.sha256() {
                None => Err(FileProgress::Failed(FileFault::Unreadable)),
                Some(sha256) => {
                    let new = NewEventFile {
                        copy: copy.stored().to_owned(),
                        name: name.as_str().to_owned(),
                        size: copy.size(),
                        sha256,
                    };
                    let kept = self.keep_copy(number, file, new, copy).await;
                    kept.map_err(|error| {
                        tracing::warn!(%error, "the copy of an attached file cannot be kept");
                        FileProgress::Failed(FileFault::DiskFull)
                    })
                }
            },
        };
        if let Err(progress) = stands
            && let Some(form) = self.forms.open.get_mut(&number)
        {
            if !form.tray.stands(file, None, progress.clone()) {
                form.tray.not_kept(file, from, progress);
            }
            form.files_changed();
        }
        self.tell_form(number, &here);
    }

    /// Keeps a copy with what is written: both are on the disk, or the form does not have it.
    async fn keep_copy(
        &mut self,
        number: u64,
        file: i64,
        new: NewEventFile,
        copy: Copied,
    ) -> Result<(), FormError> {
        // First as it stands: its account may have left, and it is kept with another one then.
        self.save_form(number).await?;
        let Some(form) = self.forms.open.get_mut(&number) else {
            return Ok(());
        };
        form.tray.copied(file, new);
        form.writing.files = form.tray.work();
        let Some(form) = self.forms.open.get(&number) else {
            return Ok(());
        };
        let row = self.row(form).await?;
        let at = row.changed_at;
        let id = self.store.keep_event_draft_with(row, vec![copy]).await?;
        if let Some(form) = self.forms.open.get_mut(&number) {
            form.is_kept(id, at);
        }
        self.forms.reads_again = true;
        Ok(())
    }

    /// Removes the copies nothing needs any more. Not while something that is only in memory still names one: what was thrown away can be
    /// brought back, and a form that has something new is stored first.
    pub(super) async fn tidy_files(&mut self) {
        let is_settled = self.forms.are_settled(&self.order);
        if !self.files.is_untidy || !is_settled {
            return;
        }
        self.files.is_untidy = false;
        if let Err(error) = self.store.tidy_event_files().await {
            // The next start does it.
            tracing::warn!(%error, "copies of attached files cannot be removed");
        }
    }
}

impl super::forms::Form {
    /// Whether files can come and go now. A guest has no say in them.
    fn takes_files(&self) -> bool {
        self.edits == Edits::All && !self.is_held
    }

    fn files_changed(&mut self) {
        self.writing.files = self.tray.work();
        self.touched();
    }
}

/// Tells how much of a file has arrived.
fn arrives(
    answers: &mpsc::UnboundedSender<Answered>,
    look: u64,
    file: &EventFile,
) -> impl Fn(u64, u64) + Send + Sync + use<> {
    let (answers, file) = (answers.clone(), file.id.clone());
    move |received, total| {
        let _ = answers.send(Answered::Files(FileNews::Arrives {
            look,
            file: file.clone(),
            received,
            total,
        }));
    }
}

/// Gives a file to the user's desktop to open it, or its address to the browser. With what came of it comes the copy that was opened.
async fn hand_over<M: Mailbox, D: Desktop>(
    desktop: &D,
    copies: &Copies,
    source: Option<OfEvent<M>>,
    file: &EventFile,
    known: Option<PathBuf>,
    window: ParentWindow,
    arrives: impl Fn(u64, u64) + Sync,
) -> (Result<FileState, FileProblem>, Option<PathBuf>) {
    if let FileAt::Link(link) = &file.at {
        return (opened(desktop.open_link(link.clone(), window).await), None);
    }
    match copy_to_open(source, file, known, copies, arrives).await {
        Ok((path, handle)) => {
            let done = opened(desktop.open_file(&path, handle, window).await);
            (done, Some(path))
        }
        Err(problem) => (Err(problem), None),
    }
}

/// The copy that is opened: the one of the last time, or a new one.
async fn copy_to_open<M: Mailbox>(
    source: Option<OfEvent<M>>,
    file: &EventFile,
    known: Option<PathBuf>,
    copies: &Copies,
    arrives: impl Fn(u64, u64) + Sync,
) -> Result<(PathBuf, std::fs::File), FileProblem> {
    if let Some(path) = known
        && let Some(handle) = open_copy(path.clone()).await
    {
        return Ok((path, handle));
    }
    let source = source.ok_or_else(|| FileProblem::Fetch(Problem::no_account()))?;
    let path = copies.fetch_from(&source, &file.name, arrives).await?;
    let handle = open_copy(path.clone()).await;
    let handle = handle.ok_or_else(|| FileProblem::Fetch(Problem::not_found()))?;
    Ok((path, handle))
}

/// Says how much was read.
struct Counted<'a, R> {
    source: R,
    size: u64,
    read: u64,
    told: std::time::Instant,
    tell: &'a dyn Fn(u64, u64),
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(to)?;
        self.read = self.read.saturating_add(count as u64);
        if self.told.elapsed() >= TELL_EVERY {
            self.told = std::time::Instant::now();
            // It can have grown since it was looked at.
            (self.tell)(self.size.max(self.read), self.read);
        }
        Ok(count)
    }
}

/// Copies a file beside the database. Blocks.
fn copy_in(
    store: &Store,
    from: &Path,
    goes_on: &AtomicBool,
    tell: &dyn Fn(u64, u64),
) -> Result<Copied, FileProgress> {
    let unreadable = |_: io::Error| FileProgress::Failed(FileFault::Unreadable);
    let source = regular(from).map_err(unreadable)?;
    let size = source.metadata().map_err(unreadable)?.len();
    tell(size, 0);
    let limit = MAX_EVENT_FILE_BYTES;
    if size > limit {
        return Err(FileProgress::Refused { limit });
    }
    let mut source = Counted {
        source,
        size,
        read: 0,
        told: std::time::Instant::now(),
        tell,
    };
    let go_on = || goes_on.load(Ordering::Relaxed);
    let copy = if is_message(from) {
        // No guest is told who else was written to.
        store.copy_for_draft(&mut WithoutBcc::new(source), limit, &go_on)
    } else {
        store.copy_for_draft(&mut source, limit, &go_on)
    };
    copy.map_err(|error| match error {
        CopyError::TooLarge { limit } => FileProgress::Refused { limit },
        CopyError::Store(error) => {
            tracing::error!(%error, "an attached file could not be copied");
            FileProgress::Failed(FileFault::DiskFull)
        }
        _ => FileProgress::Failed(FileFault::Unreadable),
    })
}
