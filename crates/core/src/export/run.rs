//! An export that runs: its messages, folder by folder and in each the oldest first, from the server into the files.
//!
//! A [`run`] is one task. It ends when all is saved or named, when it has to wait, or when it is told to leave off; what comes next is the
//! hub's, and so is how the export stands in the store. It can be cut off anywhere: a message counts as written only when its bytes are on
//! the disk, and a new run goes on from there.

use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind as Io};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_model::{FolderId, MessageSummary, ServerId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_store::{
    Export, ExportFile, ExportId, ExportItem, ExportKind, ExportOutcome, FileText, Store,
    StoreError,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::disk::{self, Mailbox, Refused, Reopened, Writing, blocking};
use super::names;
use super::source::{Source, Unfetched};
use super::things::Things;
use super::view::{ExportLoss, ExportReason};
use crate::import::Clock;
use crate::import::wait::{self, Speed};
use crate::storage::FreeSpace;

/// The largest message that is saved, as with one alone (`reading/files.rs`).
const LARGEST: u64 = 512 * 1024 * 1024;

/// So many messages are fetched at a time. An account at Microsoft answers four requests at once; one stays for the user.
const AHEAD: usize = 3;

/// So many rows are read from the store at once.
const ROWS: u32 = 200;

/// After so many messages, bytes, or so long, what was written is made safe. Whatever comes first.
const SAFE_MESSAGES: usize = 200;
const SAFE_BYTES: u64 = 64 * 1024 * 1024;
const SAFE_AFTER: Duration = Duration::from_secs(10);

/// So much of a disk stays free, for everybody else who writes there.
pub(super) const SPARE: u64 = 256 * 1024 * 1024;

/// After so many messages that the server refuses one after the other it is found out whether it is these, or gives out none.
const REFUSALS: usize = 20;

/// The number of a message that is fetched only to see whether the server gives any out. Those of an export begin with 1.
const SAMPLE: i64 = 0;

/// So often a message is tried that the server refuses, and one for which the line is too slow.
pub(super) const TRIES: u32 = 3;
pub(super) const SLOW_TRIES: u32 = 5;

/// So long until the next try.
pub(super) const PAUSE: Duration = Duration::from_secs(5);

/// So long a message that is not found may be on its way into another folder.
const MOVING: Duration = Duration::from_secs(30);

/// What a run is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Leave {
    /// Nothing: it goes on.
    No,
    /// Leave off; it goes on later.
    Pause,
    /// Leave off for good: the files that are begun get their names.
    Stop,
}

/// An export stands still.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hold {
    pub(super) reason: ExportReason,
    /// When it is tried again by itself.
    pub(super) until: Option<Timestamp>,
}

/// How far it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Progress {
    pub(super) written: u64,
    pub(super) failed: u64,
    pub(super) left: Option<Duration>,
    /// The quarter that was just reached, 1 to 4.
    pub(super) quarter: Option<u8>,
    /// Something became of a calendar, or of the contacts.
    pub(super) is_shelf: bool,
}

/// How a run ended.
#[derive(Debug)]
pub(super) enum End {
    /// Every message is written or named.
    Done,
    Held(Hold),
    /// As it was told.
    Left(Leave),
    /// The store did not do it.
    Store(StoreError),
}

pub(super) struct Ended {
    pub(super) end: End,
    /// How often in a row the server had no time so far.
    pub(super) misses: u32,
}

/// What a run needs.
pub(super) struct Job<S> {
    pub(super) store: Store,
    pub(super) export: Export,
    /// `None`: nothing is fetched, only the files that are begun get their names.
    pub(super) source: Option<S>,
    /// Where calendars and contacts come from.
    pub(super) things: Option<Arc<dyn Things>>,
    pub(super) zone: TimeZone,
    pub(super) free_space: FreeSpace,
    pub(super) clock: Clock,
    pub(super) misses: u32,
    /// It waited because the server refused one message after the other, and the user let it go on: the first that are refused in a row are
    /// named and passed over.
    pub(super) insists: bool,
    pub(super) tell: mpsc::UnboundedSender<(ExportId, Progress)>,
    pub(super) leave: watch::Receiver<Leave>,
}

/// Why a run ends before the export does.
pub(super) enum Stop {
    Hold(Hold),
    Left(Leave),
    Store(StoreError),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

type Done<T> = Result<T, Stop>;

/// A message on its way. Dropped, it is not fetched any further.
struct Coming {
    item: ExportItem,
    task: JoinHandle<Result<Fetched, Miss>>,
}

impl Drop for Coming {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A message that is on this computer, in its own file.
struct Fetched {
    message: Box<MessageSummary>,
    size: u64,
    /// It is in its place already: my-mail was ended before it wrote that down.
    is_put: bool,
}

/// Why one is not.
enum Miss {
    /// It is named.
    Lost(ExportLoss),
    /// It is about everything.
    Server(ErrorKind, Option<Duration>),
    Disk(io::Error),
    Store(StoreError),
}

/// What it takes to fetch one.
struct Fetch<S> {
    store: Store,
    source: S,
    clock: Clock,
    zone: TimeZone,
    root: PathBuf,
    item: ExportItem,
    /// For a file of its own: its folder, below `root`.
    folder: Option<PathBuf>,
    /// It may be in its place already.
    may_be_put: bool,
}

impl<S: Source> Fetch<S> {
    async fn run(self) -> Result<Fetched, Miss> {
        let part = disk::message_part(&self.root, self.item.id);
        let Some(mut message) = self.message().await? else {
            return Err(Miss::Lost(ExportLoss::Gone));
        };
        if self.is_put(&part, &message).await? {
            let size = self.item.size;
            return Ok(Fetched {
                message: Box::new(message),
                size,
                is_put: true,
            });
        }
        let (mut refused, mut slow, mut missing) = (0, 0, 0);
        let size = loop {
            let why = match self.fetch(&part, &message).await {
                Ok(size) => break size,
                Err(why) => why,
            };
            match why {
                Unfetched::TooLarge => return Err(Miss::Lost(ExportLoss::TooLarge)),
                Unfetched::Write(error) if error.kind() == Io::FileTooLarge => {
                    return Err(Miss::Lost(ExportLoss::TooLarge));
                }
                Unfetched::Write(error) => return Err(Miss::Disk(error)),
                Unfetched::Server { kind, after } => {
                    if ExportReason::of(kind).is_some() {
                        return Err(Miss::Server(kind, after));
                    }
                    match kind {
                        ErrorKind::NotFound => {
                            // It may have another id in the folder it was moved to.
                            let Some(now) = self.message().await? else {
                                return Err(Miss::Lost(ExportLoss::Gone));
                            };
                            let has_moved = now.server_id != message.server_id;
                            message = now;
                            missing += 1;
                            if missing > TRIES || (missing > 1 && !has_moved) {
                                return Err(Miss::Lost(ExportLoss::Gone));
                            }
                            if !has_moved {
                                self.clock.sleep(MOVING).await;
                            }
                        }
                        ErrorKind::TooSlow => {
                            slow += 1;
                            if slow == SLOW_TRIES {
                                return Err(Miss::Lost(ExportLoss::TooSlow));
                            }
                            self.clock.sleep(PAUSE).await;
                        }
                        _ => {
                            refused += 1;
                            if refused == TRIES {
                                return Err(Miss::Lost(ExportLoss::Refused));
                            }
                            self.clock.sleep(PAUSE).await;
                        }
                    }
                }
            }
        };
        let is_put = self.may_be_put && self.is_put(&part, &message).await?;
        Ok(Fetched {
            message: Box::new(message),
            size,
            is_put,
        })
    }

    async fn message(&self) -> Result<Option<MessageSummary>, Miss> {
        let message = self.store.message(self.item.message).await;
        message.map_err(Miss::Store)
    }

    async fn is_put(&self, part: &Path, message: &MessageSummary) -> Result<bool, Miss> {
        let Some(folder) = &self.folder else {
            return Ok(false);
        };
        let (part, folder) = (part.to_path_buf(), self.root.join(folder));
        let stem = stem_of(message, self.item.date, &self.zone, &folder);
        let found = blocking(move || {
            Ok(part.is_file()
                && (disk::is_put(&part, &folder, &stem, EML)?
                    || disk::is_put(&part, &folder, names::shorter(&stem), EML)?))
        });
        found.await.map_err(Miss::Disk)
    }

    /// Into `part`, whole and on the disk when this returns.
    async fn fetch(&self, part: &Path, message: &MessageSummary) -> Result<u64, Unfetched> {
        let date = self.item.date;
        let fetched = fetch_into(&self.source, &message.server_id, part.to_path_buf());
        let file = fetched.await?;
        let whole = async {
            let file = file.whole().await?;
            blocking(move || {
                disk::date(&file, date);
                file.sync_all()?;
                Ok(file.metadata()?.len())
            })
            .await
        };
        whole.await.map_err(Unfetched::Write)
    }
}

/// A message in a new file at `part`, not yet safe on the disk.
async fn fetch_into<S: Source>(
    source: &S,
    message: &ServerId,
    part: PathBuf,
) -> Result<Writing, Unfetched> {
    let file = blocking(move || disk::new_part(&part)).await;
    let mut file = Writing::new(file.map_err(Unfetched::Write)?);
    let to = file.file().map_err(Unfetched::Write)?;
    if let Err(error) = source.fetch(message, to, LARGEST).await {
        // The next try begins with a new file in the same place.
        let _ = file.whole().await;
        return Err(error);
    }
    Ok(file)
}

const EML: &str = ".eml";

fn stem_of(message: &MessageSummary, date: Timestamp, zone: &TimeZone, folder: &Path) -> String {
    names::message(
        date,
        message.from.as_ref().map(my_mail_model::Mailbox::label),
        message.subject_outside(),
        zone,
        names::path_length(folder),
    )
}

/// The file messages go into now.
struct Current {
    /// Its number in the export.
    file: i64,
    folder: FolderId,
    /// `None` where each message is a file of its own, and this is their folder.
    mailbox: Option<Mailbox>,
}

pub(super) struct Run<S> {
    pub(super) job: Job<S>,
    pub(super) root: PathBuf,
    /// Where each folder goes.
    places: HashMap<FolderId, PathBuf>,
    /// The folders of messages that are files of their own, as they were written down.
    folders: HashMap<FolderId, (i64, PathBuf)>,
    current: Option<Current>,
    /// What became of messages, and is not written down yet.
    outcomes: Vec<(i64, ExportOutcome)>,
    /// The files these messages came in: they go when that is written down.
    parts: Vec<PathBuf>,
    unsafe_bytes: u64,
    safe_at: Instant,
    /// Refused one after the other, up to now.
    refusals: Vec<(i64, ExportOutcome)>,
    written: u64,
    failed: u64,
    speed: Speed,
}

/// Goes on with an export for as long as it can. When it ends nothing of it writes any more, and another run can begin.
pub(super) async fn run<S: Source>(job: Job<S>) -> Ended {
    disk::to_the_end(go_on(job)).await
}

async fn go_on<S: Source>(job: Job<S>) -> Ended {
    let (written, failed) = (job.export.written, job.export.failed);
    let mut run = Run {
        root: job.export.place.path().to_path_buf(),
        places: HashMap::new(),
        folders: HashMap::new(),
        current: None,
        outcomes: Vec::new(),
        parts: Vec::new(),
        unsafe_bytes: 0,
        safe_at: Instant::now(),
        refusals: Vec::new(),
        written,
        failed,
        speed: Speed::default(),
        job,
    };
    let end = match run.go().await {
        Ok(()) => End::Done,
        Err(Stop::Hold(hold)) => End::Held(hold),
        Err(Stop::Left(leave)) => End::Left(leave),
        Err(Stop::Store(error)) => End::Store(error),
    };
    Ended {
        end,
        misses: run.job.misses,
    }
}

impl<S: Source> Run<S> {
    async fn go(&mut self) -> Done<()> {
        let begun = self.settle().await?;
        let Some(source) = self.job.source.clone() else {
            self.finish_all(begun).await?;
            self.finish_shelves().await?;
            return Err(Stop::Left(Leave::Stop));
        };
        let result = match self.save_all(&source, begun).await {
            // After the mail, so that a calendar server never holds that up.
            Ok(()) => self.save_shelves().await,
            result => result,
        };
        let result = match result {
            Err(Stop::Left(leave)) => {
                // What is written is safe before anything else is said of it.
                self.make_safe().await?;
                if leave == Leave::Stop {
                    self.finish().await?;
                    // One an earlier run began may not have had its turn.
                    let begun = self.settle().await?;
                    self.finish_all(begun).await?;
                    self.finish_shelves().await?;
                }
                Err(Stop::Left(leave))
            }
            Err(Stop::Hold(hold)) => {
                // When the disk is why, this fails as well, and the messages are fetched again.
                if let Err(Stop::Store(error)) = self.make_safe().await {
                    return Err(error.into());
                }
                Err(Stop::Hold(hold))
            }
            other => other,
        };
        self.current = None;
        result
    }

    /// Looks at the files an earlier run began, and says which go on.
    async fn settle(&mut self) -> Done<Vec<Current>> {
        let (id, account, kind) = (
            self.job.export.id,
            self.job.export.account,
            self.job.export.kind,
        );
        let folders = self.job.store.folders(account).await?;
        self.places = names::places(&folders);
        let files = self.job.store.export_files(id).await?;
        let mut begun = Vec::new();
        for file in files {
            if kind == ExportKind::Eml {
                let place = PathBuf::from(file.name.as_str());
                self.folders.insert(file.folder, (file.id, place));
                continue;
            }
            if file.is_whole {
                continue;
            }
            begun.extend(self.reopen(&file).await?);
        }
        if kind == ExportKind::Mbox {
            // What was fetched for a mailbox file is fetched again.
            self.sweep().await?;
        }
        Ok(begun)
    }

    async fn open_again(&self, file: &ExportFile, safe_bytes: u64) -> Done<Reopened> {
        let (root, name) = (self.root.clone(), file.name.as_str().to_owned());
        let opened = blocking(move || Mailbox::reopen(&root, &name, safe_bytes)).await;
        opened.map_err(|error| self.held_by(&error))
    }

    async fn reopen(&mut self, file: &ExportFile) -> Done<Option<Current>> {
        let (store, id) = (self.job.store.clone(), self.job.export.id);
        let mailbox = match self.open_again(file, file.safe_bytes).await? {
            Reopened::Open(mailbox) => mailbox,
            Reopened::Whole => {
                let whole = store.wrote_export(id, file.id, file.safe_bytes, true, Vec::new());
                whole.await?;
                return Ok(None);
            }
            Reopened::Lost => {
                store.redo_export_file(id, file.id).await?;
                let now = store.exports().await?.into_iter().find(|own| own.id == id);
                if let Some(now) = now {
                    self.written = now.written;
                }
                match self.open_again(file, 0).await? {
                    Reopened::Open(mailbox) => mailbox,
                    _ => return Ok(None),
                }
            }
        };
        Ok(Some(Current {
            file: file.id,
            folder: file.folder,
            mailbox: Some(mailbox),
        }))
    }

    async fn save_all(&mut self, source: &S, begun: Vec<Current>) -> Done<()> {
        let mut begun: HashMap<FolderId, Current> =
            begun.into_iter().map(|own| (own.folder, own)).collect();
        let mut coming: VecDeque<Coming> = VecDeque::new();
        let mut rows: VecDeque<ExportItem> = VecDeque::new();
        let mut last: Option<ExportItem> = None;
        let mut is_first = true;
        loop {
            while coming.len() < AHEAD {
                if rows.is_empty() {
                    let (store, id) = (&self.job.store, self.job.export.id);
                    rows = store.waiting_export_items(id, last, ROWS).await?.into();
                    last = rows.back().copied().or(last);
                }
                let Some(item) = rows.pop_front() else {
                    break;
                };
                self.look_for_room(&item)?;
                coming.push_back(self.fetch(source, item, std::mem::take(&mut is_first)));
            }
            let Some(mut next) = coming.pop_front() else {
                break;
            };
            let fetched = tokio::select! {
                biased;
                leave = told(&mut self.job.leave) => return Err(Stop::Left(leave)),
                fetched = &mut next.task => fetched,
                // A slow server does not keep what is written from being safe.
                () = self.job.clock.sleep(SAFE_AFTER), if !self.outcomes.is_empty() => {
                    self.make_safe().await?;
                    coming.push_front(next);
                    continue;
                }
            };
            let item = next.item;
            drop(next);
            match fetched {
                Ok(Ok(message)) => {
                    let size = message.size;
                    self.save(&item, message, &mut begun).await?;
                    self.job.misses = 0;
                    let refused = std::mem::take(&mut self.refusals);
                    self.outcomes.extend(refused);
                    self.unsafe_bytes += size;
                    self.speed.add(self.job.clock.now(), size.max(1));
                }
                Ok(Err(miss)) => self.missed(&item, miss)?,
                // The runtime is ending, or the task failed: the message waits.
                Err(error) if error.is_cancelled() => return Err(Stop::Left(Leave::Pause)),
                Err(_) => self.missed(&item, Miss::Lost(ExportLoss::Something))?,
            }
            if self.refusals.len() >= REFUSALS {
                self.weigh(source).await?;
            }
            self.tell();
            if self.outcomes.len() >= SAFE_MESSAGES
                || self.unsafe_bytes >= SAFE_BYTES
                || self.safe_at.elapsed() * self.job.clock.times() >= SAFE_AFTER
            {
                self.make_safe().await?;
            }
        }
        let refused = std::mem::take(&mut self.refusals);
        self.outcomes.extend(refused);
        self.finish().await?;
        self.finish_all(begun.into_values().collect()).await
    }

    /// Gives these files their names, and clears away what was only on its way.
    async fn finish_all(&mut self, begun: Vec<Current>) -> Done<()> {
        for current in begun {
            self.current = Some(current);
            self.finish().await?;
        }
        self.sweep().await
    }

    fn look_for_room(&self, item: &ExportItem) -> Done<()> {
        let free = (self.job.free_space)(&self.root);
        if free.is_some_and(|free| free < item.size.saturating_add(SPARE)) {
            return Err(self.hold(ExportReason::PlaceFull));
        }
        Ok(())
    }

    fn fetch(&self, source: &S, item: ExportItem, is_first: bool) -> Coming {
        let is_file = self.job.export.kind == ExportKind::Eml;
        let fetch = Fetch {
            store: self.job.store.clone(),
            source: source.clone(),
            clock: self.job.clock,
            zone: self.job.zone.clone(),
            root: self.root.clone(),
            item,
            folder: is_file.then(|| self.place_of(item.folder)),
            may_be_put: is_first,
        };
        Coming {
            item,
            task: tokio::spawn(disk::of_this_run(fetch.run())),
        }
    }

    /// Where the messages of a folder go, below the folder of the export.
    fn place_of(&self, folder: FolderId) -> PathBuf {
        if let Some((_, place)) = self.folders.get(&folder) {
            return place.clone();
        }
        let place = self.places.get(&folder).cloned();
        // It was deleted, and the message is about to go as well.
        place.unwrap_or_else(|| PathBuf::from(folder.raw().to_string()))
    }

    // ----- Writing -----

    async fn save(
        &mut self,
        item: &ExportItem,
        message: Fetched,
        begun: &mut HashMap<FolderId, Current>,
    ) -> Done<()> {
        match self.job.export.kind {
            ExportKind::Eml => self.save_file(item, message).await,
            ExportKind::Mbox => self.save_in_mailbox(item, message, begun).await,
        }
    }

    async fn save_file(&mut self, item: &ExportItem, message: Fetched) -> Done<()> {
        let place = self.place_of(item.folder);
        let file = if let Some((file, _)) = self.folders.get(&item.folder) {
            *file
        } else {
            let name = FileText::new(place.to_string_lossy().into_owned());
            let (store, id) = (&self.job.store, self.job.export.id);
            let file = store.new_export_file(id, item.folder, name).await?;
            self.folders.insert(item.folder, (file, place.clone()));
            file
        };
        if self.current.as_ref().is_none_or(|own| own.file != file) {
            self.make_safe().await?;
            self.current = Some(Current {
                file,
                folder: item.folder,
                mailbox: None,
            });
        }
        let part = disk::message_part(&self.root, item.id);
        if !message.is_put {
            let (root, from) = (self.root.clone(), part.clone());
            let stem = stem_of(
                &message.message,
                item.date,
                &self.job.zone,
                &root.join(&place),
            );
            let put = blocking(move || {
                disk::make_folder(&root, &place)?;
                let folder = root.join(&place);
                match disk::put(&from, &folder, &stem, EML) {
                    // Some disks take less: one that is encrypted, for example.
                    Err(error) if error.kind() == Io::InvalidFilename => {
                        disk::put(&from, &folder, names::shorter(&stem), EML)
                    }
                    put => put,
                }
            });
            put.await.map_err(|error| self.held_by(&error))?;
        }
        self.wrote(item, part.clone());
        if !part.exists() {
            // It has only its new name: after a crash nothing would say that it is this message.
            self.make_safe().await?;
        }
        Ok(())
    }

    async fn save_in_mailbox(
        &mut self,
        item: &ExportItem,
        message: Fetched,
        begun: &mut HashMap<FolderId, Current>,
    ) -> Done<()> {
        if (self.current.as_ref()).is_some_and(|own| own.folder != item.folder) {
            self.finish().await?;
        }
        let part = disk::message_part(&self.root, item.id);
        let sender = message.message.from.as_ref();
        let sender = sender.map(|from| from.address.as_str().to_owned());
        loop {
            if self.current.is_none() {
                self.current = Some(match begun.remove(&item.folder) {
                    Some(current) => current,
                    None => self.new_mailbox(item.folder).await?,
                });
            }
            let Some(mut mailbox) = self.current.as_mut().and_then(|own| own.mailbox.take()) else {
                // It was dropped with an error; the next run opens it again.
                return Err(self.hold(ExportReason::PlaceClosed));
            };
            let (sender, date, part_of) = (sender.clone(), item.date, part.clone());
            let (free_space, root) = (self.job.free_space, self.root.clone());
            let added = blocking(move || {
                let free = || free_space(&root);
                let added = mailbox.add(sender.as_deref(), date, &part_of, free);
                Ok((mailbox, added))
            });
            let (mailbox, added) = added.await.map_err(|error| self.held_by(&error))?;
            let is_empty = mailbox.len() == 0;
            if let Some(current) = &mut self.current {
                current.mailbox = Some(mailbox);
            }
            match added {
                Ok(()) => {
                    self.wrote(item, part);
                    return Ok(());
                }
                Err(Refused::TooLarge) if is_empty => {
                    self.parts.push(part);
                    return self.missed(item, Miss::Lost(ExportLoss::TooLarge));
                }
                // This disk takes no larger file: another one goes on.
                Err(Refused::TooLarge) => self.finish().await?,
                Err(Refused::Io(error)) => {
                    // What is on the disk of it is not known: it is cut back by the next run.
                    if let Some(current) = &mut self.current {
                        current.mailbox = None;
                    }
                    return Err(self.held_by(&error));
                }
            }
        }
    }

    async fn new_mailbox(&mut self, folder: FolderId) -> Done<Current> {
        let (store, id) = (&self.job.store, self.job.export.id);
        let files = store.export_files(id).await?;
        let taken = files.iter().map(|file| file.name.as_str().to_owned());
        let (root, taken, place) = (
            self.root.clone(),
            taken.collect::<Vec<_>>(),
            self.place_of(folder),
        );
        let name = blocking(move || Mailbox::free_name(&root, &place, &taken)).await;
        let name = name.map_err(|error| self.held_by(&error))?;
        let name = FileText::new(name);
        let file = store.new_export_file(id, folder, name.clone()).await?;
        let begun = ExportFile {
            id: file,
            folder,
            name,
            safe_bytes: 0,
            is_whole: false,
        };
        let current = self.reopen(&begun).await?;
        current.ok_or_else(|| self.hold(ExportReason::PlaceClosed))
    }

    fn wrote(&mut self, item: &ExportItem, part: PathBuf) {
        self.outcomes.push((item.id, ExportOutcome::Written));
        self.parts.push(part);
        self.count(1, 0);
    }

    fn count(&mut self, written: u64, failed: u64) {
        self.written += written;
        self.failed += failed;
    }

    /// A message cannot be had.
    fn missed(&mut self, item: &ExportItem, miss: Miss) -> Done<()> {
        let why = match miss {
            Miss::Lost(why) => why,
            Miss::Store(error) => return Err(error.into()),
            Miss::Disk(error) => return Err(self.held_by(&error)),
            Miss::Server(kind, after) => return Err(self.held_by_server(kind, after)),
        };
        self.count(0, 1);
        match why {
            ExportLoss::Gone => self.outcomes.push((item.id, ExportOutcome::Gone)),
            ExportLoss::Refused => {
                let refused = ExportOutcome::Failed(why.code().to_owned());
                self.refusals.push((item.id, refused));
            }
            why => {
                let failed = ExportOutcome::Failed(why.code().to_owned());
                self.outcomes.push((item.id, failed));
            }
        }
        Ok(())
    }

    /// Many were refused in a row. When the server gives out others it is these messages: they are named, and hold nobody up. When it gives
    /// out none they wait with the others, until the user lets it go on; then they are named too, or nothing would ever come after them.
    async fn weigh(&mut self, source: &S) -> Done<()> {
        if std::mem::take(&mut self.job.insists) || self.gives_any(source).await? {
            let refused = std::mem::take(&mut self.refusals);
            self.outcomes.extend(refused);
            return Ok(());
        }
        self.failed -= self.refusals.len() as u64;
        self.refusals.clear();
        Err(self.hold(ExportReason::Refusing))
    }

    /// Whether the server gives out one of a few other messages, each asked for once.
    async fn gives_any(&mut self, source: &S) -> Done<bool> {
        let samples = self.job.store.export_samples(self.job.export.id).await?;
        let refused: Vec<i64> = self.refusals.iter().map(|(id, _)| *id).collect();
        let part = disk::message_part(&self.root, SAMPLE);
        let mut found = Ok(false);
        for sample in samples.iter().filter(|own| !refused.contains(&own.id)) {
            // It may be deleted.
            let Some(message) = self.job.store.message(sample.message).await? else {
                continue;
            };
            let fetch = fetch_into(source, &message.server_id, part.clone());
            let fetched = tokio::select! {
                biased;
                leave = told(&mut self.job.leave) => return Err(Stop::Left(leave)),
                fetched = fetch => fetched,
            };
            found = match fetched {
                Ok(_) => Ok(true),
                Err(Unfetched::Server { kind, after }) if ExportReason::of(kind).is_some() => {
                    Err(self.held_by_server(kind, after))
                }
                Err(Unfetched::Write(error)) => Err(self.held_by(&error)),
                Err(_) => continue,
            };
            break;
        }
        if let Err(error) = blocking(move || disk::remove(&part)).await {
            // It is swept away at the end.
            tracing::debug!(kind = ?error.kind(), "a message that was only tried could not be cleared away");
        }
        found
    }

    /// What was written is on the disk, and then in the store.
    async fn make_safe(&mut self) -> Done<()> {
        self.safe_at = Instant::now();
        self.unsafe_bytes = 0;
        let outcomes = std::mem::take(&mut self.outcomes);
        let parts = std::mem::take(&mut self.parts);
        let (mut file, mut safe_bytes) = (0, 0);
        if let Some(current) = &mut self.current {
            file = current.file;
            if self.job.export.kind == ExportKind::Mbox {
                let Some(mut mailbox) = current.mailbox.take() else {
                    // It was given up: nothing of what waits here is certain.
                    return Ok(());
                };
                let flushed = blocking(move || {
                    let safe_bytes = mailbox.flush()?;
                    Ok((mailbox, safe_bytes))
                });
                let (mailbox, bytes) = flushed.await.map_err(|error| self.held_by(&error))?;
                safe_bytes = bytes;
                if let Some(current) = &mut self.current {
                    current.mailbox = Some(mailbox);
                }
            }
        }
        if !outcomes.is_empty() {
            let (store, id) = (&self.job.store, self.job.export.id);
            store
                .wrote_export(id, file, safe_bytes, false, outcomes)
                .await?;
        }
        let removed = blocking(move || parts.iter().try_for_each(|part| disk::remove(part)));
        if let Err(error) = removed.await {
            // They are swept away at the end.
            tracing::debug!(kind = ?error.kind(), "a message that was saved could not be cleared away");
        }
        Ok(())
    }

    /// Nothing more goes into the file that is open: it gets its name.
    async fn finish(&mut self) -> Done<()> {
        self.make_safe().await?;
        let Some(Current { file, mailbox, .. }) = self.current.take() else {
            return Ok(());
        };
        let Some(mailbox) = mailbox else {
            return Ok(());
        };
        let bytes = mailbox.len();
        let named = blocking(move || mailbox.finish()).await;
        named.map_err(|error| self.held_by(&error))?;
        let (store, id) = (&self.job.store, self.job.export.id);
        store
            .wrote_export(id, file, bytes, true, Vec::new())
            .await?;
        Ok(())
    }

    /// Removes the messages that were fetched and never saved.
    async fn sweep(&self) -> Done<()> {
        let root = self.root.clone();
        let swept = blocking(move || {
            let left = disk::left(&root)?;
            left.iter().try_for_each(|(_, part)| disk::remove(part))
        });
        swept.await.map_err(|error| self.held_by(&error))
    }

    // ----- What it says -----

    fn tell(&self) {
        let export = &self.job.export;
        let done = self.written + self.failed;
        let left = u128::from(export.chosen.saturating_sub(done));
        let bytes = (left * u128::from(export.bytes)).checked_div(u128::from(export.chosen));
        let bytes = bytes
            .and_then(|bytes| u64::try_from(bytes).ok())
            .unwrap_or(0);
        let progress = Progress {
            written: self.written,
            failed: self.failed,
            left: self.speed.left(self.job.clock.now(), bytes, None),
            quarter: wait::quarter(done.saturating_sub(1), done, export.chosen),
            is_shelf: false,
        };
        let _ = self.job.tell.send((export.id, progress));
    }

    /// Something became of a calendar, or of the contacts.
    pub(super) fn tell_shelf(&self) {
        let progress = Progress {
            written: self.written,
            failed: self.failed,
            left: None,
            quarter: None,
            is_shelf: true,
        };
        let _ = self.job.tell.send((self.job.export.id, progress));
    }

    // ----- Why it waits -----

    pub(super) fn hold(&self, reason: ExportReason) -> Stop {
        let now = self.job.clock.now().unix_millis();
        let is_looked_at = matches!(reason, ExportReason::PlaceFull | ExportReason::PlaceGone);
        Stop::Hold(Hold {
            reason,
            until: is_looked_at.then(|| Timestamp::from_unix_millis(now + 60_000)),
        })
    }

    pub(super) fn held_by(&self, error: &io::Error) -> Stop {
        tracing::warn!(kind = ?error.kind(), "something could not be saved where it goes");
        self.hold(match error.kind() {
            // A stick that is pulled out gives errors of all kinds.
            _ if !self.root.is_dir() => ExportReason::PlaceGone,
            Io::StorageFull | Io::QuotaExceeded => ExportReason::PlaceFull,
            _ => ExportReason::PlaceClosed,
        })
    }

    pub(super) fn held_by_server(&mut self, kind: ErrorKind, after: Option<Duration>) -> Stop {
        let hold = held_by_server(kind, after, self.job.misses, self.job.clock.now());
        self.job.misses += 1;
        Stop::Hold(hold)
    }
}

/// What a server's error means that is about everything.
pub(super) fn held_by_server(
    kind: ErrorKind,
    after: Option<Duration>,
    misses: u32,
    now: Timestamp,
) -> Hold {
    let reason = ExportReason::of(kind).unwrap_or(ExportReason::Busy);
    let is_timed = matches!(reason, ExportReason::Busy | ExportReason::Offline);
    let until = is_timed.then(|| wait::Hold::busy(after, misses, now).until);
    Hold {
        reason,
        until: until.flatten(),
    }
}

/// Waits until the run is told to leave off.
pub(super) async fn told(leave: &mut watch::Receiver<Leave>) -> Leave {
    match leave.wait_for(|leave| *leave != Leave::No).await {
        Ok(leave) => *leave,
        // The hub is gone.
        Err(_) => Leave::Pause,
    }
}
