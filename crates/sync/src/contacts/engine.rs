//! The contacts' engine: one task per account that asks the plan what to do, does it, and tells its owner what changed.
//!
//! A page and where the next one begins are stored together, so an engine that stops at any moment goes on from there. A request
//! that reads is dropped when the engine stops or the network changes; one that writes is given a few seconds, and what is not known by
//! then is asked again after the next start.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_model::{AccountId, ContactId, ContactPlaceId, ItemChangeId, RemoteId, Timestamp};
use my_mail_provider::contacts::{
    Attempt, ContactError, ContactRefusal, ContactRound, Contacts, Cursor,
};
use my_mail_store::{
    ContactPage, ContactPlace, ItemCall, ItemEnd, ItemOutcome, ItemState, ItemToAsk, Store,
    StoreError, WaitingItem,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::ContactNotice;
use super::ending::{Ending, Pace, ending, fault, has_to_be_read};
use crate::agenda::Now;
use crate::at_rest::AtRest;
use crate::calendars::ending::Fault;
use crate::calendars::plan;
use crate::calendars::{CalendarConfig, CalendarStatus, Clock};
use crate::config::jitter;
use crate::status::{Connectivity, ProblemKind};

type Plan = plan::Plan<ContactPlaceId, ContactPlaceId>;
type Job = plan::Job<ContactPlaceId>;
type Done = plan::Done<ContactPlaceId, ContactPlaceId>;
type Changed = plan::Changed<ContactPlaceId>;
type Listed = plan::Listed<ContactPlaceId, ContactPlaceId>;

/// No round has so many pages.
const MOST_PAGES: u32 = 10_000;
/// So many contacts to be read are handed out at first.
const READ_AT_ONCE: u32 = 32;
/// So long a change that cannot be asked for yet is passed over.
const PASSED_OVER: Duration = Duration::from_mins(1);
/// Nothing is put off longer, whatever a server says: the store takes a later time for that of a clock that was set ahead.
const LONGEST_WAIT: Duration = Duration::from_hours(24);

/// Where the notices go, with the account they are about.
pub type ContactNotices = mpsc::UnboundedSender<(AccountId, ContactNotice)>;

/// What an engine works with.
pub struct ContactParts<M, G> {
    /// The account it is for.
    pub account: AccountId,
    /// Its contacts.
    pub contacts: Contacts<M, G>,
    /// Where everything is kept.
    pub store: Store,
    /// Whether the computer is online.
    pub network: watch::Receiver<Connectivity>,
    /// Who is told.
    pub notices: ContactNotices,
    /// The user has the contacts open ([`ContactEngine::look`]).
    pub is_open: bool,
    /// The account's contacts are shown. Otherwise only what the user changed before is still sent, and read
    /// what that needs.
    pub is_shown: bool,
    /// How often it asks and how long it waits: [`CalendarConfig::contacts`].
    pub config: CalendarConfig,
    /// The time: `Arc::new(Timestamp::now)`.
    pub clock: Clock,
}

impl<M, G> std::fmt::Debug for ContactParts<M, G> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ContactParts")
            .field("account", &self.account)
            .field("is_shown", &self.is_shown)
            .finish_non_exhaustive()
    }
}

/// A running engine. Dropping it stops it too, without waiting.
#[derive(Debug)]
pub struct ContactEngine {
    inputs: mpsc::UnboundedSender<Input>,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

#[derive(Debug)]
enum Input {
    Look(bool),
    Show(bool),
    Refresh,
    Changed,
    Woke,
}

impl ContactEngine {
    /// Starts the engine of one account on the current Tokio runtime. An account must not have two at once: stop the old one first.
    ///
    /// # Panics
    ///
    /// Outside a Tokio runtime.
    #[must_use]
    pub fn start<M, G>(parts: ContactParts<M, G>) -> Self
    where
        M: my_mail_graph::AccessTokens,
        G: my_mail_gmail::AccessTokens,
    {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let stop = CancellationToken::new();
        let task = tokio::spawn(run(parts, receiver, stop.clone()));
        Self { inputs, stop, task }
    }

    /// The user opened the contacts, or left them. What was not read for a minute is looked at when they are opened.
    pub fn look(&self, is_open: bool) {
        self.tell(Input::Look(is_open));
    }

    /// The account's contacts are shown from now on, or are not.
    pub fn show(&self, is_shown: bool) {
        self.tell(Input::Show(is_shown));
    }

    /// Reads everything now, whatever failed before. A pause the server asked for still holds.
    pub fn refresh(&self) {
        self.tell(Input::Refresh);
    }

    /// The user changed something: it is in the store, and to be sent when its time comes.
    pub fn changed(&self) {
        self.tell(Input::Changed);
    }

    /// The computer woke up, or its clock was set.
    pub fn woke(&self) {
        self.tell(Input::Woke);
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
            tracing::error!("an engine of contacts had failed");
        }
    }
}

impl Drop for ContactEngine {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

async fn run<M, G>(
    parts: ContactParts<M, G>,
    inputs: mpsc::UnboundedReceiver<Input>,
    stop: CancellationToken,
) where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    let ContactParts {
        account,
        contacts,
        store,
        mut network,
        notices,
        is_open,
        is_shown,
        config,
        clock,
    } = parts;
    let worker = Worker {
        account,
        contacts,
        store,
        notices: notices.clone(),
        config,
        is_open,
        is_shown,
        places: HashMap::new(),
        rounds: HashMap::new(),
        tries: HashMap::new(),
        at_rest: AtRest::default(),
        passed_over: HashMap::new(),
        reads: HashMap::new(),
        unstored: None,
        has_begun: false,
        is_storing: Arc::default(),
        stop: stop.clone(),
        clock: Arc::clone(&clock),
    };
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
    desk.run(worker).await;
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
    notices: ContactNotices,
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
                self.take(&input, &mut worker);
            }
            let turn = self.plan.next(read(&self.clock));
            self.tell_status();
            let goes_on = match turn {
                plan::Turn::Do(job) => self.work(&mut worker, job, &mut said).await,
                plan::Turn::Wait(until) => match self.listen(until).await {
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

    fn take<M, G>(&mut self, input: &Input, worker: &mut Worker<M, G>) {
        match input {
            Input::Look(is_open) => {
                worker.is_open = *is_open;
                self.plan.looks();
            }
            Input::Show(is_shown) => {
                let is_new = *is_shown && !worker.is_shown;
                worker.is_shown = *is_shown;
                self.plan.looks();
                if is_new {
                    self.plan.refresh();
                }
            }
            Input::Refresh => {
                worker.passed_over.clear();
                worker.reads.clear();
                self.plan.refresh();
            }
            Input::Changed => {
                worker.passed_over.clear();
                self.plan.changed();
            }
            Input::Woke => self.plan.woke(),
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
                .send((self.account, ContactNotice::Status(status)));
        }
    }
}

/// Why a job could not be done.
enum Trouble {
    Provider(ContactError),
    Store(StoreError),
    Fault(Fault),
}

impl From<ContactError> for Trouble {
    fn from(error: ContactError) -> Self {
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

/// When something that failed is tried again.
#[derive(Debug, Clone, Copy)]
struct Tried {
    failures: u32,
    not_before: Instant,
}

/// Which contacts are read whole.
enum Wanted {
    All,
    Only(HashSet<ContactId>),
}

impl Wanted {
    fn is_nobody(&self) -> bool {
        matches!(self, Self::Only(some) if some.is_empty())
    }

    fn has(&self, contact: ContactId) -> bool {
        match self {
            Self::All => true,
            Self::Only(some) => some.contains(&contact),
        }
    }
}

/// The engine's side towards the server and the store: does the jobs.
struct Worker<M, G> {
    account: AccountId,
    contacts: Contacts<M, G>,
    store: Store,
    notices: ContactNotices,
    config: CalendarConfig,
    is_open: bool,
    is_shown: bool,
    /// The address books there are.
    places: HashMap<ContactPlaceId, ContactPlace>,
    rounds: HashMap<ContactPlaceId, Round>,
    /// How often in a row a change did not reach the server.
    tries: HashMap<ItemChangeId, u32>,
    at_rest: AtRest,
    /// Changes that cannot be asked for yet.
    passed_over: HashMap<ItemChangeId, Instant>,
    reads: HashMap<ContactId, Tried>,
    /// What a call came to and could not be stored. Until it is, nothing else is asked for: the change is on its way for the store,
    /// and nobody else would put it back.
    unstored: Option<(ItemChangeId, Ending, Changed)>,
    /// What an earlier run was asking for was put back.
    has_begun: bool,
    /// Something is being stored: from then on the job is not given up.
    is_storing: Arc<AtomicBool>,
    stop: CancellationToken,
    clock: Clock,
}

impl<M, G> Worker<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    fn tell(&self, notice: ContactNotice) {
        let _ = self.notices.send((self.account, notice));
    }

    fn storing(&self) {
        self.is_storing.store(true, Ordering::SeqCst);
    }

    /// Does `job`. `None` when the engine is over: the store is closed, or the account gone.
    async fn perform(&mut self, job: Job) -> Option<Done> {
        let result = match job {
            Job::Windows => self.stored_places().await,
            Job::Changes => self.changes().await,
            Job::Page(place) => self.page(place).await,
            Job::List => self.list().await,
            Job::Event => self.contact().await,
        };
        let trouble = match result {
            Ok(done) => return Some(done),
            Err(trouble) => trouble,
        };
        let fault = match trouble {
            Trouble::Store(StoreError::Closed | StoreError::NotFound { .. }) => return None,
            Trouble::Store(error) => {
                tracing::warn!(%error, "contacts could not be stored");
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
    fn is_refused(&self, error: &ContactError, is_list: bool) -> Fault {
        tracing::debug!(%error, "a request about contacts failed");
        let fault = fault(error, is_list);
        if fault == Fault::SignInAgain {
            self.tell(ContactNotice::SignInAgain {
                claims: error.claims().map(str::to_owned),
            });
        }
        fault
    }

    // ----- Reading -----

    async fn stored_places(&mut self) -> Result<Done, Trouble> {
        self.storing();
        if !self.has_begun {
            // Before the first request: nobody waits for those answers any more.
            let open = self.store.contact_changes_after_start(self.account).await?;
            if open > 0 {
                tracing::info!(open, "changes to contacts are asked for again");
            }
            // What stopped before is known.
            let waiting = self.store.waiting_items().await?;
            let own = waiting.iter().filter(|item| is_own(item, self.account));
            self.at_rest.news(own);
            self.has_begun = true;
        }
        Ok(Done::Windows(self.known().await?))
    }

    /// The address books as they are stored.
    async fn known(&mut self) -> Result<Vec<Listed>, StoreError> {
        let mut own = self.store.contact_places().await?;
        own.retain(|place| place.account == self.account);
        let listed = own.iter().map(|place| Listed {
            window: place.id,
            calendar: place.id,
            is_main: true,
            is_hidden: false,
            is_seen: self.is_open,
            is_apart: false,
            is_whole: place.synced_at.is_none() || place.cursor.is_none(),
            synced_at: place.synced_at,
        });
        // Of an account that is switched off none is read.
        let listed = listed.filter(|_| self.is_shown).collect();
        self.places = own.into_iter().map(|place| (place.id, place)).collect();
        self.rounds.retain(|id, _| self.places.contains_key(id));
        Ok(listed)
    }

    async fn list(&mut self) -> Result<Done, Trouble> {
        if !self.is_shown {
            return Ok(Done::List(self.known().await?));
        }
        let known: Vec<RemoteId> = self
            .places
            .values()
            .map(|place| place.record.id.clone())
            .collect();
        let list = self.contacts.places(&known).await?;
        self.storing();
        if list.unreadable > 0 {
            tracing::warn!(count = list.unreadable, "address books could not be read");
        }
        let now = (self.clock)();
        self.store
            .put_contact_places(self.account, list.places, list.unreadable, now)
            .await?;
        let listed = self.known().await?;
        self.tell(ContactNotice::Contacts);
        Ok(Done::List(listed))
    }

    async fn page(&mut self, id: ContactPlaceId) -> Result<Done, Trouble> {
        let Some(place) = self.places.get(&id) else {
            return Ok(Done::NoWindow);
        };
        let cursor = place.cursor.clone().map(Cursor::from_stored);
        let round = self
            .contacts
            .round(&place.record.id, cursor.as_ref())
            .await?;
        if round.has_more && !self.rounds.entry(id).or_default().goes_on(&round.cursor) {
            // It is read from the start, but not at once: its pages were read for nothing.
            self.rounds.remove(&id);
            if let Some(place) = self.places.get_mut(&id) {
                place.cursor = None;
            }
            return Err(Trouble::Fault(Fault::One {
                kind: ProblemKind::Unexpected,
                details: "a round of changes that does not end".to_owned(),
            }));
        }
        if !round.stuck.is_empty() || round.unnamed > 0 {
            tracing::warn!(
                stuck = round.stuck.len(),
                unnamed = round.unnamed,
                "contacts could not be read"
            );
        }
        let (has_more, cursor) = (round.has_more, round.cursor.clone());
        let is_news = !round.news.is_empty() || !round.stuck.is_empty() || round.is_full;
        self.storing();
        let stored = self
            .store
            .apply_contact_page(id, page_of(round), (self.clock)());
        if !stored.await? {
            return Ok(Done::NoWindow);
        }
        if let Some(place) = self.places.get_mut(&id) {
            place.cursor = Some(cursor.as_str().to_owned());
        }
        if !has_more {
            self.rounds.remove(&id);
        }
        if is_news {
            self.tell(ContactNotice::Contacts);
        }
        Ok(Done::Page { has_more })
    }

    /// Which contacts are read. Of an account that is switched off only those a change waits for: it was made before, and what it goes with can
    /// be broken since.
    async fn wanted(&self) -> Result<Wanted, StoreError> {
        if self.is_shown {
            return Ok(Wanted::All);
        }
        let waiting = self.store.waiting_items().await?;
        let own = waiting
            .iter()
            .filter(|item| item.account == self.account)
            .filter_map(|item| item.contact);
        Ok(Wanted::Only(own.collect()))
    }

    /// Reads one contact whole.
    async fn contact(&mut self) -> Result<Done, Trouble> {
        let wanted = self.wanted().await?;
        if wanted.is_nobody() {
            return Ok(Done::NothingToRead(None));
        }
        let now = Instant::now();
        let mut most = READ_AT_ONCE;
        let own = loop {
            let all = self.store.contacts_to_read((self.clock)(), most).await?;
            let is_all = all.len() < most as usize;
            let own: Vec<_> = all
                .into_iter()
                .filter(|one| one.account == self.account && wanted.has(one.contact))
                .collect();
            // Those of others, and those that failed, must not stand before the rest.
            if is_all || own.iter().any(|one| !self.reads.contains_key(&one.contact)) {
                break own;
            }
            most = most.saturating_mul(4);
        };
        let there: HashSet<ContactId> = own.iter().map(|one| one.contact).collect();
        self.reads.retain(|contact, _| there.contains(contact));
        let tried = |one: ContactId| self.reads.get(&one);
        let due = own
            .iter()
            .filter(|one| tried(one.contact).is_none_or(|tried| tried.not_before <= now));
        let next = due.min_by_key(|one| tried(one.contact).map_or(0, |tried| tried.failures));
        let Some(one) = next else {
            let next = self.reads.values().map(|tried| tried.not_before).min();
            return Ok(Done::NothingToRead(next));
        };
        // Also when it is read: if it is asked for once more, the server says no more of it than it did.
        let failures = tried(one.contact).map_or(1, |tried| tried.failures + 1);
        let not_before = now + self.config.backoff.wait(failures, jitter());
        self.reads.insert(
            one.contact,
            Tried {
                failures,
                not_before,
            },
        );
        match self.read_contact(one.contact, &one.place, &one.id).await {
            Ok(()) => {
                // A change may have waited for just this.
                self.passed_over.clear();
                Ok(Done::Event)
            }
            Err(Trouble::Provider(error)) if !fault(&error, false).is_of_all() => {
                tracing::debug!(%error, "a contact could not be read");
                match fault(&error, false) {
                    // It may be about this one or about all: the next one waits too, longer each time.
                    failing @ Fault::Failing { .. } => Err(Trouble::Fault(failing)),
                    _ => Ok(Done::Event),
                }
            }
            Err(trouble) => {
                // That was not about this one.
                self.reads.remove(&one.contact);
                Err(trouble)
            }
        }
    }

    async fn read_contact(
        &self,
        contact: ContactId,
        place: &RemoteId,
        id: &RemoteId,
    ) -> Result<(), Trouble> {
        let news = self.contacts.contact(place, id).await?;
        self.storing();
        self.store
            .put_read_contact(contact, news, (self.clock)())
            .await?;
        self.tell(ContactNotice::Contacts);
        Ok(())
    }

    // ----- What the user changed -----

    async fn changes(&mut self) -> Result<Done, Trouble> {
        if let Some((id, ending, changed)) = self.unstored.take() {
            return self.end(id, ending, changed).await;
        }
        let (at, now) = ((self.clock)(), Instant::now());
        self.passed_over.retain(|_, until| *until > now);
        let items = self.store.contact_changes_to_ask(at).await?;
        let mine = items
            .into_iter()
            .find(|item| item.account == self.account && !self.passed_over.contains_key(&item.id));
        match mine {
            Some(item) => self.ask(&item).await,
            None => self.nothing_to_ask(at).await,
        }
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
            self.tell(ContactNotice::Contacts);
        }
        Ok(Done::NothingToAsk(next, count))
    }

    /// Tells how a change ended.
    fn tell_end(&mut self, id: ItemChangeId, end: ItemEnd) {
        self.at_rest.told(id, end);
        self.tell(ContactNotice::Change { id, end });
    }

    /// Asks the server for a change, and stores what it came to.
    async fn ask(&mut self, item: &ItemToAsk) -> Result<Done, Trouble> {
        if self.stop.is_cancelled() {
            return Ok(Done::NothingToAsk(None, 1));
        }
        let Some(asked) = self.store.ask_item_change(item.id, (self.clock)()).await? else {
            // Its text is lost and read again first, or it was not its turn after all.
            self.passed_over
                .insert(item.id, Instant::now() + PASSED_OVER);
            return Ok(Done::Changed(Changed::default()));
        };
        // Whether this is the first time is the store's word alone.
        let attempt = asked
            .last_at
            .map_or(Attempt::First, |last| Attempt::Again { last });
        let answer = match &asked.call {
            ItemCall::Contact(call) => {
                let kept = asked.kept.as_ref();
                self.contacts.write(call, kept, attempt).await
            }
            // The store gives none of these to this engine.
            _ => Err(ContactRefusal::Kept.into()),
        };
        let mut changed = Changed {
            calendar: item.place,
            ..Changed::default()
        };
        let ending = match answer {
            Ok(outcome) => ending(attempt, Ok(outcome)),
            Err(error) => {
                tracing::debug!(%error, "a change to contacts did not go through");
                let ending = ending(attempt, Err(&error));
                changed.list = error.kind() == my_mail_provider::ErrorKind::NotFound;
                changed.fault = Some(self.is_refused(&error, false));
                if has_to_be_read(&error) {
                    self.read_again(item).await;
                }
                ending
            }
        };
        self.end(item.id, ending, changed).await
    }

    /// Reads the contact a change is about once more. That it cannot be read now is no trouble: the change waits for the user anyway.
    async fn read_again(&self, item: &ItemToAsk) {
        let ItemCall::Contact(call) = &item.call else {
            return;
        };
        let Some(id) = call.work.seen() else {
            return;
        };
        let contact = match self.store.waiting_items().await {
            Ok(waiting) => waiting
                .into_iter()
                .find(|one| one.id == item.id)
                .and_then(|one| one.contact),
            Err(error) => {
                tracing::warn!(%error, "the changes that wait could not be read");
                None
            }
        };
        if let Some(contact) = contact
            && let Err(Trouble::Store(error)) = self.read_contact(contact, &call.place, id).await
        {
            tracing::warn!(%error, "a contact that was read again could not be stored");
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
        if let Some(end) = end {
            if end != ItemEnd::GoesOn {
                self.tries.remove(&id);
            }
            self.tell_end(id, end);
        }
        self.tell(ContactNotice::Contacts);
        Ok(Done::Changed(changed))
    }

    /// `None`: it is asked for again.
    async fn store_end(
        &mut self,
        id: ItemChangeId,
        ending: &Ending,
    ) -> Result<Option<ItemEnd>, StoreError> {
        let now = (self.clock)();
        let after = |wait: Duration| {
            let wait = i64::try_from(wait.min(LONGEST_WAIT).as_millis()).unwrap_or(i64::MAX);
            Timestamp::from_unix_millis(now.unix_millis().saturating_add(wait))
        };
        match ending {
            Ending::Answered(outcome) => {
                let outcome = ItemOutcome::Contact((**outcome).clone());
                let done = self.store.item_change_done(id, outcome, None, now);
                done.await.map(Some)
            }
            Ending::NotKnownYet { wait, last } => {
                self.store
                    .item_change_not_known_yet(id, after(*wait), *last)
                    .await?;
                Ok(None)
            }
            Ending::Failed(problem) => {
                self.store.item_change_failed(id, problem.clone()).await?;
                Ok(Some(ItemEnd::Failed))
            }
            // Only a refusal of the first try is one, and that was made here.
            Ending::Question(problem) => {
                let problem = (*problem).to_owned();
                self.store.item_change_not_sent(id, problem).await?;
                Ok(Some(ItemEnd::Question))
            }
            Ending::Again {
                problem,
                is_about_it,
                pace,
                at_least,
            } => {
                let tries = self.tries.get(&id).map_or(1, |tries| tries + 1);
                let wait = match pace {
                    Pace::WithTheAccount => Duration::ZERO,
                    Pace::Soon => self.config.offline_backoff.wait(tries, jitter()),
                    Pace::Later => self.config.backoff.wait(tries, jitter()),
                };
                let retry_at = after(wait.max(*at_least));
                let state = self
                    .store
                    .item_change_again(id, retry_at, Some(problem.clone()), *is_about_it)
                    .await?;
                self.tries.insert(id, tries);
                Ok((state == Some(ItemState::Failed)).then_some(ItemEnd::Failed))
            }
        }
    }
}

fn page_of(round: ContactRound) -> ContactPage {
    ContactPage {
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
    item.account == account && matches!(item.call, ItemCall::Contact(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_that_does_not_end_is_noticed() {
        let cursor = |text: &str| Cursor::from_stored(text.to_owned());
        let mut round = Round::default();
        assert!(round.goes_on(&cursor("a")) && round.goes_on(&cursor("b")));
        assert!(!round.goes_on(&cursor("b")));
        let mut round = Round::default();
        let ends = (1..=MOST_PAGES).find(|page| !round.goes_on(&cursor(&page.to_string())));
        assert_eq!(ends, Some(MOST_PAGES));
    }
}
