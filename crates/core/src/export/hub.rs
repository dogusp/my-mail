//! The hub of saving: one task that leads through the dialog, keeps the rows of the page, and lets the exports run. What takes long are
//! tasks of their own that report back; an answer for a dialog that is gone changes nothing.
//!
//! One export runs at a time, the oldest first. One that waits, or is paused, holds nobody up. How an export stands is written by the hub
//! alone, after its [`run`](super::run) has ended.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_model::{
    AccountId, CalendarId, Day, Folder, FolderId, FolderRole, Timestamp, folder_tree,
};
use my_mail_store::{
    Export, ExportChoice, ExportId, ExportKind, ExportPlace, ExportState, ExportSums, FileText,
    ImportWait, Store, StoreError,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{Id, JoinSet};
use tokio::time::Instant;

use super::disk::{self, blocking};
use super::names;
use super::run::{self, End, Ended, Hold, Job, Leave, Progress, SPARE};
use super::source::{Sources, Unfetched};
use super::things::Things;
use super::view::{
    ExportAs, ExportCommand, ExportDialog, ExportEvent, ExportFolderRow, ExportLoss, ExportLossRow,
    ExportReason, ExportRow, ExportShelfRow, ExportShelfTick, ExportSum, ExportThingLoss,
    ExportThingLossRow, ExportTrouble, ExportWhat,
};
use super::{Input, Parts};
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::accounts::{Bus, ParentWindow, portal};
use crate::calendar::Wall;
use crate::event::EventSink;
use crate::import::wait::GoesOn;
use crate::import::{Clock, ImportTick};
use crate::mail::Mailbox;
use crate::reading::FileProblem;
use crate::storage::FreeSpace;

/// So many messages that could not be saved are told at once.
const PAGE: u32 = 100;

/// So long an export rests that could not be written down.
const REST: Duration = Duration::from_mins(1);

/// The clock is read again after so long at the latest: it can be set, and the computer can sleep.
const LONGEST_WAIT: Duration = Duration::from_mins(1);

/// How often it is looked whether the list of the messages is complete now.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// So long a run has to make safe what it has when my-mail quits. What it doesn't is fetched again.
const LAST_WORDS: Duration = Duration::from_secs(5);

/// The step the dialog is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    What,
    As,
    Starting,
}

/// An export that is being chosen.
struct New {
    /// Reports for another one are late.
    number: u64,
    /// The last look at the store; answers to those before are late.
    look: u64,
    at: At,
    account: AccountId,
    folders: Vec<Folder>,
    /// `None` until the folders are known; then what is usual is chosen.
    wanted: Option<HashSet<FolderId>>,
    first: Option<Day>,
    last: Option<Day>,
    /// The numbers with all folders chosen, and with those that are.
    all: ExportSums,
    chosen: Option<ExportSums>,
    is_incomplete: bool,
    kind: ExportKind,
    place: Option<PathBuf>,
    /// The free room there.
    free: Option<u64>,
    problem: Option<FileProblem>,
    /// Calendars and contacts are chosen here too.
    has_shelves: bool,
    shelves: Vec<ExportShelfTick>,
    /// What the user said of one; the others are as is usual.
    said: HashMap<Option<CalendarId>, bool>,
}

impl New {
    fn wants_shelves(&self) -> bool {
        self.shelves.iter().any(|own| own.is_wanted)
    }

    fn want_shelf(&mut self, calendar: Option<CalendarId>, is_wanted: bool) {
        self.said.insert(calendar, is_wanted);
        for own in &mut self.shelves {
            if own.calendar == calendar {
                own.is_wanted = is_wanted;
            }
        }
    }

    /// Whether there is something to be saved, and all of it is known.
    fn can_go_on(&self) -> bool {
        if self.wants_shelves() && self.wanted.as_ref().is_some_and(HashSet::is_empty) {
            // No folder is chosen: it does not matter how much of their list is here.
            return true;
        }
        !self.is_incomplete
            && self.chosen.is_some()
            && (self.sum().messages > 0 || self.wants_shelves())
    }

    fn sum(&self) -> ExportSum {
        self.chosen.as_ref().map_or_else(ExportSum::default, |own| {
            let (messages, bytes) = (own.messages, own.bytes);
            ExportSum { messages, bytes }
        })
    }

    /// The room it needs: files of mail are a little larger than what the server counts.
    fn needed(&self) -> u64 {
        let bytes = self.sum().bytes;
        bytes.saturating_add(bytes / 50).saturating_add(SPARE)
    }

    fn trouble(&self) -> Option<ExportTrouble> {
        if self.place.is_none() {
            return Some(ExportTrouble::NoPlace);
        }
        if let Some(problem) = &self.problem {
            return Some(ExportTrouble::Place(problem.clone()));
        }
        let needed = self.needed();
        let free = self.free.filter(|free| *free < needed)?;
        Some(ExportTrouble::NoRoom { needed, free })
    }

    fn choice(&self, zone: &TimeZone) -> ExportChoice {
        choice(
            self.wanted.iter().flatten().copied().collect(),
            self.first,
            self.last,
            zone,
        )
    }

    /// `folder` and all that is in it.
    fn branch(&self, folder: FolderId) -> Vec<FolderId> {
        let rows = folder_tree(&self.folders);
        let Some(at) = (rows.iter()).position(|row| self.folders[row.index].id == folder) else {
            return Vec::new();
        };
        let depth = rows[at].depth;
        let inside = rows[at + 1..].iter().take_while(|row| row.depth > depth);
        let all = std::iter::once(&rows[at]).chain(inside);
        all.map(|row| self.folders[row.index].id).collect()
    }

    fn what(&self, order: &[AccountId]) -> ExportWhat {
        let wanted = |id: FolderId| self.wanted.as_ref().is_some_and(|all| all.contains(&id));
        let count = |sums: &ExportSums, id| {
            let own = sums.folders.iter().find(|(folder, _)| *folder == id);
            own.map_or(0, |(_, count)| *count)
        };
        let rows = folder_tree(&self.folders);
        let tick = |rows: &mut dyn Iterator<Item = FolderId>| {
            let (mut some, mut all) = (false, true);
            for id in rows {
                some |= wanted(id);
                all &= wanted(id);
            }
            match (some, all) {
                (true, true) => ImportTick::On,
                (true, false) => ImportTick::Part,
                _ => ImportTick::Off,
            }
        };
        let folders = rows.iter().enumerate().map(|(at, row)| {
            let folder = &self.folders[row.index];
            let inside = rows[at + 1..]
                .iter()
                .take_while(|own| own.depth > row.depth);
            let mut branch = std::iter::once(row).chain(inside);
            let messages = match &self.chosen {
                Some(chosen) if wanted(folder.id) => count(chosen, folder.id),
                _ => count(&self.all, folder.id),
            };
            ExportFolderRow {
                folder: folder.id,
                name: folder.name.clone(),
                depth: row.depth,
                messages,
                tick: tick(&mut branch.by_ref().map(|row| self.folders[row.index].id)),
            }
        });
        ExportWhat {
            accounts: order.to_vec(),
            account: self.account,
            folders: folders.collect(),
            all: tick(&mut rows.iter().map(|row| self.folders[row.index].id)),
            first: self.first,
            last: self.last,
            sum: self.chosen.as_ref().map(|_| self.sum()),
            is_incomplete: self.is_incomplete,
        }
    }

    fn view(&self, order: &[AccountId]) -> ExportDialog {
        match self.at {
            At::What => ExportDialog::What(self.what(order)),
            At::As | At::Starting => ExportDialog::As(ExportAs {
                kind: self.kind,
                place: self.place.clone(),
                sum: self.sum(),
                trouble: self.trouble(),
                is_starting: self.at == At::Starting,
            }),
        }
    }
}

fn choice(
    folders: Vec<FolderId>,
    first: Option<Day>,
    last: Option<Day>,
    zone: &TimeZone,
) -> ExportChoice {
    // Two days in the wrong order are the same time.
    let (first, last) = match (first, last) {
        (Some(first), Some(last)) if last < first => (Some(last), Some(first)),
        other => other,
    };
    let wall = Wall::new(zone.clone());
    ExportChoice {
        folders,
        from: first.map(|day| wall.start_of(day)),
        until: last.map(|day| wall.start_of(day.plus(1))),
    }
}

/// What is chosen at first: everything but the bin and junk mail, with what is in them.
fn usual(folders: &[Folder]) -> HashSet<FolderId> {
    let mut wanted = HashSet::new();
    let mut left_out_at = None;
    for row in folder_tree(folders) {
        if left_out_at.is_some_and(|depth| row.depth > depth) {
            continue;
        }
        let folder = &folders[row.index];
        let is_left_out = matches!(
            folder.role,
            FolderRole::DeletedItems | FolderRole::JunkEmail
        );
        left_out_at = is_left_out.then_some(row.depth);
        if !is_left_out {
            wanted.insert(folder.id);
        }
    }
    wanted
}

/// The calendars and contacts of `account` that can be saved. The user's own are chosen at first, and not what others keep: a colleague's
/// calendar, or one that was subscribed to.
async fn shelves(store: &Store, account: AccountId) -> Result<Vec<ExportShelfTick>, StoreError> {
    let calendars = store.calendars().await?.into_iter();
    let calendars = calendars.filter(|own| {
        own.account == account && !own.is_going && own.record.calendar.rights.see_details
    });
    let mut shelves: Vec<_> = calendars
        .map(|own| ExportShelfTick {
            calendar: Some(own.id),
            name: own.record.calendar.name,
            is_wanted: !own.is_opened && own.record.calendar.rights.add,
        })
        .collect();
    let places = store.contact_places().await?;
    if places.iter().any(|own| own.account == account) {
        shelves.push(ExportShelfTick {
            calendar: None,
            name: String::new(),
            is_wanted: true,
        });
    }
    Ok(shelves)
}

/// What a look at the store found.
struct Looked {
    shelves: Vec<ExportShelfTick>,
    folders: Vec<Folder>,
    wanted: HashSet<FolderId>,
    all: ExportSums,
    chosen: ExportSums,
    is_incomplete: bool,
}

async fn look(
    store: Store,
    account: AccountId,
    wanted: Option<HashSet<FolderId>>,
    days: [Option<Day>; 2],
    zone: TimeZone,
    has_shelves: bool,
) -> Result<Looked, StoreError> {
    let folders = store.folders(account).await?;
    let shown = folder_tree(&folders);
    let shown: Vec<FolderId> = shown.iter().map(|row| folders[row.index].id).collect();
    // One that is gone meanwhile is not chosen any more.
    let wanted: HashSet<_> = match wanted {
        Some(wanted) => shown
            .iter()
            .copied()
            .filter(|id| wanted.contains(id))
            .collect(),
        None => usual(&folders),
    };
    let choose = |folders| choice(folders, days[0], days[1], &zone);
    let all = store.export_sums(account, choose(shown)).await?;
    let own: Vec<_> = wanted.iter().copied().collect();
    let chosen = store.export_sums(account, choose(own.clone())).await?;
    let mut is_incomplete = !store.folder_sync_state(account).await?.is_complete();
    for folder in own {
        if is_incomplete {
            break;
        }
        is_incomplete = !store.message_sync_state(folder).await?.is_complete();
    }
    let shelves = if has_shelves {
        shelves(&store, account).await?
    } else {
        Vec::new()
    };
    Ok(Looked {
        shelves,
        folders,
        wanted,
        all,
        chosen,
        is_incomplete,
    })
}

/// Why an export did not begin.
enum NotBegun {
    Place(io::Error),
    /// The path of the folder is no text.
    NoText,
    Store(StoreError),
}

impl From<StoreError> for NotBegun {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// What is to be saved, and as what.
struct Chosen {
    account: AccountId,
    kind: ExportKind,
    choice: ExportChoice,
    shelves: Vec<(Option<CalendarId>, FileText)>,
}

async fn begin(
    store: &Store,
    chosen: Chosen,
    place: PathBuf,
    now: Timestamp,
) -> Result<bool, NotBegun> {
    let Chosen {
        account,
        kind,
        choice,
        shelves,
    } = chosen;
    let accounts = store.accounts().await?;
    let name = accounts.iter().find(|own| own.id == account);
    let Some(name) = name.map(|own| names::account(own.label())) else {
        return Ok(false);
    };
    let folder = blocking(move || disk::new_folder(&place, &name));
    let folder = folder.await.map_err(NotBegun::Place)?;
    let begun = async {
        let place = ExportPlace::new(&folder).ok_or(NotBegun::NoText)?;
        let export = store.new_export(account, kind, place, choice, now).await?;
        Ok(store.add_export_shelves(export, shelves).await? && store.begin_export(export).await?)
    };
    let begun = begun.await;
    if !matches!(begun, Ok(true)) {
        // Nothing is in it.
        let _ = blocking(move || std::fs::remove_dir(folder)).await;
    }
    begun
}

/// What the dialog is about.
enum Talk {
    New(Box<New>),
    /// What could not be saved.
    Result(ExportId),
}

/// What a task has to say.
enum Report {
    Looked(u64, u64, Result<Looked, StoreError>),
    /// The free room of a place that was chosen, where it is known. One that is no folder is a problem.
    Room(u64, PathBuf, Result<Option<u64>, FileProblem>),
    Begun(u64, Result<bool, NotBegun>),
    Losses(ExportId, i64, Result<Vec<ExportLossRow>, StoreError>),
    ThingLosses(ExportId, i64, Result<Vec<ExportThingLossRow>, StoreError>),
    /// The folder was shown, or not; `true` when it is gone.
    Opened(Option<bool>),
    Ran(ExportId, Ended),
    /// One that did not run was stopped.
    Finished(ExportId, Ended),
}

/// An export that did not run and was stopped: its files get their names.
struct Finishing {
    task: Id,
    /// How it is to stand then: the user's last word counts.
    then: ExportState,
}

/// The export that runs.
struct Running {
    export: ExportId,
    account: AccountId,
    task: Id,
    leave: watch::Sender<Leave>,
    /// How it is to stand when it has left off. `None`: as it does.
    then: Option<ExportState>,
}

#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Hub<M, S> {
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    sources: S,
    things: Arc<dyn Things>,
    bus: Bus,
    documents: Option<PathBuf>,
    zone: fn() -> TimeZone,
    free_space: FreeSpace,
    clock: Clock,
    events: EventSink,
    /// The accounts in the user's order, with what each signs in with.
    known: Mailboxes<M>,
    order: Vec<AccountId>,
    running: Option<Running>,
    /// Nobody else writes into the files of these.
    finishing: HashMap<ExportId, Finishing>,
    /// Exports the user let go on though the server had refused one message after the other.
    insisted: HashSet<ExportId>,
    progress: Option<(ExportId, Progress)>,
    /// Which one runs next is to be found out, now or then.
    may_run: bool,
    run_at: Option<Instant>,
    /// Exports that need not wait any longer.
    freed: HashSet<ExportId>,
    /// Exports that are left alone for a while.
    resting: HashMap<ExportId, Instant>,
    /// How often in a row the server had no time for each.
    misses: HashMap<ExportId, u32>,
    is_connected_anew: bool,
    is_signed_in_anew: bool,
    talk: Option<Talk>,
    told_dialog: Option<ExportDialog>,
    look_at: Option<Instant>,
    page_is_open: bool,
    rows: Vec<ExportRow>,
    told_rows: Option<Vec<ExportRow>>,
    shelf_rows: Vec<ExportShelfRow>,
    /// Nothing is told where there are none and never were.
    told_shelf_rows: Vec<ExportShelfRow>,
    told_shelves: Vec<ExportShelfTick>,
    rows_are_stale: bool,
    last_number: u64,
    tasks: JoinSet<()>,
    report: mpsc::UnboundedSender<Report>,
    reports: mpsc::UnboundedReceiver<Report>,
    tell_progress: mpsc::UnboundedSender<(ExportId, Progress)>,
    progresses: mpsc::UnboundedReceiver<(ExportId, Progress)>,
}

impl<M: Mailbox, S: Sources> Hub<M, S> {
    pub(super) fn new(parts: Parts<M, S>) -> Self {
        let (report, reports) = mpsc::unbounded_channel();
        let (tell_progress, progresses) = mpsc::unbounded_channel();
        Self {
            store: parts.store,
            mailboxes: parts.mailboxes,
            network: parts.network,
            sources: parts.sources,
            things: parts.things,
            bus: parts.bus,
            documents: parts.documents,
            zone: parts.zone,
            free_space: parts.free_space,
            clock: parts.clock,
            events: parts.events,
            known: Vec::new(),
            order: Vec::new(),
            running: None,
            finishing: HashMap::new(),
            insisted: HashSet::new(),
            progress: None,
            may_run: true,
            run_at: None,
            freed: HashSet::new(),
            resting: HashMap::new(),
            misses: HashMap::new(),
            // What waited for that when my-mail ended is tried once.
            is_connected_anew: true,
            is_signed_in_anew: true,
            talk: None,
            told_dialog: None,
            look_at: None,
            page_is_open: false,
            rows: Vec::new(),
            told_rows: None,
            shelf_rows: Vec::new(),
            told_shelf_rows: Vec::new(),
            told_shelves: Vec::new(),
            rows_are_stale: true,
            last_number: 0,
            tasks: JoinSet::new(),
            report,
            reports,
            tell_progress,
            progresses,
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        self.follow_accounts();
        loop {
            self.choose_next().await;
            self.read_rows().await;
            self.tell();
            let (run_at, look_at) = (self.run_at, self.look_at);
            let never = Instant::now();
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Shutdown(reply)) => {
                        self.shut_down().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts(),
                Ok(()) = self.network.changed() => {
                    self.is_connected_anew |= *self.network.borrow_and_update() != Connectivity::Offline;
                    self.may_run = true;
                    self.rows_are_stale = true;
                }
                Some(report) = self.reports.recv() => self.reported(report).await,
                Some(done) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Err(error) = done {
                        self.broke(error.id());
                    }
                }
                Some((export, progress)) = self.progresses.recv() => self.went_on(export, progress),
                () = tokio::time::sleep_until(run_at.unwrap_or(never)), if run_at.is_some() => {
                    self.run_at = None;
                    self.may_run = true;
                }
                () = tokio::time::sleep_until(look_at.unwrap_or(never)), if look_at.is_some() => {
                    self.look_at = None;
                    self.look();
                }
            }
        }
    }

    fn spawn(&mut self, work: impl Future<Output = Report> + Send + 'static) -> Id {
        let report = self.report.clone();
        let task = self.tasks.spawn(async move {
            let _ = report.send(work.await);
        });
        task.id()
    }

    fn emit(&self, event: ExportEvent) {
        self.events.emit(Event::Export(event));
    }

    fn failed(&self, error: &StoreError) {
        tracing::error!(%error, "an export could not be changed");
        self.emit(ExportEvent::Failed(error.to_string()));
    }

    /// What is written becomes safe before my-mail quits.
    async fn shut_down(&mut self) {
        if let Some(running) = &self.running {
            running.leave.send_replace(Leave::Pause);
            let task = running.task;
            let ends = async {
                while let Some(done) = self.tasks.join_next_with_id().await {
                    let id = done.map_or_else(|error| error.id(), |(id, ())| id);
                    if id == task {
                        break;
                    }
                }
            };
            if tokio::time::timeout(LAST_WORDS, ends).await.is_err() {
                tracing::warn!(
                    "an export did not end in time; what it did not write down is fetched again"
                );
            }
        }
        self.tasks.shutdown().await;
    }

    /// A task failed.
    fn broke(&mut self, task: Id) {
        tracing::error!("a task of an export failed");
        if let Some(running) = self.running.take_if(|own| own.task == task) {
            self.resting.insert(running.export, Instant::now() + REST);
            self.progress = None;
            self.may_run = true;
            self.rows_are_stale = true;
        }
        // It is paused, and can be stopped again.
        let before = self.finishing.len();
        self.finishing.retain(|_, own| own.task != task);
        self.may_run |= self.finishing.len() < before;
        // The dialog must not wait for ever.
        if let Some(Talk::New(new)) = &mut self.talk
            && new.at == At::Starting
        {
            new.at = At::As;
        }
    }

    /// The accounts changed. The rows of one that is being removed go, and come back with it.
    fn follow_accounts(&mut self) {
        let known = self.mailboxes.borrow_and_update().clone();
        if let Some(running) = &mut self.running {
            let own = |all: &Mailboxes<M>| {
                let own = all.iter().find(|(account, _)| *account == running.account);
                own.map(|(_, mailbox)| mailbox.clone())
            };
            match (own(&self.known), own(&known)) {
                // Its account goes. Nothing is written about that: Undo lets it go on.
                (_, None) => {
                    running.then = None;
                    running.leave.send_replace(Leave::Pause);
                }
                (Some(before), Some(now)) if !before.is_same(&now) => {
                    // It goes on with what the account signs in with now.
                    running.leave.send_replace(Leave::Pause);
                }
                _ => {}
            }
        }
        self.order = known.iter().map(|(account, _)| *account).collect();
        self.known = known;
        self.rows_are_stale = true;
        self.is_signed_in_anew = true;
        self.may_run = true;
        let is_gone =
            matches!(&self.talk, Some(Talk::New(new)) if !self.order.contains(&new.account));
        if is_gone {
            let has_shelves = matches!(&self.talk, Some(Talk::New(new)) if new.has_shelves);
            self.talk = None;
            self.open(has_shelves);
        }
    }

    // ----- Running -----

    /// Whether an export can run now.
    fn is_due(&self, own: &Export) -> bool {
        let rests = self.resting.get(&own.id);
        if own.is_suspended
            || !self.order.contains(&own.account)
            || self.finishing.contains_key(&own.id)
            || rests.is_some_and(|until| *until > Instant::now())
        {
            return false;
        }
        match own.state {
            ExportState::Queued | ExportState::Running => true,
            ExportState::Waiting if self.freed.contains(&own.id) => true,
            ExportState::Waiting => match goes_on(own.reason.as_deref()) {
                GoesOn::Time | GoesOn::Connection => {
                    own.retry_at.is_none_or(|at| at <= self.clock.now())
                }
                GoesOn::SignIn | GoesOn::User => false,
            },
            _ => false,
        }
    }

    /// Lets the next export run, if none does.
    async fn choose_next(&mut self) {
        if !std::mem::take(&mut self.may_run) {
            return;
        }
        let exports = match self.store.exports().await {
            Ok(exports) => exports,
            Err(error) => {
                self.failed(&error);
                self.run_at = Some(Instant::now() + REST);
                return;
            }
        };
        let is_connected = std::mem::take(&mut self.is_connected_anew);
        let is_signed_in = std::mem::take(&mut self.is_signed_in_anew);
        for own in exports
            .iter()
            .filter(|own| own.state == ExportState::Waiting)
        {
            let is_freed = match goes_on(own.reason.as_deref()) {
                GoesOn::Connection => is_connected,
                GoesOn::SignIn => is_signed_in,
                _ => false,
            };
            if is_freed {
                self.freed.insert(own.id);
            }
        }
        // When it does not run any more, or there is a connection, this is asked again.
        if self.running.is_some() || *self.network.borrow() == Connectivity::Offline {
            return;
        }
        for own in &exports {
            if self.is_due(own) && self.start_run(own).await {
                return;
            }
        }
        let now = Instant::now();
        let waits = exports.iter().filter_map(|own| match own.state {
            ExportState::Waiting => own.retry_at,
            _ => None,
        });
        let waits = waits.map(|at| now + self.clock.until(at) / self.clock.times());
        let rests = self.resting.values().copied().filter(|until| *until > now);
        let next = waits.chain(rests).min();
        self.run_at = next.map(|at| at.clamp(now + Duration::from_millis(5), now + LONGEST_WAIT));
    }

    /// Whether it runs now.
    async fn start_run(&mut self, own: &Export) -> bool {
        self.freed.remove(&own.id);
        self.resting.remove(&own.id);
        let misses = self.misses.get(&own.id).copied().unwrap_or(0);
        let source = match self.sources.source(own.account) {
            Ok(source) => source,
            Err(why) => {
                let (kind, after) = match why {
                    Unfetched::Server { kind, after } => (kind, after),
                    _ => (my_mail_provider::ErrorKind::Other, None),
                };
                let hold = run::held_by_server(kind, after, misses, self.clock.now());
                self.misses.insert(own.id, misses + 1);
                self.hold(own.id, hold).await;
                return false;
            }
        };
        if !self.set(own.id, ExportState::Running, None).await {
            return false;
        }
        let (leave, told) = watch::channel(Leave::No);
        let mut job = self.job(own, Some(source), told, misses);
        job.insists = self.insisted.remove(&own.id);
        let id = own.id;
        let task = self.spawn(async move { Report::Ran(id, run::run(job).await) });
        self.running = Some(Running {
            export: id,
            account: own.account,
            task,
            leave,
            then: Some(ExportState::Queued),
        });
        true
    }

    fn job<Q>(
        &self,
        own: &Export,
        source: Option<Q>,
        leave: watch::Receiver<Leave>,
        misses: u32,
    ) -> Job<Q> {
        Job {
            store: self.store.clone(),
            export: own.clone(),
            source,
            things: Some(Arc::clone(&self.things)),
            zone: (self.zone)(),
            free_space: self.free_space,
            clock: self.clock,
            misses,
            insists: false,
            tell: self.tell_progress.clone(),
            leave,
        }
    }

    /// Writes down how an export stands. Whether it does.
    async fn set(
        &mut self,
        export: ExportId,
        state: ExportState,
        wait: Option<ImportWait>,
    ) -> bool {
        self.rows_are_stale = true;
        let now = Timestamp::now();
        match self.store.set_export_state(export, state, wait, now).await {
            Ok(is_set) => is_set,
            Err(error) => {
                self.failed(&error);
                self.resting.insert(export, Instant::now() + REST);
                self.run_at.get_or_insert(Instant::now() + REST);
                false
            }
        }
    }

    async fn hold(&mut self, export: ExportId, hold: Hold) {
        let wait = ImportWait {
            reason: hold.reason.code().to_owned(),
            retry_at: hold.until,
        };
        self.set(export, ExportState::Waiting, Some(wait)).await;
    }

    async fn ran(&mut self, export: ExportId, ended: Ended) {
        let running = self.running.take();
        let then = running.and_then(|own| own.then);
        self.progress = None;
        self.rows_are_stale = true;
        self.may_run = true;
        self.misses.insert(export, ended.misses);
        match ended.end {
            End::Done => {
                if self.set(export, ExportState::Done, None).await {
                    self.misses.remove(&export);
                } else {
                    // A file was taken away, and what was in it waits again.
                    self.resting.insert(export, Instant::now() + REST);
                }
            }
            // The user's word counts more than why it would have waited.
            _ if then == Some(ExportState::Paused) => {
                self.set(export, ExportState::Paused, None).await;
            }
            // Unless it was told to go on after that.
            End::Left(Leave::Stop) if then != Some(ExportState::Queued) => {
                self.set(export, ExportState::Stopped, None).await;
            }
            _ if then == Some(ExportState::Stopped) => self.finish(export).await,
            End::Held(hold) => self.hold(export, hold).await,
            End::Left(_) => {}
            End::Store(error) => {
                self.failed(&error);
                self.resting.insert(export, Instant::now() + REST);
            }
        }
    }

    /// The files of an export that does not run get their names, and then it is stopped.
    async fn finish(&mut self, export: ExportId) {
        if let Some(finishing) = self.finishing.get_mut(&export) {
            finishing.then = ExportState::Stopped;
            self.set(export, ExportState::Paused, None).await;
            return;
        }
        let own = match one(&self.store, export).await {
            Ok(own) => own,
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        let Some(own) =
            own.filter(|own| !matches!(own.state, ExportState::Stopped | ExportState::Done))
        else {
            return;
        };
        // Until then it does not go on by itself.
        self.set(export, ExportState::Paused, None).await;
        let (_, told) = watch::channel(Leave::No);
        let job = self.job(&own, None::<S::Source>, told, 0);
        let task = self.spawn(async move { Report::Finished(export, run::run(job).await) });
        let then = ExportState::Stopped;
        self.finishing.insert(export, Finishing { task, then });
    }

    fn went_on(&mut self, export: ExportId, progress: Progress) {
        if self.running.as_ref().is_none_or(|own| own.export != export) {
            return;
        }
        self.rows_are_stale |= progress.is_shelf;
        self.progress = Some((export, progress));
        self.show_progress();
        if let Some(quarter) = progress.quarter
            && self.page_is_open
        {
            self.emit(ExportEvent::Quarter { export, quarter });
        }
    }

    /// The numbers of the export that runs are better than those of the store.
    fn show_progress(&mut self) {
        if let Some((export, progress)) = &self.progress
            && let Some(row) = self.rows.iter_mut().find(|row| row.export == *export)
        {
            (row.written, row.failed, row.left) =
                (progress.written, progress.failed, progress.left);
        }
    }

    /// The export that runs is to leave off, and to stand like this then. `false` when it doesn't run.
    fn interrupt(&mut self, export: ExportId, leave: Leave, then: ExportState) -> bool {
        match &mut self.running {
            Some(running) if running.export == export => {
                running.then = Some(then);
                running.leave.send_replace(leave);
                true
            }
            _ => false,
        }
    }

    // ----- What is told -----

    fn dialog(&self) -> Option<ExportDialog> {
        match self.talk.as_ref()? {
            Talk::New(new) => Some(new.view(&self.order)),
            Talk::Result(export) => {
                let row = self.rows.iter().find(|row| row.export == *export)?;
                Some(ExportDialog::Result(row.clone()))
            }
        }
    }

    fn tell(&mut self) {
        let dialog = self.dialog();
        if dialog != self.told_dialog {
            self.told_dialog.clone_from(&dialog);
            self.emit(ExportEvent::Dialog(dialog.map(Box::new)));
        }
        let shelves = match &self.talk {
            Some(Talk::New(new)) => new.shelves.as_slice(),
            _ => &[],
        };
        if shelves != self.told_shelves {
            self.told_shelves = shelves.to_vec();
            self.emit(ExportEvent::Shelves(self.told_shelves.clone()));
        }
        let are_seen = !self.rows_are_stale
            && (self.page_is_open || matches!(self.talk, Some(Talk::Result(_))));
        if are_seen && self.told_shelf_rows != self.shelf_rows {
            self.told_shelf_rows.clone_from(&self.shelf_rows);
            self.emit(ExportEvent::ShelfRows(self.shelf_rows.clone()));
        }
        if self.page_is_open && !self.rows_are_stale && self.told_rows.as_ref() != Some(&self.rows)
        {
            self.told_rows = Some(self.rows.clone());
            self.emit(ExportEvent::Rows(self.rows.clone()));
        }
    }

    /// Reads the rows when somebody sees them and they may have changed.
    async fn read_rows(&mut self) {
        let is_seen = self.page_is_open || matches!(self.talk, Some(Talk::Result(_)));
        if !is_seen || !std::mem::take(&mut self.rows_are_stale) {
            return;
        }
        let exports = match self.store.exports().await {
            Ok(exports) => exports,
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        let is_offline = *self.network.borrow() == Connectivity::Offline;
        let runs = self.running.as_ref().map(|own| own.export);
        let mut rows = Vec::new();
        let mut shelf_rows = Vec::new();
        for own in exports {
            if own.is_suspended
                || own.state == ExportState::New
                || !self.order.contains(&own.account)
            {
                continue;
            }
            match shelf_rows_of(&self.store, own.id).await {
                Ok(own) => shelf_rows.extend(own),
                Err(error) => {
                    self.failed(&error);
                    return;
                }
            }
            let is_queued = own.state == ExportState::Queued
                || (own.state == ExportState::Running && runs != Some(own.id));
            let reason = own.reason.as_deref().and_then(ExportReason::from_code);
            rows.push(ExportRow {
                export: own.id,
                account: own.account,
                kind: own.kind,
                place: own.place.path().to_path_buf(),
                state: if is_queued {
                    ExportState::Queued
                } else {
                    own.state
                },
                reason: reason
                    .or_else(|| (is_queued && is_offline).then_some(ExportReason::Offline)),
                until: own.retry_at,
                after: if is_queued { runs } else { None },
                chosen: own.chosen,
                written: own.written,
                failed: own.failed,
                left: None,
                ended: own.ended_at,
            });
        }
        rows.reverse();
        self.rows = rows;
        self.shelf_rows = shelf_rows;
        self.show_progress();
    }

    // ----- Commands -----

    async fn command(&mut self, command: ExportCommand) {
        match command {
            ExportCommand::Query => {
                self.page_is_open = true;
                self.rows_are_stale = true;
                self.told_rows = None;
                // A page that opens anew shows the dialog that is open.
                self.told_dialog = None;
                (self.told_shelf_rows, self.told_shelves) = (Vec::new(), Vec::new());
                let dialog = self.dialog();
                if dialog.is_none() {
                    self.emit(ExportEvent::Dialog(None));
                }
            }
            ExportCommand::Close => self.page_is_open = false,
            ExportCommand::Open => self.open(false),
            ExportCommand::OpenAll => self.open(true),
            ExportCommand::Account(account) => self.choose_account(account),
            ExportCommand::Want { folder, is_wanted } => self.want(Some(folder), is_wanted),
            ExportCommand::WantAll(is_wanted) => self.want(None, is_wanted),
            ExportCommand::WantCalendar {
                calendar,
                is_wanted,
            } => {
                if let Some(new) = self.at(At::What) {
                    new.want_shelf(Some(calendar), is_wanted);
                }
            }
            ExportCommand::WantContacts(is_wanted) => {
                if let Some(new) = self.at(At::What) {
                    new.want_shelf(None, is_wanted);
                }
            }
            ExportCommand::First(day) => self.set_days(|new| new.first = day),
            ExportCommand::Last(day) => self.set_days(|new| new.last = day),
            ExportCommand::Kind(kind) => {
                if let Some(new) = self.at(At::As) {
                    new.kind = kind;
                }
            }
            ExportCommand::Place(place) => {
                if let Some(new) = self.at(At::As) {
                    new.place = Some(place);
                    self.look_at_place();
                }
            }
            ExportCommand::Continue => self.go_on(),
            ExportCommand::Back => {
                if let Some(new) = self.at(At::As) {
                    new.at = At::What;
                }
            }
            ExportCommand::Start => self.start(),
            ExportCommand::Dismiss => {
                if self.at(At::Starting).is_none() {
                    self.talk = None;
                    self.look_at = None;
                }
            }
            ExportCommand::Pause(export) => {
                if !self.interrupt(export, Leave::Pause, ExportState::Paused) {
                    if let Some(finishing) = self.finishing.get_mut(&export) {
                        finishing.then = ExportState::Paused;
                    }
                    self.set(export, ExportState::Paused, None).await;
                }
            }
            ExportCommand::GoOn(export) => self.let_go_on(export).await,
            ExportCommand::Stop(export) => {
                if !self.interrupt(export, Leave::Stop, ExportState::Stopped) {
                    self.finish(export).await;
                }
            }
            ExportCommand::OpenPlace { export, window } => self.open_place(export, window).await,
            ExportCommand::ShowResult(export) => {
                if self.at(At::Starting).is_none() {
                    self.talk = Some(Talk::Result(export));
                    self.rows_are_stale = true;
                }
            }
            ExportCommand::Losses { export, after } => {
                let store = self.store.clone();
                self.spawn(async move {
                    let rows = losses(&store, export, after).await;
                    Report::Losses(export, after, rows)
                });
            }
            ExportCommand::ThingLosses { export, after } => {
                let store = self.store.clone();
                self.spawn(async move {
                    let rows = thing_losses(&store, export, after).await;
                    Report::ThingLosses(export, after, rows)
                });
            }
        }
    }

    fn choose_account(&mut self, account: AccountId) {
        let is_there = self.order.contains(&account);
        if let Some(new) = self.at(At::What)
            && is_there
            && new.account != account
        {
            new.account = account;
            new.folders.clear();
            (new.wanted, new.chosen) = (None, None);
            new.shelves.clear();
            new.said.clear();
            new.all = ExportSums::default();
            self.look();
        }
    }

    async fn let_go_on(&mut self, export: ExportId) {
        self.misses.remove(&export);
        self.resting.remove(&export);
        self.may_run = true;
        if let Some(running) = &mut self.running
            && running.export == export
        {
            // It was only just told to leave off.
            running.then = Some(ExportState::Queued);
            return;
        }
        if let Some(finishing) = self.finishing.get_mut(&export) {
            // It goes on when its files have their names; until then it is not due.
            finishing.then = ExportState::Queued;
        }
        let was = match one(&self.store, export).await {
            Ok(own) => own,
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        let reason = was.and_then(|own| ExportReason::from_code(own.reason.as_deref()?));
        if reason == Some(ExportReason::Refusing) {
            self.insisted.insert(export);
        }
        self.set(export, ExportState::Queued, None).await;
    }

    async fn open_place(&mut self, export: ExportId, window: ParentWindow) {
        let place = match one(&self.store, export).await {
            Ok(own) => own.map(|own| own.place.path().to_path_buf()),
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        let bus = self.bus.clone();
        self.spawn(async move {
            let Some(place) = place else {
                return Report::Opened(Some(true));
            };
            let asked = portal::open_folder(&bus, &place, &window).await;
            let is_there = blocking(move || Ok(place.is_dir())).await.unwrap_or(false);
            Report::Opened(asked.err().map(|error| {
                tracing::warn!(
                    reason = error.kind(),
                    "the folder of an export was not shown"
                );
                !is_there
            }))
        });
    }

    /// The export that is being chosen, if it is at this step.
    fn at(&mut self, at: At) -> Option<&mut New> {
        match &mut self.talk {
            Some(Talk::New(new)) if new.at == at => Some(new),
            _ => None,
        }
    }

    fn new_of(&mut self, number: u64) -> Option<&mut New> {
        match &mut self.talk {
            Some(Talk::New(new)) if new.number == number => Some(new),
            _ => None,
        }
    }

    fn next_number(&mut self) -> u64 {
        self.last_number += 1;
        self.last_number
    }

    fn open(&mut self, has_shelves: bool) {
        let is_open = matches!(self.talk, Some(Talk::New(_)));
        let Some(account) = self.order.first().copied().filter(|_| !is_open) else {
            return;
        };
        let number = self.next_number();
        self.talk = Some(Talk::New(Box::new(New {
            number,
            look: 0,
            at: At::What,
            account,
            folders: Vec::new(),
            wanted: None,
            first: None,
            last: None,
            all: ExportSums::default(),
            chosen: None,
            is_incomplete: false,
            kind: ExportKind::Mbox,
            place: None,
            free: None,
            problem: None,
            has_shelves,
            shelves: Vec::new(),
            said: HashMap::new(),
        })));
        self.look();
    }

    /// Counts what is chosen, away from here: a large mailbox takes a moment.
    fn look(&mut self) {
        let look_number = self.next_number();
        let (store, zone) = (self.store.clone(), (self.zone)());
        let Some(new) = self.at(At::What) else {
            return;
        };
        new.look = look_number;
        let (number, account) = (new.number, new.account);
        let (wanted, days) = (new.wanted.clone(), [new.first, new.last]);
        let has_shelves = new.has_shelves;
        self.spawn(async move {
            let looked = look(store, account, wanted, days, zone, has_shelves).await;
            Report::Looked(number, look_number, looked)
        });
    }

    fn looked(&mut self, number: u64, look: u64, looked: Result<Looked, StoreError>) {
        let Some(new) = self.new_of(number).filter(|new| new.look == look) else {
            return;
        };
        match looked {
            Ok(looked) => {
                new.folders = looked.folders;
                new.shelves = looked.shelves;
                for own in &mut new.shelves {
                    let said = new.said.get(&own.calendar);
                    own.is_wanted = said.copied().unwrap_or(own.is_wanted);
                }
                new.wanted = Some(looked.wanted);
                new.all = looked.all;
                new.chosen = Some(looked.chosen);
                new.is_incomplete = looked.is_incomplete;
                let looks_again = looked.is_incomplete;
                self.look_at = looks_again.then(|| Instant::now() + LOOK_AGAIN);
            }
            Err(error) => {
                self.talk = None;
                self.failed(&error);
            }
        }
    }

    fn want(&mut self, folder: Option<FolderId>, is_wanted: bool) {
        let Some(new) = self.at(At::What) else {
            return;
        };
        let branch = match folder {
            Some(folder) => new.branch(folder),
            None => new.folders.iter().map(|own| own.id).collect(),
        };
        let Some(wanted) = &mut new.wanted else {
            return;
        };
        for folder in branch {
            if is_wanted {
                wanted.insert(folder);
            } else {
                wanted.remove(&folder);
            }
        }
        new.chosen = None;
        self.look();
    }

    fn set_days(&mut self, set: impl FnOnce(&mut New)) {
        if let Some(new) = self.at(At::What) {
            set(new);
            new.chosen = None;
            self.look();
        }
    }

    fn go_on(&mut self) {
        let last = self.rows.first().map(|row| row.place.clone());
        let documents = self.documents.clone();
        let Some(new) = self.at(At::What) else {
            return;
        };
        if !new.can_go_on() {
            return;
        }
        new.at = At::As;
        if new.place.is_none() {
            // Where the last one went, or the user's documents.
            let last = last.as_deref().and_then(Path::parent);
            let last = last.filter(|place| place.is_dir()).map(Path::to_path_buf);
            new.place = last.or_else(|| documents.filter(|place| place.is_dir()));
        }
        self.look_at = None;
        self.look_at_place();
    }

    fn look_at_place(&mut self) {
        let free_space = self.free_space;
        let Some(new) = self.at(At::As) else {
            return;
        };
        (new.free, new.problem) = (None, None);
        let (number, Some(place)) = (new.number, new.place.clone()) else {
            return;
        };
        self.spawn(async move {
            let own = place.clone();
            let room = blocking(move || Ok(own.is_dir().then(|| free_space(&own))));
            let room = room.await.ok().flatten();
            Report::Room(number, place, room.ok_or(FileProblem::NoFolder))
        });
    }

    fn start(&mut self) {
        let (store, zone) = (self.store.clone(), (self.zone)());
        let now = Timestamp::now();
        let Some(new) = self.at(At::As) else {
            return;
        };
        let (None, Some(place)) = (new.trouble(), new.place.clone()) else {
            return;
        };
        new.at = At::Starting;
        let number = new.number;
        let shelves = new.shelves.iter().filter(|own| own.is_wanted);
        let shelves = shelves.map(|own| (own.calendar, FileText::new(own.name.clone())));
        let chosen = Chosen {
            account: new.account,
            kind: new.kind,
            choice: new.choice(&zone),
            shelves: shelves.collect(),
        };
        self.spawn(async move { Report::Begun(number, begin(&store, chosen, place, now).await) });
    }

    fn begun(&mut self, number: u64, begun: Result<bool, NotBegun>) {
        self.may_run = true;
        self.rows_are_stale = true;
        let problem = match begun {
            Ok(true) => {
                if self.new_of(number).is_some() {
                    self.talk = None;
                }
                return;
            }
            // Its account is being removed.
            Ok(false) => None,
            Err(NotBegun::Place(error)) => Some(FileProblem::from_io(&error)),
            Err(NotBegun::NoText) => Some(FileProblem::NotAllowed),
            Err(NotBegun::Store(error)) => {
                self.failed(&error);
                None
            }
        };
        if let Some(new) = self.new_of(number) {
            new.at = At::As;
            new.problem = problem;
        }
    }

    async fn reported(&mut self, report: Report) {
        match report {
            Report::Looked(number, look, looked) => self.looked(number, look, looked),
            Report::Room(number, place, room) => {
                if let Some(new) = self.new_of(number)
                    && new.place.as_ref() == Some(&place)
                {
                    match room {
                        Ok(free) => new.free = free,
                        Err(problem) => new.problem = Some(problem),
                    }
                }
            }
            Report::Begun(number, begun) => self.begun(number, begun),
            Report::Losses(export, after, rows) => match rows {
                Ok(rows) => {
                    let is_all = rows.len() < PAGE as usize;
                    self.emit(ExportEvent::Losses {
                        export,
                        after,
                        rows,
                        is_all,
                    });
                }
                Err(error) => self.failed(&error),
            },
            Report::ThingLosses(export, after, rows) => match rows {
                Ok(rows) => {
                    let is_all = rows.len() < PAGE as usize;
                    self.emit(ExportEvent::ThingLosses {
                        export,
                        after,
                        rows,
                        is_all,
                    });
                }
                Err(error) => self.failed(&error),
            },
            Report::Opened(problem) => {
                if let Some(is_gone) = problem {
                    self.emit(ExportEvent::NotOpened { is_gone });
                }
            }
            Report::Ran(export, ended) => self.ran(export, ended).await,
            Report::Finished(export, ended) => {
                if let End::Store(error) = &ended.end {
                    self.failed(error);
                }
                // Also when the disk is not there: what is on it stays as it is.
                let finishing = self.finishing.remove(&export);
                let then = finishing.map_or(ExportState::Stopped, |own| own.then);
                self.set(export, then, None).await;
                self.may_run = true;
            }
        }
    }
}

fn goes_on(reason: Option<&str>) -> GoesOn {
    let reason = reason.and_then(ExportReason::from_code);
    reason.map_or(GoesOn::User, ExportReason::goes_on)
}

async fn one(store: &Store, export: ExportId) -> Result<Option<Export>, StoreError> {
    let exports = store.exports().await?;
    Ok(exports.into_iter().find(|own| own.id == export))
}

async fn losses(
    store: &Store,
    export: ExportId,
    after: i64,
) -> Result<Vec<ExportLossRow>, StoreError> {
    let Some(own) = one(store, export).await? else {
        return Ok(Vec::new());
    };
    let folders = store.folders(own.account).await?;
    let mut rows = Vec::new();
    for (item, problem) in store.export_failures(export, after, PAGE).await? {
        let folder = folders.iter().find(|folder| folder.id == item.folder);
        let message = store.message(item.message).await?;
        rows.push(ExportLossRow {
            id: item.id,
            folder: folder.map(|folder| folder.name.clone()),
            date: item.date,
            subject: message.map(|message| message.subject.as_str().to_owned()),
            why: ExportLoss::from_code(problem.as_deref()),
        });
    }
    Ok(rows)
}

async fn shelf_rows_of(store: &Store, export: ExportId) -> Result<Vec<ExportShelfRow>, StoreError> {
    let shelves = store.export_shelves(export).await?.into_iter();
    let rows = shelves.map(|own| ExportShelfRow {
        export,
        shelf: own.id,
        is_contacts: own.calendar.is_none(),
        name: own.name.as_str().to_owned(),
        state: own.state,
        why: (own.problem.as_deref()).map(|problem| ExportLoss::from_code(Some(problem))),
        items: own.items,
        unreadable: own.unreadable,
        losses: own.losses,
    });
    Ok(rows.collect())
}

async fn thing_losses(
    store: &Store,
    export: ExportId,
    after: i64,
) -> Result<Vec<ExportThingLossRow>, StoreError> {
    let losses = store.export_shelf_losses(export, after, PAGE).await?;
    let words = |text: Option<FileText>| text.map(|text| text.as_str().to_owned());
    let rows = losses.into_iter().map(|own| ExportThingLossRow {
        id: own.id,
        shelf: own.shelf,
        title: words(own.loss.title),
        what: ExportThingLoss::from_code(&own.loss.what),
        name: words(own.loss.name),
        count: own.loss.count,
    });
    Ok(rows.collect())
}
