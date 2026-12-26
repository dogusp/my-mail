//! The hub of imports: one task that leads through the dialog, keeps the rows of the page, and does what the user says to an
//! import that has begun. What takes long are tasks of their own that report back; an answer for a dialog that is gone changes
//! nothing.
//!
//! One import runs at a time, the oldest first ([`run`](super::run)). One that waits for the user, or is paused, holds nobody up.
//!
//! An import is `new` while its dialog is open and ends with it. "Bring in" writes everything down at once: from then on it
//! belongs to the store, whatever becomes of the dialog.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_import::{AskedLabel, FolderId as SourceFolder, Kind, Labels, Means, OpenError, What};
use my_mail_model::{AccountId, ContactGroups, Folder, FolderId, Timestamp};
use my_mail_provider::calendar::can_be_quiet;
use my_mail_store::{
    FileText, FolderState, Import, ImportId, ImportKind, ImportPlan, ImportResult, ImportState,
    ImportWait, Store, StoreError, TargetState,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{self, AbortHandle, JoinSet};
use tokio::time::Instant;

use super::choice::{self, Choice};
use super::homes::{Homes, Takes};
use super::look::{self, Failure, Files, News, Opened, Seen};
use super::losses::ImportLossKind;
use super::run::{self, Ended, Job, Progress, Said};
use super::view::{
    ImportCommand, ImportDialog, ImportEvent, ImportFolderRow, ImportLabelRow, ImportLeftOut,
    ImportPlace, ImportReason, ImportRefusal, ImportRow, ImportShelfRow, ImportStays, ImportTarget,
    ImportThings, ImportTrouble, ImportUnsure, ImportWhere, TakesImports, TakesThings,
};
use super::wait::{GoesOn, Hold};
use super::{Can, Clock, Facts, Input, Pace, Parts, Takers, check, losses, prepare, wait};
use crate::Event;
use crate::accounts::tokens::Mailboxes;
use crate::accounts::{ParentWindow, TypedPassword};
use crate::event::EventSink;
use crate::mail::{self, Mailbox};
use crate::reading::FileProblem;
use crate::storage::{FreeSpace, NEARLY_FULL};

/// So many losses are told at once.
const PAGE: u32 = 100;

/// The room my-mail's own list takes for one message, about.
const ROW: u64 = 2500;

/// From so many days on it is said that it takes days.
const LEAST_DAYS: u64 = 2;

const DAY_SECONDS: u64 = 24 * 60 * 60;

/// The clock is read again after so long at the latest: it can be set, and the computer can sleep.
const LONGEST_WAIT: Duration = Duration::from_mins(1);

/// So long an import rests that ended without a reason, or could not be written down.
const REST: Duration = Duration::from_mins(1);

/// Where in an account it goes.
#[derive(Debug, Clone)]
enum Place {
    New,
    Folder {
        id: FolderId,
        server_id: String,
        name: String,
    },
}

/// The step a new import is at.
#[derive(Debug, Clone, PartialEq, Eq)]
enum At {
    Looking { done: u64, of: u64 },
    Password { was_wrong: bool, is_checking: bool },
    Labels,
    What,
    Where,
    Asking(AccountId),
    NotAllowed(AccountId, String),
    Starting,
    Refused(ImportRefusal, Option<String>),
}

/// An import that is being chosen.
struct New {
    /// Reports for another one are late.
    number: u64,
    paths: Vec<PathBuf>,
    name: FileText,
    at: At,
    import: Option<ImportId>,
    /// The window the browser is opened from.
    window: ParentWindow,
    /// The look, or what else the dialog waits for.
    work: Option<AbortHandle>,
    passwords: Option<mpsc::Sender<TypedPassword>>,
    /// The labels that are asked about, in an order that stays, and what they mean.
    labels: Vec<(AskedLabel, Means)>,
    has_more_labels: bool,
    /// The answers the last look went by; `None` before there were any.
    answers: Option<Labels>,
    seen: Option<Seen>,
    choice: Choice,
    /// The calendars and address books that were found, with how much is in them and whether it comes in.
    shelves: Vec<ImportShelfRow>,
    can: HashMap<AccountId, Can>,
    /// Which accounts take events, and which contacts.
    takes: HashMap<AccountId, [TakesThings; 2]>,
    account: Option<AccountId>,
    place: Place,
    typed_name: Option<String>,
    /// The free room on this computer; `None` when the system does not say.
    free: Option<u64>,
    /// The import whose place this one takes.
    replaces: Option<ImportId>,
}

impl New {
    /// Accounts that could not be asked are not known any more, so that they are asked again: all, or this one. Whether there was one.
    fn forget_unasked(&mut self, only: Option<AccountId>) -> bool {
        let is_meant = |account: &AccountId| only.is_none_or(|only| only == *account);
        let before = self.can.len();
        self.can
            .retain(|account, can| !(is_meant(account) && matches!(can, Can::NotNow(_))));
        let mut has_forgotten = self.can.len() < before;
        for (_, takes) in self.takes.iter_mut().filter(|(own, _)| is_meant(own)) {
            for own in takes.iter_mut().filter(|own| **own == TakesThings::NotNow) {
                *own = TakesThings::Asking;
                has_forgotten = true;
            }
        }
        has_forgotten
    }

    /// What an account said. It can have been asked twice: that it could not be asked says nothing against what it said the other time.
    fn heard_can(&mut self, account: AccountId, can: Can) {
        let is_known = !matches!(self.can.get(&account), None | Some(Can::NotNow(_)));
        if !(is_known && matches!(can, Can::NotNow(_))) {
            self.can.insert(account, can);
        }
    }

    fn heard_takes(&mut self, account: AccountId, takes: [TakesThings; 2]) {
        let known = self
            .takes
            .entry(account)
            .or_insert([TakesThings::Asking; 2]);
        for (known, now) in known.iter_mut().zip(takes) {
            let is_known = matches!(
                known,
                TakesThings::Yes { .. } | TakesThings::AsksFirst | TakesThings::No
            );
            if !(is_known && now == TakesThings::NotNow) {
                *known = now;
            }
        }
    }

    /// How many events or contacts come in.
    fn things(&self, kind: ImportKind) -> u64 {
        let own = self.shelves.iter();
        let own = own.filter(|own| own.kind == kind && own.is_wanted);
        own.map(|own| own.count).sum()
    }

    /// Whether an account takes events and contacts, each `None` when none are chosen.
    fn takes_things(&self, account: AccountId) -> [Option<TakesThings>; 2] {
        let known = self.takes.get(&account);
        let [events, contacts] = known.copied().unwrap_or([TakesThings::Asking; 2]);
        [
            (ImportKind::Calendar, events),
            (ImportKind::Contacts, contacts),
        ]
        .map(|(kind, takes)| (self.things(kind) > 0).then_some(takes))
    }

    /// Whether it brings in anything but mail. An account that takes none of it brings nothing.
    fn has_things(&self) -> bool {
        match self.account {
            Some(account) => (self.takes_things(account).into_iter().flatten())
                .any(|takes| takes != TakesThings::No),
            None => self
                .shelves
                .iter()
                .any(|own| own.is_wanted && own.count > 0),
        }
    }

    fn has_mail(&self) -> bool {
        self.choice.sum().messages > 0
    }

    fn facts(&self) -> Option<Facts> {
        if !self.has_mail() {
            // No server is asked for mail that does not come.
            return Some(super::way::unknown());
        }
        match self.can.get(&self.account?)? {
            Can::Yes(facts) | Can::Permission(facts) => Some(*facts),
            _ => None,
        }
    }

    /// The name of the new folder, as it is typed or proposed.
    fn new_name(&self) -> String {
        let typed = self
            .typed_name
            .as_ref()
            .filter(|name| !name.trim().is_empty());
        typed.cloned().unwrap_or_else(|| {
            let names: Vec<_> = self.paths.iter().map(|path| file_name(path)).collect();
            let names: Vec<_> = names.iter().map(String::as_str).collect();
            choice::new_name(&names)
        })
    }

    /// The room this computer needs: two messages on their way, my-mail's list, and what must stay free.
    fn needed(&self) -> u64 {
        let largest = self.seen.as_ref().map_or(0, |seen| {
            let wanted = |folder: &u32| self.choice.is_wanted(SourceFolder(*folder));
            let largest = seen.largest.iter().filter(|(folder, _)| wanted(folder));
            largest.map(|(_, size)| *size).max().unwrap_or(0)
        });
        let things = self.things(ImportKind::Calendar) + self.things(ImportKind::Contacts);
        let rows = self.choice.sum().messages.saturating_add(things);
        let rows = rows.saturating_mul(ROW);
        largest
            .saturating_mul(2)
            .saturating_add(rows)
            .saturating_add(NEARLY_FULL)
    }

    fn trouble(&self) -> Option<ImportTrouble> {
        let sum = self.choice.sum();
        if sum.messages == 0 && !self.has_things() {
            return Some(ImportTrouble::Nothing);
        }
        let needed = self.needed();
        if let Some(free) = self.free.filter(|free| *free < needed) {
            return Some(ImportTrouble::DiskFull { needed, free });
        }
        let room = self.facts().and_then(|facts| facts.room);
        room.filter(|free| *free < sum.bytes)
            .map(|free| ImportTrouble::AccountFull { free })
    }

    /// Whether it can begin like this. Room at the server can still be made.
    fn can_begin(&self) -> bool {
        matches!(
            self.trouble(),
            None | Some(ImportTrouble::AccountFull { .. })
        )
    }

    fn view(&self, order: &[AccountId]) -> ImportDialog {
        let name = self.name.clone();
        match &self.at {
            At::Looking { done, of } => ImportDialog::Looking {
                name,
                is_again: self.answers.is_some(),
                done: *done,
                of: *of,
            },
            At::Password {
                was_wrong,
                is_checking,
            } => ImportDialog::Password {
                name,
                was_wrong: *was_wrong,
                is_checking: *is_checking,
            },
            At::Labels => ImportDialog::Labels {
                name,
                rows: self.labels.iter().map(label_row).collect(),
                are_all: !self.has_more_labels,
            },
            At::What => self.what(),
            At::Where | At::Starting => ImportDialog::Where(Box::new(self.target(order))),
            At::Asking(account) => ImportDialog::Asking { account: *account },
            At::NotAllowed(account, details) => ImportDialog::NotAllowed {
                account: *account,
                details: details.clone(),
            },
            At::Refused(why, details) => ImportDialog::Refused {
                name,
                why: *why,
                details: details.clone(),
            },
        }
    }

    fn what(&self) -> ImportDialog {
        let rows = self.choice.rows();
        let all = self
            .seen
            .as_ref()
            .map(|seen| seen.overview.sum_of(|_| true));
        let all = all.unwrap_or_default();
        let folders = rows.iter().enumerate().map(|(index, row)| ImportFolderRow {
            folder: row.folder.0,
            name: row.name.clone(),
            depth: row.depth,
            messages: row.sum.messages,
            tick: self.choice.tick(index),
        });
        let left_out = self
            .seen
            .iter()
            .flat_map(|seen| look::left_out(&seen.losses));
        ImportDialog::What {
            name: self.name.clone(),
            messages: all.messages,
            bytes: all.bytes,
            first: all.first,
            last: all.last,
            chosen: self.choice.sum().messages,
            folders: folders.collect(),
            shelves: self.shelves.clone(),
            left_out: left_out
                .map(|(what, count)| ImportLeftOut {
                    kind: what.into(),
                    count,
                })
                .collect(),
            has_labels: !self.labels.is_empty(),
            has_more_labels: self.has_more_labels,
        }
    }

    fn target(&self, order: &[AccountId]) -> ImportWhere {
        let sum = self.choice.sum();
        let of = |account: &AccountId| self.takes_things(*account);
        let accounts = order.iter().map(|account| ImportTarget {
            account: *account,
            events: of(account)[0],
            contacts: of(account)[1],
            takes: match self.can.get(account) {
                None => TakesImports::Asking,
                Some(Can::Yes(facts)) => takes(facts, false),
                Some(Can::Permission(facts)) => takes(facts, true),
                Some(Can::Blocked(details)) => TakesImports::Blocked(details.clone()),
                Some(Can::NotNow(why)) => TakesImports::NotNow(*why),
            },
        });
        let a_day = self.facts().and_then(|facts| facts.a_day);
        let days = a_day.map(|a_day| {
            let seconds = wait::at_a_day(sum.bytes, a_day).as_secs();
            seconds.div_ceil(DAY_SECONDS)
        });
        let (place, folder) = match &self.place {
            Place::New => (ImportPlace::New, self.new_name()),
            Place::Folder { id, name, .. } => (ImportPlace::Folder(*id), name.clone()),
        };
        ImportWhere {
            name: self.name.clone(),
            accounts: accounts.collect(),
            account: self.account,
            place,
            folder,
            things: self.new_name(),
            events: self.things(ImportKind::Calendar),
            contacts: self.things(ImportKind::Contacts),
            messages: sum.messages,
            bytes: sum.bytes,
            days: days.filter(|days| *days >= LEAST_DAYS),
            is_outlook: (self.seen.as_ref()).is_some_and(|seen| seen.kind == Kind::Outlook),
            trouble: self.trouble(),
            is_starting: self.at == At::Starting,
        }
    }
}

/// Whether something of what came in can be taken out again. When not, a page that is a moment old can still ask for it, and then only the
/// folders go in which nothing is.
fn can_remove(own: &Import, things: &[Option<ImportThings>; 2]) -> bool {
    let is_some_ours = |result: &ImportResult| result.there > result.unnamed;
    let has_things = things.iter().flatten().any(|own| is_some_ours(&own.result));
    let is_all_known = own.result.unnamed == 0 && (own.chosen > 0 || things == &[None, None]);
    own.has_items
        && matches!(own.state, ImportState::Stopped | ImportState::Done)
        && (is_all_known || is_some_ours(&own.result) || has_things)
}

fn takes(facts: &Facts, asks_first: bool) -> TakesImports {
    TakesImports::Yes {
        room: facts.room,
        a_day: facts.a_day,
        asks_first,
        can_take_out: facts.can_take_out,
    }
}

fn label_row((asked, means): &(AskedLabel, Means)) -> ImportLabelRow {
    ImportLabelRow {
        label: my_mail_model::FolderName::new(&asked.label),
        count: asked.count,
        guess: asked.guess,
        means: *means,
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// What files are called together.
fn name_of(paths: &[PathBuf]) -> FileText {
    FileText::new(match paths {
        [one] => file_name(one),
        many => format!("{} files", many.len()),
    })
}

/// What the dialog is about.
enum Talk {
    /// An import that is being chosen.
    New(Box<New>),
    /// The password of one that waits for it.
    Unlock {
        number: u64,
        import: ImportId,
        name: FileText,
        was_wrong: bool,
        is_checking: bool,
    },
    /// How one ended.
    Result(ImportId),
}

/// What a task has to say. The number is that of its dialog.
enum Report {
    /// What an earlier my-mail left was put away; a look may begin.
    Ready,
    News(u64, News),
    Seen(u64, Box<Result<Seen, Failure>>),
    Can(u64, AccountId, Can),
    Takes(u64, AccountId, [TakesThings; 2]),
    Allowed(u64, AccountId, Can),
    /// The user was asked for the contacts: how it is with what comes in beside mail now.
    Contacts(u64, AccountId, [TakesThings; 2]),
    Begun(
        u64,
        ImportId,
        Option<TypedPassword>,
        Result<bool, StoreError>,
    ),
    Tried(u64, ImportId, TypedPassword, Result<bool, Failure>),
    /// Files were chosen again: where the import stands now.
    Again(ImportId, Result<Option<ImportReason>, Failure>),
    Rows(Result<Vec<ImportRow>, StoreError>),
    Losses(ImportId, i64, Result<Vec<super::ImportLossRow>, StoreError>),
    Saved(ImportId, Result<(), FileProblem>),
    /// Something about the imports changed, or did not.
    Changed(Result<(), StoreError>),
    /// An import does not run any more.
    Ran(ImportId, Ended),
}

/// The import that runs.
struct Running {
    import: ImportId,
    account: AccountId,
    task: AbortHandle,
    leave: watch::Sender<bool>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "they have nothing to do with each other"
)]
pub(super) struct Hub<M, T, F> {
    store: Store,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    takers: Arc<T>,
    homes: Arc<dyn Homes>,
    files: F,
    free_space: FreeSpace,
    pace: Pace,
    clock: Clock,
    events: EventSink,
    network: watch::Receiver<Connectivity>,
    mail: Option<mpsc::UnboundedSender<mail::Input>>,
    /// The accounts in the user's order.
    order: Vec<AccountId>,
    /// What each signs in with.
    known: Mailboxes<M>,
    running: Option<Running>,
    progress: Option<(ImportId, Progress)>,
    /// Which one runs next is to be found out.
    may_run: bool,
    /// The same, then.
    run_at: Option<Instant>,
    /// The connection is back; somebody signed in.
    is_connected_anew: bool,
    is_signed_in_anew: bool,
    /// Imports that need not wait any longer.
    freed: HashSet<ImportId>,
    /// Imports that are left alone for a while.
    resting: HashMap<ImportId, Instant>,
    /// Imports whose folders are to be made anew where they are gone.
    renewed: HashSet<ImportId>,
    /// How often in a row the server had no time for each.
    misses: HashMap<ImportId, u32>,
    talk: Option<Talk>,
    told_dialog: Option<ImportDialog>,
    told_at: Instant,
    /// The progress of a look waits until it is told.
    tell_at: Option<Instant>,
    page_is_open: bool,
    rows: Vec<ImportRow>,
    told_rows: Option<Vec<ImportRow>>,
    rows_are_stale: bool,
    rows_are_read: bool,
    /// Passwords of files. In memory alone, and gone with it.
    passwords: HashMap<ImportId, TypedPassword>,
    is_ready: bool,
    last_number: u64,
    tidy_at: Instant,
    tasks: JoinSet<()>,
    report: mpsc::UnboundedSender<Report>,
    reports: mpsc::UnboundedReceiver<Report>,
    tell_progress: mpsc::UnboundedSender<(ImportId, Said)>,
    progresses: mpsc::UnboundedReceiver<(ImportId, Said)>,
}

impl<M: Mailbox, T: Takers, F: Files> Hub<M, T, F> {
    pub(super) fn new(parts: Parts<M, T, F>) -> Self {
        let (report, reports) = mpsc::unbounded_channel();
        let (tell_progress, progresses) = mpsc::unbounded_channel();
        let now = Instant::now();
        Self {
            store: parts.store,
            mailboxes: parts.mailboxes,
            takers: Arc::new(parts.takers),
            homes: parts.homes,
            files: parts.files,
            free_space: parts.free_space,
            pace: parts.pace,
            clock: parts.clock,
            events: parts.events,
            network: parts.network,
            mail: parts.mail,
            order: Vec::new(),
            known: Vec::new(),
            running: None,
            progress: None,
            may_run: false,
            run_at: None,
            // What waited for that when my-mail ended is tried once.
            is_connected_anew: true,
            is_signed_in_anew: true,
            freed: HashSet::new(),
            resting: HashMap::new(),
            renewed: HashSet::new(),
            misses: HashMap::new(),
            talk: None,
            told_dialog: None,
            told_at: now,
            tell_at: None,
            page_is_open: false,
            rows: Vec::new(),
            told_rows: None,
            rows_are_stale: true,
            rows_are_read: false,
            passwords: HashMap::new(),
            is_ready: false,
            last_number: 0,
            tidy_at: now + parts.pace.tidy,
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
        let store = self.store.clone();
        self.spawn(async move {
            let files = prepare::directory(&store);
            let swept = task::spawn_blocking(move || prepare::sweep(&files)).await;
            if let Ok(Err(error)) = swept {
                tracing::warn!(error = %error.kind(), "what an earlier import prepared could not be removed");
            }
            if let Err(error) = store.drop_new_imports().await {
                tracing::error!(%error, "what was left of earlier imports could not be put away");
            }
            if let Err(error) = store.tidy_imports(Timestamp::now()).await {
                tracing::error!(%error, "old imports could not be put away");
            }
            Report::Ready
        });
        loop {
            self.choose_next().await;
            self.read_rows();
            self.tell();
            let (tell_at, run_at) = (self.tell_at, self.run_at);
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Shutdown(reply)) => {
                        self.tasks.shutdown().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts(),
                Ok(()) = self.network.changed() => self.follow_network(),
                Some(report) = self.reports.recv() => self.reported(report).await,
                Some(done) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Err(error) = done {
                        if error.is_panic() {
                            tracing::error!("a task of an import failed");
                        }
                        self.broke(error.id(), error.is_panic());
                    }
                }
                () = tokio::time::sleep_until(tell_at.unwrap_or(self.told_at)), if tell_at.is_some() => {
                    self.tell_at = None;
                }
                Some((import, said)) = self.progresses.recv() => self.went_on(import, said),
                () = tokio::time::sleep_until(run_at.unwrap_or(self.told_at)), if run_at.is_some() => {
                    self.run_at = None;
                    self.may_run = true;
                }
                () = tokio::time::sleep_until(self.tidy_at) => self.tidy(),
            }
        }
    }

    fn spawn(&mut self, work: impl Future<Output = Report> + Send + 'static) -> AbortHandle {
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let _ = report.send(work.await);
        })
    }

    fn emit(&self, event: ImportEvent) {
        self.events.emit(Event::Import(event));
    }

    fn failed(&self, error: &StoreError) {
        tracing::error!(%error, "an import could not be changed");
        self.emit(ImportEvent::Failed(error.to_string()));
    }

    fn tidy(&mut self) {
        self.tidy_at = Instant::now() + self.pace.tidy;
        let store = self.store.clone();
        self.spawn(async move { Report::Changed(store.tidy_imports(Timestamp::now()).await) });
    }

    /// The accounts changed. The rows of one that is being removed go, and come back with it.
    fn follow_accounts(&mut self) {
        let known = self.mailboxes.borrow_and_update().clone();
        if let Some(running) = &self.running {
            let own = |all: &Mailboxes<M>| {
                let own = all.iter().find(|(account, _)| *account == running.account);
                own.map(|(_, mailbox)| mailbox.clone())
            };
            match (own(&self.known), own(&known)) {
                // Its account goes. Nothing is written about that: Undo lets it go on from where it is cut off now.
                (_, None) => running.task.abort(),
                (Some(before), Some(now)) if !before.is_same(&now) => {
                    // It goes on with what the account signs in with now.
                    let _ = running.leave.send(true);
                }
                _ => {}
            }
        }
        self.order = known.iter().map(|(account, _)| *account).collect();
        self.known = known;
        self.rows_are_stale = true;
        self.is_signed_in_anew = true;
        self.may_run = true;
        self.ask_again(None);
    }

    fn follow_network(&mut self) {
        self.rows_are_stale = true;
        if *self.network.borrow_and_update() != Connectivity::Offline {
            self.is_connected_anew = true;
            self.may_run = true;
            self.ask_again(None);
        }
    }

    // ----- Running -----

    /// Whether an import can go on now. It may have to wait for another one.
    fn is_due(&self, own: &Import) -> bool {
        let rests = self.resting.get(&own.id);
        if rests.is_some_and(|until| *until > Instant::now()) {
            return false;
        }
        let Some(reason) = &own.reason else {
            return true;
        };
        if self.freed.contains(&own.id) {
            return true;
        }
        match goes_on(reason) {
            GoesOn::Time | GoesOn::Connection => {
                own.retry_at.is_none_or(|at| at <= self.clock.now())
            }
            // Whoever stopped it is never asked for anything: it ends without what is missing.
            GoesOn::SignIn | GoesOn::User => own.state == ImportState::Stopping,
        }
    }

    /// Lets the next import run, if none does.
    async fn choose_next(&mut self) {
        if !self.may_run || !self.is_ready {
            return;
        }
        self.may_run = false;
        let imports = match self.store.imports().await {
            Ok(imports) => imports,
            Err(error) => {
                self.failed(&error);
                self.run_at = Some(Instant::now() + REST);
                return;
            }
        };
        let is_connected = std::mem::take(&mut self.is_connected_anew);
        let is_signed_in = std::mem::take(&mut self.is_signed_in_anew);
        for own in &imports {
            let is_freed = match own.reason.as_deref().map(goes_on) {
                Some(GoesOn::Connection) => is_connected,
                Some(GoesOn::SignIn) => is_signed_in,
                _ => false,
            };
            if is_freed {
                self.freed.insert(own.id);
            }
        }
        // When it does not run any more this is asked again.
        if self.running.is_some() {
            return;
        }
        let is_offline = *self.network.borrow() == Connectivity::Offline;
        let mut is_held_up = is_offline;
        let mut next = None;
        for own in &imports {
            let is_here = own.account.is_some_and(|own| self.order.contains(&own));
            let is_through = own.state.is_ended() && own.state != ImportState::Removing;
            if !is_here || own.is_suspended || own.state == ImportState::New || is_through {
                continue;
            }
            let has_a_turn = match own.state {
                ImportState::Removing | ImportState::Stopping => !is_offline,
                ImportState::Paused => continue,
                _ if !holds_up(own) && !self.freed.contains(&own.id) => continue,
                _ => !std::mem::replace(&mut is_held_up, true),
            };
            if next.is_none() && has_a_turn && self.is_due(own) {
                next = Some(own.clone());
            }
        }
        match next {
            Some(own) => self.run_import(own).await,
            // Some may be waiting for a time.
            None if imports
                .iter()
                .any(|own| !own.state.is_ended() || own.state == ImportState::Removing) =>
            {
                self.run_at = self.next_time(&imports);
            }
            None => {}
        }
    }

    /// When it is to be asked again who can run.
    fn next_time(&self, imports: &[Import]) -> Option<Instant> {
        let now = Instant::now();
        let waits = imports.iter().filter_map(|own| own.retry_at);
        let waits = waits.map(|at| now + self.clock.until(at) / self.clock.times());
        let rests = self.resting.values().copied().filter(|until| *until > now);
        let next = waits.chain(rests).min()?;
        Some(next.clamp(now + Duration::from_millis(5), now + LONGEST_WAIT))
    }

    async fn run_import(&mut self, import: Import) {
        let (id, Some(account)) = (import.id, import.account) else {
            return;
        };
        self.freed.remove(&id);
        self.resting.remove(&id);
        let misses = self.misses.get(&id).copied().unwrap_or(0);
        let way = match self.takers.way(account) {
            Ok(way) => way,
            Err(fault) => {
                let now = self.clock.now();
                let hold = wait::hold_after(fault.kind, fault.after, misses, now)
                    .unwrap_or_else(|| Hold::busy(fault.after, misses, now));
                if import.state == ImportState::Stopping && hold.needs_the_user() {
                    self.end_unlooked(id).await;
                    return;
                }
                self.misses.insert(id, misses.saturating_add(1));
                let state = match import.state {
                    state @ (ImportState::Checking
                    | ImportState::Stopping
                    | ImportState::Removing) => state,
                    _ => ImportState::Waiting,
                };
                self.set(id, state, Some(written(hold))).await;
                return;
            }
        };
        tracing::info!(import = id.raw(), state = ?import.state, "an import goes on");
        let (leave, left) = watch::channel(false);
        let job = Job {
            store: self.store.clone(),
            import,
            account,
            way,
            homes: Arc::clone(&self.homes),
            files: self.files.clone(),
            password: self.passwords.get(&id).cloned(),
            renews: self.renewed.remove(&id),
            free_space: self.free_space,
            clock: self.clock,
            pace: self.pace,
            misses,
            tell: self.tell_progress.clone(),
            mail: self.mail.clone(),
            leave: left,
        };
        let task = self.spawn(async move { Report::Ran(id, run::run(job).await) });
        self.running = Some(Running {
            import: id,
            account,
            task,
            leave,
        });
        self.rows_are_stale = true;
    }

    /// One that is being stopped has no way to its account that anybody but the user could open. It ends as it is.
    async fn end_unlooked(&mut self, import: ImportId) {
        let ended = check::end_unlooked(&self.store, import, self.clock.now()).await;
        let is_over = ended.unwrap_or_else(|error| {
            self.failed(&error);
            false
        });
        if is_over {
            self.forget(import);
        } else {
            self.resting.insert(import, Instant::now() + REST);
        }
        // Another one can have its turn, or this one a new one.
        self.run_at = Some(Instant::now() + Duration::from_millis(5));
        self.rows_are_stale = true;
    }

    /// An import ended, waits, or was told to leave off.
    async fn ran(&mut self, import: ImportId, ended: Ended) {
        let running = self.running.take();
        let was_told = running.is_some_and(|own| *own.leave.borrow());
        self.progress = None;
        self.rows_are_stale = true;
        self.may_run = true;
        self.misses.insert(import, ended.misses);
        if let Some(error) = ended.error {
            self.failed(&error);
            self.resting.insert(import, Instant::now() + REST);
            return;
        }
        match one(&self.store, import).await {
            Ok(Some(own))
                if own.state == ImportState::Running && !own.is_suspended && !was_told =>
            {
                // It could go on, and did not say why it does not.
                self.resting.insert(import, Instant::now() + REST);
            }
            Ok(Some(own)) if !own.state.is_ended() || own.state == ImportState::Removing => {}
            Ok(_) => self.forget(import),
            Err(error) => self.failed(&error),
        }
    }

    /// What was only for an import that has ended.
    fn forget(&mut self, import: ImportId) {
        self.passwords.remove(&import);
        self.misses.remove(&import);
        self.resting.remove(&import);
        self.freed.remove(&import);
        self.renewed.remove(&import);
    }

    fn went_on(&mut self, import: ImportId, said: Said) {
        if self.running.as_ref().is_none_or(|own| own.import != import) {
            return;
        }
        let progress = match said {
            // The rows were read before: nothing else says that it runs now.
            Said::Stands => {
                self.rows_are_stale = true;
                return;
            }
            Said::Goes(progress) => progress,
        };
        self.progress = Some((import, progress));
        self.rows_are_stale |= progress.has_new_things;
        self.show_progress();
        let is_shown = matches!(self.talk, Some(Talk::Result(own)) if own == import);
        if let Some(quarter) = progress.quarter
            && (self.page_is_open || is_shown)
        {
            self.emit(ImportEvent::Quarter { import, quarter });
        }
    }

    /// The numbers of the import that runs are better than those of the store.
    fn show_progress(&mut self) {
        let Some((import, progress)) = &self.progress else {
            return;
        };
        if let Some(row) = self.rows.iter_mut().find(|row| row.import == *import) {
            (row.result, row.left) = (progress.result, progress.left);
        }
    }

    /// The run of an import, if there is one, asks the store what is to be done now.
    fn interrupt(&self, import: ImportId) {
        if let Some(running) = &self.running
            && running.import == import
        {
            let _ = running.leave.send(true);
        }
    }

    // ----- What is told -----

    fn dialog(&self) -> Option<ImportDialog> {
        Some(match self.talk.as_ref()? {
            Talk::New(new) => new.view(&self.order),
            Talk::Unlock {
                name,
                was_wrong,
                is_checking,
                ..
            } => ImportDialog::Password {
                name: name.clone(),
                was_wrong: *was_wrong,
                is_checking: *is_checking,
            },
            Talk::Result(import) => {
                let row = self.rows.iter().find(|row| row.import == *import)?;
                ImportDialog::Result(Box::new(row.clone()))
            }
        })
    }

    fn tell(&mut self) {
        let dialog = self.dialog();
        let is_progress = matches!(
            (&dialog, &self.told_dialog),
            (
                Some(ImportDialog::Looking { .. }),
                Some(ImportDialog::Looking { .. })
            )
        );
        let next = self.told_at + self.pace.tell;
        if dialog == self.told_dialog {
            self.tell_at = None;
        } else if is_progress && Instant::now() < next {
            self.tell_at = Some(next);
        } else {
            self.tell_at = None;
            self.told_at = Instant::now();
            self.told_dialog.clone_from(&dialog);
            self.emit(ImportEvent::Dialog(dialog.map(Box::new)));
        }
        let has_news = !self.rows_are_stale && !self.rows_are_read;
        if self.page_is_open && has_news && self.told_rows.as_ref() != Some(&self.rows) {
            self.told_rows = Some(self.rows.clone());
            self.emit(ImportEvent::Rows(self.rows.clone()));
        }
    }

    /// Reads the rows when somebody sees them and they may have changed.
    fn read_rows(&mut self) {
        let is_seen = self.page_is_open || matches!(self.talk, Some(Talk::Result(_)));
        if !is_seen || !self.rows_are_stale || self.rows_are_read {
            return;
        }
        self.rows_are_stale = false;
        self.rows_are_read = true;
        let store = self.store.clone();
        let runs = self.running.as_ref().map(|own| own.import);
        let is_offline = *self.network.borrow() == Connectivity::Offline;
        self.spawn(async move { Report::Rows(rows(&store, runs, is_offline).await) });
    }

    // ----- Commands -----

    async fn command(&mut self, command: ImportCommand) {
        match command {
            ImportCommand::Query => {
                self.page_is_open = true;
                self.rows_are_stale = true;
                self.told_rows = None;
                // A page that opens anew shows the dialog that is open.
                self.told_dialog = None;
            }
            ImportCommand::Close => self.page_is_open = false,
            ImportCommand::Take { paths, into } => self.take(paths, into).await,
            ImportCommand::Unlock(password) => self.unlock(password),
            ImportCommand::SetLabel { index, means } => {
                if let Some(new) = self.at(&At::Labels)
                    && let Some((_, own)) = new.labels.get_mut(index)
                {
                    *own = means;
                }
            }
            ImportCommand::Want { folder, is_wanted } => {
                if let Some(new) = self.at(&At::What) {
                    new.choice.want(SourceFolder(folder), is_wanted);
                }
            }
            ImportCommand::WantShelf { shelf, is_wanted } => {
                if let Some(new) = self.at(&At::What)
                    && let Some(own) = new.shelves.iter_mut().find(|own| own.shelf == shelf)
                {
                    own.is_wanted = is_wanted;
                }
            }
            ImportCommand::Account(account) => {
                let is_there = self.order.contains(&account);
                if let Some(new) = self.at(&At::Where)
                    && is_there
                {
                    if new.account != Some(account) {
                        new.account = Some(account);
                        // The folder was one of the other account.
                        new.place = Place::New;
                    }
                    self.ask_again(Some(account));
                }
            }
            ImportCommand::Place(place) => self.place(place).await,
            ImportCommand::Name(name) => {
                if let Some(new) = self.at(&At::Where) {
                    new.typed_name = Some(name);
                }
            }
            ImportCommand::Continue => self.go_on().await,
            ImportCommand::Back => self.back(),
            ImportCommand::Start { window } => self.start(window),
            ImportCommand::Dismiss => self.dismiss(),
            ImportCommand::Pause(import) => self.set(import, ImportState::Paused, None).await,
            ImportCommand::GoOn(import) => self.go_on_with(import).await,
            ImportCommand::NewFolder(import) => {
                self.renewed.insert(import);
                self.go_on_with(import).await;
            }
            ImportCommand::LookAgain(import) => self.look_again(import).await,
            ImportCommand::Stop(import) => self.stop(import).await,
            ImportCommand::Remove(import) => self.remove(import).await,
            ImportCommand::ChooseAgain { import, paths } => self.choose_again(import, paths),
            ImportCommand::AskPassword(import) => self.ask_password(import).await,
            ImportCommand::ShowResult(import) => {
                if !self.is_starting() {
                    self.dismiss();
                    self.talk = Some(Talk::Result(import));
                    self.rows_are_stale = true;
                }
            }
            ImportCommand::Losses { import, after } => {
                let store = self.store.clone();
                self.spawn(async move {
                    let rows = losses::page(&store, import, after, PAGE).await;
                    Report::Losses(import, after, rows)
                });
            }
            ImportCommand::SaveLosses { import, to } => {
                let store = self.store.clone();
                self.spawn(async move {
                    let saved = save_losses(&store, import, &to).await;
                    Report::Saved(import, saved)
                });
            }
        }
    }

    /// The import that is being chosen, if it is at this step.
    fn at(&mut self, at: &At) -> Option<&mut New> {
        match &mut self.talk {
            Some(Talk::New(new)) if new.at == *at => Some(new),
            _ => None,
        }
    }

    /// The import that is being chosen, if it is the one a report is for.
    fn new_of(&mut self, number: u64) -> Option<&mut New> {
        match &mut self.talk {
            Some(Talk::New(new)) if new.number == number => Some(new),
            _ => None,
        }
    }

    fn is_starting(&mut self) -> bool {
        self.at(&At::Starting).is_some()
    }

    fn next_number(&mut self) -> u64 {
        self.last_number += 1;
        self.last_number
    }

    async fn take(&mut self, paths: Vec<PathBuf>, into: Option<FolderId>) {
        if paths.is_empty() || self.is_starting() {
            return;
        }
        self.dismiss();
        let (account, place) = match into {
            Some(folder) => match self.find_folder(folder).await {
                Some((account, place)) => (Some(account), place),
                None => (None, Place::New),
            },
            None => (None, Place::New),
        };
        let number = self.next_number();
        self.talk = Some(Talk::New(Box::new(New {
            number,
            name: name_of(&paths),
            paths,
            at: At::Looking { done: 0, of: 0 },
            import: None,
            window: ParentWindow::none(),
            work: None,
            passwords: None,
            labels: Vec::new(),
            has_more_labels: false,
            answers: None,
            seen: None,
            choice: Choice::default(),
            shelves: Vec::new(),
            can: HashMap::new(),
            takes: HashMap::new(),
            account,
            place,
            typed_name: None,
            free: None,
            replaces: None,
        })));
        if self.is_ready {
            self.look().await;
        }
    }

    /// The folder `id` of one of the accounts.
    async fn find_folder(&self, id: FolderId) -> Option<(AccountId, Place)> {
        for account in &self.order {
            let folders = match self.store.folders(*account).await {
                Ok(folders) => folders,
                Err(error) => {
                    self.failed(&error);
                    return None;
                }
            };
            if let Some(folder) = folders.into_iter().find(|folder| folder.id == id) {
                let place = Place::Folder {
                    id,
                    server_id: folder.server_id.as_str().to_owned(),
                    name: folder.name.as_str().to_owned(),
                };
                return Some((*account, place));
            }
        }
        None
    }

    async fn place(&mut self, place: ImportPlace) {
        if self.at(&At::Where).is_none() {
            return;
        }
        let (account, place) = match place {
            ImportPlace::New => (None, Place::New),
            ImportPlace::Folder(folder) => match self.find_folder(folder).await {
                Some((account, place)) => (Some(account), place),
                None => return,
            },
        };
        if let Some(new) = self.at(&At::Where) {
            new.account = account.or(new.account);
            new.place = place;
        }
    }

    /// Looks through the files, for the first time or by new answers.
    async fn look(&mut self) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        let begun = look::begin(&self.store, new.name.clone()).await;
        let import = match begun {
            Ok(import) => import,
            Err(error) => {
                let failure = Failure::Store(error);
                self.refuse(&failure);
                return;
            }
        };
        let before = new.import.replace(import);
        new.at = At::Looking { done: 0, of: 0 };
        new.seen = None;
        let (passwords, typed) = mpsc::channel(1);
        new.passwords = Some(passwords);
        let number = new.number;
        let paths = new.paths.clone();
        let labels = new.answers.clone().unwrap_or_default();
        let (files, store) = (self.files.clone(), self.store.clone());
        let report = self.report.clone();
        let work = self.spawn(async move {
            let tell = move |news| {
                let _ = report.send(Report::News(number, news));
            };
            let seen = look::run(files, store, import, paths, labels, typed, tell).await;
            Report::Seen(number, Box::new(seen))
        });
        if let Some(new) = self.new_of(number) {
            new.work = Some(work);
        }
        self.drop_import(before);
    }

    /// What a dialog looked through is given up. The rows can be many, so nobody waits for it.
    fn drop_import(&mut self, import: Option<ImportId>) {
        let Some(import) = import else {
            return;
        };
        let store = self.store.clone();
        self.spawn(async move { Report::Changed(store.drop_import(import).await.map(drop)) });
    }

    fn dismiss(&mut self) {
        let is_starting = self.is_starting();
        if let Some(Talk::New(new)) = self.talk.take()
            // What has begun goes on without its dialog.
            && !is_starting
        {
            if let Some(work) = &new.work {
                work.abort();
            }
            self.drop_import(new.import);
        }
    }

    fn refuse(&mut self, failure: &Failure) {
        let Some((why, details)) = failure.told() else {
            return;
        };
        self.refuse_as(why, details);
    }

    fn refuse_as(&mut self, why: ImportRefusal, details: Option<String>) {
        if let Some(Talk::New(new)) = &mut self.talk {
            tracing::info!(?why, "files can't be brought in");
            new.at = At::Refused(why, details);
            new.seen = None;
            let import = new.import.take();
            self.drop_import(import);
        }
    }

    fn unlock(&mut self, password: TypedPassword) {
        match &mut self.talk {
            Some(Talk::New(new)) => {
                if let At::Password { is_checking, .. } = &mut new.at
                    && !*is_checking
                    && let Some(passwords) = &new.passwords
                {
                    *is_checking = passwords.try_send(password).is_ok();
                }
            }
            Some(Talk::Unlock {
                number,
                import,
                is_checking,
                ..
            }) if !*is_checking => {
                *is_checking = true;
                let (number, import) = (*number, *import);
                let (files, store) = (self.files.clone(), self.store.clone());
                self.spawn(async move {
                    let tried = try_password(&files, &store, import, &password).await;
                    Report::Tried(number, import, password, tried)
                });
            }
            _ => {}
        }
    }

    async fn go_on(&mut self) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        match new.at {
            At::Labels => {
                let mut answers = Labels::default();
                for (asked, means) in &new.labels {
                    answers.insert(asked.label.clone(), *means);
                }
                // Nothing changed since the last look: what it found still holds.
                if new.seen.is_some() && new.answers.as_ref() == Some(&answers) {
                    new.at = At::What;
                    return;
                }
                new.answers = Some(answers);
                self.look().await;
            }
            At::What
                if new.has_mail()
                    || new.shelves.iter().any(|own| own.is_wanted && own.count > 0) =>
            {
                new.at = At::Where;
                new.free = (self.free_space)(&crate::storage::directory(&self.store));
                self.ask_again(None);
            }
            _ => {}
        }
    }

    fn back(&mut self) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        new.at = match new.at {
            At::What if !new.labels.is_empty() => At::Labels,
            At::Where => At::What,
            At::NotAllowed(..) => At::Where,
            At::Asking(_) => {
                if let Some(work) = new.work.take() {
                    work.abort();
                }
                At::Where
            }
            _ => return,
        };
    }

    /// Asks once more those that could not be asked: all, or this one. With all of them go those that have not answered yet: what they were
    /// asked may be on its way over a connection that is gone.
    fn ask_again(&mut self, only: Option<AccountId>) {
        if let Some(Talk::New(new)) = &mut self.talk
            && (new.forget_unasked(only) || only.is_none())
        {
            self.ask_accounts();
        }
    }

    /// Asks the accounts that were not asked yet, and forgets those that are gone.
    fn ask_accounts(&mut self) {
        let order = self.order.clone();
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        if !matches!(new.at, At::Where | At::Asking(_) | At::NotAllowed(..)) {
            return;
        }
        new.can.retain(|account, _| order.contains(account));
        new.takes.retain(|account, _| order.contains(account));
        let has_shelves = !new.shelves.is_empty();
        if new.account.is_some_and(|account| !order.contains(&account)) {
            new.account = None;
            new.place = Place::New;
        }
        if let At::Asking(account) | At::NotAllowed(account, _) = &new.at
            && !order.contains(account)
        {
            new.at = At::Where;
        }
        let number = new.number;
        let unknown = |all: &[AccountId], known: &dyn Fn(&AccountId) -> bool| -> Vec<AccountId> {
            all.iter().copied().filter(|own| !known(own)).collect()
        };
        let of_things = unknown(&order, &|own| {
            let takes = new.takes.get(own);
            !has_shelves || takes.is_some_and(|own| !own.contains(&TakesThings::Asking))
        });
        let of_mail = unknown(&order, &|own| new.can.contains_key(own));
        for account in of_things {
            let homes = Arc::clone(&self.homes);
            self.spawn(
                async move { Report::Takes(number, account, takes_of(&*homes, account).await) },
            );
        }
        for account in of_mail {
            let takers = Arc::clone(&self.takers);
            self.spawn(async move { Report::Can(number, account, takers.can(account).await) });
        }
        self.choose_account();
    }

    /// The first account that can take mail is proposed, once all before it have answered.
    fn choose_account(&mut self) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        if new.account.is_some() {
            return;
        }
        if !new.has_mail() {
            // The first one that takes something of what is chosen.
            for account in &self.order {
                let takes = new.takes_things(*account);
                let mut takes = takes.into_iter().flatten();
                match takes.clone().any(|own| own == TakesThings::Asking) {
                    true => return,
                    false
                        if takes.any(|own| {
                            matches!(own, TakesThings::Yes { .. } | TakesThings::AsksFirst)
                        }) =>
                    {
                        new.account = Some(*account);
                        return;
                    }
                    false => {}
                }
            }
            return;
        }
        for account in &self.order {
            match new.can.get(account) {
                Some(Can::Yes(_) | Can::Permission(_)) => {
                    new.account = Some(*account);
                    return;
                }
                Some(_) => {}
                None => return,
            }
        }
    }

    fn start(&mut self, window: ParentWindow) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        let account = match &new.at {
            At::Where if new.can_begin() => new.account,
            At::NotAllowed(account, _) => Some(*account),
            _ => None,
        };
        let Some(account) = account else {
            return;
        };
        if new
            .takes_things(account)
            .contains(&Some(TakesThings::Asking))
        {
            // It says in a moment whether the user has to allow something first.
            return;
        }
        new.window = window.clone();
        // Without mail nobody's permission for old mail is needed.
        let asks = new.has_mail()
            && (matches!(new.at, At::NotAllowed(..))
                || matches!(new.can.get(&account), Some(Can::Permission(_))));
        if asks {
            new.at = At::Asking(account);
            let number = new.number;
            let takers = Arc::clone(&self.takers);
            let work = self.spawn(async move {
                Report::Allowed(number, account, takers.allow(account, window).await)
            });
            if let Some(new) = self.new_of(number) {
                new.work = Some(work);
            }
        } else if !new.has_mail() || matches!(new.can.get(&account), Some(Can::Yes(_))) {
            self.begin_with_contacts(account);
        }
    }

    /// The mail may come in, or there is none: begins, once the user let my-mail use the account's contacts too, if any come in.
    fn begin_with_contacts(&mut self, account: AccountId) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        if !new
            .takes_things(account)
            .contains(&Some(TakesThings::AsksFirst))
        {
            self.begin();
            return;
        }
        new.at = At::Asking(account);
        let (number, window) = (new.number, new.window.clone());
        let (takers, homes) = (Arc::clone(&self.takers), Arc::clone(&self.homes));
        let work = self.spawn(async move {
            // Who said no is told with the sign-in: nothing else depends on it here.
            let _ = takers.allow_contacts(account, window).await;
            Report::Contacts(number, account, takes_of(&*homes, account).await)
        });
        if let Some(new) = self.new_of(number) {
            new.work = Some(work);
        }
    }

    fn contacts_allowed(&mut self, number: u64, account: AccountId, takes: [TakesThings; 2]) {
        let Some(new) = self.new_of(number) else {
            return;
        };
        // "Back" was pressed, or the account is gone.
        if new.at != At::Asking(account) {
            return;
        }
        new.work = None;
        new.at = At::Where;
        new.takes.insert(account, takes);
        // Right after it was allowed the address book is not known yet: the import waits for that.
        let is_allowed = !new
            .takes_things(account)
            .contains(&Some(TakesThings::AsksFirst));
        if is_allowed && new.can_begin() {
            self.begin();
        }
    }

    /// Everything is chosen and allowed: it is written down, and lasts from then on.
    fn begin(&mut self) {
        let Some(Talk::New(new)) = &mut self.talk else {
            return;
        };
        let (Some(facts), Some(account), Some(import), Some(seen)) =
            (new.facts(), new.account, new.import, &new.seen)
        else {
            return;
        };
        let record = match serde_json::to_string(&seen.record) {
            Ok(record) => FileText::new(record),
            Err(error) => {
                // It has no maps with keys that are no text, and nothing else can fail.
                self.refuse_as(ImportRefusal::Data, Some(error.to_string()));
                return;
            }
        };
        let (target_folder, new_name) = match &new.place {
            _ if !new.has_mail() => (None, None),
            Place::New => (None, Some(new.new_name())),
            Place::Folder { server_id, .. } => (Some(server_id.clone()), None),
        };
        let shelves = new.shelves.iter().filter(|own| own.is_wanted);
        let shelves: Vec<u32> = shelves.map(|own| own.shelf).collect();
        let plan = ImportPlan {
            account,
            record,
            target_folder,
            new_name: None,
            folders: new.choice.folders(&facts.rules),
            things_name: (!shelves.is_empty()).then(|| FileText::new(new.new_name())),
            shelves,
            losses: seen.rows.clone(),
        };
        let password = seen.password.clone();
        let (number, replaces) = (new.number, new.replaces);
        new.at = At::Starting;
        let store = self.store.clone();
        let work = self.spawn(async move {
            let mut begun = begin(&store, import, plan, new_name, facts).await;
            if let (Ok(true), Some(old)) = (&begun, replaces) {
                let now = Timestamp::now();
                let stopped = store.set_import_state(old, ImportState::Stopping, None, now);
                begun = stopped.await.map(|_| true);
            }
            Report::Begun(number, import, password, begun)
        });
        if let Some(new) = self.new_of(number) {
            new.work = Some(work);
        }
    }

    // ----- Imports that have begun -----

    async fn set(&mut self, import: ImportId, state: ImportState, wait: Option<ImportWait>) {
        let set = self
            .store
            .set_import_state(import, state, wait, Timestamp::now())
            .await;
        // When it was refused the import went on meanwhile: the rows say how it stands.
        if let Err(error) = set {
            self.failed(&error);
        }
        self.interrupt(import);
        self.may_run = true;
        self.rows_are_stale = true;
    }

    /// The user has seen to it, or wants it tried now.
    async fn go_on_with(&mut self, import: ImportId) {
        self.misses.remove(&import);
        self.resting.remove(&import);
        // One that is being ended goes on with that.
        let state = match one(&self.store, import).await {
            Ok(Some(own)) => match own.state {
                state @ (ImportState::Checking | ImportState::Stopping | ImportState::Removing) => {
                    state
                }
                _ => ImportState::Queued,
            },
            Ok(None) => return,
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        self.set(import, state, None).await;
    }

    /// Opens the dialog with the files of an import again, for the folder it went into.
    async fn look_again(&mut self, import: ImportId) {
        if self.is_starting() {
            return;
        }
        let (paths, account, target) = match again(&self.store, import).await {
            Ok(Some(found)) => found,
            Ok(None) => {
                self.rows_are_stale = true;
                return;
            }
            Err(error) => {
                self.failed(&error);
                return;
            }
        };
        self.take(paths, target).await;
        if let Some(Talk::New(new)) = &mut self.talk {
            new.account = Some(account);
            new.replaces = Some(import);
        }
    }

    async fn stop(&mut self, import: ImportId) {
        // One that runs settles what is on its way, looks at what came in, and ends itself. One that waits does so in a run of its own, unless
        // nothing came in or there is no connection: then nobody can say more about it than the server did.
        let is_running = (self.running.as_ref()).is_some_and(|own| own.import == import);
        self.set(import, ImportState::Stopping, None).await;
        let is_offline = *self.network.borrow() == Connectivity::Offline;
        if !is_running {
            let ended =
                check::end_stopping(&self.store, import, is_offline, self.clock.now()).await;
            match ended {
                Ok(true) => self.forget(import),
                Ok(false) => {}
                Err(error) => self.failed(&error),
            }
        }
    }

    async fn remove(&mut self, import: ImportId) {
        match one(&self.store, import).await {
            Ok(Some(own)) if own.has_items && !own.is_suspended => {
                self.set(import, ImportState::Removing, None).await;
            }
            Ok(_) => self.rows_are_stale = true,
            Err(error) => self.failed(&error),
        }
    }

    fn choose_again(&mut self, import: ImportId, paths: Vec<PathBuf>) {
        let (files, store) = (self.files.clone(), self.store.clone());
        self.spawn(async move {
            let again = moved(&files, &store, import, &paths).await;
            Report::Again(import, again)
        });
    }

    async fn ask_password(&mut self, import: ImportId) {
        if self.is_starting() {
            return;
        }
        match one(&self.store, import).await {
            Ok(Some(own)) if !own.state.is_ended() && !own.is_suspended => {
                self.dismiss();
                let number = self.next_number();
                self.talk = Some(Talk::Unlock {
                    number,
                    import,
                    name: own.name,
                    was_wrong: false,
                    is_checking: false,
                });
            }
            Ok(_) => self.rows_are_stale = true,
            Err(error) => self.failed(&error),
        }
    }

    // ----- Reports -----

    async fn reported(&mut self, report: Report) {
        match report {
            Report::Ready => {
                self.is_ready = true;
                self.may_run = true;
                self.rows_are_stale = true;
                if matches!(&self.talk, Some(Talk::New(new)) if new.import.is_none() && matches!(new.at, At::Looking { .. }))
                {
                    self.look().await;
                }
            }
            Report::News(number, news) => {
                if let Some(new) = self.new_of(number) {
                    new.at = match news {
                        News::Password { was_wrong } => At::Password {
                            was_wrong,
                            is_checking: false,
                        },
                        News::Progress { done, of } => At::Looking { done, of },
                    };
                }
            }
            Report::Seen(number, seen) => self.seen(number, *seen),
            Report::Can(number, account, can) => {
                if let Some(new) = self.new_of(number) {
                    new.heard_can(account, can);
                    self.choose_account();
                }
            }
            Report::Takes(number, account, takes) => {
                if let Some(new) = self.new_of(number) {
                    new.heard_takes(account, takes);
                    self.choose_account();
                }
            }
            Report::Allowed(number, account, can) => self.allowed(number, account, can),
            Report::Contacts(number, account, takes) => {
                self.contacts_allowed(number, account, takes);
            }
            Report::Begun(number, import, password, begun) => {
                self.begun(number, import, password, &begun);
            }
            Report::Tried(number, import, password, tried) => {
                self.tried(number, import, password, tried).await;
            }
            Report::Again(import, again) => match again {
                Ok(None) => self.go_on_with(import).await,
                // It may have been given meanwhile.
                Ok(Some(ImportReason::Password)) if self.passwords.contains_key(&import) => {
                    self.go_on_with(import).await;
                }
                Ok(Some(reason)) => self.hold(import, reason).await,
                Err(Failure::Files(error)) => self.hold(import, look::reason(&error)).await,
                Err(Failure::Store(error)) => self.failed(&error),
                Err(Failure::GivenUp) => self.rows_are_stale = true,
            },
            Report::Rows(rows) => {
                self.rows_are_read = false;
                match rows {
                    Ok(rows) => {
                        self.rows = rows;
                        self.show_progress();
                        if let Some(Talk::Result(import)) = self.talk
                            && !self.rows.iter().any(|row| row.import == import)
                        {
                            self.talk = None;
                        }
                    }
                    Err(error) => self.failed(&error),
                }
            }
            Report::Losses(import, after, rows) => match rows {
                Ok(rows) => self.emit(ImportEvent::Losses {
                    import,
                    after,
                    is_all: rows.len() < PAGE as usize,
                    rows,
                }),
                Err(error) => self.failed(&error),
            },
            Report::Saved(import, result) => {
                self.emit(ImportEvent::ListSaved { import, result });
            }
            Report::Ran(import, ended) => self.ran(import, ended).await,
            Report::Changed(changed) => {
                if let Err(error) = changed {
                    self.failed(&error);
                }
                self.rows_are_stale = true;
            }
        }
    }

    fn seen(&mut self, number: u64, seen: Result<Seen, Failure>) {
        let Some(new) = self.new_of(number) else {
            return;
        };
        new.work = None;
        new.passwords = None;
        let mut seen = match seen {
            Ok(seen) => seen,
            Err(failure) => {
                self.refuse(&failure);
                return;
            }
        };
        let shelves = seen.overview.shelves().iter();
        let shelves: Vec<_> = shelves
            .map(|(shelf, count)| ImportShelfRow {
                shelf: shelf.number,
                name: shelf.name.clone(),
                kind: look::kind_of(shelf.kind),
                count: *count,
                is_wanted: *count > 0,
            })
            .collect();
        let has_things = shelves.iter().any(|own| own.count > 0);
        if seen.overview.sum_of(|_| true).messages == 0 && !has_things {
            // Nothing to read is not the same as nothing there.
            let is_damaged = seen
                .losses
                .left_out
                .iter()
                .any(|own| matches!(own.what, What::Damaged | What::Rest | What::Unreadable));
            let why = if is_damaged {
                ImportRefusal::Damaged
            } else {
                ImportRefusal::Empty
            };
            self.refuse_as(why, None);
            return;
        }
        new.choice = Choice::new(&seen.overview);
        new.shelves = shelves;
        let question = seen.losses.question.take();
        if new.answers.is_none()
            && let Some(mut question) = question
        {
            new.has_more_labels = !question.are_all;
            choice::order(&mut question.labels);
            let labels = question.labels.into_iter();
            new.labels = labels
                .map(|asked| {
                    let means = asked.guess.unwrap_or(Means::Folder);
                    (asked, means)
                })
                .collect();
        }
        new.at = if new.answers.is_none() && !new.labels.is_empty() {
            At::Labels
        } else {
            At::What
        };
        new.seen = Some(seen);
    }

    fn allowed(&mut self, number: u64, account: AccountId, can: Can) {
        let Some(new) = self.new_of(number) else {
            return;
        };
        // "Back" was pressed, or the account is gone.
        if new.at != At::Asking(account) {
            return;
        }
        new.work = None;
        new.at = match &can {
            Can::Blocked(details) => At::NotAllowed(account, details.clone()),
            _ => At::Where,
        };
        let is_allowed = matches!(can, Can::Yes(_));
        new.can.insert(account, can);
        // What was asked for is known better now: there may be too little room after all.
        if is_allowed && new.can_begin() {
            self.begin_with_contacts(account);
        }
    }

    fn begun(
        &mut self,
        number: u64,
        import: ImportId,
        password: Option<TypedPassword>,
        begun: &Result<bool, StoreError>,
    ) {
        self.rows_are_stale = true;
        self.may_run = true;
        if let Ok(true) = begun {
            if let Some(password) = password {
                self.passwords.insert(import, password);
            }
            if self.new_of(number).is_some() {
                self.talk = None;
            }
            return;
        }
        if let Err(error) = begun {
            self.failed(error);
        }
        match self.new_of(number) {
            // The account is being removed: another one can be chosen.
            Some(new) => {
                new.at = At::Where;
                new.work = None;
                self.ask_accounts();
            }
            None => self.drop_import(Some(import)),
        }
    }

    async fn tried(
        &mut self,
        number: u64,
        import: ImportId,
        password: TypedPassword,
        tried: Result<bool, Failure>,
    ) {
        let is_shown =
            matches!(&self.talk, Some(Talk::Unlock { number: own, .. }) if *own == number);
        match tried {
            Ok(false) => {
                if let Some(Talk::Unlock {
                    was_wrong,
                    is_checking,
                    ..
                }) = &mut self.talk
                    && is_shown
                {
                    (*was_wrong, *is_checking) = (true, false);
                }
                return;
            }
            Ok(true) => {
                self.passwords.insert(import, password);
                self.go_on_with(import).await;
            }
            Err(Failure::Files(error)) => self.hold(import, look::reason(&error)).await,
            Err(Failure::Store(error)) => self.failed(&error),
            Err(Failure::GivenUp) => self.rows_are_stale = true,
        }
        if is_shown {
            self.talk = None;
        }
    }

    /// An import waits for something.
    async fn hold(&mut self, import: ImportId, reason: ImportReason) {
        let hold = match reason {
            ImportReason::FileInUse => Hold::a_minute(reason, self.clock.now()),
            _ => Hold {
                reason,
                until: None,
            },
        };
        self.set(import, ImportState::Waiting, Some(written(hold)))
            .await;
    }

    /// A task ended without a word: what waits for it waits no longer.
    fn broke(&mut self, task: task::Id, is_fault: bool) {
        if let Some(running) = self.running.take_if(|own| own.task.id() == task) {
            self.progress = None;
            self.may_run = true;
            if is_fault {
                self.resting.insert(running.import, Instant::now() + REST);
            }
            return;
        }
        if !is_fault {
            return;
        }
        // Whichever it was: they can be read again.
        self.rows_are_read = false;
        let Some(Talk::New(new)) = &mut self.talk else {
            if let Some(Talk::Unlock { is_checking, .. }) = &mut self.talk {
                *is_checking = false;
            }
            return;
        };
        if new.work.as_ref().is_none_or(|work| work.id() != task) {
            return;
        }
        new.work = None;
        match new.at {
            At::Asking(_) | At::Starting => new.at = At::Where,
            _ => self.refuse_as(ImportRefusal::Unreadable, None),
        }
    }
}

/// Writes down an import with a name for its folder that is free.
async fn begin(
    store: &Store,
    import: ImportId,
    mut plan: ImportPlan,
    new_name: Option<String>,
    facts: Facts,
) -> Result<bool, StoreError> {
    if let Some(name) = new_name {
        let folders = store.folders(plan.account).await?;
        let top = folders.iter().filter(|folder| folder.parent.is_none());
        let imports = store.imports().await?;
        // Those that were not made yet will be.
        let coming = imports
            .iter()
            .filter(|own| own.account == Some(plan.account) && !own.state.is_ended())
            .filter_map(|own| own.new_name.as_ref());
        let taken = top
            .map(|folder| folder.name.as_str())
            .chain(coming.map(FileText::as_str));
        let name = choice::free_name(&name, taken, &facts.rules);
        // The calendar and the group are called like the folder.
        if plan.things_name.is_some() {
            plan.things_name = Some(FileText::new(name.clone()));
        }
        plan.new_name = Some(FileText::new(name));
    }
    store.begin_import(import, plan).await
}

/// How a reason that is stored ends; one this version does not know, when the user says so.
fn goes_on(reason: &str) -> GoesOn {
    ImportReason::from_code(reason).map_or(GoesOn::User, ImportReason::goes_on)
}

/// Whether those that began later wait for this one.
fn holds_up(own: &Import) -> bool {
    let waits_for_somebody = own
        .reason
        .as_deref()
        .is_some_and(|reason| matches!(goes_on(reason), GoesOn::User | GoesOn::SignIn));
    !own.state.is_ended() && own.state != ImportState::Paused && !waits_for_somebody
}

fn written(hold: Hold) -> ImportWait {
    ImportWait {
        reason: hold.reason.code().to_owned(),
        retry_at: hold.until,
    }
}

/// The files of an import that has not ended, its account, and the folder it goes into, if my-mail has that one by now.
async fn again(
    store: &Store,
    import: ImportId,
) -> Result<Option<(Vec<PathBuf>, AccountId, Option<FolderId>)>, StoreError> {
    let own = one(store, import).await?;
    let Some((own, account)) = own.and_then(|own| own.account.map(|account| (own, account))) else {
        return Ok(None);
    };
    if own.state.is_ended() || own.is_suspended {
        return Ok(None);
    }
    let Ok(record) = record(store, import).await else {
        return Ok(None);
    };
    let folders = store.import_folders(import).await?;
    let root = folders
        .iter()
        .find(|folder| (folder.path.as_ref()).is_some_and(|path| path.as_str() == "[]"));
    let target = match root.map(|root| &root.state) {
        Some(FolderState::There { server_id, .. }) => {
            let all = store.folders(account).await?;
            let own = all.iter().find(|own| own.server_id.as_str() == server_id);
            own.map(|own| own.id)
        }
        _ => None,
    };
    Ok(Some((record.places(), account, target)))
}

async fn one(store: &Store, import: ImportId) -> Result<Option<Import>, StoreError> {
    let imports = store.imports().await?;
    Ok(imports.into_iter().find(|own| own.id == import))
}

async fn save_losses(store: &Store, import: ImportId, to: &Path) -> Result<(), FileProblem> {
    let own = one(store, import).await;
    let own = own.map_err(|error| FileProblem::Write(error.to_string()))?;
    let name = own.map(|own| own.name).unwrap_or_default();
    losses::save(store, import, &name, to, &TimeZone::system()).await
}

/// What goes on with the files of an import.
async fn record(store: &Store, import: ImportId) -> Result<my_mail_import::Record, Failure> {
    let text = store.import_record(import).await?.ok_or(Failure::GivenUp)?;
    let record = serde_json::from_str(text.as_str());
    record.map_err(|error| OpenError::Read(std::io::Error::other(error)).into())
}

async fn try_password<F: Files>(
    files: &F,
    store: &Store,
    import: ImportId,
    password: &TypedPassword,
) -> Result<bool, Failure> {
    let record = record(store, import).await?;
    let mut open = pin!(files.resume(record, my_mail_import::Options::default())).await?;
    Ok(!open.has_password() || open.unlock(password).await?)
}

/// The files of an import are at `paths` now. Says why it still waits, if it does.
async fn moved<F: Files>(
    files: &F,
    store: &Store,
    import: ImportId,
    paths: &[PathBuf],
) -> Result<Option<ImportReason>, Failure> {
    let record = record(store, import).await?.moved_to(paths);
    let record = task::spawn_blocking(move || record.with_times()).await;
    let record = record.map_err(|error| OpenError::Read(std::io::Error::other(error)))?;
    let text = serde_json::to_string(&record);
    let text = text.map_err(|error| OpenError::Read(std::io::Error::other(error)))?;
    let open = files
        .resume(record, my_mail_import::Options::default())
        .await?;
    if !store.set_import_record(import, FileText::new(text)).await? {
        return Err(Failure::GivenUp);
    }
    Ok(open.has_password().then_some(ImportReason::Password))
}

/// Whether an account takes events, and whether contacts.
pub(super) async fn takes_of(homes: &dyn Homes, account: AccountId) -> [TakesThings; 2] {
    let (events, contacts) = tokio::join!(homes.calendars(account), homes.contacts(account));
    let events = match events {
        Takes::Yes(home) => TakesThings::Yes {
            without_guests: !can_be_quiet(&home.can),
            without_groups: false,
        },
        Takes::Permission => TakesThings::AsksFirst,
        Takes::Never => TakesThings::No,
        Takes::NotNow(_) => TakesThings::NotNow,
    };
    let contacts = match contacts {
        Takes::Yes(home) => TakesThings::Yes {
            without_guests: false,
            without_groups: home.can.groups == ContactGroups::None,
        },
        Takes::Permission => TakesThings::AsksFirst,
        Takes::Never => TakesThings::No,
        Takes::NotNow(_) => TakesThings::NotNow,
    };
    [events, contacts]
}

/// What the page says of the events or the contacts of an import that is this far.
pub(super) fn things_of(target: &my_mail_store::ImportTarget, state: ImportState) -> ImportThings {
    let sums = target.sums;
    // A group that is only a name is there as long as somebody has it.
    let is_left = state == ImportState::Removed
        && target.state == TargetState::There
        && !target.is_only_named;
    let stays = if target.is_in_use {
        ImportStays::InUse
    } else {
        ImportStays::NotDeleted
    };
    ImportThings {
        name: target.name.as_str().to_owned(),
        is_there: target.state == TargetState::There,
        chosen: target.chosen,
        result: ImportResult {
            // All that came in, as for mail: the store counts what was taken out again by itself.
            there: sums.there + sums.removed,
            already: sums.already,
            failed: sums.failed,
            unsure: sums.unsure,
            removed: sums.removed,
            unnamed: sums.unnamed,
            changed: sums.changed,
        },
        stays: is_left.then_some(stays),
    }
}

/// Why messages of an import are not certain.
async fn unsure_of(store: &Store, import: ImportId) -> Result<ImportUnsure, StoreError> {
    let words = [
        ImportLossKind::Unsure,
        ImportLossKind::NotShown,
        ImportLossKind::NotLooked,
    ];
    let words = words.map(|kind| kind.code().to_owned()).to_vec();
    let counts = store.import_losses_with(import, words).await?;
    let count = |at: usize| counts.get(at).copied().unwrap_or(0);
    Ok(ImportUnsure {
        alike: count(0),
        not_shown: count(1),
        not_looked: count(2),
    })
}

/// The folder an import goes into, as my-mail knows it.
async fn folder_of(
    store: &Store,
    own: &Import,
    account: AccountId,
) -> Result<Option<FolderId>, StoreError> {
    let at = match (&own.new_name, &own.target_folder) {
        (None, Some(target)) => Some(target.clone()),
        (None, None) => return Ok(None),
        (Some(_), _) => store.import_folder_at(own.id, run::root_path()).await?,
    };
    let Some(at) = at else {
        return Ok(None);
    };
    let folders = store.folders(account).await?;
    if let Some(found) = folders.iter().find(|own| own.server_id.as_str() == at) {
        return Ok(Some(found.id));
    }
    // The way in can know folders by other ids than the account does (Microsoft): then the one new name on top of all says which it is.
    let Some(name) = own.new_name.as_ref().map(FileText::as_str) else {
        return Ok(None);
    };
    let is_on_top = |folder: &Folder| match &folder.parent {
        Some(parent) => folders.iter().all(|other| other.server_id != *parent),
        None => true,
    };
    let mut alike = folders
        .iter()
        .filter(|folder| folder.name.as_str() == name && is_on_top(folder));
    let found = alike.next().map(|folder| folder.id);
    Ok(found.filter(|_| alike.next().is_none()))
}

/// The rows of the page, the newest first.
/// Those of the one that `runs` have its numbers from the run itself: counting them takes long.
async fn rows(
    store: &Store,
    runs: Option<ImportId>,
    is_offline: bool,
) -> Result<Vec<ImportRow>, StoreError> {
    let mut rows = Vec::new();
    let mut before: Option<FileText> = None;
    let mut names: HashMap<AccountId, HashMap<String, String>> = HashMap::new();
    for own in store.imports().await? {
        let (Some(account), false) = (own.account, own.is_suspended) else {
            continue;
        };
        if own.state == ImportState::New {
            continue;
        }
        let is_settled = own.state.is_ended() && own.state != ImportState::Removing;
        let result = if is_settled || runs == Some(own.id) {
            own.result
        } else {
            run::add_up(&store.import_sums(own.id).await?).0
        };
        let folder = match (&own.new_name, &own.target_folder) {
            (Some(name), _) => Some(name.as_str().to_owned()),
            (None, Some(target)) => {
                if let std::collections::hash_map::Entry::Vacant(entry) = names.entry(account) {
                    let folders = store.folders(account).await?.into_iter();
                    entry.insert(
                        folders
                            .map(|folder| {
                                let id = folder.server_id.as_str().to_owned();
                                (id, folder.name.as_str().to_owned())
                            })
                            .collect(),
                    );
                }
                names
                    .get(&account)
                    .and_then(|names| names.get(target))
                    .cloned()
            }
            (None, None) => None,
        };
        let things = store.import_targets(own.id).await?;
        let things = [ImportKind::Calendar, ImportKind::Contacts].map(|kind| {
            let target = things.iter().find(|own| own.kind == kind)?;
            Some(things_of(target, own.state))
        });
        let (losses, more) = store.import_loss_numbers(own.id).await?;
        let is_queued = own.state == ImportState::Queued;
        let is_first = holds_up(&own);
        let reason = own.reason.as_deref().and_then(ImportReason::from_code);
        rows.push(ImportRow {
            import: own.id,
            name: own.name.clone(),
            account,
            folder,
            folder_id: folder_of(store, &own, account).await?,
            state: own.state,
            reason: reason.or((is_queued && is_offline).then_some(ImportReason::Offline)),
            until: own.retry_at,
            after: before.clone().filter(|_| is_queued),
            events: things[0].clone(),
            contacts: things[1].clone(),
            messages: own.chosen,
            result,
            unsure: if result.unsure > 0 {
                unsure_of(store, own.id).await?
            } else {
                ImportUnsure::default()
            },
            left: None,
            losses: losses.saturating_add(more),
            can_remove: can_remove(&own, &things),
            ended: own.ended_at,
        });
        if before.is_none() && is_first {
            before = Some(own.name);
        }
    }
    rows.reverse();
    Ok(rows)
}
