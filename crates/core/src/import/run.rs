//! An import that runs: its folders at the server, then its messages, one after the other, then the look back ([`check`](super::check)).
//!
//! A [`Run`] is one task. It ends when the import does, when it has to wait, or when it is told to leave off; what comes next is the
//! hub's. It can be cut off anywhere: each step is written down before it is made (`import-core.md` §3), and a new run goes on from there.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use my_mail_import::{Options, Record};
use my_mail_model::{AccountId, CategoryName, FolderName, ServerId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::putting::{
    FolderMade, Found, Look as SeenAs, OldMessage, PutEnd, PutFacts, PutFolder, PutRefusal,
};
use my_mail_store::{
    AskedImport, FileText, FolderState, Import, ImportFolder, ImportId, ImportOutcome, ImportPut,
    ImportResult, ImportState, ImportSums, ImportToAsk, ImportWait, ItemToLookFor, Store,
    StoreError,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::check::When;
use super::choice::{self, Rules};
use super::homes::Homes;
use super::look::{self, Files, Opened};
use super::losses::{self, ImportLossKind};
use super::prepare::{self, Next as Read, Prepared, Reader, Reading};
use super::step::{Answer, Look, Next, Row, Step, Tried, after_look, after_put};
use super::wait::{Hold, ImportReason, Speed, hold_after, hour_of, quarter, wait_for_day};
use super::way::{Fault, Way, facts_of, unknown};
use super::{Clock, Pace};
use crate::accounts::TypedPassword;
use crate::mail;
use crate::storage::FreeSpace;

/// So many names are tried for a folder the server does not want or that is another's.
const NAMES: u32 = 50;

/// So many labels are made at Gmail for one import, which allows 10,000 in all.
const LABELS: usize = 1000;

/// So many messages without an answer are looked for before others go on.
const LOOKS: u32 = 20;

/// After so many messages it is looked how they are at the server.
const SEEN_TOGETHER: u32 = 500;

/// The word for a folder that is none of the source's: a label at Gmail.
const LABEL: &str = "label";

/// Why a run ends before the import does.
#[derive(Debug)]
pub(super) enum Stop {
    /// The import waits.
    Hold(Hold),
    /// Something else is to be done with it, or its account is gone: the store knows.
    Left,
    /// The store did not do it.
    Store(StoreError),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// How far an import is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Progress {
    pub(super) result: ImportResult,
    /// How long it will take, if that can be said.
    pub(super) left: Option<Duration>,
    /// The quarter that was just reached, 1 to 4.
    pub(super) quarter: Option<u8>,
    /// Something became of events or contacts: the store has their numbers.
    pub(super) has_new_things: bool,
}

/// What a run says while it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Said {
    /// The import has another state in the store.
    Stands,
    Goes(Progress),
}

/// What a run needs.
pub(super) struct Job<W, F> {
    pub(super) store: Store,
    pub(super) import: Import,
    pub(super) account: AccountId,
    pub(super) way: W,
    /// Where events and contacts go.
    pub(super) homes: Arc<dyn Homes>,
    pub(super) files: F,
    pub(super) password: Option<TypedPassword>,
    /// The folders that are gone are to be made anew.
    pub(super) renews: bool,
    pub(super) free_space: FreeSpace,
    pub(super) clock: Clock,
    pub(super) pace: Pace,
    /// How often in a row the server had no time so far.
    pub(super) misses: u32,
    pub(super) tell: mpsc::UnboundedSender<(ImportId, Said)>,
    pub(super) mail: Option<mpsc::UnboundedSender<mail::Input>>,
    /// Turns true when the run is to leave off.
    pub(super) leave: watch::Receiver<bool>,
}

/// How a run ended.
#[derive(Debug)]
pub(super) struct Ended {
    /// Nothing for an import that is at its end, or that somebody else decides about.
    pub(super) error: Option<StoreError>,
    pub(super) misses: u32,
}

/// An import that runs.
pub(super) struct Run<W, F> {
    pub(super) job: Job<W, F>,
    pub(super) id: ImportId,
    /// All of them, those that are only labels too.
    pub(super) folders: Vec<ImportFolder>,
    rules: Rules,
    labels: HashMap<String, Option<CategoryName>>,
    pub(super) result: ImportResult,
    pub(super) messages: u64,
    /// How many events and contacts have an outcome, and how many there are.
    pub(super) things: (u64, u64),
    pub(super) has_new_things: bool,
    left_bytes: u64,
    a_day: Option<u64>,
    speed: Speed,
    told_at: Option<Instant>,
    pub(super) quarter: Option<u8>,
    mail_told_at: Instant,
    /// Messages the server took that nobody looked at since.
    unseen: u32,
    /// The last of those that were looked at on the way.
    seen_up_to: i64,
    /// The folders something went into since the sync was told.
    filled: HashSet<ServerId>,
}

/// Does what is to be done for an import, as it stands.
pub(super) async fn run<W: Way, F: Files>(job: Job<W, F>) -> Ended {
    let state = job.import.state;
    let mut run = Run {
        id: job.import.id,
        folders: Vec::new(),
        rules: Rules {
            separator: None,
            levels: 1,
            bytes: 1,
        },
        labels: HashMap::new(),
        result: ImportResult::default(),
        messages: 0,
        things: (0, 0),
        has_new_things: false,
        left_bytes: 0,
        a_day: None,
        speed: Speed::default(),
        told_at: None,
        quarter: None,
        mail_told_at: Instant::now(),
        unseen: 0,
        seen_up_to: 0,
        filled: HashSet::new(),
        job,
    };
    let done = match state {
        ImportState::Removing => run.remove().await,
        ImportState::Stopping => run.stop().await,
        ImportState::Checking => run.check().await,
        _ => run.bring_in().await,
    };
    let error = match done {
        Ok(()) | Err(Stop::Left) => None,
        Err(Stop::Hold(hold)) => run.hold(hold).await.err(),
        Err(Stop::Store(error)) => Some(error),
    };
    run.tell_mail();
    Ended {
        error,
        misses: run.job.misses,
    }
}

/// A message, as the server is told of it.
pub(super) fn old_message<'a>(put: &'a ImportPut, labels: &'a [CategoryName]) -> OldMessage<'a> {
    OldMessage {
        internet_id: &put.message_id,
        date: put.date.unwrap_or(Timestamp::from_unix_millis(0)),
        size: put.size,
        sha256: &put.sha256,
        // Old mail is not news.
        read: true,
        flagged: put.is_flagged,
        answered: put.is_answered,
        labels,
        came_in: None,
    }
}

pub(super) fn categories(names: &[String]) -> Vec<CategoryName> {
    names
        .iter()
        .filter_map(|name| CategoryName::new(name))
        .collect()
}

pub(super) fn add_up(sums: &[(u32, ImportSums)]) -> (ImportResult, ImportSums) {
    let sums = sums
        .iter()
        .fold(ImportSums::default(), |all, (_, own)| all.and(*own));
    let result = ImportResult {
        there: sums.there,
        already: sums.already,
        failed: sums.failed,
        unsure: sums.unsure,
        removed: sums.removed,
        unnamed: sums.unnamed,
        changed: sums.changed,
    };
    (result, sums)
}

/// The names of the folders a folder is in at the server, below the one everything goes into; its own is the last.
fn names(folder: &ImportFolder) -> Option<Vec<String>> {
    serde_json::from_str(folder.path.as_ref()?.as_str()).ok()
}

fn path_text(names: &[String]) -> FileText {
    FileText::new(serde_json::Value::from(names).to_string())
}

/// The path of the folder everything goes into.
pub(super) fn root_path() -> FileText {
    path_text(&[])
}

pub(super) fn is_label(folder: &ImportFolder) -> bool {
    folder.role.as_deref() == Some(LABEL)
}

/// A folder as the server is told of it.
pub(super) fn at_server(state: &FolderState) -> Option<PutFolder> {
    let FolderState::There {
        server_id,
        server_path,
        ..
    } = state
    else {
        return None;
    };
    Some(PutFolder {
        server_id: server_id.parse().ok()?,
        path: server_path.clone(),
    })
}

/// What was sent, and what the server said.
struct Sent {
    item: i64,
    folder: u32,
    tries: u32,
    bytes: u64,
    answer: Result<PutEnd, Fault>,
}

impl<W: Way, F: Files> Run<W, F> {
    pub(super) fn now(&self) -> Timestamp {
        self.job.clock.now()
    }

    /// Why the import waits when a server did not do something that is not about one message.
    pub(super) fn fault(&mut self, fault: Fault) -> Stop {
        let now = self.now();
        let hold = hold_after(fault.kind, fault.after, self.job.misses, now)
            .unwrap_or_else(|| Hold::busy(fault.after, self.job.misses, now));
        self.job.misses = self.job.misses.saturating_add(1);
        Stop::Hold(hold)
    }

    /// Goes to another state, if the import still can.
    pub(super) async fn become_(&self, state: ImportState, hold: Option<Hold>) -> Result<(), Stop> {
        let wait = hold.map(|hold| ImportWait {
            reason: hold.reason.code().to_owned(),
            retry_at: hold.until,
        });
        let store = &self.job.store;
        let is_done = store.set_import_state(self.id, state, wait, self.now());
        if !is_done.await? {
            return Err(Stop::Left);
        }
        let _ = self.job.tell.send((self.id, Said::Stands));
        Ok(())
    }

    /// The import waits. One that ends keeps its state: that is where it goes on.
    async fn hold(&self, hold: Hold) -> Result<(), StoreError> {
        tracing::info!(
            import = self.id.raw(),
            reason = hold.reason.code(),
            "an import waits"
        );
        let imports = self.job.store.imports().await?;
        let own = imports.iter().find(|own| own.id == self.id);
        let state = match own.map(|own| own.state) {
            Some(
                state @ (ImportState::Checking | ImportState::Stopping | ImportState::Removing),
            ) => state,
            // Whoever paused it meanwhile is right.
            Some(ImportState::Running) => ImportState::Waiting,
            _ => return Ok(()),
        };
        match self.become_(state, Some(hold)).await {
            Err(Stop::Store(error)) => Err(error),
            _ => Ok(()),
        }
    }

    /// Waits, unless the run is to leave off.
    pub(super) async fn sleep(&mut self, how_long: Duration) -> Result<(), Stop> {
        let sleep = self.job.clock.sleep(how_long);
        tokio::select! {
            biased;
            () = left(&mut self.job.leave) => Err(Stop::Left),
            () = sleep => Ok(()),
        }
    }

    pub(super) fn is_leaving(&self) -> bool {
        *self.job.leave.borrow()
    }

    /// The sync looks for what came in.
    pub(super) fn tell_mail(&mut self) {
        self.mail_told_at = Instant::now();
        if let Some(mail) = &self.job.mail {
            let account = self.job.account;
            let folders = self.filled.drain().collect();
            let _ = mail.send(mail::Input::Imported { account, folders });
        }
    }

    // ----- The whole of it -----

    async fn bring_in(&mut self) -> Result<(), Stop> {
        if self.job.import.state != ImportState::Running {
            self.become_(ImportState::Running, None).await?;
        }
        if !self.has_mail().await? {
            let source = self.open_files(unknown().message).await?;
            self.job.store.begin_import_run(self.id, self.now()).await?;
            self.bring_things(&source).await?;
            self.become_(ImportState::Checking, None).await?;
            return self.check().await;
        }
        let facts = self.job.way.facts(None).await;
        let facts = facts.map_err(|fault| self.fault(fault))?;
        let source = self.open_files(facts_of(&facts).message).await?;
        self.job.store.begin_import_run(self.id, self.now()).await?;
        self.make_folders(&facts).await?;
        // A server says only of a folder whether it keeps what a message is marked with.
        let place = self.folders.iter().find_map(|own| at_server(&own.state));
        let facts = self.job.way.facts(place.as_ref()).await;
        let facts = facts.map_err(|fault| self.fault(fault))?;
        self.tell_mail();
        self.count().await?;
        // Those are few, and a mailbox can take days.
        let waits = match self.bring_things(&source).await {
            Ok(()) => false,
            Err(Stop::Hold(_)) => true,
            Err(stop) => return Err(stop),
        };
        self.send_all(&facts, Arc::clone(&source)).await?;
        if waits {
            self.bring_things(&source).await?;
        }
        self.become_(ImportState::Checking, None).await?;
        self.check().await
    }

    /// Whether there is mail to bring in, and not only events and contacts.
    pub(super) async fn has_mail(&self) -> Result<bool, StoreError> {
        if self.job.import.chosen > 0 {
            return Ok(true);
        }
        Ok(self.job.store.import_targets(self.id).await?.is_empty())
    }

    /// What is known of the messages so far.
    pub(super) async fn count(&mut self) -> Result<(), Stop> {
        let (result, sums) = add_up(&self.job.store.import_sums(self.id).await?);
        self.result = result;
        self.messages = self.job.import.chosen;
        self.left_bytes = sums.open_bytes;
        Ok(())
    }

    /// Opens the files again. A message in them may have so many bytes.
    async fn open_files(&self, message: u64) -> Result<Arc<tokio::sync::Mutex<F::Open>>, Stop> {
        let record = self.job.store.import_record(self.id).await?;
        let record = record.ok_or(Stop::Left)?;
        let asks = |reason| Stop::Hold(self.on_files(reason));
        let record: Record = serde_json::from_str(record.as_str()).map_err(|error| {
            tracing::error!(%error, "what is known of the files of an import cannot be read");
            asks(ImportReason::FileChanged)
        })?;
        let places = record.places();
        let total = tokio::task::spawn_blocking(move || look::total(&places)).await;
        let options = Options {
            message,
            total: total.unwrap_or(look::LEAST_TOTAL),
            ..Options::default()
        };
        let failed = |error| asks(look::reason(&error));
        let mut source = self
            .job
            .files
            .resume(record, options)
            .await
            .map_err(failed)?;
        if source.has_password() {
            let is_open = match &self.job.password {
                Some(password) => source.unlock(password).await.map_err(failed)?,
                None => false,
            };
            if !is_open {
                return Err(asks(ImportReason::Password));
            }
        }
        Ok(Arc::new(tokio::sync::Mutex::new(source)))
    }

    /// The import waits for something about its files.
    pub(super) fn on_files(&self, reason: ImportReason) -> Hold {
        match reason {
            ImportReason::FileInUse | ImportReason::Disk => Hold::a_minute(reason, self.now()),
            reason => Hold {
                reason,
                until: None,
            },
        }
    }

    // ----- Folders -----

    /// Reads the folders as the store has them.
    pub(super) async fn read_folders(&mut self) -> Result<(), Stop> {
        self.folders = self.job.store.import_folders(self.id).await?;
        Ok(())
    }

    /// Makes what is not there yet, and finds out what is in those that were there before.
    async fn make_folders(&mut self, facts: &PutFacts) -> Result<(), Stop> {
        self.rules = facts_of(facts).rules;
        self.a_day = facts.a_day;
        self.read_folders().await?;
        if self.job.renews {
            self.renew_folders().await?;
        }
        let root = self.root().await?;
        let mut order: Vec<(usize, usize)> = self
            .folders
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != root)
            .filter_map(|(index, folder)| Some((names(folder)?.len(), index)))
            .collect();
        order.sort_unstable();
        // The one everything goes into first, then the others from the top.
        let order = std::iter::once(root).chain(order.into_iter().map(|(_, index)| index));
        for index in order.collect::<Vec<_>>() {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            self.make_folder(index, root).await?;
        }
        Ok(())
    }

    /// The row of the folder everything goes into. The source has none where nothing lies outside of its folders.
    async fn root(&mut self) -> Result<usize, Stop> {
        let is_root = |folder: &ImportFolder| names(folder).is_some_and(|names| names.is_empty());
        if let Some(root) = self.folders.iter().position(is_root) {
            return Ok(root);
        }
        let folder = ImportFolder {
            folder: 0,
            parent: None,
            name: FolderName::new(""),
            role: None,
            is_wanted: true,
            messages: 0,
            bytes: 0,
            path: Some(path_text(&[])),
            state: FolderState::Wanted,
        };
        self.add_folder(folder).await
    }

    /// Writes down a folder the source does not have.
    async fn add_folder(&mut self, folder: ImportFolder) -> Result<usize, Stop> {
        let added = self.job.store.add_import_folder(self.id, folder.clone());
        let number = added.await?;
        self.folders.push(ImportFolder {
            folder: number,
            ..folder
        });
        Ok(self.folders.len() - 1)
    }

    /// Folders that are gone at the server are wanted anew.
    async fn renew_folders(&mut self) -> Result<(), Stop> {
        let mut is_any_gone = false;
        for index in 0..self.folders.len() {
            let Some(folder) = self.folders.get(index).filter(|own| own.path.is_some()) else {
                continue;
            };
            let number = folder.folder;
            let is_root = names(folder).is_some_and(|names| names.is_empty());
            let Some(place) = at_server(&folder.state) else {
                continue;
            };
            match self.job.way.count(&place).await {
                Ok(_) => continue,
                Err(fault) if fault.kind == ErrorKind::NotFound => {}
                Err(fault) => return Err(self.fault(fault)),
            }
            // The old one had a name of its own; the new one is made like for any import.
            if is_root && self.job.import.new_name.is_none() {
                let name = choice::new_name(&[self.job.import.name.as_str()]);
                self.name_root(name).await?;
            }
            self.job.store.renew_import_folder(self.id, number).await?;
            is_any_gone = true;
        }
        if is_any_gone {
            self.read_folders().await?;
        }
        Ok(())
    }

    async fn name_root(&mut self, name: String) -> Result<(), Stop> {
        let name = FileText::new(name);
        let named = self.job.store.name_import_folder(self.id, name.clone());
        named.await?;
        self.job.import.new_name = Some(name);
        Ok(())
    }

    /// The folder the user chose, or that is found by its names where the way knows it by another id.
    async fn chosen_folder(&mut self) -> Result<Option<PutFolder>, Stop> {
        let (Some(target), None) = (
            self.job.import.target_folder.clone(),
            &self.job.import.new_name,
        ) else {
            return Ok(None);
        };
        let gone = || {
            Stop::Hold(Hold {
                reason: ImportReason::FolderGone,
                until: None,
            })
        };
        if !self.job.way.has_own_ids() {
            let server_id: ServerId = target.parse().map_err(|_| gone())?;
            return Ok(Some(PutFolder {
                server_id,
                path: None,
            }));
        }
        let all = self.job.store.folders(self.job.account).await?;
        let mut names = Vec::new();
        let mut next = all.iter().find(|own| own.server_id.as_str() == target);
        while let Some(folder) = next {
            names.push(folder.name.clone());
            let parent = folder.parent.clone().filter(|_| names.len() <= all.len());
            next = parent.and_then(|parent| all.iter().find(|own| own.server_id == parent));
        }
        let mut place = None;
        for name in names.iter().rev() {
            let found = self.job.way.find_folder(place.as_ref(), name).await;
            let found = found.map_err(|fault| self.fault(fault))?;
            place = Some(found.ok_or_else(gone)?);
        }
        place.map(Some).ok_or_else(gone)
    }

    /// The folder another is in, as the server knows it: the nearest above it that is one there.
    fn parent_of(&self, index: usize) -> Option<PutFolder> {
        let depth = |folder: &ImportFolder| names(folder).map(|names| names.len());
        let own = self.folders.get(index)?;
        let own_depth = depth(own)?;
        let mut next = own.parent;
        // A source cannot make a circle, and if it did this would end.
        for _ in 0..self.folders.len() {
            let above = self
                .folders
                .iter()
                .find(|folder| Some(folder.folder) == next)?;
            if depth(above).is_some_and(|depth| depth > 0 && depth < own_depth) {
                return at_server(&above.state);
            }
            next = above.parent;
        }
        None
    }

    async fn write_folder(
        &mut self,
        index: usize,
        path: Option<FileText>,
        state: FolderState,
    ) -> Result<(), Stop> {
        let Some(folder) = self.folders.get_mut(index) else {
            return Ok(());
        };
        if path.is_some() {
            folder.path.clone_from(&path);
        }
        folder.state = state.clone();
        let number = folder.folder;
        let written = self
            .job
            .store
            .set_import_folder(self.id, number, path, state);
        Ok(written.await?)
    }

    /// Whether another folder of the import is this one already.
    fn is_used(&self, index: usize, place: &PutFolder) -> bool {
        self.folders.iter().enumerate().any(|(other, folder)| {
            other != index
                && matches!(&folder.state, FolderState::There { server_id, .. } if *server_id == place.server_id.as_str())
        })
    }

    /// Makes one folder, or takes the one that is there.
    async fn make_folder(&mut self, index: usize, root: usize) -> Result<(), Stop> {
        let Some(folder) = self.folders.get(index).cloned() else {
            return Ok(());
        };
        let is_label = is_label(&folder);
        if let FolderState::There { is_compared, .. } = &folder.state {
            return if *is_compared || is_label {
                Ok(())
            } else {
                self.compare(index).await
            };
        }
        let is_root = index == root;
        if is_root && let Some(place) = self.chosen_folder().await? {
            self.there(index, None, &place, false, false).await?;
            return self.compare(index).await;
        }
        let Some(mut path) = names(&folder) else {
            return Ok(());
        };
        let root_place = self
            .folders
            .get(root)
            .and_then(|root| at_server(&root.state));
        let parent = if is_root || is_label {
            None
        } else {
            self.parent_of(index).or(root_place)
        };
        let wanted = if is_root {
            let name = self.job.import.new_name.as_ref();
            name.map(|name| name.as_str().to_owned())
        } else {
            path.pop()
        };
        let mut name = wanted.unwrap_or_else(|| "Folder".to_owned());
        let mut base = name.clone();
        // It was asked for by an earlier run: if it is there, everything goes into it. Whether my-mail made it nobody said, so it stays when
        // the import is taken out.
        let mut was_asked = folder.state == FolderState::Asked;
        let mut number = 1;
        for _ in 0..NAMES {
            let server_name = FolderName::new(&name);
            let is_taken = is_root && !was_asked && {
                let found = self.job.way.find_folder(None, &server_name).await;
                found.map_err(|fault| self.fault(fault))?.is_some()
            };
            if !is_taken {
                if !was_asked {
                    self.ask_for_folder(index, is_root, &path, &name).await?;
                }
                let made = self
                    .job
                    .way
                    .make_folder(parent.as_ref(), &server_name)
                    .await;
                match made.map_err(|fault| self.fault(fault))? {
                    FolderMade::Made(place) => {
                        return self.there(index, None, &place, true, true).await;
                    }
                    FolderMade::WasThere(place) if is_label || !self.is_used(index, &place) => {
                        if was_asked || !is_root {
                            self.there(index, None, &place, false, is_label).await?;
                            return if is_label {
                                Ok(())
                            } else {
                                self.compare(index).await
                            };
                        }
                    }
                    FolderMade::WasThere(_) => {}
                    FolderMade::Refused(details) => {
                        tracing::info!("a server does not take the name of a folder");
                        tracing::debug!(?details, "what it said");
                        if is_label {
                            break;
                        }
                        if base != "Folder" {
                            (base, number) = ("Folder".to_owned(), 0);
                        }
                    }
                }
            }
            was_asked = false;
            number += 1;
            name = if number == 1 {
                base.clone()
            } else {
                choice::numbered(&base, number, self.rules.bytes)
            };
        }
        if is_label {
            // It is told with the messages that should have it.
            return self.write_folder(index, None, FolderState::Wanted).await;
        }
        Err(Stop::Hold(Hold {
            reason: ImportReason::Refusing,
            until: None,
        }))
    }

    /// Writes down that a folder is asked for under this name, before it is.
    async fn ask_for_folder(
        &mut self,
        index: usize,
        is_root: bool,
        above: &[String],
        name: &String,
    ) -> Result<(), Stop> {
        let path = if is_root {
            self.name_root(name.clone()).await?;
            None
        } else {
            let whole: Vec<_> = above.iter().chain([name]).cloned().collect();
            Some(path_text(&whole))
        };
        self.write_folder(index, path, FolderState::Asked).await
    }

    async fn there(
        &mut self,
        index: usize,
        path: Option<FileText>,
        place: &PutFolder,
        is_ours: bool,
        is_compared: bool,
    ) -> Result<(), Stop> {
        let state = FolderState::There {
            server_id: place.server_id.as_str().to_owned(),
            server_path: place.path.clone(),
            is_ours,
            is_compared,
        };
        self.write_folder(index, path, state).await
    }

    /// Reads what is in a folder that was there before.
    async fn compare(&mut self, index: usize) -> Result<(), Stop> {
        let Some(folder) = self.folders.get(index) else {
            return Ok(());
        };
        let number = folder.folder;
        let Some(place) = at_server(&folder.state) else {
            return Ok(());
        };
        let mut after: Option<String> = None;
        loop {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            let page = match self.job.way.list(&place, after.as_deref()).await {
                Ok(page) => page,
                // The folder was numbered anew: from the beginning.
                Err(fault) if fault.kind == ErrorKind::CursorExpired && after.is_some() => {
                    after = None;
                    continue;
                }
                Err(fault) => return Err(self.fault(fault)),
            };
            let known = page.messages.into_iter();
            let known = known.filter_map(|own| Some((own.internet_id?, own.date)));
            let (is_first, is_last) = (after.is_none(), page.next.is_none());
            let store = &self.job.store;
            let compared =
                store.compare_import_folder(self.id, number, known.collect(), is_first, is_last);
            compared.await?;
            if is_last {
                break;
            }
            after = page.next;
        }
        if let Some(ImportFolder {
            state: FolderState::There { is_compared, .. },
            ..
        }) = self.folders.get_mut(index)
        {
            *is_compared = true;
        }
        Ok(())
    }

    pub(super) fn place(&self, folder: u32) -> Option<PutFolder> {
        let own = self.folders.iter().find(|own| own.folder == folder)?;
        at_server(&own.state)
    }

    // ----- Labels -----

    /// What a message is to be marked with for the folders it was in beside its own, and whether something of that is lost here.
    async fn labels_for(
        &mut self,
        also_in: &[String],
        facts: &PutFacts,
    ) -> Result<(Vec<String>, bool), Stop> {
        if !facts.keeps_labels {
            return Ok((Vec::new(), !also_in.is_empty()));
        }
        let mut labels = Vec::new();
        let mut is_lost = false;
        for label in also_in {
            let known = if let Some(known) = self.labels.get(label) {
                known.clone()
            } else {
                let made = self.label(label).await?;
                self.labels.insert(label.clone(), made.clone());
                made
            };
            match known {
                Some(name) => labels.push(name.as_str().to_owned()),
                None => is_lost = true,
            }
        }
        Ok((labels, is_lost))
    }

    /// The name of a label at the server. At Gmail it is a folder of the import like the others, below the same one.
    async fn label(&mut self, label: &str) -> Result<Option<CategoryName>, Stop> {
        if !self.job.way.labels_are_folders() {
            return Ok(CategoryName::new(label).filter(|name| name.as_str() == label));
        }
        let path: Vec<String> = label
            .split('/')
            .map(|name| self.rules.clean(name))
            .collect();
        let is_root = |folder: &ImportFolder| names(folder).is_some_and(|names| names.is_empty());
        let above = self.folders.iter().find(|folder| is_root(folder));
        let above = above.and_then(|root| at_server(&root.state)?.path);
        let separator = self.rules.separator.unwrap_or('/').to_string();
        let whole = path.join(&separator);
        let whole = match above {
            Some(above) => format!("{above}{separator}{whole}"),
            None => whole,
        };
        let key = whole.to_lowercase();
        // It was refused, a moment ago or by an earlier run and again by this one.
        let own_path = path_text(std::slice::from_ref(&whole));
        let is_own =
            |folder: &ImportFolder| is_label(folder) && folder.path.as_ref() == Some(&own_path);
        if (self.folders.iter()).any(|own| is_own(own) && at_server(&own.state).is_none()) {
            return Ok(None);
        }
        let known = self.folders.iter().find_map(|folder| {
            let path = at_server(&folder.state)?.path?;
            (path.to_lowercase() == key).then_some(path)
        });
        if let Some(known) = known {
            return Ok(CategoryName::new(&known).filter(|name| name.as_str() == known));
        }
        let Some(name) = CategoryName::new(&whole).filter(|name| name.as_str() == whole) else {
            return Ok(None);
        };
        let labels = self.folders.iter().filter(|folder| is_label(folder));
        if labels.count() >= LABELS {
            return Ok(None);
        }
        let folder = ImportFolder {
            folder: 0,
            parent: None,
            name: FolderName::new(label),
            role: Some(LABEL.to_owned()),
            is_wanted: false,
            messages: 0,
            bytes: 0,
            path: Some(own_path),
            state: FolderState::Wanted,
        };
        let index = self.add_folder(folder).await?;
        self.make_folder(index, index.wrapping_add(1)).await?;
        let is_there = self
            .folders
            .get(index)
            .is_some_and(|folder| at_server(&folder.state).is_some());
        Ok(is_there.then_some(name))
    }

    // ----- Messages -----

    /// Sends everything that waits, and looks for what got no answer, until each has its outcome.
    async fn send_all(
        &mut self,
        facts: &PutFacts,
        source: Arc<tokio::sync::Mutex<F::Open>>,
    ) -> Result<(), Stop> {
        let senders = facts.senders.max(1);
        let mut flying: JoinSet<Sent> = JoinSet::new();
        let mut row = Row::default();
        let mut stop = None;
        let mut reader = Some(self.reader(facts, &source));
        // Something came of the last time all were read: it is worth another.
        let mut has_moved = false;
        let mut look_at = self.next_look().await?;
        loop {
            if stop.is_some() {
                reader = None;
                if flying.is_empty() {
                    break;
                }
            }
            let is_free = stop.is_none() && flying.len() < senders;
            let look_in = look_at
                .filter(|_| stop.is_none())
                .map(|at| self.job.clock.until(at));
            let event = tokio::select! {
                biased;
                () = left(&mut self.job.leave), if stop.is_none() => Event::Leave,
                Some(sent) = flying.join_next(), if !flying.is_empty() => Event::Sent(sent.ok()),
                () = self.job.clock.sleep(look_in.unwrap_or_default()), if look_in.is_some() => Event::Look,
                next = next_of(&mut reader), if is_free && reader.is_some() => Event::Read(next.map(Box::new)),
                () = std::future::ready(()), if is_free && reader.is_none() && flying.is_empty() && has_moved => Event::Anew,
                () = std::future::ready(()), if reader.is_none() && flying.is_empty() && look_in.is_none() => Event::Over,
            };
            let done = match event {
                Event::Leave => Err(Stop::Left),
                Event::Sent(Some(sent)) => {
                    has_moved = true;
                    self.sent(sent, &mut row).await
                }
                // It broke off in the middle. The message stays `asked`: the next run looks for it.
                Event::Sent(None) => Err(self.fault(ErrorKind::Cancelled.into())),
                Event::Look => {
                    has_moved = true;
                    self.look_for_some(Some(&mut row)).await
                }
                Event::Read(None) => {
                    reader = None;
                    Ok(())
                }
                Event::Read(Some(next)) => {
                    // With it goes what is ready by now: the disk is waited for once.
                    let mut all = vec![*next];
                    while flying.len() + all.len() < senders
                        && let Some(next) = reader.as_mut().and_then(Reader::ready)
                    {
                        all.push(next);
                    }
                    let sent = self.offer(all, facts, &mut flying).await;
                    sent.map(|has_outcome| has_moved |= has_outcome)
                }
                Event::Anew => {
                    has_moved = false;
                    let waiting = self.job.store.waiting_import_items(self.id, 0, 1).await?;
                    if !waiting.is_empty() {
                        reader = Some(self.reader(facts, &source));
                    }
                    Ok(())
                }
                Event::Over => break,
            };
            if let Err(error) = done {
                // The first one says why; those on their way may still end well.
                stop.get_or_insert(error);
            }
            look_at = self.next_look().await?;
            if stop.is_none() {
                self.look_back(&flying).await.unwrap_or_else(|error| {
                    stop = Some(error);
                });
            }
        }
        match stop {
            Some(stop) => Err(stop),
            // Whatever still waits now will never come in like this.
            None if self.is_over().await? => Ok(()),
            None => Err(Stop::Left),
        }
    }

    async fn is_over(&self) -> Result<bool, StoreError> {
        let waiting = self.job.store.waiting_import_items(self.id, 0, 1).await?;
        Ok(waiting.is_empty())
    }

    /// From time to time: the sync hears of what came in, and it is looked how that is at the server.
    async fn look_back(&mut self, flying: &JoinSet<Sent>) -> Result<(), Stop> {
        let is_time = self.mail_told_at.elapsed() >= self.job.pace.mail;
        if is_time {
            self.tell_mail();
        }
        if self.unseen >= SEEN_TOGETHER || is_time && self.unseen > 0 && flying.is_empty() {
            self.unseen = 0;
            if let Some(last) = self
                .look_at_some(self.seen_up_to, When::Sending)
                .await?
                .last
            {
                self.seen_up_to = last;
            }
        }
        Ok(())
    }

    fn reader(&self, facts: &PutFacts, source: &Arc<tokio::sync::Mutex<F::Open>>) -> Reader {
        Reader::start(Reading {
            store: self.job.store.clone(),
            import: self.id,
            source: Arc::clone(source),
            directory: prepare::directory(&self.job.store),
            free_space: self.job.free_space,
            largest: facts_of(facts).message,
            writes_dates: facts.date_from_header,
            // As many as are on their way, and as many that can follow at once.
            ahead: facts.senders.max(1) * 2,
        })
    }

    pub(super) async fn next_look(&self) -> Result<Option<Timestamp>, StoreError> {
        self.job.store.next_import_look(self.id).await
    }

    /// Sends messages, if they may go. Says whether one has its outcome already.
    async fn offer(
        &mut self,
        all: Vec<Read>,
        facts: &PutFacts,
        flying: &mut JoinSet<Sent>,
    ) -> Result<bool, Stop> {
        let mut hours = match facts.a_day {
            Some(_) => self.job.store.import_hours(self.job.account).await?,
            None => Vec::new(),
        };
        let (mut ready, mut has_outcome, mut stop) = (Vec::new(), false, None);
        for next in all {
            match self.make_ready(next, facts, &mut hours).await {
                Ok(Some(message)) => ready.push(message),
                Ok(None) => has_outcome = true,
                Err(error) => {
                    // Those before it go all the same.
                    stop = Some(error);
                    break;
                }
            }
        }
        let items = ready.iter_mut().map(|(message, _)| ImportToAsk {
            item: message.item.id,
            put: message.put.clone(),
            lost: std::mem::take(&mut message.lost),
            is_there: message.is_there,
        });
        let items: Vec<_> = items.collect();
        if !items.is_empty() {
            let now = self.now();
            let asked = self.job.store.ask_import_items(self.id, items, now).await?;
            for ((message, place), asked) in ready.into_iter().zip(asked) {
                match asked {
                    AskedImport::Go => {
                        flying.spawn(send(self.job.way.clone(), place, message));
                    }
                    AskedImport::Already => {
                        self.result.already += 1;
                        self.gone_on(message.item.place.size, false);
                        has_outcome = true;
                    }
                    // The one like it is not certain, and neither is this one then.
                    AskedImport::Unsure => {
                        self.result.unsure += 1;
                        self.gone_on(message.item.place.size, false);
                        has_outcome = true;
                    }
                    // It is read again when the other one has its outcome.
                    AskedImport::Later => {}
                    AskedImport::NotNow => {
                        stop.get_or_insert(Stop::Left);
                    }
                }
            }
        }
        stop.map_or(Ok(has_outcome), Err)
    }

    /// What is to be known of a message before the store is asked; `None` when it cannot be had, which is written down then. `hours` is
    /// what went in lately, with those that go now.
    async fn make_ready(
        &mut self,
        next: Read,
        facts: &PutFacts,
        hours: &mut Vec<(i64, u64)>,
    ) -> Result<Option<(Prepared, PutFolder)>, Stop> {
        let mut message = match next {
            Read::Ready(message) => *message,
            Read::Lost(item, problem) => {
                let failed = ImportOutcome::Failed(problem.code().to_owned());
                let store = &self.job.store;
                if store.settle_import_item(self.id, item.id, failed).await? {
                    self.result.failed += 1;
                    self.gone_on(item.place.size, false);
                }
                return Ok(None);
            }
            Read::Stuck(reason) => return Err(Stop::Hold(self.on_files(reason))),
            Read::Store(error) => return Err(error.into()),
        };
        if let Some(a_day) = facts.a_day {
            let now = self.now();
            if let Some(until) = wait_for_day(hours, a_day, message.put.size, now) {
                return Err(Stop::Hold(Hold {
                    reason: ImportReason::Daily,
                    until: Some(until),
                }));
            }
            hours.push((hour_of(now), message.put.size));
        }
        let Some(place) = self.place(message.item.place.folder) else {
            return Err(Stop::Left);
        };
        let (labels, is_lost) = self.labels_for(&message.also_in, facts).await?;
        message.put.labels = labels;
        if is_lost {
            message.lost.push(losses::of_message(
                message.item.id,
                message.item.place.folder,
                message.put.date,
                ImportLossKind::Labels,
                None,
            ));
        }
        message.is_there = self.is_in_by_another(&message, &place).await?;
        Ok(Some((message, place)))
    }

    /// Whether another import brought the same message into the same folder, and it is there still. The folder was looked through before
    /// anything came in; the other one can have run since, while this one waited.
    async fn is_in_by_another(
        &mut self,
        message: &Prepared,
        place: &PutFolder,
    ) -> Result<bool, Stop> {
        let (item, put) = (message.item.id, &message.put);
        let twins = self
            .job
            .store
            .import_twins(self.id, item, put.sha256)
            .await?;
        let labels = categories(&put.labels);
        let old = old_message(put, &labels);
        let twins = twins.iter().filter_map(|id| Some((id.parse().ok()?, old)));
        let twins: Vec<(ServerId, OldMessage<'_>)> = twins.collect();
        if twins.is_empty() {
            return Ok(false);
        }
        match self.job.way.look(place, &twins).await {
            Ok(looks) => Ok(looks.iter().any(|look| matches!(look, SeenAs::There(_)))),
            // Sending it says so too.
            Err(fault) if fault.kind == ErrorKind::NotFound => Ok(false),
            Err(fault) => Err(self.fault(fault)),
        }
    }

    /// Takes in what the server said to a message.
    async fn sent(&mut self, sent: Sent, row: &mut Row) -> Result<(), Stop> {
        let answer = match sent.answer {
            Ok(PutEnd::Put(id)) => Answer::There(id.map(|id| id.as_str().to_owned())),
            Ok(PutEnd::Refused(why, details)) => {
                tracing::debug!(?details, "a server refused a message");
                Answer::Refused {
                    too_large: why == PutRefusal::TooLarge,
                }
            }
            Err(Fault { kind, after }) => Answer::Error { kind, after },
        };
        let tried = Tried {
            sent: sent.tries + 1,
            looked: 0,
        };
        let now = self.now();
        let step = after_put(answer, tried, self.job.misses, now);
        let there = Settled {
            item: sent.item,
            folder: sent.folder,
            bytes: sent.bytes,
            is_answer: true,
            was_looked_for: false,
        };
        self.settle(there, step, Some(row)).await
    }

    /// Looks for the next messages whose answer never came.
    pub(super) async fn look_for_some(&mut self, mut row: Option<&mut Row>) -> Result<(), Stop> {
        let now = self.now();
        let store = &self.job.store;
        let items = store.import_items_to_look_for(self.id, now, LOOKS).await?;
        for item in items {
            if self.is_leaving() {
                return Err(Stop::Left);
            }
            self.look_for(item, row.as_deref_mut()).await?;
        }
        Ok(())
    }

    /// Looks for a message in its folder. What came in as another one, of this import or of another, is not it.
    pub(super) async fn find(
        &self,
        item: i64,
        place: &PutFolder,
        put: &ImportPut,
    ) -> Result<Result<Found, Fault>, StoreError> {
        let labels = categories(&put.labels);
        let message = old_message(put, &labels);
        let found = self.job.way.find(place, message, &[]).await;
        let store = &self.job.store;
        let known = match &found {
            Ok(Found::Unsure) => store.import_namesakes(self.id, item).await?,
            Ok(Found::There(ids)) => {
                let twins = store.import_twins(self.id, item, put.sha256).await?;
                let is_in_the_way = |twin: &String| ids.iter().any(|id| id.as_str() == twin);
                twins.into_iter().filter(is_in_the_way).collect()
            }
            _ => return Ok(found),
        };
        let known: Vec<ServerId> = known.iter().filter_map(|id| id.parse().ok()).collect();
        if known.is_empty() {
            return Ok(found);
        }
        Ok(self.job.way.find(place, message, &known).await)
    }

    async fn look_for(&mut self, own: ItemToLookFor, row: Option<&mut Row>) -> Result<(), Stop> {
        let folder = own.item.place.folder;
        let look = match self.place(folder) {
            None => Look::Error {
                kind: ErrorKind::NotFound,
                after: None,
            },
            Some(place) => match self.find(own.item.id, &place, &own.put).await? {
                Ok(Found::There(ids)) => {
                    // At the end it is looked for once more, and told when there are several.
                    Look::There(the_only(&ids))
                }
                Ok(Found::Nothing | Found::NotYet) => Look::NotSeen,
                Ok(Found::Unsure) => Look::Unsure,
                // It went with its folder. Nobody has to say where the rest goes when there is none.
                Err(fault)
                    if fault.kind == ErrorKind::NotFound
                        && self.job.import.state == ImportState::Stopping =>
                {
                    Look::Gone
                }
                Err(Fault { kind, after }) => Look::Error { kind, after },
            },
        };
        let tried = Tried {
            sent: own.item.tries,
            // Whoever stopped it does not wait for the longest pause.
            looked: match own.looks {
                1.. if self.job.import.state == ImportState::Stopping => u32::MAX,
                looks => looks,
            },
        };
        let was_looked_for = matches!(look, Look::NotSeen);
        let now = self.now();
        let step = after_look(look, tried, self.job.misses, now);
        let settled = Settled {
            item: own.item.id,
            folder,
            bytes: own.item.place.size,
            is_answer: false,
            was_looked_for,
        };
        self.settle(settled, step, row).await
    }

    /// Writes down what became of a message, and says whether the import goes on.
    /// A `row` is kept where more is sent.
    async fn settle(
        &mut self,
        own: Settled,
        step: Step,
        row: Option<&mut Row>,
    ) -> Result<(), Stop> {
        let refused = row.and_then(|row| row.add(own.item, &step.next));
        let outcome = match step.next {
            Next::There(id) if own.is_answer => ImportOutcome::There(id),
            Next::There(id) => ImportOutcome::Found(id),
            Next::Again => ImportOutcome::Again,
            Next::Held => ImportOutcome::Held,
            Next::LookAt(at) => ImportOutcome::LookAt {
                at,
                was_looked_for: own.was_looked_for,
            },
            Next::Failed(problem) => ImportOutcome::Failed(problem.code().to_owned()),
            Next::Unsure(problem) => ImportOutcome::Unsure(problem.code().to_owned()),
        };
        let store = &self.job.store;
        let is_new = store
            .settle_import_item(self.id, own.item, outcome.clone())
            .await?;
        let place = self.place(own.folder);
        if is_new {
            match outcome {
                ImportOutcome::There(_) | ImportOutcome::Found(_) => {
                    self.result.there += 1;
                    self.unseen += 1;
                    if let Some(place) = place.filter(|_| !self.job.way.has_own_ids()) {
                        self.filled.insert(place.server_id);
                    }
                    self.job.misses = 0;
                    self.gone_on(own.bytes, true);
                }
                ImportOutcome::Failed(_) => {
                    self.result.failed += 1;
                    self.gone_on(own.bytes, false);
                }
                ImportOutcome::Unsure(_) => {
                    self.result.unsure += 1;
                    self.gone_on(own.bytes, false);
                }
                ImportOutcome::Again | ImportOutcome::Held | ImportOutcome::LookAt { .. } => {}
            }
        }
        if let Some(refused) = refused {
            tracing::info!("a server refuses one message after the other; the import waits");
            self.result.failed = self.result.failed.saturating_sub(refused.len() as u64);
            self.job
                .store
                .give_back_import_items(self.id, refused)
                .await?;
            return Err(Stop::Hold(Hold {
                reason: ImportReason::Refusing,
                until: None,
            }));
        }
        if let Some(hold) = step.hold {
            self.job.misses = self.job.misses.saturating_add(1);
            return Err(Stop::Hold(hold));
        }
        Ok(())
    }

    // ----- Progress -----

    /// One message more has its outcome.
    fn gone_on(&mut self, bytes: u64, was_sent: bool) {
        self.left_bytes = self.left_bytes.saturating_sub(bytes);
        if was_sent {
            self.speed.add(self.now(), bytes);
        }
        let result = &self.result;
        let done = result.there + result.already + result.failed + result.unsure + self.things.0;
        let all = self.messages + self.things.1;
        if let Some(quarter) = quarter(done.saturating_sub(1), done, all) {
            self.quarter = Some(quarter);
        }
        let is_time = self
            .told_at
            .is_none_or(|at| at.elapsed() >= self.job.pace.tell);
        if is_time || self.quarter.is_some() {
            self.tell();
        }
    }

    pub(super) fn tell(&mut self) {
        self.told_at = Some(Instant::now());
        let progress = Progress {
            result: self.result,
            left: self.speed.left(self.now(), self.left_bytes, self.a_day),
            quarter: self.quarter.take(),
            has_new_things: std::mem::take(&mut self.has_new_things),
        };
        let _ = self.job.tell.send((self.id, Said::Goes(progress)));
    }

    /// Folders that hold something of the import, each once.
    pub(super) fn ours(&self) -> Vec<PutFolder> {
        let mut seen = HashSet::new();
        let mut ours: Vec<_> = self
            .folders
            .iter()
            .filter(|folder| matches!(folder.state, FolderState::There { is_ours: true, .. }))
            .filter_map(|folder| {
                let depth = names(folder).map_or(0, |names| names.len());
                Some((depth, at_server(&folder.state)?))
            })
            .filter(|(_, place)| seen.insert(place.server_id.clone()))
            .collect();
        // The innermost first: its path is longer than that of the one it is in.
        ours.sort_by_key(|(depth, place)| {
            let length = place.path.as_ref().map_or(0, String::len);
            Reverse((length, *depth))
        });
        ours.into_iter().map(|(_, place)| place).collect()
    }
}

/// The id a message was found under, if only one was. It says where one is, not whose it is.
fn the_only(ids: &[ServerId]) -> Option<String> {
    match ids {
        [id] => Some(id.as_str().to_owned()),
        _ => None,
    }
}

/// A message something is known of.
struct Settled {
    item: i64,
    folder: u32,
    bytes: u64,
    /// The server's own answer to it says so, not a look.
    is_answer: bool,
    was_looked_for: bool,
}

/// What can happen while messages are sent.
enum Event {
    Leave,
    Sent(Option<Sent>),
    Look,
    Read(Option<Box<Read>>),
    Anew,
    Over,
}

async fn next_of(reader: &mut Option<Reader>) -> Option<Read> {
    match reader {
        Some(reader) => reader.next().await,
        None => None,
    }
}

/// Ends when the run is to leave off.
async fn left(leave: &mut watch::Receiver<bool>) {
    // Without a hub nobody waits for the run any more.
    let _ = leave.wait_for(|leave| *leave).await;
}

async fn send<W: Way>(way: W, place: PutFolder, message: Prepared) -> Sent {
    let Prepared {
        item,
        put,
        file,
        path: _path,
        room: _room,
        ..
    } = message;
    let mut file = tokio::fs::File::from_std(file);
    let labels = categories(&put.labels);
    let old = old_message(&put, &labels);
    let answer = way.put(&place, old, &mut file).await;
    Sent {
        item: item.id,
        folder: item.place.folder,
        tries: item.tries,
        bytes: item.place.size,
        answer,
    }
}
