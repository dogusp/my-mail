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
//! **The rest of a long answer.** Where a server gives its answer in parts, the next one is asked for when somebody looks at rows it
//! can have a place among, and not before: most people never scroll that far. What an account gave stays when a later part of it fails.
//!
//! **Current.** When something is written to the database (mail comes, is read, is indexed) the search
//! is done again a moment later, and told only when something in it is different.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use my_mail_model::{AccountId, MessageId, ServerId, Timestamp};
use my_mail_search::{Calendar, Field, Highlighter, Query};
use my_mail_store::{
    FoundPerson, MAX_FOUND, MailQuery, SNIPPET_CHARS, Searched, Store, StoreError,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::filters::{SearchFilter, clear_filter};
use super::server::{self, Answer, CanAsk, Hit, Plan, Rest};
use super::view::{
    Choices, ChoicesOf, InsideEncrypted, MAX_ROWS, ResultKey, ResultRow, SearchCommand,
    SearchEvent, SearchId, SearchRequest, SearchResults, ServerMessage, ServerSearch,
};
use super::{Input, Pace, Parts, indexer, inside};
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::{Problem, ProblemReason};
use crate::{Event, Settings};

/// How many people stand over the messages, and how many the "From" filter offers.
const MOST_PEOPLE: usize = 8;

/// How many folders the "Folder" filter offers.
const MOST_FOLDERS: usize = 20;

/// The next part of an answer is asked for when it can begin this near to the rows that are looked at.
const NEAR: usize = 50;

/// The most one account's server is asked for: as much as Microsoft gives of itself.
const MOST_HITS: usize = 1_000;

/// The most parts of one answer. With filters no server knows most of what it gives is left out, and it is not asked for ever.
const MOST_PARTS: u32 = 20;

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
    /// Whether encrypted mail is found by its text, as of the switching with this number; and whether that was switched, not only asked.
    Inside(u64, InsideEncrypted, bool),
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
struct Asked {
    /// What it is asked by: the rest of an answer belongs to the question.
    plan: Arc<Plan>,
    hits: Vec<Arc<Hit>>,
    /// There is more that is not to be had.
    cut: bool,
    /// What can still be asked for; `None` with a failure means from the beginning.
    rest: Option<Rest>,
    parts: u32,
    stands: Stands,
}

enum Stands {
    Asking,
    Answered,
    Failed(Problem),
}

impl Asked {
    /// Takes a part of the answer, or why there was none.
    fn take(&mut self, result: Result<Answer, Problem>) {
        match result {
            Ok(answer) => {
                let known: HashSet<ServerId> = self
                    .hits
                    .iter()
                    .map(|hit| hit.message.server_id.clone())
                    .collect();
                let new = answer.hits.into_iter();
                self.hits.extend(
                    new.filter(|hit| !known.contains(&hit.message.server_id))
                        .map(Arc::new),
                );
                self.parts += 1;
                self.cut |= answer.cut;
                self.rest = answer.rest;
                if self.hits.len() >= MOST_HITS || self.parts >= MOST_PARTS {
                    self.cut |= self.rest.take().is_some();
                }
                self.stands = Stands::Answered;
            }
            Err(problem) => {
                let goes_on = matches!(
                    problem.reason,
                    ProblemReason::Offline
                        | ProblemReason::Busy
                        | ProblemReason::NoAnswer
                        | ProblemReason::SignInAgain
                        | ProblemReason::KeyringLocked
                );
                if !goes_on {
                    // The place where it was may be what the server does not know any more.
                    self.rest = None;
                    self.parts = 0;
                }
                self.stands = Stands::Failed(problem);
            }
        }
    }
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
    /// How often it was switched whether encrypted mail is found by its text: what an older one came to is not told.
    switched: u64,
    /// What was kept for that is being deleted.
    is_leaving: bool,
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
            switched: 0,
            is_leaving: false,
            keeping: JoinSet::new(),
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        let mut indexer = JoinSet::new();
        indexer.spawn(indexer::run(self.store.clone(), self.pace.indexer));
        if inside::state(&self.store).await == InsideEncrypted::Leaving {
            // My-mail was closed before everything was deleted.
            self.find_inside(false);
        }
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
                    // Somebody may have looked at rows near the end meanwhile.
                    self.go_on();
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
                    if self.go_on() {
                        self.tell();
                    }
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
                self.keeping.spawn(async move {
                    Done::Recents(store.recent_searches(Searched::Mail).await)
                });
            }
            SearchCommand::ForgetRecent(text) => self.forget(Some(text)),
            SearchCommand::ClearRecents => self.forget(None),
            SearchCommand::QueryInsideEncrypted => {
                let (store, number) = (self.store.clone(), self.switched);
                let is_leaving = self.is_leaving;
                self.work.spawn(async move {
                    let state = match inside::state(&store).await {
                        // It was tried, and nobody is at it.
                        InsideEncrypted::Leaving if !is_leaving => InsideEncrypted::NotLeft,
                        state => state,
                    };
                    Done::Inside(number, state, false)
                });
            }
            SearchCommand::FindInsideEncrypted(is_on) => self.find_inside(is_on),
        }
    }

    /// Switches it. What is deleted for it can take a while in a large index: quitting doesn't wait for that, and the next start goes on.
    fn find_inside(&mut self, is_on: bool) {
        self.switched += 1;
        self.is_leaving = !is_on;
        let (store, number) = (self.store.clone(), self.switched);
        if !is_on {
            self.emit(SearchEvent::InsideEncrypted(InsideEncrypted::Leaving));
        }
        self.work.spawn(async move {
            let state = if is_on {
                inside::switch_on(&store).await
            } else {
                inside::switch_off(&store).await
            };
            Done::Inside(number, state, true)
        });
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
            .spawn(async move { Done::Recents(store.forget_searches(Searched::Mail, only).await) });
    }

    /// Keeps the search among the recent ones, if it found anything.
    fn remember(&mut self) {
        let Some(search) = &self.search else { return };
        let found =
            |told: &SearchResults| told.here > 0 || told.on_server > 0 || !told.people.is_empty();
        if search.told.as_ref().is_some_and(found) {
            let (store, text) = (self.store.clone(), search.request.text.clone());
            self.keeping.spawn(async move {
                Done::Recents(store.remember_search(Searched::Mail, text).await)
            });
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
        let (mailboxes, clients) = (self.mailboxes.borrow().clone(), self.clients.clone());
        // Without a client nobody knows: it is asked, and why that fails is told.
        let can_ask: CanAsk = Box::new(move |account, search| {
            let mailbox = mailboxes.iter().find(|(id, _)| *id == account);
            mailbox
                .and_then(|(_, mailbox)| clients.mailbox(account, mailbox).ok())
                .is_none_or(|client| client.can_search(search))
        });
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
                    plan: Plan::new(&store, query.query, query.calendar, can_ask).await?,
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
        let accounts: Vec<AccountId> = plan
            .accounts()
            .filter(|account| {
                let asked = search.asked.get(account);
                asked.is_none_or(|asked| matches!(asked.stands, Stands::Failed(_)))
            })
            .collect();
        for account in accounts {
            self.ask(account, &plan);
        }
    }

    /// Asks for more where the rows that are looked at come near to the end of what was given; whether anybody was asked.
    fn go_on(&mut self) -> bool {
        if *self.network.borrow() == Connectivity::Offline {
            return false;
        }
        let Some(search) = &self.search else {
            return false;
        };
        let wanted = search.wanted();
        let plan = search.found.as_ref().and_then(|found| found.plan.clone());
        let Some(plan) = plan else { return false };
        for account in &wanted {
            self.ask(*account, &plan);
        }
        !wanted.is_empty()
    }

    /// Asks one account's server for what it has not given yet, all of it with `plan` when it was not asked before.
    fn ask(&mut self, account: AccountId, plan: &Arc<Plan>) {
        let mailbox = self.mailbox(account);
        let Some(search) = &mut self.search else {
            return;
        };
        let asked = search.asked.entry(account).or_insert_with(|| Asked {
            plan: Arc::clone(plan),
            hits: Vec::new(),
            cut: false,
            rest: None,
            parts: 0,
            stands: Stands::Asking,
        });
        let Some(mailbox) = mailbox else {
            asked.stands = Stands::Failed(Problem::no_account());
            return;
        };
        asked.stands = Stands::Asking;
        let (id, patience) = (search.request.id, self.pace.patience);
        let (plan, rest, clients) = (
            Arc::clone(&asked.plan),
            asked.rest.clone(),
            self.clients.clone(),
        );
        let task = self.work.spawn(async move {
            let answer = plan.ask(clients, account, mailbox, rest, patience).await;
            Done::Server(id, account, answer)
        });
        search.tasks.add(task);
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
                let asked = self
                    .current(id)
                    .and_then(|search| search.asked.get_mut(&account));
                // The account may be gone by now.
                let Some(asked) = asked else { return };
                asked.take(result);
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
            Done::Inside(number, state, was_switched) => {
                if number == self.switched {
                    if was_switched {
                        // Whoever asked meanwhile is answered with this.
                        self.switched += 1;
                        self.is_leaving = false;
                    }
                    self.emit(SearchEvent::InsideEncrypted(state));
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
                self.go_on();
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
        let (places, _) = search.arrange(found);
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
        self.asked.values().flat_map(|asked| &asked.hits)
    }

    /// Whether it is known of all the server's messages which of them are here.
    fn is_looked_up(&self, found: &Found) -> bool {
        self.hits().all(|hit| {
            let key = (hit.account, hit.message.server_id.clone());
            found.stored.contains_key(&key)
        })
    }

    /// The accounts that have more, which can belong among the rows that are looked at or right after them.
    fn wanted(&self) -> Vec<AccountId> {
        let Some(found) = &self.found else {
            return Vec::new();
        };
        let open = |asked: &Asked| matches!(asked.stands, Stands::Answered) && asked.rest.is_some();
        if !self.asked.values().any(open) || !self.is_looked_up(found) {
            return Vec::new();
        }
        let (places, times) = self.arrange(found);
        let seen = match self.seen {
            Some((first, count)) => first as usize + count as usize + NEAR,
            // Nobody asks for rows where there are none.
            None if places.is_empty() => NEAR,
            None => return Vec::new(),
        };
        let here = places.len() - times.len();
        let is_near = |rest: &Rest| {
            let before = rest
                .reached
                .map_or(0, |reached| times.partition_point(|time| *time >= reached));
            here + before < seen
        };
        self.asked
            .iter()
            .filter(|(_, asked)| open(asked) && asked.rest.as_ref().is_some_and(is_near))
            .map(|(account, _)| *account)
            .collect()
    }

    /// The rows in order: what is here, then what only the server found, the newest first; and the dates of the second kind.
    fn arrange(&self, found: &Found) -> (Vec<Place>, Vec<Timestamp>) {
        let mut places: Vec<Place> = found.ids.iter().copied().map(Place::Here).collect();
        let mut times = Vec::new();
        let mut hits: Vec<&Arc<Hit>> = self.hits().collect();
        if hits.is_empty() {
            return (places, times);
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
            places.push(match found.stored.get(&key) {
                Some(Some(id)) if here.contains(id) => continue,
                Some(Some(id)) => Place::Here(*id),
                Some(None) => Place::OnServer(Arc::clone(hit)),
                // It came after this was begun: it is looked up now, and shown then.
                None => continue,
            });
            times.push(hit.message.received_at);
        }
        (places, times)
    }

    /// Where the server's search stands.
    fn server(&self, found: &Found, offline: bool) -> ServerSearch {
        let mut failed = Vec::new();
        let mut cut = Vec::new();
        let mut asking = Vec::new();
        let has_rows = !self.arrange(found).0.is_empty();
        for (account, asked) in &self.asked {
            match &asked.stands {
                Stands::Asking => asking.push(*account),
                Stands::Answered if asked.cut || (asked.rest.is_some() && !has_rows) => {
                    cut.push(*account);
                }
                Stands::Answered => {}
                Stands::Failed(problem) => failed.push((*account, problem.clone())),
            }
        }
        let all = || self.asked.keys().copied().collect();
        if !asking.is_empty() {
            ServerSearch::Searching { accounts: asking }
        } else if !self.is_looked_up(found) {
            ServerSearch::Searching { accounts: all() }
        } else if !self.asked.is_empty() {
            ServerSearch::Done {
                asked: all(),
                cut,
                failed,
                left_out: found
                    .plan
                    .as_ref()
                    .map_or_else(Vec::new, |plan| plan.left_out().to_vec()),
            }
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
    let client = clients
        .mailbox(account, mailbox)
        .map_err(|error| server::problem(&error, mailbox))?;
    let found = client
        .message(id)
        .await
        .map_err(|error| server::problem(&error.into_error(), mailbox))?
        .ok_or_else(Problem::not_found)?;
    let place = found.place.ok_or_else(Problem::not_found)?;
    let folders = store.folders(account).await.map_err(from_store)?;
    let folder = folders
        .into_iter()
        .find(|folder| place.is_in(folder))
        .ok_or_else(Problem::not_found)?;
    store
        .keep_found_message(account, folder.server_id, found.message)
        .await
        .map_err(from_store)?
        .ok_or_else(Problem::not_found)
}

#[cfg(test)]
mod tests {
    use super::super::tests::mail;
    use super::*;

    fn asked() -> Asked {
        Asked {
            plan: Arc::new(Plan::empty()),
            hits: Vec::new(),
            cut: false,
            rest: None,
            parts: 0,
            stands: Stands::Asking,
        }
    }

    fn answer(first: usize, count: usize, has_rest: bool) -> Answer {
        let account = AccountId::random();
        let hits = (first..first + count).map(|number| Hit {
            account,
            message: mail(&format!("m{number}"), 0, "Budget"),
            folder: None,
        });
        Answer {
            hits: hits.collect(),
            cut: false,
            rest: has_rest.then(Rest::anywhere),
        }
    }

    #[test]
    fn a_long_answer_ends_at_a_thousand_and_says_so() {
        for (last, has_rest, goes_on, cut) in [
            (99, true, true, false),
            (100, true, false, true),
            (100, false, false, false),
        ] {
            let mut asked = asked();
            asked.take(Ok(answer(0, MOST_HITS - 100, true)));
            asked.take(Ok(answer(MOST_HITS - 100, last, has_rest)));
            assert_eq!(
                (asked.hits.len(), asked.rest.is_some(), asked.cut),
                (MOST_HITS - 100 + last, goes_on, cut),
            );
        }
    }

    #[test]
    fn a_long_answer_ends_after_twenty_parts_and_says_so() {
        for (has_rest, cut) in [(true, true), (false, false)] {
            let mut asked = asked();
            for part in 1..MOST_PARTS {
                asked.take(Ok(answer(0, 1, true)));
                assert!(asked.rest.is_some() && !asked.cut, "{part}");
            }
            asked.take(Ok(answer(0, 1, has_rest)));
            assert!(asked.rest.is_none());
            assert_eq!((asked.cut, asked.hits.len()), (cut, 1));
        }
    }

    #[test]
    fn it_goes_on_where_it_was_unless_that_can_be_the_reason() {
        for (reason, goes_on) in [
            (ProblemReason::Offline, true),
            (ProblemReason::Busy, true),
            (ProblemReason::NoAnswer, true),
            (ProblemReason::SignInAgain, true),
            (ProblemReason::KeyringLocked, true),
            (ProblemReason::Unexpected, false),
            (ProblemReason::NotAllowed, false),
            (ProblemReason::NotFound, false),
        ] {
            let mut asked = asked();
            asked.take(Ok(answer(0, 3, true)));
            asked.take(Err(Problem {
                reason,
                ..Problem::slow()
            }));
            assert!(matches!(asked.stands, Stands::Failed(_)));
            assert_eq!(asked.hits.len(), 3, "{reason:?}");
            assert_eq!(asked.rest.is_some(), goes_on, "{reason:?}");
            assert_eq!(asked.parts, u32::from(goes_on), "{reason:?}");
        }
    }
}
