//! What an engine does next, and how the account's sync stands: every decision about order, time
//! and failures, without any I/O. The engine asks [`Agenda::next`] for a job, runs it, and
//! reports how it went with [`Agenda::finished`]. The time is always given, so the tests move it
//! as they like.
//!
//! **Order.** One job runs at a time. The cheap checks come first (the folder list; the open
//! folder and the Inbox once they are stored), then the first page of an Inbox never read, so the
//! newest mail is there at once, then what is left of the open folder, then what is left of the
//! Inbox, then the stored folders something happened in (mail was filed there), then the other
//! folders in the folder pane's order, those not yet stored before those only due for a check. What
//! the user changed goes out right after the cheap checks, a piece at a time, so a long queue does
//! not keep new mail away. A job reads one page, so a folder the user opens waits for one page at
//! most, however large the folder being read.
//!
//! **A mailbox with one cursor for all of it** ([`SyncScope::Mailbox`]) is one thing to read instead of
//! one for each folder. It has the Inbox and whatever is open, so it is as pressing as they are.
//!
//! **Failures.** What is wrong with one folder makes only that folder wait. What is wrong with
//! the account (offline, throttled, refused, no space) holds every job of this account, and only
//! of this one: every account has its own agenda.

use std::time::Duration;

use my_mail_model::{FolderId, FolderRole, ListScope, ServerId, SyncScope, Timestamp};
use tokio::time::Instant;

use crate::config::{SyncConfig, jitter};
use crate::status::{Activity, Connectivity, FirstLoad, ProblemKind, SyncStatus};

/// How many jobs in a row the server has to fail before the whole account waits.
const FAILING_JOBS: u32 = 3;
/// How many times in a row the server has to fail one job before it counts as a problem of that
/// folder and not as a passing one.
const FAILING_TRIES: u32 = 3;

/// The time, on both clocks: the monotonic one decides, the wall clock is what the user is told.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Now {
    pub(crate) at: Instant,
    pub(crate) wall: Timestamp,
}

impl Now {
    pub(crate) fn read() -> Self {
        Self {
            at: Instant::now(),
            wall: Timestamp::now(),
        }
    }

    pub(crate) fn after(self, wait: Duration) -> Self {
        let millis = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
        Self {
            at: self.at + wait,
            wall: Timestamp::from_unix_millis(self.wall.unix_millis().saturating_add(millis)),
        }
    }
}

/// One step of work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Job {
    /// The folder list's round.
    Folders,
    /// One page of a folder's messages.
    Messages { folder: FolderId, server: ServerId },
    /// One page of the messages of the whole mailbox.
    Mailbox,
    /// The account's own addresses.
    Addresses,
    /// The mailbox's list of categories.
    Categories,
    /// One piece of what the user changed.
    Changes,
}

impl Job {
    /// Its name, for logs.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Folders => "folders",
            Self::Messages { .. } => "messages",
            Self::Mailbox => "mailbox",
            Self::Addresses => "addresses",
            Self::Categories => "categories",
            Self::Changes => "changes",
        }
    }
}

/// What to do now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Turn {
    Do(Job),
    /// Nothing until then; `None` waits for the network, the user or a new sign-in.
    Wait(Option<Instant>),
}

/// How a job went.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The folder list is read to its end; these are the folders to keep in sync now.
    Folders(Vec<Listed>),
    /// A page is stored.
    Page {
        /// How many messages it added.
        added: usize,
        /// Whether the round goes on.
        more: bool,
    },
    /// The server asked to start over, and the store is ready to.
    Restarted,
    /// The addresses are stored, or cannot be read; either way they wait for their next turn.
    Addresses,
    /// As [`Outcome::Addresses`], for the categories.
    Categories,
    /// A piece of what the user changed was sent and reported on; there may be more.
    Sent {
        /// The folder list is wanted: a folder something was to be moved to is gone.
        folders: bool,
    },
    /// A piece of what is in doubt was asked about, which nobody waits for. There can be a whole mailbox of it.
    Checked,
    /// Nothing the user changed is to be sent before this (`None`: before they change something).
    NothingToSend(Option<Timestamp>),
    Failed(Fault),
}

/// Why a job failed, by what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The account has to sign in again.
    SignInAgain,
    /// Microsoft cannot be reached.
    Offline,
    /// The server's name leads into the network the computer is in. As [`Fault::Offline`], but the user is told so.
    PrivateServer { details: String },
    /// The server wants no requests from this account for a while: throttled, or it said when to
    /// come back.
    Busy { wait: Option<Duration> },
    /// The server failed for the moment and did not say when to come back. One folder can fail
    /// this way while the others work, so only the job waits, until several fail in a row.
    Failing { details: String },
    /// The account cannot be read. `retries` says whether trying again by itself makes sense.
    Account {
        kind: ProblemKind,
        details: String,
        retries: bool,
    },
    /// Only this job cannot be done.
    Job { kind: ProblemKind, details: String },
    /// The folder's round did not end, and starts over.
    Endless { details: String },
    /// The folder is gone on the server: the folder list will say so.
    FolderGone,
}

/// A folder as the folder list has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) id: FolderId,
    pub(crate) server: ServerId,
    pub(crate) role: FolderRole,
    pub(crate) unread: u32,
    pub(crate) total: u32,
    /// How much of it is stored; needed for a folder the agenda does not know yet.
    pub(crate) stored: Stored,
}

/// How much of a folder is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stored {
    /// All of it, as of some moment.
    pub(crate) whole: bool,
    /// At least a page of it.
    pub(crate) started: bool,
    /// How many of its messages.
    pub(crate) messages: u32,
}

/// When something is checked, and what is wrong with it.
#[derive(Debug, Clone, Default)]
struct Check {
    /// Wanted as soon as possible.
    asap: bool,
    /// When it was last done.
    done: Option<Instant>,
    failures: u32,
    /// Not before this, after a failure.
    retry: Option<Now>,
    problem: Option<(ProblemKind, String)>,
    /// When to look because of what was written there or what the server said, the first one first.
    looks: Vec<Instant>,
    /// When it was last looked at because of that.
    looked: Option<Instant>,
    /// How often a round was started over since the last whole one, because the server asked for it
    /// or because the round did not end. Good pages do not count against it.
    restarts: u32,
}

impl Check {
    /// When it is due; `None` is at once.
    fn due(&self, every: Duration) -> Option<Instant> {
        let regular = match self.done {
            Some(done) if !self.asap => {
                let regular = done + every;
                Some(
                    self.looks
                        .first()
                        .map_or(regular, |look| regular.min(*look)),
                )
            }
            _ => None,
        };
        regular.max(self.retry.map(|retry| retry.at))
    }

    fn is_due(&self, every: Duration, now: Instant) -> bool {
        self.due(every).is_none_or(|due| due <= now)
    }

    /// Something was written there. It is looked at now and twice later, counted from the last write; many
    /// writes make one look in `writes_every`.
    fn written(&mut self, config: &SyncConfig, now: Instant) {
        let rested = self.looked.map(|at| at + config.writes_every);
        let first = rested.map_or(now, |rested| rested.max(now));
        self.looks = vec![first];
        self.looks.extend(
            config
                .after_write
                .map(|wait| now + wait)
                .iter()
                .filter(|at| **at > first),
        );
    }

    /// It is looked at now, and once more when it is being looked at already.
    fn look_now(&mut self, now: Instant) {
        if self.looks.first().is_none_or(|at| *at > now) {
            self.looks.insert(0, now);
        }
    }

    /// It is being looked at. What is written from now on needs another look.
    fn looking(&mut self, now: Instant) {
        let before = self.looks.len();
        self.looks.retain(|at| *at > now);
        if self.looks.len() < before {
            self.looked = Some(now);
        }
    }

    fn succeeded(&mut self) {
        self.failures = 0;
        self.retry = None;
        self.problem = None;
    }

    fn finished(&mut self, now: Now) {
        self.succeeded();
        self.asap = false;
        self.done = Some(now.at);
        self.restarts = 0;
    }

    fn wait(&mut self, until: Now) {
        self.asap = true;
        self.retry = Some(until);
    }
}

/// A folder being kept in sync, or the mailbox with all of them.
#[derive(Debug, Clone)]
struct Item {
    /// What reads a page of it: [`Job::Messages`] or [`Job::Mailbox`].
    job: Job,
    /// The folders read with it, in the folder pane's order.
    holds: Vec<(FolderId, FolderRole)>,
    unread: u32,
    total: u32,
    stored: Stored,
    /// A round has been read in part.
    in_round: bool,
    /// The folder list says that something happened in it since it was read.
    moved: bool,
    check: Check,
}

impl Item {
    fn new(job: Job, folders: &[Listed]) -> Self {
        let stored = Stored {
            whole: !folders.is_empty() && folders.iter().all(|folder| folder.stored.whole),
            started: folders.iter().any(|folder| folder.stored.started),
            messages: sum(folders, |folder| folder.stored.messages),
        };
        let mut item = Self {
            job,
            holds: Vec::new(),
            unread: 0,
            total: 0,
            stored,
            in_round: false,
            moved: false,
            check: Check::default(),
        };
        item.take(folders);
        item
    }

    /// Takes what the folder list says; `true` when a count moved.
    fn take(&mut self, folders: &[Listed]) -> bool {
        let before = (self.unread, self.total);
        self.holds = folders
            .iter()
            .map(|folder| (folder.id, folder.role))
            .collect();
        self.unread = sum(folders, |folder| folder.unread);
        self.total = sum(folders, |folder| folder.total);
        before != (self.unread, self.total)
    }

    /// Whether `job` reads a page of it.
    fn is_read_by(&self, job: &Job) -> bool {
        match (&self.job, job) {
            (Job::Messages { folder, .. }, Job::Messages { folder: other, .. }) => folder == other,
            (own, job) => own == job,
        }
    }

    fn has_role(&self, role: FolderRole) -> bool {
        self.holds.iter().any(|(_, held)| *held == role)
    }

    /// New mail comes in here.
    fn has_the_inbox(&self) -> bool {
        self.job == Job::Mailbox || self.has_role(FolderRole::Inbox)
    }
}

fn sum(folders: &[Listed], count: impl Fn(&Listed) -> u32) -> u32 {
    folders.iter().map(count).fold(0, u32::saturating_add)
}

/// What holds the whole account back, besides the server's own pause.
#[derive(Debug, Clone)]
struct Hold {
    why: Why,
    /// `None` until something changes.
    until: Option<Now>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// Nothing but a new sign-in, and with it a new engine, ends this.
    SignIn,
    Offline,
    Problem(ProblemKind, String),
}

/// The pause between two pieces of what is only in doubt. At Gmail one is 400 of the 6,000 units a minute, so this takes less than half of them.
const CHECKS_EVERY: Duration = Duration::from_secs(10);

/// When what the user changed is looked at.
#[derive(Debug)]
struct Changes {
    /// Due when `asap` says so, or at `at`.
    check: Check,
    at: Option<Instant>,
    /// The user changed something while the queue was being looked at.
    meanwhile: bool,
}

/// The job being done.
#[derive(Debug)]
struct Running {
    job: Job,
    started: Instant,
    /// The network went away meanwhile, and is not known to be back: how the job goes says nothing
    /// about the connection there is now.
    overtaken: bool,
}

/// See the module's documentation.
#[derive(Debug)]
pub(crate) struct Agenda {
    config: SyncConfig,
    scope: SyncScope,
    /// In the folder pane's order.
    items: Vec<Item>,
    folders: Check,
    /// Whether the folder list is known, from the store or from the server.
    listed: bool,
    addresses: Check,
    categories: Check,
    changes: Changes,
    opened: Option<ListScope>,
    network: Connectivity,
    hold: Option<Hold>,
    /// How many times in a row the account as a whole failed (offline, busy, a problem).
    failures: u32,
    /// The server asked for no requests before this. Nothing shortens it.
    pause: Option<Now>,
    /// Since when the server has been slow.
    slow_since: Option<Instant>,
    running: Option<Running>,
    /// The first look since the start, since the network or the account came back, or since the
    /// user asked for one: what happened meanwhile is not known, so "up to date" is not said
    /// before it is over.
    catching_up: bool,
    first_load: bool,
    /// How many jobs were done since the account was last found up to date.
    done: u32,
    synced_at: Option<Timestamp>,
}

impl Agenda {
    /// An agenda with everything to be checked now. `synced_at` is when the account was last
    /// found up to date in an earlier run.
    pub(crate) fn new(config: SyncConfig, scope: SyncScope, synced_at: Option<Timestamp>) -> Self {
        Self {
            config,
            scope,
            items: Vec::new(),
            folders: Check::default(),
            listed: false,
            addresses: Check::default(),
            categories: Check::default(),
            // An earlier run may have left something.
            changes: Changes {
                check: Check {
                    asap: true,
                    ..Check::default()
                },
                at: None,
                meanwhile: false,
            },
            opened: None,
            network: Connectivity::Unknown,
            hold: None,
            failures: 0,
            pause: None,
            slow_since: None,
            running: None,
            catching_up: true,
            first_load: true,
            done: 0,
            synced_at,
        }
    }

    // ----- What it is told -----

    /// The folders stored by an earlier run: they can be read before the folder list is checked.
    pub(crate) fn restore(&mut self, folders: &[Listed]) {
        self.listed = true;
        self.first_load = folders.iter().any(|folder| !folder.stored.whole);
        self.list(folders);
    }

    /// How the account is read from now on. When that is another way, everything is looked at again, once the list of folders comes.
    pub(crate) fn read_by(&mut self, scope: SyncScope) {
        if self.scope != scope {
            self.scope = scope;
            self.items.clear();
            self.catching_up = true;
        }
    }

    /// Takes the folder list, in the folder pane's order. A folder whose counts moved is checked
    /// soon.
    fn list(&mut self, folders: &[Listed]) {
        let mut known = std::mem::take(&mut self.items);
        let mut item = |job: &Job, folders: &[Listed]| {
            let at = known.iter().position(|item| item.is_read_by(job));
            let Some(mut item) = at.map(|at| known.swap_remove(at)) else {
                return Item::new(job.clone(), folders);
            };
            if item.take(folders) {
                item.check.asap = true;
                item.moved = true;
            }
            item
        };
        self.items = match self.scope {
            SyncScope::Mailbox => vec![item(&Job::Mailbox, folders)],
            SyncScope::Folder => folders
                .iter()
                .map(|listed| {
                    let job = Job::Messages {
                        folder: listed.id,
                        server: listed.server.clone(),
                    };
                    item(&job, std::slice::from_ref(listed))
                })
                .collect(),
        };
    }

    /// The user opened a list (`None`: closed it). Its folders are checked at once, unless they
    /// just were.
    pub(crate) fn open(&mut self, scope: Option<ListScope>, now: Now) {
        self.opened = scope;
        let fresh_for = self.config.fresh_for;
        for index in 0..self.items.len() {
            let item = &mut self.items[index];
            let is_fresh = |done| done + fresh_for > now.at;
            if is_open(scope, item)
                && (!item.check.looks.is_empty() || !item.check.done.is_some_and(is_fresh))
            {
                item.check.asap = true;
            }
        }
    }

    /// The user asked for new mail now: everything is checked, and whatever was waiting to be
    /// tried again is tried now. Only a pause the server asked for still holds.
    pub(crate) fn refresh(&mut self) {
        if self.is_signed_out() {
            return;
        }
        self.catching_up = true;
        self.hold = None;
        self.failures = 0;
        self.folders.succeeded();
        self.folders.asap = true;
        self.categories.succeeded();
        self.categories.asap = true;
        self.changed();
        for item in &mut self.items {
            item.check.succeeded();
            item.check.asap = true;
        }
    }

    /// Something was written to the folders with these roles, past this engine: a draft was saved, a
    /// message sent. A wait after a failure still holds.
    pub(crate) fn wrote(&mut self, roles: &[FolderRole], now: Now) {
        for item in &mut self.items {
            if roles.iter().any(|role| item.has_role(*role)) {
                item.check.written(&self.config, now.at);
            }
        }
    }

    /// The server says that something changed: in these folders, and in the list of them. A wait after a failure still holds.
    pub(crate) fn heard(&mut self, folders: &[ServerId], list: bool, now: Now) {
        for item in &mut self.items {
            let is_meant = match &item.job {
                Job::Messages { server, .. } => folders.contains(server),
                _ => !folders.is_empty(),
            };
            if is_meant {
                item.check.look_now(now.at);
            }
        }
        if list {
            self.folders.look_now(now.at);
        }
    }

    /// The user changed something. What failed before is not waited for, as far as it is only the
    /// changes' own wait.
    pub(crate) fn changed(&mut self) {
        self.changes.check.succeeded();
        self.changes.check.asap = true;
        self.changes.meanwhile = true;
    }

    /// A page left messages the server has to be asked for. A wait after a failure still holds.
    pub(crate) fn asks(&mut self) {
        self.changes.check.asap = true;
        self.changes.meanwhile = true;
    }

    /// The desktop says whether the computer is online.
    pub(crate) fn network(&mut self, network: Connectivity, now: Now) {
        if self.network == network {
            return;
        }
        self.network = network;
        if let Some(running) = &mut self.running {
            match network {
                Connectivity::Offline => running.overtaken = true,
                Connectivity::Online => running.overtaken = false,
                // It may have been gone, and nobody says that it is back.
                Connectivity::Unknown => {}
            }
        }
        if self.is_signed_out() {
            return;
        }
        // Both end with another network.
        let offline = matches!(&self.hold, Some(hold) if matches!(
            hold.why,
            Why::Offline | Why::Problem(ProblemKind::PrivateServer, _)
        ));
        match network {
            // What waits for the user goes on waiting: trying it again when the network is back
            // would ask them once more (a locked keyring shows its prompt).
            Connectivity::Offline if self.waits_for_the_user() => self.catching_up = true,
            Connectivity::Offline => {
                self.hold = Some(Hold {
                    why: Why::Offline,
                    until: None,
                });
                self.catching_up = true;
            }
            Connectivity::Online => {
                if offline {
                    self.hold = None;
                    self.failures = 0;
                }
                // Whatever happened meanwhile is not known: look at what the user looks at.
                self.folders.asap = true;
                let opened = self.opened;
                for item in &mut self.items {
                    if is_watched(opened, item) {
                        item.check.asap = true;
                    }
                }
            }
            Connectivity::Unknown => {
                if offline && let Some(hold) = &mut self.hold {
                    hold.until = Some(now);
                    // Only trying tells now.
                    self.folders.asap = true;
                }
            }
        }
    }

    /// A problem that only the user can end, by asking for new mail.
    fn waits_for_the_user(&self) -> bool {
        matches!(
            &self.hold,
            Some(Hold {
                why: Why::Problem(..),
                until: None
            })
        )
    }

    fn is_signed_out(&self) -> bool {
        matches!(&self.hold, Some(hold) if hold.why == Why::SignIn)
    }

    // ----- What it decides -----

    /// The job to do now, or how long to wait.
    pub(crate) fn next(&mut self, now: Now) -> Turn {
        let paused = self.pause.filter(|pause| pause.at > now.at);
        if let Some(hold) = &self.hold {
            match hold.until {
                None => return Turn::Wait(None),
                Some(until) if until.at > now.at => {
                    let until = paused.map_or(until.at, |pause| pause.at.max(until.at));
                    return Turn::Wait(Some(until));
                }
                Some(_) => {}
            }
        }
        if let Some(pause) = paused {
            return Turn::Wait(Some(pause.at));
        }
        if let Some(job) = self.due(now.at) {
            return Turn::Do(job);
        }
        self.settled(now);
        Turn::Wait(self.next_due())
    }

    /// The most pressing job that is due.
    fn due(&self, now: Instant) -> Option<Job> {
        if self.folders.is_due(self.config.folders_every, now) {
            return Some(Job::Folders);
        }
        if !self.listed {
            return None;
        }
        let messages = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.check.is_due(self.every(item), now))
            .map(|(position, item)| {
                let rank = self.rank(item, now);
                ((rank, !is_open(self.opened, item), position), item)
            })
            .min_by_key(|(key, _)| *key);
        // What the user did goes before everything but a look at what they look at.
        if self.changes_are_due(now) && messages.is_none_or(|((rank, ..), _)| rank != Rank::Watched)
        {
            return Some(Job::Changes);
        }
        let addresses = self.addresses.is_due(self.config.addresses_every, now);
        let categories = self.categories.is_due(self.config.categories_every, now);
        match messages {
            Some(((rank, ..), item)) if !(addresses || categories) || rank < Rank::Addresses => {
                Some(item.job.clone())
            }
            _ if addresses => Some(Job::Addresses),
            _ => categories.then_some(Job::Categories),
        }
    }

    /// Whether a piece of what the user changed is to be sent now.
    fn changes_are_due(&self, now: Instant) -> bool {
        let ready = self.changes.check.retry.is_none_or(|retry| retry.at <= now);
        ready && (self.changes.check.asap || self.changes.at.is_some_and(|at| at <= now))
    }

    /// When the next piece is, when none is now.
    fn changes_due(&self) -> Option<Instant> {
        self.changes
            .check
            .retry
            .map(|retry| retry.at)
            .or(self.changes.at)
    }

    fn rank(&self, item: &Item, now: Instant) -> Rank {
        // The user expects to find there what they just wrote.
        let written = item.check.looks.first().is_some_and(|at| *at <= now);
        let open = written || is_open(self.opened, item);
        let inbox = item.has_the_inbox();
        match (item.stored.whole, open, inbox) {
            (true, true, _) | (true, _, true) => Rank::Watched,
            (false, _, true) if !item.stored.started => Rank::InboxStart,
            (false, true, _) => Rank::Opened,
            (false, _, true) => Rank::Inbox,
            (true, ..) if item.moved => Rank::Moved,
            (false, ..) => Rank::Rest,
            (true, ..) => Rank::Regular,
        }
    }

    fn every(&self, item: &Item) -> Duration {
        if is_watched(self.opened, item) {
            self.config.watched_every
        } else {
            self.config.others_every
        }
    }

    /// When the next job is due, when none is now.
    fn next_due(&self) -> Option<Instant> {
        let folders = self.folders.due(self.config.folders_every);
        if !self.listed {
            return folders;
        }
        self.items
            .iter()
            .map(|item| item.check.due(self.every(item)))
            .chain([
                folders,
                self.addresses.due(self.config.addresses_every),
                self.categories.due(self.config.categories_every),
                self.changes_due(),
            ])
            .flatten()
            .min()
    }

    /// Nothing is due: the account is up to date, unless something it watches could not be read.
    fn settled(&mut self, now: Now) {
        self.catching_up = false;
        if self.done == 0 {
            return;
        }
        self.done = 0;
        if self.problem().is_none() && !self.is_failing() {
            self.synced_at = Some(now.wall);
        }
    }

    // ----- How a job goes -----

    /// The job is being done.
    pub(crate) fn started(&mut self, job: Job, now: Now) {
        if job == Job::Changes {
            self.changes.meanwhile = false;
        }
        if let Some(check) = self.check(&job) {
            check.looking(now.at);
        }
        self.running = Some(Running {
            job,
            started: now.at,
            overtaken: false,
        });
    }

    /// The running job was given up without an answer: it stays due.
    pub(crate) fn abandoned(&mut self) {
        if let Some(Running { job, .. }) = self.running.take()
            && let Some(check) = self.check(&job)
        {
            check.asap = true;
        }
    }

    fn check(&mut self, job: &Job) -> Option<&mut Check> {
        match job {
            Job::Folders => Some(&mut self.folders),
            Job::Addresses => Some(&mut self.addresses),
            Job::Categories => Some(&mut self.categories),
            Job::Changes => Some(&mut self.changes.check),
            Job::Messages { .. } | Job::Mailbox => self.item(job).map(|item| &mut item.check),
        }
    }

    fn item(&mut self, job: &Job) -> Option<&mut Item> {
        self.items.iter_mut().find(|item| item.is_read_by(job))
    }

    /// How the running job went.
    pub(crate) fn finished(&mut self, job: &Job, outcome: Outcome, now: Now) {
        let running = self.running.take();
        let started = running.as_ref().map_or(now.at, |running| running.started);
        let still_offline = running
            .filter(|running| running.overtaken)
            .and_then(|_| self.hold.clone())
            .filter(|hold| hold.why == Why::Offline);
        if !matches!(outcome, Outcome::Failed(_)) {
            // The server answered: nothing holds the account any more.
            self.hold = None;
            self.failures = 0;
            self.slow_since = None;
            // Sending says nothing about whether the mail here is current.
            if *job != Job::Changes {
                self.done = self.done.saturating_add(1);
            }
        }
        match outcome {
            Outcome::Folders(folders) => {
                self.listed = true;
                self.folders.finished(now);
                self.list(&folders);
            }
            Outcome::Addresses => self.addresses.finished(now),
            Outcome::Categories => self.categories.finished(now),
            Outcome::Sent { folders } => {
                self.changes.check.succeeded();
                self.changes.check.asap = true;
                self.folders.asap |= folders;
            }
            // Everything else goes before the next piece, and what the user does at once.
            Outcome::Checked => {
                self.changes.check.succeeded();
                self.changes.check.asap = self.changes.meanwhile;
                self.changes.at = Some(now.at + CHECKS_EVERY);
            }
            Outcome::NothingToSend(next) => {
                self.changes.check.finished(now);
                self.changes.check.asap = self.changes.meanwhile;
                self.changes.at = next.map(|next| {
                    let wait = next.unix_millis().saturating_sub(now.wall.unix_millis());
                    now.at + Duration::from_millis(u64::try_from(wait).unwrap_or(0))
                });
            }
            Outcome::Restarted => self.restarted(job, now),
            Outcome::Page { added, more } => self.page(job, added, more, now),
            Outcome::Failed(fault) => self.failed(job, fault, started, now),
        }
        // A refused sign-in and what waits for the user are true with and without a connection.
        if still_offline.is_some() && !self.is_signed_out() && !self.waits_for_the_user() {
            self.hold = still_offline;
        }
        // A folder that cannot be read does not keep the rest from being "loaded".
        let loaded = |item: &Item| item.stored.whole || item.check.problem.is_some();
        if self.first_load && self.listed && self.items.iter().all(loaded) {
            self.first_load = false;
        }
    }

    fn page(&mut self, job: &Job, added: usize, more: bool, now: Now) {
        let Some(item) = self.item(job) else {
            return;
        };
        item.stored.started = true;
        item.stored.messages = item
            .stored
            .messages
            .saturating_add(u32::try_from(added).unwrap_or(u32::MAX));
        item.in_round = more;
        if more {
            item.check.succeeded();
            item.check.asap = true;
        } else {
            item.stored.whole = true;
            item.moved = false;
            item.check.finished(now);
        }
    }

    /// Starting over once is normal and happens at once; a server that keeps asking for it is
    /// asked less and less often.
    fn restarted(&mut self, job: &Job, now: Now) {
        let backoff = self.config.backoff;
        if let Some(item) = self.item(job) {
            item.stored.whole = false;
            item.in_round = false;
        }
        if let Some(check) = self.check(job) {
            check.asap = true;
            if check.restarts > 0 {
                check.wait(now.after(backoff.wait(check.restarts, jitter())));
            }
            check.restarts += 1;
        }
    }

    fn failed(&mut self, job: &Job, fault: Fault, started: Instant, now: Now) {
        let config = self.config;
        if let Some(check) = self.check(job) {
            check.asap = true;
        }
        match fault {
            Fault::SignInAgain => {
                self.hold = Some(Hold {
                    why: Why::SignIn,
                    until: None,
                });
            }
            Fault::Offline => {
                self.failures = self.failures.saturating_add(1);
                self.catching_up = true;
                let wait = config.offline_backoff.wait(self.failures, jitter());
                self.hold = Some(Hold {
                    why: Why::Offline,
                    // The portal will say when the network is back, if it said that it is gone.
                    until: (self.network != Connectivity::Offline).then(|| now.after(wait)),
                });
            }
            Fault::PrivateServer { details } => {
                self.failures = self.failures.saturating_add(1);
                self.catching_up = true;
                let wait = config.offline_backoff.wait(self.failures, jitter());
                self.hold = Some(Hold {
                    why: Why::Problem(ProblemKind::PrivateServer, details),
                    until: Some(now.after(wait)),
                });
            }
            Fault::Busy { wait } => {
                self.failures = self.failures.saturating_add(1);
                let backoff = config.backoff.wait(self.failures, jitter());
                self.hold = None;
                self.slow_since.get_or_insert(started);
                // The longer of the two: a server that says "0 seconds" is not asked in a loop.
                self.pause_until(now.after(wait.map_or(backoff, |wait| wait.max(backoff))));
            }
            Fault::Failing { details } => {
                self.failures = self.failures.saturating_add(1);
                self.hold = None;
                self.slow_since.get_or_insert(started);
                if self.failures >= FAILING_JOBS {
                    let failures = self.failures - FAILING_JOBS + 1;
                    self.pause_until(now.after(config.backoff.wait(failures, jitter())));
                }
                if let Some(check) = self.check(job) {
                    check.failures = check.failures.saturating_add(1);
                    if check.failures >= FAILING_TRIES {
                        check.problem = Some((ProblemKind::Unexpected, details));
                    }
                    let wait = config.backoff.wait(check.failures, jitter());
                    check.wait(now.after(wait));
                }
            }
            Fault::Account {
                kind,
                details,
                retries,
            } => {
                self.failures = self.failures.saturating_add(1);
                self.catching_up = true;
                let wait = config.backoff.wait(self.failures, jitter());
                self.hold = Some(Hold {
                    why: Why::Problem(kind, details),
                    until: retries.then(|| now.after(wait)),
                });
            }
            Fault::Job { kind, details } => {
                if let Some(check) = self.check(job) {
                    check.failures = check.failures.saturating_add(1);
                    check.problem = Some((kind, details));
                    let wait = config.backoff.wait(check.failures, jitter());
                    check.wait(now.after(wait));
                }
            }
            Fault::Endless { details } => {
                self.restarted(job, now);
                if let Some(check) = self.check(job) {
                    check.failures = check.failures.saturating_add(1);
                    check.problem = Some((ProblemKind::Unexpected, details));
                    // Not even once at once: the pages of the round were read for nothing.
                    let wait = config.backoff.wait(check.restarts, jitter());
                    check.wait(now.after(wait));
                }
            }
            Fault::FolderGone => {
                self.folders.asap = true;
                if let Some(check) = self.check(job) {
                    check.failures = check.failures.saturating_add(1);
                    let wait = config.backoff.wait(check.failures, jitter());
                    check.wait(now.after(wait));
                }
            }
        }
    }

    fn pause_until(&mut self, until: Now) {
        if self.pause.is_none_or(|pause| pause.at < until.at) {
            self.pause = Some(until);
        }
    }

    // ----- What it tells -----

    /// The next moment the status changes by itself: when a slow server has been slow for long
    /// enough to say so.
    pub(crate) fn slow_at(&self, now: Instant) -> Option<Instant> {
        self.slow_from().filter(|at| *at > now)
    }

    fn slow_from(&self) -> Option<Instant> {
        self.slow_since
            .or(self.running.as_ref().map(|running| running.started))
            .map(|since| since + self.config.slow_after)
    }

    /// Whether the last try to read the folder list or a folder the user watches failed. It may be passing, and is no problem yet; but
    /// nobody knows what is new there.
    fn is_failing(&self) -> bool {
        self.watched().any(|check| check.failures > 0)
    }

    /// The folder list and the folders the user watches.
    fn watched(&self) -> impl Iterator<Item = &Check> {
        let items = self.items.iter();
        items
            .filter(|item| is_watched(self.opened, item))
            .map(|item| &item.check)
            .chain([&self.folders])
    }

    /// What is wrong with the folder list or a folder the user watches.
    fn problem(&self) -> Option<(&ProblemKind, &String, Option<Now>)> {
        self.watched().find_map(|check| {
            let (kind, details) = check.problem.as_ref()?;
            Some((kind, details, check.retry))
        })
    }

    /// How the account's sync stands.
    pub(crate) fn status(&self, now: Now) -> SyncStatus {
        SyncStatus {
            activity: self.activity(now),
            synced_at: self.synced_at,
            first_load: self.first_load.then(|| self.progress()),
        }
    }

    fn activity(&self, now: Now) -> Activity {
        let ahead = |moment: Option<Now>| {
            moment
                .filter(|moment| moment.at > now.at)
                .map(|moment| moment.wall)
        };
        match &self.hold {
            Some(Hold {
                why: Why::SignIn, ..
            }) => return Activity::NeedsSignIn,
            Some(Hold {
                why: Why::Problem(kind, details),
                until,
            }) => {
                return Activity::Problem {
                    kind: *kind,
                    details: details.clone(),
                    retry_at: ahead(*until),
                };
            }
            Some(Hold {
                why: Why::Offline,
                until,
            }) => {
                return Activity::Offline {
                    retry_at: ahead(*until),
                };
            }
            None => {}
        }
        if self.slow_from().is_some_and(|at| at <= now.at) {
            return Activity::Slow {
                retry_at: ahead(self.pause),
            };
        }
        if let Some((kind, details, retry)) = self.problem() {
            return Activity::Problem {
                kind: *kind,
                details: details.clone(),
                retry_at: ahead(retry),
            };
        }
        let reading = |item: &Item| item.in_round && item.check.failures == 0;
        if self.first_load || self.catching_up || self.items.iter().any(reading) {
            return Activity::Syncing;
        }
        Activity::UpToDate
    }

    fn progress(&self) -> FirstLoad {
        let mut load = FirstLoad::default();
        for item in &self.items {
            let there = item.total.max(item.stored.messages);
            let stored = if item.stored.whole {
                there
            } else {
                item.stored.messages
            };
            let folders = u32::try_from(item.holds.len()).unwrap_or(u32::MAX);
            load.folders = load.folders.saturating_add(folders);
            if item.stored.whole {
                load.folders_done = load.folders_done.saturating_add(folders);
            }
            load.messages = load.messages.saturating_add(there);
            load.messages_done = load.messages_done.saturating_add(stored);
        }
        load
    }
}

/// How pressing a folder is (the module's documentation has the order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Watched,
    InboxStart,
    Opened,
    Inbox,
    Addresses,
    Moved,
    Rest,
    Regular,
}

fn is_open(opened: Option<ListScope>, item: &Item) -> bool {
    match opened {
        Some(ListScope::Folder(id)) => item.holds.iter().any(|(held, _)| *held == id),
        Some(ListScope::AllInboxes) => item.has_role(FolderRole::Inbox),
        Some(ListScope::Drafts) => item.has_role(FolderRole::Drafts),
        // Flagged messages, and those with a label, are in any folder; none of them is more pressing for it.
        Some(ListScope::Flagged | ListScope::Label(_)) | None => false,
    }
}

fn is_watched(opened: Option<ListScope>, item: &Item) -> bool {
    item.has_the_inbox() || is_open(opened, item)
}

#[cfg(test)]
#[path = "agenda_tests.rs"]
mod tests;
