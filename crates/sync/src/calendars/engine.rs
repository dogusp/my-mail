//! The calendars' engine: one task per account that asks the [plan](super::plan) what to do, does it, and tells its owner what changed.
//!
//! **Nothing stored is lost.** A page and where the next one begins are one transaction, so an engine that stops at any moment goes
//! on from there. A request that reads is dropped when the engine stops or the network changes; one that writes is not: it is given a
//! few seconds, and what is not known by then is asked again after the next start.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_model::{
    AccountId, CalendarId, CutStart, EventCall, EventId, EventNews, EventWork, ItemChangeId, Kept,
    MoveStart, RemoteId, Timestamp,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{
    Attempt, CalendarError, CalendarRound, Calendars, Cursor, Span, zone_rules,
};
use my_mail_store::{
    AskedItem, CALENDAR_GONE, CalendarPage, CalendarWindow, GONE, ItemCall, ItemEnd, ItemOutcome,
    ItemState, ItemToAsk, Store, StoreError, WaitingItem, WindowId, WindowWish,
};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::counting::count;
use super::ending::{
    Ending, Fault, LOSES_SOMETHING, Pace, WHOLE_SERIES, ending, fault, has_to_be_read, problem,
};
use super::files;
use super::mails::GuestMails;
use super::plan::{CalendarStatus, Changed, Done, Job, Listed, Plan, Turn};
use super::{CalendarConfig, CalendarNotice};
use crate::agenda::Now;
use crate::at_rest::AtRest;
use crate::config::jitter;
use crate::status::{Connectivity, ProblemKind};

const DAY: i64 = 86_400_000;
/// So far back and ahead a calendar is always on this computer, and so much more, so that this has to be moved on only now and
/// then: moving it can mean reading everything anew.
const YEAR: i64 = 365 * DAY;
const MORE: i64 = 45 * DAY;
/// No round has so many pages.
const MOST_PAGES: u32 = 10_000;
/// So many events to be read are handed out at first.
const READ_AT_ONCE: u32 = 32;
/// So long a change that cannot be asked for yet is passed over.
const PASSED_OVER: Duration = Duration::from_mins(1);
/// Nothing is put off longer, whatever a server says: the store takes a later time for that of a clock that was set ahead.
const LONGEST_WAIT: Duration = Duration::from_hours(24);
/// So often a calendar opened from a colleague has to be "not there" before that is believed: no list says it.
const MOST_MISSED: u32 = 2;

/// Where the notices go, with the account they are about.
pub type CalendarNotices = mpsc::UnboundedSender<(AccountId, CalendarNotice)>;

/// What an engine needs of the other accounts, for an event that goes from one to another.
pub trait OtherAccounts<M, G>: Send + Sync {
    /// The calendars of another account; `None` while it is signed out or not there. The move waits then.
    fn calendars(&self, account: AccountId) -> Option<Calendars<M, G>>;

    /// Something reached another account's calendars, and changes that waited for it can be made
    /// ([`CalendarEngine::changed`]).
    fn changed(&self, account: AccountId);
}

/// What the computer's clock says. Tests have one of their own.
pub type Clock = Arc<dyn Fn() -> Timestamp + Send + Sync>;

/// What an engine works with.
pub struct CalendarParts<M, G> {
    /// The account it is for.
    pub account: AccountId,
    /// Its calendars.
    pub calendars: Calendars<M, G>,
    /// The others.
    pub others: Arc<dyn OtherAccounts<M, G>>,
    /// Who writes to guests the server doesn't tell.
    pub mails: Arc<dyn GuestMails>,
    /// Where everything is kept.
    pub store: Store,
    /// Whether the computer is online.
    pub network: watch::Receiver<Connectivity>,
    /// Who is told.
    pub notices: CalendarNotices,
    /// The zone of this computer, by its IANA name.
    pub zone: String,
    /// The part the user looks at, if any ([`CalendarEngine::look`]).
    pub look: Option<Span>,
    /// How often it asks and how long it waits.
    pub config: CalendarConfig,
    /// The time: `Arc::new(Timestamp::now)`.
    pub clock: Clock,
}

impl<M, G> std::fmt::Debug for CalendarParts<M, G> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CalendarParts")
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

/// A running engine. Dropping it stops it too, without waiting.
#[derive(Debug)]
pub struct CalendarEngine {
    inputs: mpsc::UnboundedSender<Input>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

#[derive(Debug)]
enum Input {
    Look(Option<Span>),
    Refresh,
    Changed,
    MeetingMail,
    Woke(Option<String>),
}

impl CalendarEngine {
    /// Starts the engine of one account on the current Tokio runtime. An account must not have two at once: stop the old one first.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime.
    #[must_use]
    pub fn start<M, G>(parts: CalendarParts<M, G>) -> Self
    where
        M: my_mail_graph::AccessTokens,
        G: my_mail_gmail::AccessTokens,
    {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let stop = CancellationToken::new();
        let task = tokio::spawn(run(parts, receiver, stop.clone()));
        Self { inputs, stop, task }
    }

    /// The part of the calendar the user looks at (`None`: the calendar is closed). What is not on this computer yet is read, and what
    /// was not read for a minute is looked at.
    pub fn look(&self, at: Option<Span>) {
        self.tell(Input::Look(at));
    }

    /// Reads everything now, whatever failed before. A pause the server asked for still holds.
    pub fn refresh(&self) {
        self.tell(Input::Refresh);
    }

    /// The user changed something: it is in the store, and to be sent when its time comes.
    pub fn changed(&self) {
        self.tell(Input::Changed);
    }

    /// A mail about a meeting came in: the calendar has it in a moment.
    pub fn meeting_mail(&self) {
        self.tell(Input::MeetingMail);
    }

    /// The computer woke up, or its clock was set. `zone` is the zone it is in now, when that is another one.
    pub fn woke(&self, zone: Option<String>) {
        self.tell(Input::Woke(zone));
    }

    fn tell(&self, input: Input) {
        // It ends by itself only when the store is closed or the account is gone: then there is nothing to do any more.
        let _ = self.inputs.send(input);
    }

    /// Stops the engine and waits until it no longer touches the store. Nothing new is asked. A request that reads is dropped, and one
    /// that writes may still take a few seconds.
    pub async fn stop(mut self) {
        self.stop.cancel();
        if let Err(error) = (&mut self.task).await
            && error.is_panic()
        {
            tracing::error!("an engine of calendars had failed");
        }
    }
}

impl Drop for CalendarEngine {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn run<M, G>(
    parts: CalendarParts<M, G>,
    inputs: mpsc::UnboundedReceiver<Input>,
    stop: CancellationToken,
) where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    let CalendarParts {
        account,
        calendars,
        others,
        mails,
        store,
        mut network,
        notices,
        zone,
        look,
        config,
        clock,
    } = parts;
    let to_count = Arc::new(Notify::new());
    let counting = {
        let notices = notices.clone();
        count(
            account,
            calendars.clone(),
            store.clone(),
            Arc::clone(&to_count),
            move || {
                let _ = notices.send((account, CalendarNotice::Events));
            },
        )
    };
    let mut worker = Worker {
        account,
        calendars,
        others,
        mails,
        store,
        notices: notices.clone(),
        config,
        zone,
        rules: String::new(),
        look,
        known: HashMap::new(),
        windows: HashMap::new(),
        rounds: HashMap::new(),
        missed: HashMap::new(),
        closed: BTreeSet::new(),
        tries: HashMap::new(),
        at_rest: AtRest::default(),
        passed_over: HashMap::new(),
        reads: HashMap::new(),
        unstored: None,
        has_begun: false,
        is_storing: Arc::default(),
        to_count,
        stop: stop.clone(),
        clock: Arc::clone(&clock),
    };
    worker.move_to_zone(worker.zone.clone());
    let mut plan = Plan::new(config);
    let connectivity = *network.borrow_and_update();
    plan.network(connectivity, read(&clock));
    let desk = Desk {
        account,
        clock,
        plan,
        inputs,
        network,
        notices,
        stop,
        stop_within: config.stop_within,
        told: None,
    };
    tokio::select! {
        () = desk.run(worker) => {}
        // It ends only with the store, and then the engine does.
        () = async { counting.await; std::future::pending().await } => {}
    }
}

fn read(clock: &Clock) -> Now {
    Now {
        at: Instant::now(),
        wall: clock(),
    }
}

/// The engine's side towards its owner.
struct Desk {
    account: AccountId,
    clock: Clock,
    plan: Plan,
    inputs: mpsc::UnboundedReceiver<Input>,
    network: watch::Receiver<Connectivity>,
    notices: CalendarNotices,
    stop: CancellationToken,
    stop_within: Duration,
    /// What was told last.
    told: Option<CalendarStatus>,
}

enum Heard {
    Input(Input),
    Network(Connectivity),
    Time,
    /// The engine is to stop, or nobody can say anything any more.
    Stop,
}

impl Desk {
    async fn run<M, G>(mut self, mut worker: Worker<M, G>)
    where
        M: my_mail_graph::AccessTokens,
        G: my_mail_gmail::AccessTokens,
    {
        // What the owner said while a job was being done, which has the worker until then.
        let mut said = Vec::new();
        loop {
            for input in said.drain(..) {
                self.take(input, &mut worker);
            }
            let turn = self.plan.next(read(&self.clock));
            self.tell_status();
            let goes_on = match turn {
                Turn::Do(job) => self.work(&mut worker, job, &mut said).await,
                Turn::Wait(until) => match self.listen(until).await {
                    Heard::Stop => false,
                    Heard::Input(input) => {
                        said.push(input);
                        true
                    }
                    Heard::Network(network) => {
                        self.plan.network(network, read(&self.clock));
                        true
                    }
                    Heard::Time => true,
                },
            };
            if !goes_on {
                return;
            }
        }
    }

    /// Does one job, listening meanwhile. `false` when the engine is over.
    async fn work<M, G>(
        &mut self,
        worker: &mut Worker<M, G>,
        job: Job,
        said: &mut Vec<Input>,
    ) -> bool
    where
        M: my_mail_graph::AccessTokens,
        G: my_mail_gmail::AccessTokens,
    {
        self.plan.started(job, read(&self.clock));
        self.tell_status();
        let is_storing = Arc::clone(&worker.is_storing);
        is_storing.store(false, Ordering::SeqCst);
        // What is asked for in a change is not taken back by dropping the request.
        let reads = job != Job::Changes;
        let mut doing = std::pin::pin!(worker.perform(job));
        let done = loop {
            tokio::select! {
                biased;
                done = &mut doing => break done,
                heard = self.listen(None) => match heard {
                    Heard::Stop => {
                        if !reads || is_storing.load(Ordering::SeqCst) {
                            let _ = tokio::time::timeout(self.stop_within, &mut doing).await;
                        }
                        return false;
                    }
                    Heard::Network(network) => {
                        self.plan.network(network, read(&self.clock));
                        if network == Connectivity::Online && reads && !is_storing.load(Ordering::SeqCst) {
                            // The connection the request went out on may be dead. Nothing was stored yet: it is asked again on the
                            // new one.
                            self.plan.abandoned(job);
                            return true;
                        }
                        self.tell_status();
                    }
                    Heard::Input(input) => said.push(input),
                    Heard::Time => self.tell_status(),
                },
            }
        };
        let Some(done) = done else {
            return false;
        };
        self.plan.finished(job, done, read(&self.clock));
        true
    }

    fn take<M, G>(&mut self, input: Input, worker: &mut Worker<M, G>) {
        match input {
            Input::Look(at) => {
                worker.look = at;
                self.plan.looks();
            }
            Input::Refresh => {
                worker.forget_waits();
                self.plan.refresh();
            }
            Input::Changed => {
                worker.passed_over.clear();
                worker.to_count.notify_one();
                self.plan.changed();
            }
            Input::MeetingMail => self.plan.meeting_mail(read(&self.clock)),
            Input::Woke(zone) => {
                if let Some(zone) = zone {
                    worker.move_to_zone(zone);
                }
                self.plan.woke();
            }
        }
    }

    /// The next thing that happens, at `until` or when the status changes by itself at the latest.
    async fn listen(&mut self, until: Option<Instant>) -> Heard {
        let slow = self.plan.slow_at(Instant::now());
        let wake = [until, slow].into_iter().flatten().min();
        tokio::select! {
            biased;
            () = self.stop.cancelled() => Heard::Stop,
            input = self.inputs.recv() => input.map_or(Heard::Stop, Heard::Input),
            Ok(()) = self.network.changed() => Heard::Network(*self.network.borrow_and_update()),
            () = tokio::time::sleep_until(wake.unwrap_or_else(Instant::now)), if wake.is_some() => Heard::Time,
        }
    }

    fn tell_status(&mut self) {
        let status = self.plan.status(read(&self.clock));
        if self.told.as_ref() != Some(&status) {
            self.told = Some(status.clone());
            // An owner that stopped listening is about to stop the engine.
            let _ = self
                .notices
                .send((self.account, CalendarNotice::Status(status)));
        }
    }
}

/// Why a job could not be done.
enum Trouble {
    Provider(CalendarError),
    Store(StoreError),
    Fault(Fault),
}

impl From<CalendarError> for Trouble {
    fn from(error: CalendarError) -> Self {
        Self::Provider(error)
    }
}

impl From<StoreError> for Trouble {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// A round being read, to notice one that does not end.
#[derive(Default)]
struct Round {
    pages: u32,
    cursor: Option<Cursor>,
}

impl Round {
    /// Another page came, and there is more after `cursor`. Whether that comes any further.
    fn goes_on(&mut self, cursor: &Cursor) -> bool {
        self.pages += 1;
        let is_same = self.cursor.as_ref() == Some(cursor);
        self.cursor = Some(cursor.clone());
        !is_same && self.pages < MOST_PAGES
    }
}

/// Whether this, said of a colleague's calendar, is about that calendar: whose it is lets nobody look into it any more, or the
/// permission for it was taken back. The account's own calendars are read as before.
fn is_closed(error: &CalendarError) -> bool {
    !error.is_without_token()
        && matches!(
            error.underlying_kind(),
            ErrorKind::AccessDenied
                | ErrorKind::PermissionMissing
                | ErrorKind::BlockedByAdmin
                | ErrorKind::MailboxUnavailable
        )
}

/// When something that failed is tried again.
#[derive(Debug, Clone, Copy)]
struct Tried {
    failures: u32,
    not_before: Instant,
}

/// The one of `all` to read now: of those that do not wait the one that was tried least, so that one that always fails keeps no other
/// waiting.
fn next_to_read<K: Copy + Eq + Hash>(
    all: &[K],
    reads: &HashMap<K, Tried>,
    now: Instant,
) -> Option<K> {
    let tried = |one: &K| reads.get(one);
    let is_due = |one: &&K| tried(one).is_none_or(|tried| tried.not_before <= now);
    let due = all.iter().filter(is_due);
    due.min_by_key(|one| tried(one).map_or(0, |tried| tried.failures))
        .copied()
}

/// The engine's side towards the server and the store: does the jobs.
pub(super) struct Worker<M, G> {
    pub(super) account: AccountId,
    pub(super) calendars: Calendars<M, G>,
    pub(super) others: Arc<dyn OtherAccounts<M, G>>,
    pub(super) mails: Arc<dyn GuestMails>,
    pub(super) store: Store,
    notices: CalendarNotices,
    config: CalendarConfig,
    zone: String,
    /// The rules of the world's zones, as they were read last.
    rules: String,
    look: Option<Span>,
    /// The calendars there are at the server, and whether each was opened from a colleague.
    known: HashMap<CalendarId, (RemoteId, bool)>,
    windows: HashMap<WindowId, CalendarWindow>,
    rounds: HashMap<WindowId, Round>,
    /// How often in a row the server did not have a calendar.
    missed: HashMap<CalendarId, u32>,
    /// Those of colleagues that can't be read any more, as they were told last.
    closed: BTreeSet<CalendarId>,
    /// How often in a row a change did not reach the server.
    tries: HashMap<ItemChangeId, u32>,
    at_rest: AtRest,
    /// Changes that cannot be asked for yet.
    passed_over: HashMap<ItemChangeId, Instant>,
    reads: HashMap<EventId, Tried>,
    /// What a call came to and could not be stored. Until it is, nothing else is asked for: the change is on its way for the store,
    /// and nobody else would put it back.
    unstored: Option<(ItemChangeId, Ending, Changed)>,
    /// What an earlier run was asking for was put back.
    has_begun: bool,
    /// Something is being stored: from then on the job is not given up.
    is_storing: Arc<AtomicBool>,
    to_count: Arc<Notify>,
    stop: CancellationToken,
    clock: Clock,
}

impl<M, G> Worker<M, G> {
    fn tell(&self, notice: CalendarNotice) {
        let _ = self.notices.send((self.account, notice));
    }

    /// The client counts in the zone the computer is in. A name nobody here knows leaves the one there was, in the store too:
    /// otherwise everything would be counted anew, in the zone of the start.
    fn move_to_zone(&mut self, zone: String) {
        if let Some(calendars) = self.calendars.clone().in_zone(&zone) {
            self.calendars = calendars;
            self.zone = zone;
        }
    }

    /// Whether a colleague's calendar can be read, told when that is news.
    fn is_open(&mut self, calendar: CalendarId, is_open: bool) {
        let is_news = if is_open {
            self.closed.remove(&calendar)
        } else {
            self.closed.insert(calendar)
        };
        if is_news {
            self.tell_closed();
        }
    }

    fn tell_closed(&self) {
        self.tell(CalendarNotice::Closed(
            self.closed.iter().copied().collect(),
        ));
    }

    fn forget_waits(&mut self) {
        self.passed_over.clear();
        self.reads.clear();
    }

    fn storing(&self) {
        self.is_storing.store(true, Ordering::SeqCst);
    }

    /// Something in the store is another way: it is counted, and the views are read again.
    fn stored(&self) {
        self.to_count.notify_one();
        self.tell(CalendarNotice::Events);
    }
}

impl<M, G> Worker<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    /// Does `job`. `None` when the engine is over: the store is closed, or the account gone.
    async fn perform(&mut self, job: Job) -> Option<Done> {
        let result = match job {
            Job::Windows => self.stored_windows().await,
            Job::Changes => self.changes().await,
            Job::Page(window) => self.page(window).await,
            Job::List => self.list().await,
            Job::Event => self.event().await,
        };
        let trouble = match result {
            Ok(done) => return Some(done),
            Err(trouble) => trouble,
        };
        let fault = match trouble {
            Trouble::Store(StoreError::Closed | StoreError::NotFound { .. }) => return None,
            Trouble::Store(error) => {
                tracing::warn!(%error, "calendars could not be stored");
                let (kind, details) = (ProblemKind::Storage, error.to_string());
                match job {
                    Job::Windows => Fault::One { kind, details },
                    _ => Fault::Account {
                        kind,
                        details,
                        retries: true,
                    },
                }
            }
            Trouble::Provider(error) => self.is_refused(&error, job == Job::List),
            Trouble::Fault(fault) => fault,
        };
        Some(Done::Failed(fault))
    }

    /// What is done about an error of this account's server; one that ends the sign-in is told.
    fn is_refused(&self, error: &CalendarError, is_list: bool) -> Fault {
        tracing::debug!(%error, "a request about calendars failed");
        let fault = fault(error, is_list);
        if fault == Fault::SignInAgain {
            self.tell(CalendarNotice::SignInAgain {
                claims: error.claims().map(str::to_owned),
            });
        }
        fault
    }

    // ----- The windows -----

    async fn stored_windows(&mut self) -> Result<Done, Trouble> {
        self.storing();
        if !self.has_begun {
            // Before the first request: nobody waits for those answers any more.
            let open = self.store.item_changes_after_start(self.account).await?;
            if open > 0 {
                tracing::info!(open, "changes to calendars are asked for again");
            }
            // What stopped before is known.
            let waiting = self.store.waiting_items().await?;
            let own = waiting.iter().filter(|item| is_own(item, self.account));
            self.at_rest.news(own);
            self.has_begun = true;
        }
        // Some hundred small files.
        if let Ok(rules) = tokio::task::spawn_blocking(zone_rules).await {
            self.rules = rules;
        }
        let listed = self.wish().await?;
        Ok(Done::Windows(listed))
    }

    /// Says which part of every calendar is wanted, and learns which windows there are.
    async fn wish(&mut self) -> Result<Vec<Listed>, StoreError> {
        let now = (self.clock)();
        let mut listed = Vec::new();
        self.known.clear();
        let mut windows = HashMap::new();
        let calendars = self.store.calendars().await?;
        for calendar in calendars {
            let id = &calendar.record.calendar.id;
            // One that no server has yet, or that is just being deleted, is not read.
            if calendar.account != self.account || calendar.is_going || is_new(id) {
                continue;
            }
            self.known
                .insert(calendar.id, (id.clone(), calendar.is_opened));
            let before = self.store.calendar_windows(calendar.id).await?;
            let main = before.iter().find(|window| window.is_main);
            let mut all = self
                .store
                .put_calendar_window(calendar.id, self.main_wish(main, now), now)
                .await?;
            let look = self.look.filter(|_| !calendar.is_hidden);
            if let Some(look) = look
                && !all.iter().any(|window| has(window, look))
            {
                let wish = WindowWish {
                    from: look.from,
                    until: look.until,
                    is_main: false,
                    ..self.main_wish(None, now)
                };
                all = self
                    .store
                    .put_calendar_window(calendar.id, wish, now)
                    .await?;
            }
            // The main one if it has all of it, as then there is no other.
            let seen = look.and_then(|look| {
                let found = all.iter().find(|window| has(window, look));
                found.map(|window| window.id)
            });
            for window in all {
                listed.push(Listed {
                    window: window.id,
                    calendar: window.calendar,
                    is_main: window.is_main,
                    is_hidden: calendar.is_hidden,
                    is_seen: seen == Some(window.id),
                    is_apart: calendar.is_opened,
                    is_whole: window.synced_at.is_none() || window.cursor.is_none(),
                    synced_at: window.synced_at,
                });
                windows.insert(window.id, window);
            }
        }
        self.rounds.retain(|id, _| windows.contains_key(id));
        self.windows = windows;
        let (known, before) = (&self.known, self.closed.len());
        self.closed.retain(|id| known.contains_key(id));
        if self.closed.len() != before {
            self.tell_closed();
        }
        self.stored();
        Ok(listed)
    }

    /// A year back and a year ahead, and some more, moved on only when that is not there any more.
    fn main_wish(&self, main: Option<&CalendarWindow>, now: Timestamp) -> WindowWish {
        let today = now.unix_millis().div_euclid(DAY) * DAY;
        let at = |days: i64| Timestamp::from_unix_millis(today.saturating_add(days));
        let is_enough =
            |window: &&CalendarWindow| window.from <= at(-YEAR) && at(YEAR) <= window.until;
        let (from, until) = match main.filter(is_enough) {
            Some(window) => (window.from, window.until),
            None => (at(-YEAR - MORE), at(YEAR + MORE)),
        };
        WindowWish {
            from,
            until,
            zone: self.zone.clone(),
            rules: self.rules.clone(),
            is_main: true,
            begins_anew: false,
        }
    }

    // ----- Reading -----

    async fn list(&mut self) -> Result<Done, Trouble> {
        let known: Vec<RemoteId> = self.known.values().map(|(id, _)| id.clone()).collect();
        let list = self.calendars.calendars(&known).await?;
        self.storing();
        let now = (self.clock)();
        if list.unreadable > 0 {
            tracing::warn!(count = list.unreadable, "calendars could not be read");
        }
        self.store
            .put_calendars(self.account, list.calendars, list.unreadable, now)
            .await?;
        // A colleague's is on no list, so its own server is believed, but not the first time.
        let gone: Vec<CalendarId> = self
            .missed
            .iter()
            .filter(|(id, missed)| {
                **missed >= MOST_MISSED
                    && self.known.get(id).is_some_and(|(_, is_opened)| *is_opened)
            })
            .map(|(id, _)| *id)
            .collect();
        for calendar in gone {
            self.store.calendar_is_gone(calendar, now).await?;
            self.missed.remove(&calendar);
        }
        let listed = self.wish().await?;
        self.tell(CalendarNotice::Calendars);
        Ok(Done::List(listed))
    }

    async fn page(&mut self, id: WindowId) -> Result<Done, Trouble> {
        let Some(window) = self.windows.get(&id) else {
            return Ok(Done::NoWindow);
        };
        let Some((remote, is_opened)) = self.known.get(&window.calendar) else {
            return Ok(Done::NoWindow);
        };
        let (calendar, is_opened) = (window.calendar, *is_opened);
        let cursor = window.cursor.clone().map(Cursor::from_stored);
        let span = Span {
            from: window.from,
            until: window.until,
        };
        let read = self.calendars.round(remote, cursor.as_ref(), span).await;
        let round = match read {
            Err(error) if error.kind() == ErrorKind::CursorExpired => {
                self.storing();
                self.store.read_calendar_anew(id).await?;
                return self.begins_anew(id, &error.to_string());
            }
            Err(error) => {
                if error.kind() == ErrorKind::NotFound {
                    *self.missed.entry(calendar).or_default() += 1;
                }
                if is_opened && is_closed(&error) {
                    tracing::debug!(%error, "a colleague's calendar cannot be read any more");
                    self.is_open(calendar, false);
                    return Err(Trouble::Fault(Fault::One {
                        kind: ProblemKind::AccessDenied,
                        details: error.to_string(),
                    }));
                }
                return Err(error.into());
            }
            Ok(round) => round,
        };
        self.missed.remove(&calendar);
        self.is_open(calendar, true);
        if round.has_more && !self.rounds.entry(id).or_default().goes_on(&round.cursor) {
            self.storing();
            self.store.read_calendar_anew(id).await?;
            return self.begins_anew(id, "a round of changes that does not end");
        }
        if !round.stuck.is_empty() || round.unnamed > 0 {
            tracing::warn!(
                stuck = round.stuck.len(),
                unnamed = round.unnamed,
                "events could not be read"
            );
        }
        let (has_more, cursor) = (round.has_more, round.cursor.clone());
        let is_news = !round.news.is_empty() || !round.stuck.is_empty() || round.is_full;
        self.storing();
        let is_there = self
            .store
            .apply_calendar_page(id, page_of(round), (self.clock)())
            .await?;
        if !is_there {
            return Ok(Done::NoWindow);
        }
        if let Some(window) = self.windows.get_mut(&id) {
            window.cursor = Some(cursor.as_str().to_owned());
        }
        if !has_more {
            self.rounds.remove(&id);
        }
        if is_news {
            self.stored();
        }
        Ok(Done::Page { has_more })
    }

    /// The window is read from the start, but not at once: its pages were read for nothing.
    fn begins_anew(&mut self, id: WindowId, why: &str) -> Result<Done, Trouble> {
        self.rounds.remove(&id);
        if let Some(window) = self.windows.get_mut(&id) {
            window.cursor = None;
        }
        Err(Trouble::Fault(Fault::One {
            kind: ProblemKind::Unexpected,
            details: why.to_owned(),
        }))
    }

    /// Reads one event whole.
    async fn event(&mut self) -> Result<Done, Trouble> {
        let now = Instant::now();
        let mut most = READ_AT_ONCE;
        let own = loop {
            let all = self.store.events_to_read(most).await?;
            let is_all = all.len() < most as usize;
            let own: Vec<_> = all
                .into_iter()
                .filter(|one| one.account == self.account && self.known.contains_key(&one.calendar))
                .collect();
            // Those of others, and those that failed, must not stand before the rest.
            if is_all || own.iter().any(|one| !self.reads.contains_key(&one.event)) {
                break own;
            }
            most = most.saturating_mul(4);
        };
        let there: HashSet<EventId> = own.iter().map(|one| one.event).collect();
        self.reads.retain(|event, _| there.contains(event));
        let all: Vec<EventId> = own.iter().map(|one| one.event).collect();
        let next = next_to_read(&all, &self.reads, now);
        let Some(one) = own.iter().find(|one| Some(one.event) == next) else {
            let next = self.reads.values().map(|tried| tried.not_before).min();
            return Ok(Done::NothingToRead(next));
        };
        // Also when it is read: if it is asked for once more, the server says no more of it than it did.
        let failures = self
            .reads
            .get(&one.event)
            .map_or(1, |tried| tried.failures + 1);
        let wait = self.config.backoff.wait(failures, jitter());
        self.reads.insert(
            one.event,
            Tried {
                failures,
                not_before: now + wait,
            },
        );
        match self.read_event(one.calendar, &one.id).await {
            Ok(_) => Ok(Done::Event),
            Err(Trouble::Provider(error)) if !fault(&error, false).is_of_all() => {
                tracing::debug!(%error, "an event could not be read");
                match fault(&error, false) {
                    // It may be about this one or about all: the next one waits too, longer each time.
                    failing @ Fault::Failing { .. } => Err(Trouble::Fault(failing)),
                    _ => Ok(Done::Event),
                }
            }
            Err(trouble) => {
                // That was not about this one.
                self.reads.remove(&one.event);
                Err(trouble)
            }
        }
    }

    async fn read_event(
        &self,
        calendar: CalendarId,
        event: &RemoteId,
    ) -> Result<Vec<EventNews>, Trouble> {
        let Some((remote, _)) = self.known.get(&calendar) else {
            return Ok(Vec::new());
        };
        let news = self.calendars.event(remote, event).await?;
        self.storing();
        self.store.put_read_event(calendar, news.clone()).await?;
        self.stored();
        Ok(news)
    }

    // ----- What the user changed -----

    async fn changes(&mut self) -> Result<Done, Trouble> {
        if let Some((id, ending, changed)) = self.unstored.take() {
            return self.end(id, ending, changed).await;
        }
        let (at, now) = ((self.clock)(), Instant::now());
        self.passed_over.retain(|_, until| *until > now);
        let items = self.store.items_to_ask(at).await?;
        for item in items {
            if item.account != self.account || self.passed_over.contains_key(&item.id) {
                continue;
            }
            let other = match &item.call {
                ItemCall::Move(call) => call.account,
                _ => None,
            };
            let into = other.and_then(|other| self.others.calendars(other));
            if other.is_some() && into.is_none() {
                // The other account is signed out: it waits, as when its server is busy.
                self.pass_over(item.id);
                continue;
            }
            return if item.has_to_be_planned {
                self.plan(&item, into.as_ref()).await
            } else {
                self.ask(&item, into.as_ref()).await
            };
        }
        self.nothing_to_ask(at).await
    }

    fn pass_over(&mut self, id: ItemChangeId) {
        self.pass_over_for(id, PASSED_OVER);
    }

    fn pass_over_for(&mut self, id: ItemChangeId, wait: Duration) {
        self.passed_over.insert(id, Instant::now() + wait);
    }

    async fn nothing_to_ask(&mut self, now: Timestamp) -> Result<Done, Trouble> {
        let waiting = self.store.waiting_items().await?;
        let there: HashSet<ItemChangeId> = waiting.iter().map(|item| item.id).collect();
        self.tries.retain(|id, _| there.contains(id));
        let account = self.account;
        let own = || waiting.iter().filter(move |item| is_own(item, account));
        // The user hears of a question and of a failure, and nothing goes on before they say something.
        let is_on_its_way =
            |item: &&WaitingItem| !matches!(item.state, ItemState::Question | ItemState::Failed);
        let count = own().filter(is_on_its_way).count();
        // What is due and was not handed out waits for another change, and is looked at again regularly.
        let next = own()
            .filter_map(|item| match item.state {
                ItemState::Held => item.due_at,
                ItemState::Ready => item.retry_at,
                ItemState::Asked | ItemState::Question | ItemState::Failed => None,
            })
            .filter(|at| *at > now)
            .min();
        // What became of another change can stop one as well.
        let news = self.at_rest.news(own());
        if !news.is_empty() {
            for (id, end) in news {
                self.tell_end(id, end);
            }
            self.stored();
        }
        Ok(Done::NothingToAsk(next, count))
    }

    /// Tells how a change ended.
    fn tell_end(&mut self, id: ItemChangeId, end: ItemEnd) {
        self.at_rest.told(id, end);
        self.tell(CalendarNotice::Change { id, end });
    }

    /// Asks the server for a change, and stores what it came to.
    async fn ask(
        &mut self,
        item: &ItemToAsk,
        into: Option<&Calendars<M, G>>,
    ) -> Result<Done, Trouble> {
        if self.stop.is_cancelled() {
            return Ok(Done::NothingToAsk(None, 1));
        }
        let Some(asked) = self.store.ask_item_change(item.id, (self.clock)()).await? else {
            let waiting = self.store.waiting_items().await?;
            let id = item.id;
            if (waiting.iter()).any(|one| one.id == id && one.state == ItemState::Question) {
                // It was made without knowing what somebody else had written.
                let end = ItemEnd::Question;
                self.tell_end(id, end);
                self.stored();
            } else {
                // Its text is lost and read again first, or it was not its turn after all.
                self.pass_over(id);
            }
            return Ok(Done::Changed(Changed::default()));
        };
        let attempt = attempt(&asked);
        let answer = self.call(&asked, into, attempt).await;
        let mut ending = match &answer {
            Ok(outcome) => {
                let (call, kept) = (asked.call.clone(), asked.kept.clone());
                let made = outcome.clone();
                // Whether a large series looks as it was wished takes a moment to read.
                let work = move || ending(&call, kept.as_ref(), attempt, Ok(made));
                let read = tokio::task::spawn_blocking(work).await;
                read.unwrap_or_else(|_| {
                    let kept = asked.kept.as_ref();
                    ending(&asked.call, kept, attempt, Ok(outcome.clone()))
                })
            }
            Err(error) => ending(&asked.call, asked.kept.as_ref(), attempt, Err(error)),
        };
        let mut changed = Changed {
            calendar: item.calendar,
            list: matches!(asked.call, ItemCall::Calendar(_)),
            fault: None,
        };
        if into.is_some()
            && let Err(error) = &answer
            && let Ending::Again {
                pace: pace @ Pace::WithTheAccount,
                is_about_it,
                ..
            } = &mut ending
        {
            // This account does not pause for it, so the move has to wait by itself.
            *pace = Pace::Soon;
            // An organisation that forbids it goes on doing so: after a few tries the user hears of it.
            *is_about_it |= matches!(fault(error, false), Fault::Blocked { .. });
        }
        if let Err(error) = &answer {
            tracing::debug!(%error, "a change to a calendar did not go through");
            changed.list |= error.kind() == ErrorKind::NotFound;
            // Whose server that was is not said of a move between two accounts: only the move waits.
            changed.fault = into.is_none().then(|| self.is_refused(error, false));
            if has_to_be_read(error)
                && let (Some(calendar), Some(event)) = (item.calendar, event_of(&asked.call))
                && let Err(Trouble::Store(error)) = self.read_event(calendar, &event).await
            {
                tracing::warn!(%error, "an event that was read again could not be stored");
            }
        }
        let done = self.end(item.id, ending, changed).await;
        if let ItemCall::Move(call) = &asked.call
            && let Some(other) = call.account
        {
            self.others.changed(other);
        }
        done
    }

    async fn call(
        &self,
        asked: &AskedItem,
        into: Option<&Calendars<M, G>>,
        attempt: Attempt,
    ) -> Result<ItemOutcome, CalendarError> {
        let kept = asked.kept.as_ref();
        match &asked.call {
            ItemCall::Event(call) => {
                let copies = files::copies(&self.store, call).await;
                let written = self.calendars.write_with(call, kept, attempt, &copies);
                let outcome = written.await;
                outcome.map(ItemOutcome::Event)
            }
            ItemCall::Move(call) => {
                let kept = kept.ok_or(my_mail_provider::calendar::Refusal::Kept)?;
                let outcome = self.calendars.move_event(call, kept, into, attempt).await;
                outcome.map(ItemOutcome::Move)
            }
            ItemCall::Calendar(call) => {
                let outcome = self.calendars.write_calendar(call, attempt).await;
                outcome.map(ItemOutcome::Calendar)
            }
            // The store gives none of these to this engine.
            ItemCall::Contact(_) => Err(my_mail_provider::calendar::Refusal::Kept.into()),
        }
    }

    /// Stores how a call ended. When that fails it is kept, and stored before anything else is asked for.
    async fn end(
        &mut self,
        id: ItemChangeId,
        ending: Ending,
        changed: Changed,
    ) -> Result<Done, Trouble> {
        self.storing();
        let end = match self.store_end(id, &ending).await {
            Ok(end) => end,
            Err(error) => {
                self.unstored = Some((id, ending, changed));
                return Err(error.into());
            }
        };
        match end {
            None => {}
            Some(end) => {
                if end != ItemEnd::GoesOn {
                    self.tries.remove(&id);
                }
                self.tell_end(id, end);
                if changed.list {
                    self.tell(CalendarNotice::Calendars);
                }
            }
        }
        self.stored();
        Ok(Done::Changed(changed))
    }

    /// `None`: it is asked for again.
    async fn store_end(
        &mut self,
        id: ItemChangeId,
        ending: &Ending,
    ) -> Result<Option<ItemEnd>, StoreError> {
        let now = (self.clock)();
        match ending {
            Ending::Answered(outcome, after) => {
                let end = self.answered(id, outcome, after.as_deref(), now).await?;
                Ok(Some(end))
            }
            Ending::Failed(problem) => {
                self.store.item_change_failed(id, problem.clone()).await?;
                Ok(Some(ItemEnd::Failed))
            }
            Ending::TakenBack(problem) => {
                let store = &self.store;
                store.item_change_taken_back(id, problem.clone()).await?;
                Ok(Some(ItemEnd::Failed))
            }
            // Only a refusal of the first try is one, and that was made here.
            Ending::Question(problem) => {
                self.store
                    .item_change_not_sent(id, (*problem).to_owned())
                    .await?;
                Ok(Some(ItemEnd::Question))
            }
            Ending::Again {
                problem,
                is_about_it,
                is_doubted,
                pace,
                at_least,
            } => {
                let tries = self.tries.get(&id).map_or(1, |tries| tries + 1);
                let wait = match pace {
                    Pace::WithTheAccount => Duration::ZERO,
                    Pace::Soon => self.config.offline_backoff.wait(tries, jitter()),
                    Pace::Later => self.config.backoff.wait(tries, jitter()),
                };
                let wait = wait.max(*at_least).min(LONGEST_WAIT);
                let wait = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
                let retry_at = Timestamp::from_unix_millis(now.unix_millis().saturating_add(wait));
                let (store, why) = (&self.store, Some(problem.clone()));
                let state = if *is_doubted {
                    let again = store.item_change_doubted(id, retry_at, why, *is_about_it);
                    again.await?
                } else {
                    let again = store.item_change_again(id, retry_at, why, *is_about_it);
                    again.await?
                };
                self.tries.insert(id, tries);
                Ok(match state {
                    Some(ItemState::Failed) => Some(ItemEnd::Failed),
                    // An earlier try may have been the one that people heard of.
                    Some(ItemState::Question) => Some(ItemEnd::Question),
                    _ => None,
                })
            }
        }
    }

    /// Plans a cut or a move again, as the event became another one since the user agreed to it: by a change of theirs that was made
    /// first. Whatever would be lost now is asked about.
    async fn plan(
        &mut self,
        item: &ItemToAsk,
        into: Option<&Calendars<M, G>>,
    ) -> Result<Done, Trouble> {
        let planned = match self.planned(item, into).await {
            Ok(planned) => planned,
            Err(Trouble::Provider(error)) => {
                let mut changed = Changed::default();
                // Waiting does not change what the other account's organisation forbids.
                let is_forbidden =
                    into.is_some() && matches!(fault(&error, false), Fault::Blocked { .. });
                if error.refusal().is_some() || is_forbidden {
                    // Nothing was asked for, so nothing is open.
                    self.stopped(item.id, ItemEnd::Failed, &problem(&error))
                        .await?;
                    return Ok(Done::Changed(changed));
                }
                let wait = error.retry_after().unwrap_or_default();
                self.pass_over_for(item.id, wait.clamp(PASSED_OVER, LONGEST_WAIT));
                changed.list = error.kind() == ErrorKind::NotFound;
                changed.fault = into.is_none().then(|| self.is_refused(&error, false));
                return Ok(Done::Changed(changed));
            }
            Err(trouble) => return Err(trouble),
        };
        self.storing();
        match planned {
            Planned::As(kept) => {
                if self.store.plan_item_change(item.id, kept).await? == ItemEnd::Question {
                    let id = item.id;
                    let end = ItemEnd::Question;
                    self.tell_end(id, end);
                    self.stored();
                }
            }
            Planned::Asks(problem) => self.stopped(item.id, ItemEnd::Question, problem).await?,
            Planned::Gone(problem) => self.stopped(item.id, ItemEnd::Failed, problem).await?,
            // Somebody changes it all the time.
            Planned::Later => self.pass_over(item.id),
        }
        Ok(Done::Changed(Changed::default()))
    }

    async fn stopped(
        &mut self,
        id: ItemChangeId,
        end: ItemEnd,
        problem: &str,
    ) -> Result<(), StoreError> {
        let problem = problem.to_owned();
        if end == ItemEnd::Question {
            self.store.item_change_question(id, problem).await?;
        } else {
            self.store.item_change_failed(id, problem).await?;
        }
        self.tell_end(id, end);
        self.stored();
        Ok(())
    }

    async fn planned(
        &self,
        item: &ItemToAsk,
        into: Option<&Calendars<M, G>>,
    ) -> Result<Planned, Trouble> {
        let (Some(calendar), Some(event)) = (item.calendar, event_of(&item.call)) else {
            return Ok(Planned::Gone(GONE));
        };
        // As it is now: the store may be behind.
        let news = self.read_event(calendar, &event).await?;
        let kept = news.into_iter().find_map(|news| match news {
            EventNews::Event(stored)
                if stored.event.id == event && stored.event.key().is_none() =>
            {
                stored.kept
            }
            _ => None,
        });
        let Some(kept) = kept else {
            let is_known = self.known.contains_key(&calendar);
            return Ok(Planned::Gone(if is_known { GONE } else { CALENDAR_GONE }));
        };
        match &item.call {
            ItemCall::Move(call) => {
                let start = self
                    .calendars
                    .plan_move(&call.from, &kept, &call.to, into)
                    .await?;
                Ok(match start {
                    MoveStart::Ready(plan) if plan.has_to_be_asked() => {
                        Planned::Asks(LOSES_SOMETHING)
                    }
                    MoveStart::Ready(plan) => Planned::As(plan.kept),
                    MoveStart::ChangedElsewhere(_) => Planned::Later,
                    MoveStart::Gone => Planned::Gone(GONE),
                })
            }
            ItemCall::Event(EventCall {
                calendar,
                work: work @ (EventWork::Cut { seen, .. } | EventWork::End { seen }),
                ..
            }) => {
                let Some(key) = seen.occurrence else {
                    return Ok(Planned::Gone(GONE));
                };
                let wish = match work {
                    EventWork::Cut { wish, .. } => Some(&**wish),
                    _ => None,
                };
                let start = self.calendars.plan_cut(calendar, &kept, key, wish).await?;
                if let (CutStart::Cut(plan), Some(id)) = (&start, item.calendar)
                    && !plan.later.is_empty()
                {
                    // The store compares them with what the user saw.
                    self.storing();
                    self.store.put_read_event(id, plan.later.clone()).await?;
                    self.stored();
                }
                Ok(match start {
                    CutStart::Cut(plan) if !plan.losses.is_empty() => {
                        Planned::Asks(LOSES_SOMETHING)
                    }
                    CutStart::Cut(plan) => Planned::As(plan.kept),
                    CutStart::Whole(_) => Planned::Asks(WHOLE_SERIES),
                    CutStart::ChangedElsewhere(_) => Planned::Later,
                    CutStart::Gone => Planned::Gone(GONE),
                })
            }
            // Nothing else has a plan.
            _ => Ok(Planned::Later),
        }
    }
}

/// What planning a change again came to.
enum Planned {
    As(Kept),
    Asks(&'static str),
    Gone(&'static str),
    Later,
}

/// Whether this is the first time any server is asked for it. That is the store's word ([`AskedItem::last_at`]): nothing here decides it.
fn attempt(asked: &AskedItem) -> Attempt {
    if asked.last_at.is_none() {
        Attempt::First
    } else {
        Attempt::Again
    }
}

/// The event a call is about, by the server's id.
fn event_of(call: &ItemCall) -> Option<RemoteId> {
    match call {
        ItemCall::Event(call) => call.work.seen().map(|seen| seen.id.clone()),
        ItemCall::Move(call) => Some(call.event.clone()),
        ItemCall::Calendar(_) | ItemCall::Contact(_) => None,
    }
}

/// Whether no server has it yet.
fn is_new(id: &RemoteId) -> bool {
    id.as_str().starts_with("new:")
}

fn has(window: &CalendarWindow, look: Span) -> bool {
    window.from <= look.from && look.until <= window.until
}

fn page_of(round: CalendarRound) -> CalendarPage {
    CalendarPage {
        news: round.news,
        cursor: round.cursor.as_str().to_owned(),
        is_full: round.is_full,
        begins: round.begins,
        unnamed: round.unnamed,
        has_more: round.has_more,
        stuck: round.stuck,
    }
}

/// The other engine asks for the rest.
fn is_own(item: &WaitingItem, account: AccountId) -> bool {
    item.account == account && !matches!(item.call, ItemCall::Contact(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_that_comes_no_further_is_noticed() {
        let cursor = |text: &str| Cursor::from_stored(text.to_owned());
        let mut round = Round::default();
        assert!(round.goes_on(&cursor("1")));
        assert!(round.goes_on(&cursor("2")));
        assert!(!round.goes_on(&cursor("2")));
        let mut round = Round::default();
        let mut pages = 1;
        while round.goes_on(&cursor(&pages.to_string())) {
            pages += 1;
        }
        assert_eq!(pages, MOST_PAGES);
    }

    #[test]
    fn what_was_tried_least_is_read_first() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        let tried = |failures, not_before| Tried {
            failures,
            not_before,
        };
        let mut reads = HashMap::from([
            ("broken", tried(3, now)),
            ("once", tried(1, now)),
            ("waits", tried(1, later)),
        ]);
        let all = ["broken", "waits", "once", "new"];
        assert_eq!(next_to_read(&all, &reads, now), Some("new"));
        assert_eq!(next_to_read(&all[..3], &reads, now), Some("once"));
        assert_eq!(next_to_read(&all[..2], &reads, now), Some("broken"));
        reads.insert("broken", tried(4, later));
        assert_eq!(next_to_read(&all[..2], &reads, now), None);
        assert_eq!(next_to_read(&all[..2], &reads, later), Some("waits"));
    }
}
