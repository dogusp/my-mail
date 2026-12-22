//! The hub of the search: one task that holds the search there is.
//!
//! **One search.** A new one takes the place of the last and stops all work for it: a query of the
//! database that runs is interrupted, a request to the server is dropped. What is told carries the
//! search's number, so nothing of an old one is ever taken for the new.
//!
//! **Rows.** What was found on this computer is a list of ids; what a row shows is read when somebody
//! looks at it. The server's messages stand after them. One that is here too stands once: in its place
//! among those of this computer, or, where its text is only at the server's, with the server's, but
//! as the stored message it is.
//!
//! **Current.** When something is written to the database (mail comes, is read, is indexed) the search
//! is done again a moment later, and told only when something in it is different.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use my_mail_graph::MessageId as GraphMessageId;
use my_mail_model::{AccountId, MessageId, ServerId, Timestamp};
use my_mail_search::{Calendar, Field, Highlighter, Query};
use my_mail_store::{FoundPerson, MAX_FOUND, MailQuery, SNIPPET_CHARS, Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::filters::{SearchFilter, clear_filter};
use super::server::{self, Answer, Hit, Plan};
use super::view::{
    Choices, ChoicesOf, MAX_ROWS, ResultKey, ResultRow, SearchCommand, SearchEvent, SearchId,
    SearchRequest, SearchResults, ServerMessage, ServerSearch,
};
use super::{Input, Pace, Parts, indexer};
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::Problem;
use crate::{Event, Settings};

/// How many people stand over the messages, and how many the "From" filter offers.
const MOST_PEOPLE: usize = 8;

/// How many folders the "Folder" filter offers.
const MOST_FOLDERS: usize = 20;

/// With fewer messages than this waiting for the index nothing is said of them: they are in it a moment
/// later, and mail that comes in would make every open search flicker.
const BACKLOG: u32 = 200;

/// Work that ran beside the hub, and what came of it.
enum Done {
    Found(SearchId, Result<Found, StoreError>),
    Rows(SearchId, Rows, Result<Option<Vec<ResultRow>>, StoreError>),
    Server(SearchId, AccountId, Result<Answer, Problem>),
    Opened(SearchId, ResultKey, Result<MessageId, Problem>),
    Choices(SearchId, Result<Choices, StoreError>),
    Recents(Result<Vec<String>, StoreError>),
}

/// What this computer has for a search.
struct Found {
    ids: Vec<MessageId>,
    people: Vec<FoundPerson>,
    oldest: Option<Timestamp>,
    waiting: u32,
    plan: Option<Arc<Plan>>,
    /// The server's messages that were known when this was begun, and which of them are here.
    stored: HashMap<(AccountId, ServerId), Option<MessageId>>,
}

/// A stretch of rows of some results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rows {
    revision: u64,
    first: u32,
    count: u32,
}

/// Where a row comes from.
#[derive(Clone, PartialEq, Eq)]
enum Place {
    Here(MessageId),
    OnServer(Arc<Hit>),
}

/// How far an account's server is.
enum Asked {
    Asking,
    Answered(Vec<Arc<Hit>>, bool),
    Failed(Problem),
}

/// Stops what runs for a search when the search is over.
#[derive(Default)]
struct Tasks(Vec<AbortHandle>);

impl Tasks {
    fn add(&mut self, task: AbortHandle) {
        self.0.retain(|task| !task.is_finished());
        self.0.push(task);
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

struct Search {
    request: SearchRequest,
    query: Query,
    marks: Highlighter,
    found: Option<Found>,
    asked: BTreeMap<AccountId, Asked>,
    /// The server is to be asked as soon as it is known what.
    ask_soon: bool,
    /// The rows, in order: those here and then those at the server's.
    places: Arc<Vec<Place>>,
    /// How many of them are the first kind.
    here: usize,
    told: Option<SearchResults>,
    revision: u64,
    /// The rows somebody looks at.
    seen: Option<(u32, u32)>,
    told_rows: Option<(Rows, Vec<ResultRow>)>,
    /// It is being searched here, and has to be again when that is done.
    finding: bool,
    again: bool,
    tasks: Tasks,
}

pub(super) struct Hub<M> {
    store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    settings: watch::Receiver<Settings>,
    written: watch::Receiver<u64>,
    pace: Pace,
    events: EventSink,
    search: Option<Search>,
    /// When the results are looked at again.
    refresh: Option<Instant>,
    work: JoinSet<Done>,
    /// Changes of the recent searches: these are finished, also when the application quits.
    keeping: JoinSet<Done>,
}

impl<M: Mailbox> Hub<M> {
    pub(super) fn new(parts: Parts<M>) -> Self {
        Self {
            written: parts.store.written(),
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            settings: parts.settings,
            pace: parts.pace,
            events: parts.events,
            search: None,
            refresh: None,
            work: JoinSet::new(),
            keeping: JoinSet::new(),
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        let mut indexer = JoinSet::new();
        indexer.spawn(indexer::run(self.store.clone(), self.pace.indexer));
        loop {
            let refresh = self.refresh;
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command),
                    Some(Input::Shutdown(reply)) => {
                        self.search = None;
                        indexer.shutdown().await;
                        self.work.shutdown().await;
                        while self.keeping.join_next().await.is_some() {}
                        let _ = reply.send(());
                        return;
                    }
                    None => return,
                },
                Some(done) = self.work.join_next(), if !self.work.is_empty() => self.ended(done),
                Some(done) = self.keeping.join_next(), if !self.keeping.is_empty() => {
                    self.ended(done);
                }
                Ok(()) = self.mailboxes.changed() => {
                    self.forget_accounts();
                    self.tell();
                }
                Ok(()) = self.network.changed() => {
                    self.tell();
                }
                Ok(()) = self.settings.changed() => {
                    self.tell();
                }
                Ok(()) = self.written.changed() => {
                    if self.search.is_some() && self.refresh.is_none() {
                        self.refresh = Some(Instant::now() + self.pace.refresh);
                    }
                }
                () = until(refresh) => {
                    self.refresh = None;
                    self.find();
                }
            }
        }
    }

    // ----- Commands -----

    fn command(&mut self, command: SearchCommand) {
        match command {
            SearchCommand::Search(request) => self.begin(request),
            SearchCommand::RequestRows {
                search,
                first,
                count,
            } => {
                if let Some(current) = self.current(search) {
                    current.seen = Some((first, count.min(MAX_ROWS)));
                    current.told_rows = None;
                    self.read_rows();
                }
            }
            SearchCommand::SearchServer { search } => {
                if let Some(current) = self.current(search) {
                    current.ask_soon = true;
                    self.ask_server();
                    self.tell();
                }
            }
            SearchCommand::Open { search, result } => self.open(search, result),
            SearchCommand::RequestChoices { search, of } => self.choices(search, of),
            SearchCommand::Close { search } => {
                if self.current(search).is_some() {
                    self.remember();
                    self.search = None;
                    self.refresh = None;
                }
            }
            SearchCommand::QueryRecents => {
                let store = self.store.clone();
                self.keeping
                    .spawn(async move { Done::Recents(store.recent_searches().await) });
            }
            SearchCommand::ForgetRecent(text) => self.forget(Some(text)),
            SearchCommand::ClearRecents => self.forget(None),
        }
    }

    /// The search with this number, if it is the one there is.
    fn current(&mut self, search: SearchId) -> Option<&mut Search> {
        self.search
            .as_mut()
            .filter(|current| current.request.id == search)
    }

    fn begin(&mut self, request: SearchRequest) {
        let query = Query::parse_with(&request.text, request.date_order);
        // What runs for the last one stops here.
        self.search = Some(Search {
            marks: Highlighter::new(&query),
            query,
            request,
            found: None,
            asked: BTreeMap::new(),
            ask_soon: false,
            places: Arc::default(),
            here: 0,
            told: None,
            revision: 0,
            seen: None,
            told_rows: None,
            finding: false,
            again: false,
            tasks: Tasks::default(),
        });
        self.refresh = None;
        self.find();
    }

    fn forget(&mut self, only: Option<String>) {
        let store = self.store.clone();
        self.keeping
            .spawn(async move { Done::Recents(store.forget_searches(only).await) });
    }

    /// Keeps the search among the recent ones, if it found anything.
    fn remember(&mut self) {
        let Some(search) = &self.search else { return };
        let found =
            |told: &SearchResults| told.here > 0 || told.on_server > 0 || !told.people.is_empty();
        if search.told.as_ref().is_some_and(found) {
            let (store, text) = (self.store.clone(), search.request.text.clone());
            self.keeping
                .spawn(async move { Done::Recents(store.remember_search(text).await) });
        }
    }

    fn open(&mut self, id: SearchId, result: ResultKey) {
        if self.current(id).is_none() {
            return;
        }
        self.remember();
        let (account, server_id) = match &result {
            ResultKey::Stored(message) => {
                let message = *message;
                self.emit(SearchEvent::Opened {
                    search: id,
                    result,
                    message,
                });
                return;
            }
            ResultKey::OnServer { account, id } => (*account, id.clone()),
        };
        let Some(mailbox) = self.mailbox(account) else {
            self.emit(SearchEvent::OpenFailed {
                search: id,
                result,
                problem: Problem::no_account(),
            });
            return;
        };
        let (store, clients) = (self.store.clone(), self.clients.clone());
        let task = self.work.spawn(async move {
            let opened = fetch(&store, &clients, account, &mailbox, &server_id).await;
            Done::Opened(id, result, opened)
        });
        self.belongs(task);
    }

    fn choices(&mut self, id: SearchId, of: ChoicesOf) {
        let Some(search) = self.current(id) else {
            return;
        };
        let filter = match of {
            ChoicesOf::From => SearchFilter::From,
            ChoicesOf::Folder => SearchFilter::Folder,
        };
        // What could be chosen in the place of what is.
        let text = clear_filter(&search.request.text, search.request.date_order, filter);
        let query = MailQuery {
            query: Query::parse_with(&text, search.request.date_order),
            calendar: Calendar::system(search.request.week_start),
        };
        let store = self.store.clone();
        let task = self.work.spawn(async move {
            let choices = match of {
                ChoicesOf::From => store
                    .senders_found(query, MOST_PEOPLE)
                    .await
                    .map(Choices::From),
                ChoicesOf::Folder => store
                    .folders_found(query, MOST_FOLDERS)
                    .await
                    .map(Choices::Folder),
            };
            Done::Choices(id, choices)
        });
        self.belongs(task);
    }

    // ----- Work -----

    /// Has a task end with the search.
    fn belongs(&mut self, task: AbortHandle) {
        match &mut self.search {
            Some(search) => search.tasks.add(task),
            None => task.abort(),
        }
    }

    fn mailbox(&self, account: AccountId) -> Option<M> {
        let mailboxes = self.mailboxes.borrow();
        let found = mailboxes.iter().find(|(id, _)| *id == account);
        found.map(|(_, mailbox)| mailbox.clone())
    }

    /// Searches this computer, for the first time or again.
    fn find(&mut self) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.finding {
            search.again = true;
            return;
        }
        search.finding = true;
        let (id, order) = (search.request.id, search.request.order);
        // Made each time: it can be another day by now.
        let query = MailQuery {
            query: search.query.clone(),
            calendar: Calendar::system(search.request.week_start),
        };
        let mut hits: BTreeMap<AccountId, Vec<ServerId>> = BTreeMap::new();
        for hit in search.hits() {
            let ids = hits.entry(hit.account).or_default();
            ids.push(hit.message.server_id.clone());
        }
        let store = self.store.clone();
        let task = self.work.spawn(async move {
            let found = async {
                let ids = store.find_messages(query.clone(), order, MAX_FOUND).await?;
                let people = store.find_people(query.clone(), MOST_PEOPLE).await?;
                let mut stored = HashMap::new();
                for (account, ids) in hits {
                    let here = store.stored_messages(account, ids.clone()).await?;
                    let here = ids.into_iter().zip(here);
                    stored.extend(here.map(|(id, here)| ((account, id), here)));
                }
                Ok(Found {
                    ids,
                    people,
                    oldest: store.oldest_indexed().await?,
                    waiting: store.waiting_to_be_indexed().await?,
                    plan: Plan::new(&store, query.query, query.calendar).await?,
                    stored,
                })
            };
            Done::Found(id, found.await)
        });
        self.belongs(task);
    }

    /// Asks the servers that are to be asked, once it is known what.
    fn ask_server(&mut self) {
        if *self.network.borrow() == Connectivity::Offline {
            if let Some(search) = &mut self.search {
                search.ask_soon = false;
            }
            return;
        }
        let Some(search) = &mut self.search else {
            return;
        };
        let Some(found) = &search.found else { return };
        if !std::mem::take(&mut search.ask_soon) {
            return;
        }
        let Some(plan) = found.plan.clone() else {
            return;
        };
        let id = search.request.id;
        let mailboxes = self.mailboxes.borrow().clone();
        for account in plan.accounts() {
            if matches!(
                search.asked.get(&account),
                Some(Asked::Asking | Asked::Answered(..))
            ) {
                continue;
            }
            let Some((_, mailbox)) = mailboxes.iter().find(|(id, _)| *id == account) else {
                search
                    .asked
                    .insert(account, Asked::Failed(Problem::no_account()));
                continue;
            };
            search.asked.insert(account, Asked::Asking);
            let (plan, clients, mailbox) =
                (Arc::clone(&plan), self.clients.clone(), mailbox.clone());
            let task = self.work.spawn(async move {
                Done::Server(id, account, plan.ask(clients, account, mailbox).await)
            });
            search.tasks.add(task);
        }
    }

    /// Reads the rows somebody looks at.
    fn read_rows(&mut self) {
        let Some(search) = &mut self.search else {
            return;
        };
        let Some((first, count)) = search.seen else {
            return;
        };
        let Some(told) = &search.told else {
            // The first results are not there yet; they are read with them.
            return;
        };
        let rows = Rows {
            revision: told.revision,
            first,
            count,
        };
        let places: Vec<Place> = search
            .places
            .iter()
            .skip(first as usize)
            .take(count as usize)
            .cloned()
            .collect();
        let (id, marks) = (search.request.id, search.marks.clone());
        let plan = search.found.as_ref().and_then(|found| found.plan.clone());
        let store = self.store.clone();
        let task = self
            .work
            .spawn(async move { Done::Rows(id, rows, shown(&store, &places, marks, plan).await) });
        search.tasks.add(task);
    }

    fn ended(&mut self, done: Result<Done, tokio::task::JoinError>) {
        let done = match done {
            Ok(done) => done,
            Err(error) => {
                if error.is_panic() {
                    tracing::error!("a part of a search failed");
                }
                return;
            }
        };
        match done {
            Done::Found(id, result) => self.found(id, result),
            Done::Rows(id, rows, result) => self.rows(id, rows, result),
            Done::Server(id, account, result) => {
                let Some(search) = self.current(id) else {
                    return;
                };
                let asked = match result {
                    Ok(answer) => {
                        Asked::Answered(answer.hits.into_iter().map(Arc::new).collect(), answer.cut)
                    }
                    Err(problem) => Asked::Failed(problem),
                };
                search.asked.insert(account, asked);
                // Which of them are here is looked up before they are shown.
                self.find();
            }
            Done::Opened(search, result, opened) => {
                if self.current(search).is_some() {
                    self.emit(match opened {
                        Ok(message) => SearchEvent::Opened {
                            search,
                            result,
                            message,
                        },
                        Err(problem) => SearchEvent::OpenFailed {
                            search,
                            result,
                            problem,
                        },
                    });
                }
            }
            Done::Choices(search, result) => {
                if self.current(search).is_some() {
                    self.emit(match result {
                        Ok(choices) => SearchEvent::Choices { search, choices },
                        Err(error) => failed(search, &error),
                    });
                }
            }
            Done::Recents(Ok(recents)) => self.emit(SearchEvent::Recents(recents)),
            Done::Recents(Err(error)) => {
                tracing::warn!(%error, "the recent searches could not be read or written");
            }
        }
    }

    fn found(&mut self, id: SearchId, result: Result<Found, StoreError>) {
        let Some(search) = self.current(id) else {
            return;
        };
        search.finding = false;
        let again = std::mem::take(&mut search.again);
        match result {
            Ok(found) => {
                search.found = Some(found);
                self.ask_server();
                if !self.tell() {
                    // No row is another one, but what one shows can be.
                    self.read_rows();
                }
            }
            Err(error) => {
                tracing::warn!(%error, "the stored mail could not be searched");
                self.emit(failed(id, &error));
            }
        }
        if again {
            self.find();
        }
    }

    fn rows(
        &mut self,
        id: SearchId,
        rows: Rows,
        result: Result<Option<Vec<ResultRow>>, StoreError>,
    ) {
        let Some(search) = self.current(id) else {
            return;
        };
        if search.told.as_ref().map(|told| told.revision) != Some(rows.revision)
            || search.seen != Some((rows.first, rows.count))
        {
            return;
        }
        match result {
            Ok(Some(shown)) => {
                if search.told_rows.as_ref() == Some(&(rows, shown.clone())) {
                    return;
                }
                search.told_rows = Some((rows, shown.clone()));
                self.emit(SearchEvent::Rows {
                    search: id,
                    revision: rows.revision,
                    first: rows.first,
                    rows: shown,
                });
            }
            // One of them is gone: the results are others now.
            Ok(None) => self.find(),
            Err(error) => {
                tracing::warn!(%error, "results could not be read");
                self.emit(failed(id, &error));
            }
        }
    }

    // ----- Telling -----

    fn emit(&self, event: SearchEvent) {
        self.events.emit(Event::Search(event));
    }

    /// Leaves out what the server said of accounts that are gone.
    fn forget_accounts(&mut self) {
        let mailboxes = self.mailboxes.borrow().clone();
        if let Some(search) = &mut self.search {
            search
                .asked
                .retain(|account, _| mailboxes.iter().any(|(id, _)| id == account));
        }
    }

    /// Tells the results when they are not what was told last, and then has the rows that are looked at
    /// read again if they are others; whether they are.
    fn tell(&mut self) -> bool {
        let offline = *self.network.borrow() == Connectivity::Offline;
        let kept_since = kept_since(*self.settings.borrow(), Timestamp::now());
        let Some(search) = &mut self.search else {
            return false;
        };
        let Some(found) = &search.found else {
            return false;
        };
        let places = search.arrange(found);
        let here = found.ids.len();
        if search.told.is_some() && (*search.places != places || search.here != here) {
            search.revision += 1;
        }
        let results = SearchResults {
            search: search.request.id,
            revision: search.revision,
            here: number(here),
            more_here: here >= MAX_FOUND as usize,
            on_server: number(places.len() - here),
            people: found.people.clone(),
            back_to: found
                .oldest
                .map(|oldest| kept_since.map_or(oldest, |since| since.max(oldest))),
            waiting: if found.waiting < BACKLOG {
                0
            } else {
                found.waiting
            },
            server: search.server(found, offline),
        };
        search.places = Arc::new(places);
        search.here = here;
        let before = search.told.replace(results.clone());
        if same(before.as_ref(), &results) {
            // Not worth an event: only the time went on.
            search.told = before;
            return false;
        }
        let moved = before.is_none_or(|before| before.revision != results.revision);
        self.emit(SearchEvent::Results(results));
        if moved {
            self.read_rows();
        }
        moved
    }
}

/// Whether both say the same. How far back texts are kept moves with the clock: a day is what is
/// shown of it.
fn same(before: Option<&SearchResults>, after: &SearchResults) -> bool {
    const DAY: i64 = 86_400_000;
    let Some(before) = before else { return false };
    let near = match (before.back_to, after.back_to) {
        (Some(one), Some(other)) => one.unix_millis().abs_diff(other.unix_millis()) < DAY as u64,
        (one, other) => one == other,
    };
    near && *before
        == SearchResults {
            back_to: before.back_to,
            ..after.clone()
        }
}

fn failed(search: SearchId, error: &StoreError) -> SearchEvent {
    SearchEvent::Failed {
        search,
        problem: Problem::from_store(error),
    }
}

fn number(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Since when the texts of messages are kept on this computer; `None` when all of them are.
fn kept_since(settings: Settings, now: Timestamp) -> Option<Timestamp> {
    let months = settings.keep_offline.months()?;
    let now = jiff::Timestamp::from_millisecond(now.unix_millis()).ok()?;
    let zoned = now.to_zoned_datetime(jiff::tz::TimeZone::system());
    let since = zoned
        .checked_sub(jiff::Span::new().try_months(months).ok()?)
        .ok()?;
    Some(Timestamp::from_unix_millis(
        since.timestamp().as_millisecond(),
    ))
}

async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time).await,
        None => std::future::pending().await,
    }
}

impl Search {
    fn hits(&self) -> impl Iterator<Item = &Arc<Hit>> {
        self.asked.values().flat_map(|asked| match asked {
            Asked::Answered(hits, _) => hits.as_slice(),
            Asked::Asking | Asked::Failed(_) => &[],
        })
    }

    /// The rows in order: what is here, then what only the server found, the newest first.
    fn arrange(&self, found: &Found) -> Vec<Place> {
        let mut places: Vec<Place> = found.ids.iter().copied().map(Place::Here).collect();
        let mut hits: Vec<&Arc<Hit>> = self.hits().collect();
        if hits.is_empty() {
            return places;
        }
        hits.sort_by(|one, other| {
            let time = |hit: &Hit| hit.message.received_at;
            let id = |hit: &Hit| (hit.account, hit.message.server_id.as_str().to_owned());
            time(other)
                .cmp(&time(one))
                .then_with(|| id(one).cmp(&id(other)))
        });
        let here: HashSet<MessageId> = found.ids.iter().copied().collect();
        for hit in hits {
            let key = (hit.account, hit.message.server_id.clone());
            match found.stored.get(&key) {
                Some(Some(id)) if here.contains(id) => {}
                Some(Some(id)) => places.push(Place::Here(*id)),
                Some(None) => places.push(Place::OnServer(Arc::clone(hit))),
                // It came after this was begun: it is looked up now, and shown then.
                None => {}
            }
        }
        places
    }

    /// Where the server's search stands.
    fn server(&self, found: &Found, offline: bool) -> ServerSearch {
        let mut failed = Vec::new();
        let mut cut = false;
        for (account, asked) in &self.asked {
            match asked {
                Asked::Asking => return ServerSearch::Searching,
                Asked::Answered(_, more) => cut |= more,
                Asked::Failed(problem) => failed.push((*account, problem.clone())),
            }
        }
        let is_looked_up = |hit: &Arc<Hit>| {
            let key = (hit.account, hit.message.server_id.clone());
            found.stored.contains_key(&key)
        };
        if !self.hits().all(is_looked_up) {
            ServerSearch::Searching
        } else if !self.asked.is_empty() {
            ServerSearch::Done { cut, failed }
        } else if found.plan.is_none() {
            ServerSearch::Unavailable
        } else if offline {
            ServerSearch::Offline
        } else {
            ServerSearch::Ready
        }
    }
}

/// What rows show; `None` when a message is no longer there.
async fn shown(
    store: &Store,
    places: &[Place],
    marks: Highlighter,
    plan: Option<Arc<Plan>>,
) -> Result<Option<Vec<ResultRow>>, StoreError> {
    let ids: Vec<MessageId> = places
        .iter()
        .filter_map(|place| match place {
            Place::Here(id) => Some(*id),
            Place::OnServer(_) => None,
        })
        .collect();
    let wanted = ids.len();
    let found = store.found_messages(ids, marks.clone()).await?;
    if found.len() != wanted {
        return Ok(None);
    }
    let mut found = found.into_iter();
    let mut rows = Vec::with_capacity(places.len());
    for place in places {
        match place {
            Place::Here(_) => rows.extend(found.next().map(Box::new).map(ResultRow::Stored)),
            Place::OnServer(hit) => {
                let folder = plan.as_ref().and_then(|plan| plan.folder(hit.folder));
                rows.push(ResultRow::OnServer(Box::new(ServerMessage {
                    account: hit.account,
                    folder: folder.map(|folder| (folder.name.clone(), folder.role)),
                    snippet: marks.snippet(
                        Field::Body,
                        hit.message.preview.as_str(),
                        SNIPPET_CHARS,
                    ),
                    message: hit.message.clone(),
                })));
            }
        }
    }
    Ok(Some(rows))
}

/// Fetches a message the server found and stores it, so that it can be read like any other.
async fn fetch<M: Mailbox>(
    store: &Store,
    clients: &Clients<M>,
    account: AccountId,
    mailbox: &M,
    id: &ServerId,
) -> Result<MessageId, Problem> {
    let from_store = |error: StoreError| {
        tracing::warn!(%error, "a message from the server's search could not be stored");
        Problem::from_store(&error)
    };
    // The sync may have brought it meanwhile.
    let here = store
        .stored_messages(account, vec![id.clone()])
        .await
        .map_err(from_store)?;
    if let Some(message) = here.into_iter().flatten().next() {
        return Ok(message);
    }
    let graph_id = GraphMessageId::from_stored(id.as_str()).ok_or_else(Problem::not_found)?;
    let client = clients
        .get(account, mailbox)
        .map_err(|error| server::problem(&error, mailbox))?;
    let record = client
        .fetch_message(&graph_id)
        .await
        .map_err(|error| server::problem(&error, mailbox))?
        .ok_or_else(Problem::not_found)?;
    let folder: ServerId = record
        .folder_id
        .as_ref()
        .and_then(|folder| folder.as_str().parse().ok())
        .ok_or_else(Problem::not_found)?;
    let message = my_mail_sync::remote_message(&record).ok_or_else(Problem::not_found)?;
    store
        .keep_found_message(account, folder, message)
        .await
        .map_err(from_store)?
        .ok_or_else(Problem::not_found)
}
