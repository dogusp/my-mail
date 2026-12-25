//! What the calendars' engine does next, and how things stand: every decision about order, time and failures, without any I/O.
//! The time is always given, so the tests move it as they like.
//!
//! **Order.** One job at a time. First the calendars as they are stored, so that an earlier run goes on at once; then what the user
//! changed; what they look at; the main windows of the calendars that are shown, then of hidden ones; the list of calendars; at
//! last single events that are to be read whole. Without any calendar the list comes first. A job reads one page, so nobody
//! waits longer than for one.
//!
//! **Failures.** What is wrong with one calendar makes only that one wait. What is wrong with the account, or on the way to its
//! server, holds every job of the account and of no other.
//!
//! It knows windows and calendars only by their numbers, so the contacts' engine has the same plan ([`crate::contacts`]): an address book is a
//! calendar with one window there, and a contact that is to be read whole an event.

use std::time::Duration;

use my_mail_model::{CalendarId, Timestamp};
use my_mail_store::WindowId;
use tokio::time::Instant;

use super::CalendarConfig;
use super::ending::Fault;
use crate::agenda::Now;
use crate::config::jitter;
use crate::status::{Activity, Connectivity, ProblemKind};

/// How many jobs in a row the server has to fail before the whole account waits, and how many times one job before it counts as a
/// problem and not as a passing one.
const FAILING: u32 = 3;

/// How the calendars of an account stand.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarStatus {
    /// What is going on.
    pub activity: Activity,
    /// When everything that is shown was last found up to date ("As of").
    pub synced_at: Option<Timestamp>,
    /// Before that was ever so: since when the oldest of what was read so far is known.
    pub read_at: Option<Timestamp>,
    /// So many changes of the user's have not reached the server and will be tried. It is never [`Activity::UpToDate`] then.
    pub waiting: usize,
    /// The first reading is not finished.
    pub is_first_load: bool,
}

/// One step of work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Job<W = WindowId> {
    /// Which part of each calendar is wanted, and which are to be read. Asks nobody.
    Windows,
    /// One thing the user changed.
    Changes,
    /// A page of a window.
    Page(W),
    /// The list of calendars.
    List,
    /// One event, whole.
    Event,
}

/// A window as it is stored.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Listed<W = WindowId, C = CalendarId> {
    pub(crate) window: W,
    pub(crate) calendar: C,
    /// The one that is always kept up to date.
    pub(crate) is_main: bool,
    pub(crate) is_hidden: bool,
    /// The user looks at a part of it.
    pub(crate) is_seen: bool,
    /// It is a colleague's: what is wrong with it is told of it alone, and what was read of it says nothing of the rest.
    pub(crate) is_apart: bool,
    /// It is to be read from the start, or is being read so.
    pub(crate) is_whole: bool,
    pub(crate) synced_at: Option<Timestamp>,
}

/// How a job went.
#[derive(Debug)]
pub(crate) enum Done<W = WindowId, C = CalendarId> {
    /// These are the windows now.
    Windows(Vec<Listed<W, C>>),
    /// The list is stored; so are these windows.
    List(Vec<Listed<W, C>>),
    /// A page is stored.
    Page {
        has_more: bool,
    },
    /// The window is not there any more.
    NoWindow,
    /// Something the user changed was asked for, or could not be.
    Changed(Changed<C>),
    /// Nothing is to be asked for before this, though so many wait; `None` when nobody knows until when.
    NothingToAsk(Option<Timestamp>, usize),
    /// An event was read, or could not be.
    Event,
    /// None is to be read before this.
    NothingToRead(Option<Instant>),
    Failed(Fault),
}

/// What follows from asking for one change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Changed<C = CalendarId> {
    /// It is in this calendar, which is looked at shortly after.
    pub(crate) calendar: Option<C>,
    /// The calendars themselves may be others.
    pub(crate) list: bool,
    /// What kept the server from it.
    pub(crate) fault: Option<Fault>,
}

impl<C> Default for Changed<C> {
    fn default() -> Self {
        Self {
            calendar: None,
            list: false,
            fault: None,
        }
    }
}

/// What to do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn<W = WindowId> {
    Do(Job<W>),
    /// Nothing until then; `None` waits for somebody to say something.
    Wait(Option<Instant>),
}

/// When something is done, and what is wrong with it.
#[derive(Debug, Clone, Default)]
struct Check {
    asap: bool,
    done: Option<Instant>,
    /// It is looked at then as well.
    look: Option<Instant>,
    failures: u32,
    /// Not before this, after a failure.
    retry: Option<Now>,
    /// The organisation does not allow it. Trying again by itself changes nothing: the user has to ask for it, or to sign in again.
    is_blocked: bool,
    problem: Option<(ProblemKind, String)>,
}

impl Check {
    fn now() -> Self {
        Self {
            asap: true,
            ..Self::default()
        }
    }

    /// When it is due; `None` is at once. `every`: without it only when somebody asks for it.
    fn due(&self, every: Option<Duration>, never: Instant) -> Option<Instant> {
        if self.is_blocked {
            return Some(never);
        }
        let regular = if self.asap {
            None
        } else {
            let regular = match (self.done, every) {
                (Some(done), Some(every)) => Some(done + every),
                (None, Some(_)) => None,
                (_, None) => Some(never),
            };
            match (regular, self.look) {
                (Some(regular), Some(look)) => Some(regular.min(look)),
                (regular, _) => regular,
            }
        };
        regular.max(self.retry.map(|retry| retry.at))
    }

    fn succeeded(&mut self) {
        self.failures = 0;
        self.retry = None;
        self.is_blocked = false;
        self.problem = None;
    }

    fn finished(&mut self, now: Now) {
        self.succeeded();
        self.asap = false;
        self.done = Some(now.at);
    }

    fn look(&mut self, at: Instant) {
        self.look = Some(self.look.map_or(at, |look| look.min(at)));
    }

    /// It is being done: what is wanted from now on is another time.
    fn started(&mut self, now: Now) {
        self.asap = false;
        self.look = self.look.filter(|look| *look > now.at);
    }
}

#[derive(Debug, Clone)]
struct Window<W, C> {
    listed: Listed<W, C>,
    check: Check,
    /// A round was read in part.
    is_in_round: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Why {
    /// Only a new sign-in ends this, and with it a new engine.
    SignIn,
    Offline,
    Problem(ProblemKind, String),
}

/// What holds the whole account back, besides the pause its server asked for.
#[derive(Debug, Clone)]
struct Hold {
    why: Why,
    /// `None`: until something changes.
    until: Option<Now>,
}

#[derive(Debug, Clone, Copy)]
struct Running {
    since: Instant,
    /// The network went away meanwhile, and is not known to be back.
    is_overtaken: bool,
}

/// See the module's documentation.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Debug)]
pub(crate) struct Plan<W = WindowId, C = CalendarId> {
    config: CalendarConfig,
    stored: Check,
    changes: Check,
    changes_at: Option<Instant>,
    waiting: usize,
    list: Check,
    events: Check,
    events_at: Option<Instant>,
    windows: Vec<Window<W, C>>,
    /// Whether the windows of an earlier run are known.
    is_restored: bool,
    /// Whether the calendars are known, from the store or from the server.
    is_listed: bool,
    network: Connectivity,
    hold: Option<Hold>,
    failures: u32,
    pause: Option<Now>,
    slow_since: Option<Instant>,
    running: Option<Running>,
    /// What happened since the start, or while there was no network, is not known yet.
    is_catching_up: bool,
    is_first_load: bool,
    /// How much was read since the account was last found up to date.
    read: u32,
    synced_at: Option<Timestamp>,
}

impl<W: Copy + Eq, C: Copy + Eq> Plan<W, C> {
    /// Everything is to be done now.
    pub(crate) fn new(config: CalendarConfig) -> Self {
        Self {
            config,
            stored: Check::now(),
            changes: Check::now(),
            changes_at: None,
            waiting: 0,
            list: Check::now(),
            events: Check::now(),
            events_at: None,
            windows: Vec::new(),
            is_restored: false,
            is_listed: false,
            network: Connectivity::Unknown,
            hold: None,
            failures: 0,
            pause: None,
            slow_since: None,
            running: None,
            is_catching_up: true,
            is_first_load: true,
            read: 0,
            synced_at: None,
        }
    }

    // ----- What it is told -----

    /// The user looks at another part of the calendar, or opened it.
    pub(crate) fn looks(&mut self) {
        self.stored.asap = true;
    }

    /// The user asks for everything now. What waited after a failure is tried; only a pause the server asked for holds.
    pub(crate) fn refresh(&mut self) {
        if self.is_signed_out() {
            return;
        }
        self.is_catching_up = true;
        self.hold = None;
        self.failures = 0;
        for check in [&mut self.stored, &mut self.list, &mut self.events] {
            check.succeeded();
            check.asap = true;
        }
        self.changed();
        for window in &mut self.windows {
            // What nobody looks at any more is read when somebody does.
            if window.listed.is_main || window.listed.is_seen {
                window.check.succeeded();
                window.check.asap = true;
            }
        }
    }

    /// The computer woke up, or its clock or zone is another one: what is wanted is worked out again, and whatever happened
    /// meanwhile is looked at. Waits after failures hold.
    pub(crate) fn woke(&mut self) {
        self.is_catching_up |= !self.is_signed_out();
        self.stored.asap = true;
        self.changes.asap = true;
        for window in self.shown() {
            window.check.asap = true;
        }
    }

    /// The user changed something, or something one of their changes waited for is there.
    pub(crate) fn changed(&mut self) {
        self.changes.succeeded();
        self.changes.asap = true;
        // Until it is known how many there are.
        self.waiting = self.waiting.max(1);
        // One can wait for an event that has to be read first.
        self.events.asap = true;
    }

    /// A mail about a meeting came in: the calendar has it in a moment.
    pub(crate) fn meeting_mail(&mut self, now: Now) {
        let at = now.at + self.config.soon;
        for window in self.shown() {
            window.check.look(at);
        }
    }

    fn shown(&mut self) -> impl Iterator<Item = &mut Window<W, C>> {
        let windows = self.windows.iter_mut();
        windows.filter(|window| window.listed.is_main && !window.listed.is_hidden)
    }

    /// Whether the computer is online, as far as the system says.
    pub(crate) fn network(&mut self, network: Connectivity, now: Now) {
        if self.network == network {
            return;
        }
        self.network = network;
        if let Some(running) = &mut self.running {
            match network {
                Connectivity::Offline => running.is_overtaken = true,
                Connectivity::Online => running.is_overtaken = false,
                Connectivity::Unknown => {}
            }
        }
        if self.is_signed_out() {
            return;
        }
        // Another network ends both.
        let is_offline = matches!(&self.hold, Some(hold) if matches!(
            hold.why,
            Why::Offline | Why::Problem(ProblemKind::PrivateServer, _)
        ));
        match network {
            // What waits for the user goes on waiting: coming back would ask them once more.
            Connectivity::Offline if self.waits_for_the_user() => self.is_catching_up = true,
            Connectivity::Offline => {
                self.hold = Some(Hold {
                    why: Why::Offline,
                    until: None,
                });
                self.is_catching_up = true;
            }
            Connectivity::Online => {
                if is_offline {
                    self.hold = None;
                    self.failures = 0;
                }
                for window in self.shown() {
                    window.check.asap = true;
                }
            }
            Connectivity::Unknown => {
                if is_offline && let Some(hold) = &mut self.hold {
                    // Only trying tells now.
                    hold.until = Some(now);
                }
            }
        }
    }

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
    pub(crate) fn next(&mut self, now: Now) -> Turn<W> {
        // Further away than anything.
        let never = now.at + Duration::from_hours(24 * 365);
        // This asks nobody, so nothing holds it but its own failure.
        let stored = self.stored.due(Some(self.config.others_every), never);
        if stored.is_none_or(|at| at <= now.at) {
            return Turn::Do(Job::Windows);
        }
        let paused = self.pause.filter(|pause| pause.at > now.at);
        let held = match &self.hold {
            Some(Hold { until: None, .. }) => return Turn::Wait(stored),
            Some(Hold { until, .. }) => until.filter(|until| until.at > now.at),
            None => None,
        };
        if let Some(until) = paused.map(|pause| pause.at).max(held.map(|held| held.at)) {
            return Turn::Wait(Some(stored.map_or(until, |stored| stored.min(until))));
        }
        let all = self.dues(never);
        let due = all.iter().find(|(_, at)| at.is_none_or(|at| at <= now.at));
        if let Some((job, _)) = due {
            return Turn::Do(*job);
        }
        let first = all.iter().filter_map(|(_, at)| *at).chain(stored).min();
        self.settled(now);
        Turn::Wait(first)
    }

    /// Every job with when it is due, the most pressing first.
    fn dues(&self, never: Instant) -> Vec<(Job<W>, Option<Instant>)> {
        let every = |window: &Window<W, C>| match window.listed {
            Listed {
                is_main: true,
                is_hidden: true,
                ..
            } => Some(self.config.others_every),
            Listed { is_seen: true, .. } => Some(self.config.seen_every),
            Listed { is_main: true, .. } => Some(self.config.shown_every),
            _ => None,
        };
        let list = (
            Job::List,
            self.list.due(Some(self.config.others_every), never),
        );
        let mut all = Vec::with_capacity(self.windows.len() + 3);
        if !self.is_listed {
            // There is nothing else to go by.
            return vec![list];
        }
        let changes = Check {
            look: self.changes_at,
            ..self.changes.clone()
        };
        all.push((
            Job::Changes,
            changes.due(Some(self.config.changes_every), never),
        ));
        let mut windows: Vec<&Window<W, C>> = self.windows.iter().collect();
        windows.sort_by_key(|window| {
            let listed = window.listed;
            (!listed.is_seen, !listed.is_main, listed.is_hidden)
        });
        all.extend(windows.into_iter().map(|window| {
            let due = window.check.due(every(window), never);
            (Job::Page(window.listed.window), due)
        }));
        all.push(list);
        let events = Check {
            look: self.events_at,
            ..self.events.clone()
        };
        all.push((
            Job::Event,
            events.due(Some(self.config.others_every), never),
        ));
        all
    }

    /// Nothing is due: everything is up to date, unless something that is shown could not be read.
    fn settled(&mut self, now: Now) {
        self.is_catching_up = false;
        if self.read == 0 {
            return;
        }
        self.read = 0;
        let is_well = self.watched().all(|check| check.failures == 0);
        if is_well {
            self.synced_at = Some(now.wall);
        }
    }

    // ----- How a job goes -----

    fn check(&mut self, job: Job<W>) -> Option<&mut Check> {
        match job {
            Job::Windows => Some(&mut self.stored),
            Job::Changes => Some(&mut self.changes),
            Job::List => Some(&mut self.list),
            Job::Event => Some(&mut self.events),
            Job::Page(id) => self.window(id).map(|window| &mut window.check),
        }
    }

    fn window(&mut self, id: W) -> Option<&mut Window<W, C>> {
        self.windows
            .iter_mut()
            .find(|window| window.listed.window == id)
    }

    /// The job is being done.
    pub(crate) fn started(&mut self, job: Job<W>, now: Now) {
        if let Some(check) = self.check(job) {
            check.started(now);
        }
        self.running = Some(Running {
            since: now.at,
            is_overtaken: false,
        });
    }

    /// The job was given up without an answer: it stays due.
    pub(crate) fn abandoned(&mut self, job: Job<W>) {
        self.running = None;
        if let Some(check) = self.check(job) {
            check.asap = true;
        }
    }

    /// How the job went.
    pub(crate) fn finished(&mut self, job: Job<W>, done: Done<W, C>, now: Now) {
        let running = self.running.take();
        let started = running.map_or(now.at, |running| running.since);
        let still_offline = running
            .filter(|running| running.is_overtaken)
            .and_then(|_| self.hold.clone())
            .filter(|hold| hold.why == Why::Offline);
        match done {
            Done::Windows(windows) => {
                self.stored.done = Some(now.at);
                self.stored.succeeded();
                self.is_listed |= !windows.is_empty();
                self.put(windows, now);
            }
            Done::List(windows) => {
                self.answered();
                self.is_listed = true;
                self.list.finished_but_wanted(now);
                self.put(windows, now);
            }
            Done::Page { has_more } => {
                self.answered();
                // Something in it may not have been said whole.
                self.events.asap |= !has_more;
                if let Some(window) = self.window_of(job) {
                    window.is_in_round = has_more;
                    window.check.finished_but_wanted(now);
                    window.check.asap |= has_more;
                    if !has_more {
                        window.listed.is_whole = false;
                        window.listed.synced_at = Some(now.wall);
                    }
                }
            }
            Done::NoWindow => {
                if let Job::Page(id) = job {
                    self.windows.retain(|window| window.listed.window != id);
                }
                self.stored.asap = true;
            }
            Done::Changed(changed) => self.asked(changed, started, now),
            Done::NothingToAsk(next, waiting) => {
                self.waiting = waiting;
                self.changes.finished_but_wanted(now);
                self.changes_at = next.map(|next| {
                    let wait = next.unix_millis().saturating_sub(now.wall.unix_millis());
                    now.at + Duration::from_millis(u64::try_from(wait).unwrap_or(0))
                });
            }
            Done::Event => {
                self.answered();
                self.events.succeeded();
                self.events.asap = true;
                // A change may have waited for it.
                self.changes.asap = true;
            }
            Done::NothingToRead(next) => {
                self.events.finished_but_wanted(now);
                self.events_at = next;
            }
            Done::Failed(fault) => self.failed(job, fault, started, now),
        }
        // Being signed out, and what waits for the user, are true with and without a connection.
        if still_offline.is_some() && !self.is_signed_out() && !self.waits_for_the_user() {
            self.hold = still_offline;
        }
        let is_loaded =
            |window: &Window<W, C>| !window.listed.is_whole || window.check.problem.is_some();
        let is_waited_for =
            |window: &&Window<W, C>| window.listed.is_main && !window.listed.is_hidden;
        if self.is_listed && self.windows.iter().filter(is_waited_for).all(is_loaded) {
            self.is_first_load = false;
        }
    }

    /// The server answered: nothing holds the account any more.
    fn answered(&mut self) {
        self.hold = None;
        self.failures = 0;
        self.slow_since = None;
        self.read = self.read.saturating_add(1);
    }

    fn window_of(&mut self, job: Job<W>) -> Option<&mut Window<W, C>> {
        match job {
            Job::Page(id) => self.window(id),
            _ => None,
        }
    }

    /// Takes the windows as they are stored.
    fn put(&mut self, windows: Vec<Listed<W, C>>, now: Now) {
        let mut known = std::mem::take(&mut self.windows);
        let is_restored = std::mem::replace(&mut self.is_restored, true);
        for listed in windows {
            let at = known
                .iter()
                .position(|window| window.listed.window == listed.window);
            let mut is_shown_again = false;
            let mut window = match at.map(|at| known.swap_remove(at)) {
                Some(window) => {
                    is_shown_again = window.listed.is_hidden && !listed.is_hidden;
                    Window { listed, ..window }
                }
                None => Window {
                    listed,
                    check: Check::default(),
                    is_in_round: false,
                },
            };
            let age = listed
                .synced_at
                .map(|at| now.wall.unix_millis().saturating_sub(at.unix_millis()));
            let fresh_for = i64::try_from(self.config.fresh_for.as_millis()).unwrap_or(i64::MAX);
            // After the clock was set back it is not known how old that is.
            let is_fresh = age.is_some_and(|age| (0..fresh_for).contains(&age));
            let is_wanted = listed.is_main || listed.is_seen;
            window.check.asap |= is_wanted && listed.is_whole;
            window.check.asap |= listed.is_seen && !is_fresh;
            // It was read now and then while it was hidden. Whoever shows it wants to see how it is now.
            window.check.asap |= is_wanted && is_shown_again;
            window.check.asap |= listed.is_main && !is_restored;
            // One that comes back, as when an account's contacts are switched on again: nobody read it meanwhile.
            window.check.asap |= listed.is_main && at.is_none() && !is_fresh;
            if window.check.done.is_none() && !window.check.asap {
                window.check.done = Some(now.at);
            }
            self.windows.push(window);
        }
        if !is_restored {
            // The oldest of what is shown says how current all of it is.
            let shown = self.shown().filter(|window| !window.listed.is_apart);
            let shown = shown.map(|window| window.listed.synced_at);
            self.synced_at = shown.min().flatten();
        }
    }

    fn asked(&mut self, changed: Changed<C>, started: Instant, now: Now) {
        self.changes.asap = true;
        self.events.asap = true;
        self.list.asap |= changed.list;
        let soon = now.at + self.config.soon;
        for window in &mut self.windows {
            if Some(window.listed.calendar) == changed.calendar {
                window.check.look(soon);
            }
        }
        match changed.fault {
            None => {
                self.answered();
                self.changes.succeeded();
            }
            // That one waits by itself, and the others go on, until too much fails.
            Some(Fault::Failing { .. }) => self.failing(started, now),
            Some(fault) if fault.is_of_all() => self.failed(Job::Changes, fault, started, now),
            Some(_) => {}
        }
    }

    fn failing(&mut self, started: Instant, now: Now) {
        self.failures = self.failures.saturating_add(1);
        self.hold = None;
        self.slow_since.get_or_insert(started);
        if self.failures >= FAILING {
            let failures = self.failures - FAILING + 1;
            let wait = self.config.backoff.wait(failures, jitter());
            self.pause_until(now.after(wait));
        }
    }

    fn failed(&mut self, job: Job<W>, fault: Fault, started: Instant, now: Now) {
        let config = self.config;
        if let Some(check) = self.check(job) {
            check.asap = true;
        }
        let hold = |plan: &mut Self, why, wait: Option<Duration>| {
            plan.is_catching_up = true;
            plan.hold = Some(Hold {
                why,
                until: wait.map(|wait| now.after(wait)),
            });
        };
        match fault {
            Fault::SignInAgain => hold(self, Why::SignIn, None),
            Fault::Offline => {
                self.failures = self.failures.saturating_add(1);
                let wait = config.offline_backoff.wait(self.failures, jitter());
                // The system will say when the network is back, if it said that it is gone.
                let is_told = self.network == Connectivity::Offline;
                hold(self, Why::Offline, (!is_told).then_some(wait));
            }
            Fault::Account {
                kind,
                details,
                retries,
            } => {
                self.failures = self.failures.saturating_add(1);
                let backoff = match kind {
                    // In another network it is another server.
                    ProblemKind::PrivateServer => config.offline_backoff,
                    _ => config.backoff,
                };
                let wait = backoff.wait(self.failures, jitter());
                hold(self, Why::Problem(kind, details), retries.then_some(wait));
            }
            Fault::Busy { wait } => {
                self.failures = self.failures.saturating_add(1);
                self.hold = None;
                self.slow_since.get_or_insert(started);
                let backoff = config.backoff.wait(self.failures, jitter());
                // The longer of the two: a server that says "0 seconds" is not asked in a loop.
                self.pause_until(now.after(wait.map_or(backoff, |wait| wait.max(backoff))));
            }
            Fault::Failing { details } => {
                // A single event that can't be read holds up the other events, and not the calendars.
                if job != Job::Event {
                    self.failing(started, now);
                }
                self.wait(job, now, |failures| {
                    (failures >= FAILING).then_some((ProblemKind::Unexpected, details))
                });
            }
            Fault::Blocked { details } => {
                self.hold = None;
                if let Some(check) = self.check(job) {
                    check.is_blocked = true;
                    check.failures = check.failures.saturating_add(1);
                    check.problem = Some((ProblemKind::AccessDenied, details));
                }
            }
            Fault::One { kind, details } => self.wait(job, now, |_| Some((kind, details))),
            Fault::CalendarGone => {
                self.list.asap = true;
                self.wait(job, now, |_| None);
            }
        }
    }

    /// One job waits, and after the same failure longer. `problem` says what is told of it.
    fn wait(
        &mut self,
        job: Job<W>,
        now: Now,
        problem: impl FnOnce(u32) -> Option<(ProblemKind, String)>,
    ) {
        let backoff = self.config.backoff;
        if let Some(check) = self.check(job) {
            check.failures = check.failures.saturating_add(1);
            check.problem = problem(check.failures).or(check.problem.take());
            check.retry = Some(now.after(backoff.wait(check.failures, jitter())));
        }
    }

    fn pause_until(&mut self, until: Now) {
        if self.pause.is_none_or(|pause| pause.at < until.at) {
            self.pause = Some(until);
        }
    }

    // ----- What it tells -----

    /// The next moment the status changes by itself.
    pub(crate) fn slow_at(&self, now: Instant) -> Option<Instant> {
        self.slow_from().filter(|at| *at > now)
    }

    fn slow_from(&self) -> Option<Instant> {
        self.slow_since
            .or(self.running.map(|running| running.since))
            .map(|since| since + self.config.slow_after)
    }

    /// The list, and the calendars that are shown. What is wrong with a colleague's is nothing about the account.
    fn watched(&self) -> impl Iterator<Item = &Check> {
        let windows = self.windows.iter();
        windows
            .filter(|window| !window.listed.is_apart)
            .filter(|window| window.listed.is_seen || !window.listed.is_hidden)
            .filter(|window| window.listed.is_seen || window.listed.is_main)
            .map(|window| &window.check)
            .chain([&self.list, &self.stored])
    }

    /// How things stand.
    pub(crate) fn status(&self, now: Now) -> CalendarStatus {
        CalendarStatus {
            activity: self.activity(now),
            synced_at: self.synced_at,
            read_at: self.read_at(),
            waiting: self.waiting,
            is_first_load: self.is_first_load,
        }
    }

    fn read_at(&self) -> Option<Timestamp> {
        if self.synced_at.is_some() {
            return None;
        }
        let shown = (self.windows.iter())
            .filter(|window| window.listed.is_main && !window.listed.is_hidden)
            .filter(|window| !window.listed.is_apart);
        shown.filter_map(|window| window.listed.synced_at).min()
    }

    fn activity(&self, now: Now) -> Activity {
        let ahead = |moment: Option<Now>| {
            moment
                .filter(|moment| moment.at > now.at)
                .map(|moment| moment.wall)
        };
        if let Some(Hold { why, until }) = &self.hold {
            let retry_at = ahead(*until);
            return match why {
                Why::SignIn => Activity::NeedsSignIn,
                Why::Offline => Activity::Offline { retry_at },
                Why::Problem(kind, details) => Activity::Problem {
                    kind: *kind,
                    details: details.clone(),
                    retry_at,
                },
            };
        }
        if self.slow_from().is_some_and(|at| at <= now.at) {
            return Activity::Slow {
                retry_at: ahead(self.pause),
            };
        }
        // These are said only when nobody goes on with them.
        let blocked = [&self.changes, &self.events].into_iter();
        let problem = self
            .watched()
            .chain(blocked.filter(|check| check.is_blocked))
            .find_map(|check| check.problem.as_ref().map(|problem| (problem, check.retry)));
        if let Some(((kind, details), retry)) = problem {
            return Activity::Problem {
                kind: *kind,
                details: details.clone(),
                retry_at: ahead(retry),
            };
        }
        let is_reading = |window: &Window<W, C>| window.is_in_round && window.check.failures == 0;
        let is_busy = self.is_first_load || self.is_catching_up || self.waiting > 0;
        if is_busy || self.windows.iter().any(is_reading) {
            return Activity::Syncing;
        }
        Activity::UpToDate
    }
}

impl Check {
    /// It is done; if somebody asked for it meanwhile it is due once more.
    fn finished_but_wanted(&mut self, now: Now) {
        let is_wanted = self.asap;
        self.finished(now);
        self.asap = is_wanted;
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
