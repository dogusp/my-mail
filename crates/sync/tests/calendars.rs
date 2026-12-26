//! The calendars' engine with a real store, at each of the made-up servers the provider's own tests use: Microsoft Graph,
//! Google, and two `CalDAV` servers, one that tells people about meetings by itself and one that does not.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[allow(dead_code, reason = "the provider's tests use the rest")]
#[path = "../../provider/tests/calendars/gate.rs"]
mod gate;
#[path = "common/fake.rs"]
mod graph;
#[allow(dead_code, reason = "the provider's tests use the rest")]
#[path = "../../provider/tests/calendars/world.rs"]
mod world;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_model::{
    AccountId, AppRegistration, CalendarCall, CalendarId, CalendarWork, DisplayName, DraftId,
    EventCall, EventDraft, EventId, EventSeen, EventTime, EventWish, EventWork, IdentityKey, Kept,
    MoveCall, MoveStart, NewAccount, NewItemKey, OccurrenceKey, OccurrenceTime, RemoteId,
    RepeatEnd, RepeatOn, RepeatRule, Telling, Timestamp, Told, Weekday,
};
use my_mail_provider::calendar::Span;
use my_mail_store::{
    CHANGED_ELSEWHERE, ItemCall, ItemEnd, ItemOutcome, ItemState, ItemsAdded, NewItemChange,
    NewMeetingOrder, OpenEvent, Store, ViewRow, ViewSpan, WaitingItem, Waits,
};
use my_mail_sync::{
    Activity, Afterwards, Backoff, CalendarConfig, CalendarEngine, CalendarNotice, CalendarParts,
    Connectivity, GuestMails, HeldBack, LOSES_SOMETHING, OtherAccounts, Writing, Written,
};
use tempfile::TempDir;
use tokio::sync::{mpsc, watch};
use world::{BERLIN, Client, Fake, Mishap, World, Write, at, day, hour, key, spring, titled};

/// Generous: a busy CI machine.
const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Others {
    clients: Mutex<HashMap<AccountId, Client>>,
    changed: Mutex<Vec<AccountId>>,
}

impl Others {
    /// This account is signed in.
    fn knows(&self, account: AccountId, client: Client) {
        self.clients.lock().unwrap().insert(account, client);
    }
}

impl OtherAccounts<GraphTokens, GoogleTokens> for Others {
    fn calendars(&self, account: AccountId) -> Option<Client> {
        self.clients.lock().unwrap().get(&account).cloned()
    }

    fn changed(&self, account: AccountId) {
        self.changed.lock().unwrap().push(account);
    }
}

/// Writes a mail for every change that needs one: what is in it is the core's.
#[derive(Default)]
struct Letters {
    /// What it was asked to write about.
    asked: Mutex<Vec<Afterwards>>,
    queued: Mutex<Vec<DraftId>>,
    /// It cannot write any.
    is_broken: AtomicBool,
    /// It writes for an account nobody has.
    is_for_nobody: AtomicBool,
    /// So many people have no mail address.
    no_address: AtomicUsize,
    /// These get no mail by itself.
    held: Mutex<Option<HeldBack>>,
}

impl GuestMails for Letters {
    fn write<'a>(
        &'a self,
        account: AccountId,
        after: &'a Afterwards,
        _: &'a ItemOutcome,
    ) -> Writing<'a> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(after.clone());
            let account = if self.is_for_nobody.load(Ordering::SeqCst) {
                AccountId::random()
            } else {
                account
            };
            let mail = NewMeetingOrder {
                account,
                key: "a letter".to_owned(),
                fields: "{}".to_owned(),
                order: "a mail".to_owned(),
                reply: None,
                state: "queued:0".to_owned(),
                queued_at: at("2027-03-01T08:00:00Z"),
            };
            let written = Written {
                mails: vec![mail],
                no_address: self.no_address.load(Ordering::SeqCst),
                held: self.held.lock().unwrap().clone(),
            };
            (!self.is_broken.load(Ordering::SeqCst)).then_some(written)
        })
    }

    fn queued(&self, mails: Vec<DraftId>) {
        self.queued.lock().unwrap().extend(mails);
    }
}

type GraphTokens = Arc<graph::FakeTokens>;
type GoogleTokens = my_mail_google::fake::FakeTokens;

/// It is 1 March 2027, eight o'clock in London, and time passes.
fn clock() -> my_mail_sync::Clock {
    let start = std::time::Instant::now();
    Arc::new(move || {
        let passed = i64::try_from(start.elapsed().as_millis()).unwrap();
        Timestamp::from_unix_millis(at("2027-03-01T08:00:00Z").unix_millis() + passed)
    })
}

fn config() -> CalendarConfig {
    let mut config = CalendarConfig::default();
    config.soon = Duration::from_millis(20);
    config.changes_every = Duration::from_millis(200);
    config.stop_within = Duration::from_millis(300);
    config.backoff = Backoff {
        first: Duration::from_millis(20),
        longest: Duration::from_millis(100),
    };
    config.offline_backoff = config.backoff;
    config
}

/// Where everything of one computer is kept.
struct Home {
    store: Store,
    dir: TempDir,
}

impl Home {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        Self { store, dir }
    }

    /// Does something to the database behind the store's back.
    fn sql(&self, text: &str) {
        let connection = rusqlite::Connection::open(self.dir.path().join("mail.db")).unwrap();
        connection.busy_timeout(PATIENCE).unwrap();
        connection.execute_batch(text).unwrap();
    }
}

/// One account's engine with everything around it.
struct Bench {
    home: Arc<Home>,
    /// Another bench can stand before the same server.
    world: Arc<World>,
    account: AccountId,
    others: Arc<Others>,
    letters: Arc<Letters>,
    network: watch::Sender<Connectivity>,
    config: CalendarConfig,
    look: Option<Span>,
    zone: String,
    /// When the user does what they do. A server's file tells by it whose change it has.
    presses: Timestamp,
    engine: Option<CalendarEngine>,
    sender: mpsc::UnboundedSender<(AccountId, CalendarNotice)>,
    notices: mpsc::UnboundedReceiver<(AccountId, CalendarNotice)>,
    heard: Vec<CalendarNotice>,
}

impl Bench {
    async fn new(world: impl Into<Arc<World>>) -> Self {
        Self::at(Arc::new(Home::new().await), world, 1).await
    }

    async fn at(home: Arc<Home>, world: impl Into<Arc<World>>, number: u8) -> Self {
        let world = world.into();
        let person = format!("00000000-0000-0000-0000-0000000000{number:02}");
        let account = home
            .store
            .add_account(NewAccount::microsoft(
                IdentityKey {
                    tenant_id: "00000000-0000-0000-0000-0000000000aa".parse().unwrap(),
                    object_id: person.parse().unwrap(),
                },
                format!("me{number}@example.com").parse().unwrap(),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap()
            .id;
        if !world.is_microsoft() {
            // As an account of another provider would be: my-mail counts.
            home.sql(&format!(
                "UPDATE accounts SET provider = 'google', identity = id, access = 'gmail', kind = NULL, \
                 tenant_id = NULL, object_id = NULL WHERE id = '{account}'"
            ));
        }
        let (sender, notices) = mpsc::unbounded_channel();
        Self {
            home,
            world,
            account,
            others: Arc::default(),
            letters: Arc::default(),
            network: watch::Sender::new(Connectivity::Unknown),
            config: config(),
            look: None,
            zone: BERLIN.to_owned(),
            presses: at("2027-03-01T08:00:00Z"),
            engine: None,
            sender,
            notices,
            heard: Vec::new(),
        }
    }

    fn start(&mut self) {
        assert!(self.engine.is_none());
        self.engine = Some(CalendarEngine::start(CalendarParts {
            account: self.account,
            calendars: self.world.client.clone(),
            others: Arc::<Others>::clone(&self.others),
            mails: Arc::<Letters>::clone(&self.letters),
            store: self.home.store.clone(),
            network: self.network.subscribe(),
            notices: self.sender.clone(),
            zone: self.zone.clone(),
            look: self.look,
            config: self.config,
            clock: clock(),
        }));
    }

    /// A bench whose engine has read everything there is.
    async fn ready(world: impl Into<Arc<World>>) -> Self {
        let mut bench = Self::new(world).await;
        bench.start();
        bench.is_current().await;
        bench
    }

    fn engine(&self) -> &CalendarEngine {
        self.engine.as_ref().unwrap()
    }

    async fn stop(&mut self) {
        self.engine.take().unwrap().stop().await;
    }

    fn store(&self) -> &Store {
        &self.home.store
    }

    /// Waits for a notice, however many others come first.
    async fn hears(
        &mut self,
        what: &str,
        is_it: impl Fn(&CalendarNotice) -> bool,
    ) -> CalendarNotice {
        let name = self.world.name;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                let (account, notice) = self.notices.recv().await.unwrap();
                assert_eq!(account, self.account);
                self.heard.push(notice.clone());
                if is_it(&notice) {
                    return notice;
                }
            }
        });
        let Ok(found) = found.await else {
            panic!("{name}: {what} was not heard, but {:?}", self.heard);
        };
        found
    }

    async fn is_current(&mut self) {
        let is_it = |notice: &CalendarNotice| {
            matches!(notice, CalendarNotice::Status(status)
                if status.activity == Activity::UpToDate && status.synced_at.is_some())
        };
        self.hears("up to date", is_it).await;
    }

    /// Waits until everything was read once more, whatever of the user's still waits. The clock begins anew with each start of an
    /// engine, so the time can also be an earlier one.
    async fn is_read(&mut self) {
        let synced = |notice: &CalendarNotice| match notice {
            CalendarNotice::Status(status) => status.synced_at,
            _ => None,
        };
        self.catches_up();
        let before = self.heard.iter().filter_map(synced).next_back();
        let is_it = |notice: &CalendarNotice| synced(notice).is_some_and(|at| Some(at) != before);
        self.hears("read again", is_it).await;
    }

    /// Waits until it is known when everything takes place: until then the old times are shown.
    async fn is_counted(&self) {
        let is_so = tokio::time::timeout(PATIENCE, async {
            while !self.store().events_to_count(1).await.unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(is_so.await.is_ok(), "{}", self.world.name);
    }

    /// Waits until nothing of the user's waits any more.
    async fn is_all_sent(&self) {
        let is_so = tokio::time::timeout(PATIENCE, async {
            while !self.waiting().await.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let is_so = is_so.await.is_ok();
        assert!(is_so, "{}: {:?}", self.world.name, self.waiting().await);
    }

    /// Takes in what was told until now.
    fn catches_up(&mut self) {
        while let Ok((_, notice)) = self.notices.try_recv() {
            self.heard.push(notice);
        }
    }

    async fn ends(&mut self, expected: ItemEnd) {
        let is_it = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Change { end, .. } if *end != ItemEnd::GoesOn);
        let end = self.hears("the end of a change", is_it).await;
        let CalendarNotice::Change { end, .. } = end else {
            unreachable!()
        };
        let waiting = self.waiting().await;
        assert_eq!(end, expected, "{}: {waiting:?}", self.world.name);
    }

    /// Waits until the calendar shows this.
    async fn shows(&self, expected: &[&str]) {
        let mut lines = Vec::new();
        let is_so = tokio::time::timeout(PATIENCE, async {
            loop {
                lines = self.agenda().await;
                if lines == expected {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        if is_so.await.is_err() {
            let waiting = self.waiting().await;
            panic!(
                "{}: {lines:#?} instead of {expected:#?}, waiting {waiting:?}, heard {:?}",
                self.world.name, self.heard
            );
        }
    }

    async fn rows(&self) -> Vec<ViewRow> {
        let span = ViewSpan {
            from: spring().from,
            until: spring().until,
            first: day(3, 1),
            end: day(5, 1),
        };
        self.store().calendar_view(span).await.unwrap().rows
    }

    /// Day and hour in Berlin, and the title.
    async fn agenda(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.rows().await.iter().map(line).collect();
        lines.sort();
        lines
    }

    async fn waiting(&self) -> Vec<WaitingItem> {
        self.store().waiting_items().await.unwrap()
    }

    async fn calendar(&self) -> CalendarId {
        let all = self.store().calendars().await.unwrap();
        let mut own = all.iter().filter(|one| one.account == self.account);
        own.find(|one| one.record.calendar.id == self.world.calendar)
            .unwrap()
            .id
    }

    // ----- What the user does -----

    /// An event as it is stored: a series as the whole.
    async fn open(&self, title: &str) -> (EventId, OpenEvent) {
        let rows = self.rows().await;
        let row = rows.iter().find(|row| row.title.as_str() == title).unwrap();
        let open = self.store().open_event(row.event, None).await.unwrap();
        (row.event, open.unwrap())
    }

    fn call(&self, work: EventWork) -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: self.world.calendar.clone(),
            work,
            telling: Telling::Nobody,
            at: self.presses,
        })
    }

    /// Stores what the user did, and tells the engine. `undo` is how long Undo is offered.
    async fn does(&self, call: ItemCall, kept: Option<Kept>, undo: Duration) -> i64 {
        let change = NewItemChange {
            account: self.account,
            call,
            kept,
        };
        let undo = i64::try_from(undo.as_millis()).unwrap();
        let due = clock()().unix_millis() + undo;
        let due = (undo > 0).then(|| Timestamp::from_unix_millis(due));
        let added = self.store().add_item_changes(vec![change], due).await;
        let ItemsAdded::Step(step) = added.unwrap() else {
            panic!("{}: not added", self.world.name)
        };
        if let Some(engine) = &self.engine {
            engine.changed();
        }
        step
    }

    async fn creates(&self, time: EventTime, says: EventWish, undo: Duration) -> i64 {
        let work = EventWork::Create {
            key: new_key(),
            draft: Box::new(EventDraft { time, says }),
        };
        self.does(self.call(work), None, undo).await
    }

    async fn changes(&self, title: &str, wish: EventWish) {
        let (_, open) = self.open(title).await;
        let work = EventWork::Change {
            seen: EventSeen {
                id: open.event.id.clone(),
                occurrence: None,
            },
            wish: Box::new(wish),
            loses: Box::default(),
        };
        self.does(self.call(work), open.kept, Duration::ZERO).await;
    }
}

fn line(row: &ViewRow) -> String {
    let title = row.title.as_str();
    match row.time {
        OccurrenceTime::Timed(from, _) => {
            let from = jiff::Timestamp::from_millisecond(from.unix_millis()).unwrap();
            let zone = jiff::tz::TimeZone::get(BERLIN).unwrap();
            format!("{} {title}", zone.to_datetime(from).strftime("%m-%d %H:%M"))
        }
        OccurrenceTime::AllDay(first, _) => {
            let (_, month, day) = first.date();
            format!("{month:02}-{day:02} all day {title}")
        }
    }
}

fn new_key() -> NewItemKey {
    NewItemKey::random(at("2027-03-01T08:00:00Z"))
}

/// Every Monday, three times.
fn weekly(title: &str) -> EventWish {
    EventWish {
        repeats: Some(Some(RepeatRule {
            every: 1,
            on: RepeatOn::Weeks {
                days: [Weekday::Monday].into_iter().collect(),
                starts: Weekday::Monday,
            },
            ends: RepeatEnd::After(3),
        })),
        ..titled(title)
    }
}

// ----- Reading -----

#[tokio::test]
async fn a_calendar_is_read_and_kept_current() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::ready(world).await;
        bench.shows(&["03-16 13:00 Design review"]).await;
        let is_first = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if status.is_first_load);
        assert!(bench.heard.iter().any(is_first));
        // What others do is there after the next look, and after a mail about it at once.
        bench.world.rename_elsewhere(&id, "Review");
        bench.engine().meeting_mail();
        bench.shows(&["03-16 13:00 Review"]).await;
        // Also when the server does not remember where the last round ended.
        bench.world.rename_elsewhere(&id, "Drawings");
        bench.world.expire_cursors();
        bench.engine().refresh();
        bench.shows(&["03-16 13:00 Drawings"]).await;
        bench.world.delete_elsewhere(&id).await;
        bench.engine().refresh();
        bench.shows(&[]).await;
        bench.stop().await;
    }
}

/// The server forgot where the last round ended: it is read anew at once, and that is no trouble anybody hears of.
#[tokio::test]
async fn a_cursor_that_expired_is_no_trouble() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::ready(world).await;
        bench.catches_up();
        bench.heard.clear();
        bench.world.expire_cursors();
        bench.world.rename_elsewhere(&id, "Review");
        bench.engine().refresh();
        bench.shows(&["03-16 13:00 Review"]).await;
        bench.is_current().await;
        let is_trouble = |notice: &CalendarNotice| {
            matches!(notice, CalendarNotice::Status(status)
                if !matches!(status.activity, Activity::Syncing | Activity::UpToDate))
        };
        let trouble = bench.heard.iter().find(|one| is_trouble(one));
        assert_eq!(trouble, None, "{}", bench.world.name);
        bench.stop().await;
    }
}

/// The server says so also when it is asked from the start, or in the middle of a round: what is remembered of it goes, and all is read anew.
#[tokio::test]
async fn a_cursor_the_server_never_takes_is_forgotten() {
    let world = World::microsoft().await;
    let id = world.put_review(false);
    let mut bench = Bench::ready(world).await;
    let has_cursor = async |bench: &Bench| {
        let windows = bench.store().calendar_windows(bench.calendar().await).await;
        windows.unwrap().iter().any(|one| one.cursor.is_some())
    };
    assert!(has_cursor(&bench).await);
    let body = serde_json::json!({"error": {"code": "syncStateNotFound", "message": "A made-up message."}});
    let expired = wiremock::ResponseTemplate::new(410).set_body_json(body);
    // The client asks from the start by itself, once.
    let graph = bench.world.graph();
    graph.mailbox().fail("/calendarView/delta", 2, expired);
    bench.engine().refresh();
    let is_forgotten = tokio::time::timeout(PATIENCE, async {
        while has_cursor(&bench).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert!(is_forgotten.await.is_ok());
    // What was read stays, and what is there now is read when it answers.
    bench.shows(&["03-16 13:00 Design review"]).await;
    bench.world.rename_elsewhere(&id, "Review");
    bench.engine().refresh();
    bench.shows(&["03-16 13:00 Review"]).await;
    assert!(has_cursor(&bench).await);
    bench.stop().await;
}

/// The user's own calendar goes when the list no longer has it, and never because its events were not found.
#[tokio::test]
async fn an_own_calendar_whose_events_are_not_found_stays() {
    let world = World::google().await;
    world.put_review(false);
    let mut bench = Bench::ready(world).await;
    let gone = my_mail_google::fake::Fault::status(404, "notFound");
    google(&bench).fail("/events?", 100_000, gone);
    let calendars = bench.remotes().await;
    for _ in 0..6 {
        let before = google(&bench).asked().len();
        bench.engine().refresh();
        let is_asked = tokio::time::timeout(PATIENCE, async {
            loop {
                let asked = google(&bench).asked();
                let mut asked = asked[before..].iter();
                if asked.any(|one| one.line.contains("/events?"))
                    && asked.any(|one| one.line.contains("calendarList?"))
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        is_asked.await.unwrap();
    }
    assert_eq!(bench.remotes().await, calendars);
    bench.shows(&["03-16 13:00 Design review"]).await;
    google(&bench).mend();
    bench.engine().refresh();
    bench.is_current().await;
    bench.stop().await;
}

/// An earlier run's calendar is there at once, and it goes on where that one ended.
#[tokio::test]
async fn it_goes_on_after_a_start() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::ready(world).await;
        bench.stop().await;
        bench.world.rename_elsewhere(&id, "Review");
        bench.heard.clear();
        while bench.notices.try_recv().is_ok() {}
        bench.start();
        bench.shows(&["03-16 13:00 Review"]).await;
        bench.is_current().await;
        let is_first = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if status.is_first_load);
        assert_eq!(bench.heard.iter().filter(|one| is_first(one)).count(), 1);
        bench.stop().await;
    }
}

/// Where the server counts, what is further away is read when somebody looks there; elsewhere it is here already and only
/// counted.
#[tokio::test]
async fn looking_further_away_brings_it() {
    let far = Span {
        from: at("2029-03-01T00:00:00Z"),
        until: at("2029-04-01T00:00:00Z"),
    };
    let every_march = EventWish {
        repeats: Some(Some(RepeatRule {
            every: 1,
            on: RepeatOn::YearDay(3, 16),
            ends: RepeatEnd::Never,
        })),
        ..titled("Birthday")
    };
    for mut world in World::all().await {
        let made = world.create(hour(3, 16, 13), every_march.clone(), Telling::Nobody);
        made.await.unwrap();
        let bench = Bench::ready(world).await;
        let there = async || {
            let span = ViewSpan {
                from: far.from,
                until: far.until,
                first: my_mail_model::Day::new(2029, 3, 1).unwrap(),
                end: my_mail_model::Day::new(2029, 4, 1).unwrap(),
            };
            let view = bench.store().calendar_view(span).await.unwrap();
            (view.rows.len(), view.not_here.is_empty())
        };
        assert_eq!(there().await, (0, false), "{}", bench.world.name);
        bench.engine().look(Some(far));
        let is_there = tokio::time::timeout(PATIENCE, async {
            while there().await != (1, true) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(is_there.await.is_ok(), "{}", bench.world.name);
        // The main window is what it was.
        bench.shows(&["03-16 13:00 Birthday"]).await;
    }
}

/// A calendar that is gone at the server goes here too, and nothing else does.
#[tokio::test]
async fn a_calendar_that_is_gone_goes() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        let made = CalendarWork::Create {
            key: new_key(),
            name: "Garden".to_owned(),
            colour: None,
            known: bench.remotes().await,
        };
        bench.does(calendar_call(made), None, Duration::ZERO).await;
        bench.ends(ItemEnd::Over).await;
        bench.has_calendar("Garden", true).await;
        let id = bench.remote("Garden").await;
        let gone = my_mail_model::CalendarCall {
            work: CalendarWork::Delete { calendar: id },
            at: at("2027-03-01T08:00:00Z"),
        };
        // Somebody deletes it on another device.
        let client = bench.world.client.clone();
        let first = my_mail_provider::calendar::Attempt::First;
        client.write_calendar(&gone, first).await.unwrap();
        bench.engine().refresh();
        bench.has_calendar("Garden", false).await;
        assert!(!bench.remotes().await.is_empty(), "{}", bench.world.name);
    }
}

fn calendar_call(work: CalendarWork) -> ItemCall {
    ItemCall::Calendar(CalendarCall {
        work,
        at: at("2027-03-01T08:00:00Z"),
    })
}

impl Bench {
    async fn remotes(&self) -> Vec<RemoteId> {
        let all = self.store().calendars().await.unwrap();
        all.into_iter().map(|one| one.record.calendar.id).collect()
    }

    async fn remote(&self, name: &str) -> RemoteId {
        let all = self.store().calendars().await.unwrap();
        let mut all = all.into_iter().map(|one| one.record.calendar);
        all.find(|one| one.name == name).unwrap().id
    }

    async fn has_calendar(&self, name: &str, is_there: bool) {
        let becomes = tokio::time::timeout(PATIENCE, async {
            loop {
                let all = self.store().calendars().await.unwrap();
                if all.iter().any(|one| one.record.calendar.name == name) == is_there {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(
            becomes.await.is_ok(),
            "{}: {name} is there: {is_there} was expected, heard {:?}",
            self.world.name,
            self.heard
        );
    }
}

// ----- What the user changes -----

#[tokio::test]
async fn what_the_user_changes_reaches_the_server() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench
            .creates(hour(3, 16, 13), titled("Design review"), Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
        bench.changes("Design review", titled("Review")).await;
        bench.ends(ItemEnd::Over).await;
        bench.shows(&["03-16 13:00 Review"]).await;
        // The next round finds nothing else.
        bench.engine().refresh();
        bench.is_current().await;
        bench.shows(&["03-16 13:00 Review"]).await;
        let rows = bench.rows().await;
        assert!(
            rows.iter().all(|row| row.waits == Waits::Nothing),
            "{rows:?}"
        );
        assert_eq!(bench.waiting().await, []);
    }
}

/// Within its time Undo leaves no request behind, and after it the change goes out by itself.
#[tokio::test]
async fn nothing_is_asked_while_undo_is_offered() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        let before = bench.world.writes();
        let long = Duration::from_secs(600);
        let step = bench
            .creates(hour(3, 16, 13), titled("Design review"), long)
            .await;
        bench.shows(&["03-16 13:00 Design review"]).await;
        bench.engine().refresh();
        bench.is_read().await;
        assert!(bench.store().undo_item_step(step).await.unwrap());
        bench.engine().changed();
        bench.engine().refresh();
        bench.is_current().await;
        assert_eq!(bench.world.writes(), before, "{}", bench.world.name);
        bench.shows(&[]).await;
        let short = Duration::from_millis(100);
        bench.creates(hour(3, 17, 13), titled("Other"), short).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// An answer that is lost makes nothing twice, and neither does an engine that is stopped while it waits for one.
#[tokio::test]
async fn nothing_is_made_twice() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.world.next_write(Write::Create, Mishap::LostAnswer);
        bench
            .creates(hour(3, 16, 13), titled("Design review"), Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
        bench.shows(&["03-16 13:00 Design review"]).await;
        bench.stop().await;
    }
}

fn with_ben(title: &str) -> EventWish {
    EventWish {
        people: Some(vec![my_mail_model::Invitee {
            address: world::BEN.parse().unwrap(),
            name: "Ben".to_owned(),
            kind: my_mail_model::AttendeeKind::Required,
        }]),
        ..titled(title)
    }
}

impl Bench {
    /// The user invites Ben to something new.
    async fn invites(&self) {
        let ItemCall::Event(call) = self.call(EventWork::Create {
            key: new_key(),
            draft: Box::new(EventDraft {
                time: hour(3, 16, 13),
                says: with_ben("Design review"),
            }),
        }) else {
            unreachable!()
        };
        let telling = Telling::People;
        let call = ItemCall::Event(EventCall { telling, ..call });
        self.does(call, None, Duration::ZERO).await;
    }

    /// The mails to guests that are in the outbox.
    async fn letters(&self) -> Vec<DraftId> {
        let rows = self.store().drafts().await.unwrap();
        let mails = rows.iter().filter(|row| row.meeting.is_some());
        mails.map(|row| row.id).collect()
    }

    async fn left(&self) -> Vec<Afterwards> {
        let notices = self.store().item_notices().await.unwrap();
        let read = notices
            .iter()
            .map(|one| Afterwards::from_stored(&one.what).unwrap());
        read.collect()
    }
}

/// Where the server tells nobody, one mail goes into the outbox together with the change, and nothing is left to ask. Where it does,
/// there is none.
#[tokio::test]
async fn guests_the_server_does_not_tell_get_a_mail() {
    for world in World::all().await {
        let is_plain = world.name == "a plain server";
        let mut bench = Bench::ready(world).await;
        bench.invites().await;
        bench.ends(ItemEnd::Over).await;
        let mails = bench.letters().await;
        assert_eq!(mails.len(), usize::from(is_plain), "{}", bench.world.name);
        assert_eq!(*bench.letters.queued.lock().unwrap(), mails);
        assert_eq!(bench.left().await, []);
        let asked = bench.letters.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), usize::from(is_plain));
        if let Some(after) = asked.first() {
            assert_eq!(after.told, Told::ByMail);
            assert_eq!(after.me[0], format!("mailto:{}", bench.world.me));
        }
        // What only the user sees is no news.
        let own = EventWish {
            reminder: Some(Some(5)),
            ..EventWish::default()
        };
        bench.changes("Design review", own).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.letters().await, mails, "it was to tell nobody");
    }
}

/// The answer to any of the requests is lost, and my-mail is closed: after the next start Ben gets one mail, and no second one.
#[tokio::test]
async fn a_guest_gets_one_mail_whatever_is_cut_off() {
    for after in 0..5 {
        let mut bench = Bench::ready(World::dav(false).await).await;
        bench.world.cut_after(after, Mishap::LostAnswer);
        bench.invites().await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        bench.stop().await;
        bench.world.recover();
        bench.start();
        bench.is_all_sent().await;
        assert_eq!(bench.letters().await.len(), 1, "after {after}");
        assert_eq!(bench.world.count(), 1);
        bench.stop().await;
        bench.start();
        bench.is_current().await;
        assert_eq!(bench.letters().await.len(), 1);
    }
}

/// Whom no mail can reach is still to be said, also after a start; the others get theirs, once.
#[tokio::test]
async fn guests_without_an_address_are_left_to_say() {
    let mut bench = Bench::ready(World::dav(false).await).await;
    bench.letters.no_address.store(2, Ordering::SeqCst);
    bench.invites().await;
    bench.ends(ItemEnd::Over).await;
    assert_eq!(bench.letters().await.len(), 1);
    bench.stop().await;
    bench.start();
    bench.is_current().await;
    let left = bench.left().await;
    assert_eq!(left.len(), 1);
    assert_eq!((left[0].no_address, &left[0].told), (2, &Told::Nobody));
    assert_eq!(bench.letters().await.len(), 1);
    bench.stop().await;
}

/// The others get theirs, and whoever the user always encrypts to is still to be said after a start: nothing goes to them.
#[tokio::test]
async fn whoever_a_mail_is_held_back_from_is_left_to_ask_about() {
    let mut bench = Bench::ready(World::dav(false).await).await;
    let held = HeldBack {
        here: vec![my_mail_model::Mailbox {
            name: my_mail_model::DisplayName::new("Mateo Silva"),
            address: my_mail_model::ClaimedAddress::new("mateo@example.org"),
        }],
        there: Vec::new(),
        is_certain: true,
    };
    *bench.letters.held.lock().unwrap() = Some(held.clone());
    bench.letters.no_address.store(2, Ordering::SeqCst);
    bench.invites().await;
    bench.ends(ItemEnd::Over).await;
    assert_eq!(bench.letters().await.len(), 1);
    bench.stop().await;
    bench.start();
    bench.is_current().await;
    // Each has its own end: whoever has no address is no question.
    let left = bench.left().await;
    assert_eq!(left.len(), 2);
    assert_eq!((left[0].no_address, &left[0].held), (2, &None));
    assert_eq!((left[1].no_address, &left[1].held), (0, &Some(held)));
    assert_eq!(left[1].me[0], format!("mailto:{}", bench.world.me));
    assert_eq!(bench.letters().await.len(), 1);
    bench.stop().await;
}

/// The outcome cannot be stored for a while: neither can the mail, and then both are there once.
#[tokio::test]
async fn a_mail_waits_until_the_outcome_is_stored() {
    let mut bench = Bench::ready(World::dav(false).await).await;
    bench.home.sql(
        "CREATE TRIGGER broken BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT, 'broken'); END;",
    );
    bench.invites().await;
    let is_storage = |notice: &CalendarNotice| {
        matches!(notice, CalendarNotice::Status(status) if matches!(status.activity,
            Activity::Problem { kind: my_mail_sync::ProblemKind::Storage, .. }))
    };
    bench.hears("trouble with the store", is_storage).await;
    assert_eq!(bench.waiting().await.len(), 1);
    assert_eq!(bench.letters().await, []);
    assert_eq!(*bench.letters.queued.lock().unwrap(), []);
    let writes = bench.world.writes();
    bench.home.sql("DROP TRIGGER broken;");
    bench.ends(ItemEnd::Over).await;
    let mails = bench.letters().await;
    assert_eq!(mails.len(), 1);
    assert_eq!(*bench.letters.queued.lock().unwrap(), mails);
    assert_eq!(bench.world.writes(), writes, "it was made before");
}

/// The change is made though nobody can write the mail, and the user is to hear that nobody was told.
#[tokio::test]
async fn what_cannot_be_written_is_left_to_say() {
    for is_for_nobody in [false, true] {
        let mut bench = Bench::ready(World::dav(false).await).await;
        let letters = &bench.letters;
        letters.is_broken.store(!is_for_nobody, Ordering::SeqCst);
        letters.is_for_nobody.store(is_for_nobody, Ordering::SeqCst);
        bench.invites().await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.letters().await, []);
        assert_eq!(*bench.letters.queued.lock().unwrap(), []);
        let left = bench.left().await;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].told, Told::ByMail);
        assert_eq!(bench.world.count(), 1);
    }
}

/// The answer to any of its requests is lost, and then my-mail is closed. After the start the change is asked for as one that may
/// have been done.
async fn cut_off(which: usize, after: usize, is_event: bool) {
    let mut bench = Bench::ready(World::gated(which).await).await;
    let name = bench.world.name;
    bench.stop().await;
    if is_event {
        let time = hour(3, 16, 13);
        bench.creates(time, titled("Garden"), Duration::ZERO).await;
    } else {
        let made = CalendarWork::Create {
            key: new_key(),
            name: "Garden".to_owned(),
            colour: None,
            known: bench.remotes().await,
        };
        bench.does(calendar_call(made), None, Duration::ZERO).await;
    }
    // The first requests are the change's own.
    bench.world.cut_after(after, Mishap::LostAnswer);
    bench.start();
    let is_asked = tokio::time::timeout(PATIENCE, async {
        loop {
            let waiting = bench.waiting().await;
            let is_asked =
                |one: &WaitingItem| one.state == ItemState::Asked || one.problem.is_some();
            if waiting.first().is_none_or(is_asked) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    is_asked.await.unwrap();
    bench.stop().await;
    bench.world.recover();
    bench.start();
    let is_done = tokio::time::timeout(PATIENCE, async {
        while !bench.waiting().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    is_done.await.unwrap();
    if is_event {
        bench.shows(&["03-16 13:00 Garden"]).await;
        assert_eq!(bench.world.count(), 1, "{name}, after {after}");
    } else {
        let list = bench.world.client.calendars(&[]).await.unwrap().calendars;
        let made = list.iter().filter(|one| one.calendar.name == "Garden");
        assert_eq!(made.count(), 1, "{name}, after {after}");
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_change_cut_off_by_a_stop_is_made_once() {
    for which in 0..3 {
        for after in 0..4 {
            for is_event in [true, false] {
                cut_off(which, after, is_event).await;
            }
        }
    }
}

/// Its request is still on its way when my-mail ends, and arrives after all.
#[tokio::test]
async fn a_change_on_its_way_at_the_end_is_made_once() {
    for which in 0..2 {
        let mut bench = Bench::ready(World::gated(which).await).await;
        bench.world.hold(true);
        bench
            .creates(hour(3, 16, 13), titled("Garden"), Duration::ZERO)
            .await;
        let is_asked = tokio::time::timeout(PATIENCE, async {
            while bench.waiting().await[0].state != ItemState::Asked {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        is_asked.await.unwrap();
        bench.stop().await;
        assert_eq!(bench.waiting().await[0].state, ItemState::Asked);
        bench.world.hold(false);
        bench.start();
        let is_done = tokio::time::timeout(PATIENCE, async {
            while !bench.waiting().await.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        is_done.await.unwrap();
        bench.shows(&["03-16 13:00 Garden"]).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// It is stopped, or the network comes back, while a change is on its way: the answer is waited for, and the change is not asked for twice.
#[tokio::test]
async fn a_change_on_its_way_is_not_given_up() {
    for is_stopped in [true, false] {
        let mut world = World::gated(0).await;
        // Something the server has to be asked for only once.
        world
            .create(hour(3, 17, 13), titled("Lunch"), Telling::Nobody)
            .await
            .unwrap();
        let mut bench = Bench::new(world).await;
        bench.config.stop_within = PATIENCE;
        bench.start();
        bench.is_current().await;
        bench.world.hold(true);
        bench
            .creates(hour(3, 16, 13), titled("Garden"), Duration::ZERO)
            .await;
        let is_asked = tokio::time::timeout(PATIENCE, async {
            while bench.waiting().await[0].state != ItemState::Asked {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        });
        is_asked.await.unwrap();
        let later = Duration::from_millis(200);
        if is_stopped {
            let engine = bench.engine.take().unwrap();
            tokio::join!(engine.stop(), async {
                tokio::time::sleep(later).await;
                bench.world.hold(false);
            });
        } else {
            bench.network.send_replace(Connectivity::Offline);
            tokio::time::sleep(later).await;
            bench.network.send_replace(Connectivity::Online);
            tokio::time::sleep(later).await;
            bench.world.hold(false);
            bench.ends(ItemEnd::Over).await;
            bench.stop().await;
        }
        assert_eq!(bench.waiting().await, [], "stopped: {is_stopped}");
        assert_eq!(bench.world.count(), 2);
    }
}

/// When the outcome cannot be stored, it is kept until it can be: nothing is asked again, and nothing after it.
#[tokio::test]
async fn an_outcome_that_cannot_be_stored_is_not_lost() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.home.sql(
            "CREATE TRIGGER broken BEFORE DELETE ON item_changes BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        );
        bench
            .creates(hour(3, 16, 13), titled("One"), Duration::ZERO)
            .await;
        bench
            .creates(hour(3, 16, 14), titled("Two"), Duration::ZERO)
            .await;
        let is_storage = |notice: &CalendarNotice| {
            matches!(notice, CalendarNotice::Status(status) if matches!(status.activity,
                Activity::Problem { kind: my_mail_sync::ProblemKind::Storage, .. }))
        };
        bench.hears("trouble with the store", is_storage).await;
        bench.hears("trouble with the store", is_storage).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
        let writes = bench.world.writes();
        bench.home.sql("DROP TRIGGER broken;");
        bench.ends(ItemEnd::Over).await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 2, "{}", bench.world.name);
        assert!(bench.world.writes() > writes);
        assert_eq!(bench.waiting().await, []);
        bench.shows(&["03-16 13:00 One", "03-16 14:00 Two"]).await;
    }
}

/// Somebody else changed it first: nothing is written over theirs, and the user decides.
#[tokio::test]
async fn what_others_changed_meanwhile_is_asked_about() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::new(world).await;
        // No round tells it: the event is read because of the answer.
        bench.config.soon = Duration::from_secs(600);
        bench.start();
        bench.is_current().await;
        bench.world.rename_elsewhere(&id, "Theirs");
        bench.changes("Design review", titled("Mine")).await;
        bench.ends(ItemEnd::Question).await;
        let waiting = bench.waiting().await;
        assert_eq!(waiting[0].problem.as_deref(), Some(CHANGED_ELSEWHERE));
        let client = bench.world.client.clone();
        let news = client.event(&bench.world.calendar, &id).await.unwrap();
        let is_theirs = news.iter().any(|news| {
            matches!(news, my_mail_model::EventNews::Event(one) if one.event.title.as_str() == "Theirs")
        });
        assert!(is_theirs, "{}", bench.world.name);
        // When the user lets go of theirs, what is there now shows at once.
        assert!(
            bench
                .store()
                .let_item_change_go(waiting[0].id)
                .await
                .unwrap()
        );
        bench.shows(&["03-16 13:00 Theirs"]).await;
    }
}

/// A window was open while somebody else changed the event. The change made in it stops when the one before it is done, and the user
/// hears of that.
#[tokio::test]
async fn what_stops_with_another_change_is_told_too() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::ready(world).await;
        let (_, open) = bench.open("Design review").await;
        bench.world.rename_elsewhere(&id, "Theirs");
        bench.catches_up();
        bench.engine().refresh();
        bench.shows(&["03-16 13:00 Theirs"]).await;
        bench.stop().await;
        bench.changes("Theirs", titled("Mine")).await;
        let work = EventWork::Change {
            seen: EventSeen {
                id: open.event.id.clone(),
                occurrence: None,
            },
            wish: Box::new(titled("Mine too")),
            loses: Box::default(),
        };
        bench
            .does(bench.call(work), open.kept, Duration::ZERO)
            .await;
        bench.start();
        bench.ends(ItemEnd::Over).await;
        bench.ends(ItemEnd::Question).await;
        let waiting = bench.waiting().await;
        assert_eq!(waiting[0].problem.as_deref(), Some(CHANGED_ELSEWHERE));
        bench.stop().await;
    }
}

/// What the user saw of the event can't be compared with what the server has: nothing is written over it, and it is read again.
#[tokio::test]
async fn what_cannot_be_compared_is_read_and_asked_about() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::new(world).await;
        // No round tells it: the event is read because of the answer.
        bench.config.soon = Duration::from_secs(600);
        bench.start();
        bench.is_current().await;
        bench.world.rename_elsewhere(&id, "Theirs");
        let work = EventWork::Change {
            seen: EventSeen {
                id: id.clone(),
                occurrence: None,
            },
            wish: Box::new(titled("Mine")),
            loses: Box::default(),
        };
        let unreadable = Some(Kept::new("not what was kept".to_owned()));
        bench
            .does(bench.call(work), unreadable, Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Question).await;
        let waiting = bench.waiting().await;
        assert_eq!(waiting[0].problem.as_deref(), Some(CHANGED_ELSEWHERE));
        let has_gone = bench.store().let_item_change_go(waiting[0].id).await;
        assert!(has_gone.unwrap());
        bench.shows(&["03-16 13:00 Theirs"]).await;
    }
}

/// What the server will not do is told after a few tries, and what comes after it goes on.
#[tokio::test]
async fn a_change_the_server_refuses_fails_and_keeps_nobody_waiting() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        for _ in 0..my_mail_store::MOST_TRIES {
            bench.world.next_write(Write::Create, Mishap::Denied);
        }
        bench
            .creates(hour(3, 16, 13), titled("One"), Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Failed).await;
        assert_eq!(bench.waiting().await[0].state, ItemState::Failed);
        bench
            .creates(hour(3, 16, 14), titled("Two"), Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// A series is counted, before and after the server has it.
#[tokio::test]
async fn a_series_is_counted_and_cut_after_another_change_of_it() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench
            .creates(hour(3, 15, 9), weekly("Stand-up"), Duration::ZERO)
            .await;
        bench
            .shows(&[
                "03-15 09:00 Stand-up",
                "03-22 09:00 Stand-up",
                "03-29 09:00 Stand-up",
            ])
            .await;
        bench.ends(ItemEnd::Over).await;
        // Its new name and the cut are stored at once: the cut was planned for the series as it was.
        bench.stop().await;
        let (_, open) = bench.open("Stand-up").await;
        let kept = open.kept.unwrap();
        let cut: OccurrenceKey = key(3, 22, 9);
        let wish = titled("Later");
        let client = bench.world.client.clone();
        let plan = client
            .plan_cut(&bench.world.calendar, &kept, cut, Some(&wish))
            .await;
        let my_mail_model::CutStart::Cut(plan) = plan.unwrap() else {
            panic!("{}: nothing to cut", bench.world.name)
        };
        bench.changes("Stand-up", titled("Daily")).await;
        let work = EventWork::Cut {
            seen: EventSeen {
                id: open.event.id,
                occurrence: Some(cut),
            },
            wish: Box::new(wish),
            key: new_key(),
        };
        bench
            .does(bench.call(work), Some(plan.kept), Duration::ZERO)
            .await;
        while bench.notices.try_recv().is_ok() {}
        bench.start();
        bench.ends(ItemEnd::Over).await;
        bench.ends(ItemEnd::Over).await;
        bench
            .shows(&[
                "03-15 09:00 Daily",
                "03-22 09:00 Later",
                "03-29 09:00 Later",
            ])
            .await;
        assert_eq!(bench.waiting().await, []);
    }
}

// ----- What must not go on for ever, and what must not stop -----

const YEAR: Duration = Duration::from_hours(365 * 24);

/// The clock was a year ahead when the user changed it, or when it was put off, and is right again: nothing waits for that date.
#[tokio::test]
async fn a_clock_that_was_set_ahead_holds_no_change() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.creates(hour(3, 16, 13), titled("Garden"), YEAR).await;
        bench.is_all_sent().await;
        bench.stop().await;
        bench
            .creates(hour(3, 16, 14), titled("Lunch"), Duration::ZERO)
            .await;
        let far = clock()().unix_millis() + i64::try_from(YEAR.as_millis()).unwrap();
        bench.home.sql(&format!(
            "UPDATE item_changes SET retry_at = {far}, began = 1; \
             INSERT INTO handed_out (account_id, name, kind, key, change_id, plan, stage, at) \
                SELECT account_id, 'key:lunch', 'invited', '', id, 0, 0, {far} FROM item_changes"
        ));
        bench.start();
        bench.is_all_sent().await;
        assert_eq!(bench.world.count(), 2, "{}", bench.world.name);
        bench.stop().await;
    }
}

/// While something of the user's has not reached the server it is never said that all is up to date.
#[tokio::test]
async fn it_is_not_up_to_date_while_something_waits() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.catches_up();
        bench.heard.clear();
        let long = Duration::from_secs(600);
        let step = bench.creates(hour(3, 16, 13), titled("Garden"), long).await;
        let waits = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if status.waiting == 1);
        bench.hears("one waits", waits).await;
        bench.heard.clear();
        for _ in 0..2 {
            bench.engine().refresh();
            bench.is_read().await;
        }
        let is_calm = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if status.activity == Activity::UpToDate);
        assert!(!bench.heard.iter().any(is_calm), "{:?}", bench.heard);
        assert!(bench.store().undo_item_step(step).await.unwrap());
        bench.engine().changed();
        bench.is_current().await;
        bench.stop().await;
    }
}

/// What has no zone goes along with the computer, once or repeated, while the engine runs.
#[tokio::test]
async fn what_has_no_zone_goes_along_with_the_computer() {
    let world = World::gated(3).await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    for (name, rule) in [("Single", ""), ("Weekly", "RRULE:FREQ=WEEKLY;COUNT=2\r\n")] {
        let text = format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:{name}\r\n\
             DTSTAMP:20270101T000000Z\r\nDTSTART:20270316T090000\r\nDTEND:20270316T100000\r\n\
             SUMMARY:{name}\r\n{rule}END:VEVENT\r\nEND:VCALENDAR\r\n"
        );
        fake.put("work", &format!("{name}.ics"), text);
    }
    let mut bench = Bench::ready(world).await;
    let berlin = [
        "03-16 09:00 Single",
        "03-16 09:00 Weekly",
        "03-23 09:00 Weekly",
    ];
    bench.shows(&berlin).await;
    // Nine o'clock in New York, five hours later in March, after its clocks changed.
    bench.engine().woke(Some("America/New_York".to_owned()));
    let new_york = [
        "03-16 14:00 Single",
        "03-16 14:00 Weekly",
        "03-23 14:00 Weekly",
    ];
    bench.shows(&new_york).await;
    // A name nobody knows changes nothing.
    bench.engine().woke(Some("Nowhere/Town".to_owned()));
    bench.engine().refresh();
    bench.is_read().await;
    bench.is_counted().await;
    bench.shows(&new_york).await;
    // The next start counts nothing anew, and has it as it was.
    bench.stop().await;
    bench.zone = "America/New_York".to_owned();
    bench.start();
    bench.is_current().await;
    bench.shows(&new_york).await;
    bench.engine().woke(Some(BERLIN.to_owned()));
    bench.shows(&berlin).await;
    bench.stop().await;
}

fn google(bench: &Bench) -> &my_mail_google::fake::FakeGoogle {
    let Fake::Google(fake) = &bench.world.fake else {
        panic!("not Google")
    };
    fake
}

impl Bench {
    /// Waits until so many events are still to be read.
    async fn has_to_read(&self, expected: usize) {
        let mut left = 0;
        let is_so = tokio::time::timeout(PATIENCE, async {
            loop {
                left = self.store().events_to_read(1000).await.unwrap().len();
                if left == expected {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        assert!(is_so.await.is_ok(), "{left} are to be read");
    }
}

fn is_denied(notice: &CalendarNotice) -> bool {
    matches!(notice, CalendarNotice::Status(status) if matches!(status.activity,
        Activity::Problem { kind: my_mail_sync::ProblemKind::AccessDenied, .. }))
}

/// The company does not let my-mail write: that is told, and tried again when the user gives reason to. Reading goes on.
#[tokio::test]
async fn what_the_organisation_forbids_is_told_once() {
    let mut bench = Bench::ready(World::google().await).await;
    let policy = || my_mail_google::fake::Fault::status(403, "domainPolicy");
    google(&bench).fail("POST", 100_000, policy());
    let posts = |bench: &Bench| {
        let asked = google(bench).asked();
        asked
            .iter()
            .filter(|one| one.line.starts_with("POST"))
            .count()
    };
    let before = posts(&bench);
    // Nobody says that there is something new, as that would be a reason to try once more if the engine had seen it by itself already.
    bench.stop().await;
    bench
        .creates(hour(3, 16, 13), titled("Garden"), Duration::ZERO)
        .await;
    bench.start();
    bench.hears("it is forbidden", is_denied).await;
    // Many times as long as it takes to look at the changes again.
    tokio::time::sleep(bench.config.changes_every * 5).await;
    assert_eq!(posts(&bench), before + 1);
    // Waking up is no reason, and neither is a mail about a meeting.
    bench.engine().woke(None);
    bench.engine().meeting_mail();
    bench.is_read().await;
    assert_eq!(posts(&bench), before + 1);
    bench.catches_up();
    let told = bench
        .heard
        .iter()
        .rev()
        .find(|one| matches!(one, CalendarNotice::Status(_)));
    assert!(told.is_some_and(is_denied), "{told:?}");
    // The user asks for it: once more.
    bench.engine().refresh();
    bench.is_read().await;
    tokio::time::sleep(bench.config.changes_every * 3).await;
    assert_eq!(posts(&bench), before + 2);
    assert_eq!(bench.waiting().await[0].state, ItemState::Ready);
    // It is allowed now, and nothing was lost.
    google(&bench).mend();
    bench.engine().refresh();
    bench.ends(ItemEnd::Over).await;
    bench.is_current().await;
    assert_eq!(bench.world.count(), 1);
    bench.stop().await;
}

/// Reading single events fails, all of them or one: it is tried again after waits that grow, and nothing else waits for it.
#[tokio::test]
async fn events_that_cannot_be_read_are_not_asked_for_in_a_loop() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    for number in 0..100 {
        let event = serde_json::json!({"summary": "E", "start": {"dateTime": "2027-06-01T09:00:00Z"},
            "end": {"dateTime": "2027-06-01T10:00:00Z"}});
        fake.put_event(
            my_mail_google::fake::ADDRESS,
            &format!("event{number}"),
            &event,
        );
    }
    let mut bench = Bench::ready(world).await;
    bench.stop().await;
    bench.home.sql("UPDATE events SET to_read = 1");
    let before = google(&bench).asked().len();
    let broken = my_mail_google::fake::Fault::status(500, "backendError");
    google(&bench).fail("/events/event", 100_000, broken);
    bench.config.backoff = Backoff {
        first: Duration::from_millis(400),
        longest: Duration::from_secs(600),
    };
    bench.start();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let asked = google(&bench).asked();
    let events = asked[before..]
        .iter()
        .filter(|one| one.line.contains("/events/event"))
        .count();
    let lines: Vec<_> = asked[before..].iter().map(|one| &one.line).collect();
    // The client itself asks four times before it gives one up.
    assert!(
        (2 * 4..=6 * 4).contains(&events),
        "{events} requests: {lines:#?}"
    );
    // The calendars go on.
    bench.world.put_review(false);
    bench.engine().refresh();
    bench.shows(&["03-16 13:00 Design review"]).await;
    // One of them stays broken: all others are read, though it comes first.
    google(&bench).mend();
    let broken = my_mail_google::fake::Fault::status(500, "backendError");
    google(&bench).fail("/events/event0", 100_000, broken);
    bench.engine().refresh();
    bench.has_to_read(1).await;
    // It may not be read, which says nothing of the others: it is not asked for in a loop either.
    google(&bench).mend();
    let refused = my_mail_google::fake::Fault::status(403, "forbidden");
    google(&bench).fail("/events/event0", 100_000, refused);
    bench.engine().refresh();
    let before = google(&bench).asked().len();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let asked = google(&bench).asked().len() - before;
    assert!((1..=20).contains(&asked), "{asked} requests");
    // It is mended, and the user asks for everything.
    google(&bench).mend();
    bench.engine().refresh();
    bench.has_to_read(0).await;
    bench.stop().await;
}

/// The other account's server asks for patience: it is left alone that long, and this account goes on.
#[tokio::test]
async fn a_move_waits_as_long_as_the_other_server_asks() {
    let home = Arc::new(Home::new().await);
    let from = World::google().await;
    let id = from.put_review(false);
    let mut here = Bench::at(Arc::clone(&home), from, 1).await;
    let mut there = Bench::at(home, World::microsoft().await, 2).await;
    for bench in [&mut here, &mut there] {
        bench.start();
        bench.is_current().await;
    }
    there.stop().await;
    let (_, open) = here.open("Design review").await;
    let (client, other) = (here.world.client.clone(), there.world.client.clone());
    let to = there.world.calendar.clone();
    let kept = open.kept.unwrap();
    let plan = client.plan_move(&here.world.calendar, &kept, &to, Some(&other));
    let MoveStart::Ready(plan) = plan.await.unwrap() else {
        panic!("it cannot be moved")
    };
    here.others.knows(there.account, other);
    let busy = wiremock::ResponseTemplate::new(429).insert_header("retry-after", "600");
    there.world.graph().mailbox().fail("/", 100_000, busy);
    let call = ItemCall::Move(MoveCall {
        from: here.world.calendar.clone(),
        event: id,
        account: Some(there.account),
        to,
        key: new_key(),
        telling: Telling::Nobody,
        called_off: None,
        at: at("2027-03-01T08:00:00Z"),
    });
    here.does(call, Some(plan.kept), Duration::ZERO).await;
    let is_put_off = tokio::time::timeout(PATIENCE, async {
        while here.waiting().await[0].retry_at.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    is_put_off.await.unwrap();
    let wait = here.waiting().await[0].retry_at.unwrap().unix_millis() - clock()().unix_millis();
    assert!((590_000..=610_000).contains(&wait), "{wait}");
    let asked = there.world.graph().mailbox().requests.len();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(there.world.graph().mailbox().requests.len(), asked);
    here.creates(hour(3, 17, 13), titled("Other"), Duration::ZERO)
        .await;
    here.ends(ItemEnd::Over).await;
    here.stop().await;
}

/// A server that asks for patience is not asked for the change before, also after a new start, and not because so long looks like
/// a clock that was set ahead.
#[tokio::test]
async fn a_change_waits_as_long_as_the_server_asks_also_after_a_start() {
    for hours in [1, 24] {
        let mut bench = Bench::ready(World::microsoft().await).await;
        let seconds = (hours * 3600).to_string();
        let busy = wiremock::ResponseTemplate::new(429).insert_header("retry-after", &*seconds);
        bench.world.graph().mailbox().fail("/", 100_000, busy);
        bench
            .creates(hour(3, 16, 13), titled("Garden"), Duration::ZERO)
            .await;
        let is_put_off = tokio::time::timeout(PATIENCE, async {
            while bench.waiting().await[0].retry_at.is_none() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        is_put_off.await.unwrap();
        bench.stop().await;
        let before = bench.world.writes();
        // The clock of a start is set back by what passed: some seconds.
        bench.start();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(bench.world.writes(), before, "{hours} h");
        let waiting = bench.waiting().await;
        assert_eq!(waiting[0].state, ItemState::Ready);
        let wait = waiting[0].retry_at.unwrap().unix_millis() - clock()().unix_millis();
        assert!(wait > hours * 3_600_000 - 60_000, "{wait}");
        bench.stop().await;
    }
}

// ----- Two computers -----

impl Bench {
    /// Another computer with the same account at the same server, and a store of its own.
    async fn beside(&self) -> Self {
        let mut other = Self::new(Arc::clone(&self.world)).await;
        other.presses = at("2027-03-01T08:01:00Z");
        other.start();
        other.is_current().await;
        other
    }

    /// The change of one occurrence, or of the whole series, as this computer sees it now.
    async fn series_change(&self, one: Option<OccurrenceKey>, wish: EventWish) {
        self.series_change_within(Duration::ZERO, one, wish).await;
    }

    async fn series_change_within(
        &self,
        undo: Duration,
        one: Option<OccurrenceKey>,
        wish: EventWish,
    ) {
        let rows = self.rows().await;
        let open = async |event, key| {
            let open = self.store().open_event(event, key).await.unwrap();
            open.unwrap()
        };
        // Any of them leads to the series, and it is the one to open for all of it.
        let any = open(rows[0].event, rows[0].key).await;
        let whole = match any.series {
            Some(series) => open(series, None).await,
            None => open(any.id, None).await,
        };
        let kept = match one {
            Some(key) => {
                let row = rows.iter().find(|row| row.key == Some(key)).unwrap();
                open(row.event, row.key).await.kept
            }
            None => whole.kept,
        };
        let seen = EventSeen {
            id: whole.event.id,
            occurrence: one,
        };
        let wish = Box::new(wish);
        let work = EventWork::Change {
            seen,
            wish,
            loses: Box::default(),
        };
        self.does(self.call(work), kept, undo).await;
    }

    /// The calendar once so many are in it and nothing is left to be counted.
    async fn counted(&self, expected: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let is_so = tokio::time::timeout(PATIENCE, async {
            loop {
                let left = self.store().events_to_count(1).await.unwrap();
                lines = self.agenda().await;
                if left.is_empty() && lines.len() == expected {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(is_so.await.is_ok(), "{}: {lines:?}", self.world.name);
        lines
    }

    /// Lets the engine work until nothing goes on by itself, and says what became of the change.
    async fn comes_to_rest(&self) -> Option<ItemState> {
        let mut state = None;
        let rests = tokio::time::timeout(PATIENCE, async {
            loop {
                state = self.waiting().await.first().map(|one| one.state);
                if matches!(state, None | Some(ItemState::Question | ItemState::Failed)) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        assert!(rests.await.is_ok(), "{}: {state:?}", self.world.name);
        state
    }
}

/// Two computers change one series before either hears of the other. Whoever comes second writes nothing over the first without a
/// question, both show the same in the end, and there is one series.
#[tokio::test]
async fn two_computers_change_one_series() {
    let renamed = || titled("Daily");
    let moved = || EventWish {
        time: Some(hour(3, 15, 11)),
        ..EventWish::default()
    };
    let one = key(3, 22, 9);
    let pairs = [
        // The same field of all, two fields, one occurrence and all, and the same occurrence.
        ((None, renamed()), (None, titled("Morning"))),
        ((None, renamed()), (None, moved())),
        ((Some(one), titled("Only this")), (None, renamed())),
        ((None, renamed()), (Some(one), titled("Only this"))),
        ((Some(one), titled("Mine")), (Some(one), titled("Yours"))),
    ];
    for (number, (first, second)) in pairs.into_iter().enumerate() {
        for world in World::all().await {
            let name = world.name;
            let mut here = Bench::ready(world).await;
            here.creates(hour(3, 15, 9), weekly("Stand-up"), Duration::ZERO)
                .await;
            here.ends(ItemEnd::Over).await;
            here.is_current().await;
            let mut there = here.beside().await;
            assert_eq!(here.counted(3).await, there.counted(3).await);
            // Neither hears of the other before both have decided.
            here.stop().await;
            there.stop().await;
            here.series_change(first.0, first.1.clone()).await;
            there.series_change(second.0, second.1.clone()).await;
            here.start();
            assert_eq!(here.comes_to_rest().await, None, "{name} {number}");
            here.engine().refresh();
            here.is_current().await;
            let after_first = here.counted(3).await;
            there.start();
            let state = there.comes_to_rest().await;
            // One meeting and all of them are two events where the server counts, or keeps each by itself: both changes stay. In a
            // file they are one.
            let is_file = matches!(here.world.fake, Fake::Dav(_));
            let expected = (number != 2 || is_file).then_some(ItemState::Question);
            assert_eq!(state, expected, "{name} {number}");
            if state.is_some() {
                // Theirs is untouched, and it shows here when the user lets go of their own.
                here.engine().refresh();
                here.is_read().await;
                here.shows(&after_first.iter().map(String::as_str).collect::<Vec<_>>())
                    .await;
                let waiting = there.waiting().await;
                let gone = there.store().let_item_change_go(waiting[0].id).await;
                assert!(gone.unwrap());
                there.engine().changed();
            }
            for bench in [&mut here, &mut there] {
                bench.engine().refresh();
                bench.is_read().await;
            }
            let both = here.counted(3).await;
            there
                .shows(&both.iter().map(String::as_str).collect::<Vec<_>>())
                .await;
            if expected.is_some() {
                assert_eq!(both, after_first, "{name} {number}");
            } else {
                let merged = [
                    "03-15 09:00 Daily",
                    "03-22 09:00 Only this",
                    "03-29 09:00 Daily",
                ];
                assert_eq!(both, merged, "{name}");
            }
            here.stop().await;
            there.stop().await;
        }
    }
}

// ----- What was planned for an event that is another one now -----

/// Ben was invited to the later part, and the old series can't be ended: he gets one cancellation, and no second invitation by another try.
#[tokio::test]
async fn a_cut_that_was_taken_back_is_tried_again_by_the_user_alone() {
    for world in [World::microsoft().await, World::google().await] {
        taken_back_and_tried_again(world).await;
    }
}

#[allow(clippy::too_many_lines, reason = "one scene after the other")]
async fn taken_back_and_tried_again(world: World) {
    let mut bench = Bench::ready(world).await;
    let telling = |call: ItemCall| {
        let ItemCall::Event(call) = call else {
            unreachable!("it is about an event")
        };
        ItemCall::Event(EventCall {
            telling: Telling::People,
            ..call
        })
    };
    let says = EventWish {
        repeats: weekly("Stand-up").repeats,
        ..with_ben("Stand-up")
    };
    let time = hour(3, 15, 9);
    let work = EventWork::Create {
        key: new_key(),
        draft: Box::new(EventDraft { time, says }),
    };
    bench
        .does(telling(bench.call(work)), None, Duration::ZERO)
        .await;
    bench.ends(ItemEnd::Over).await;
    bench.is_current().await;
    bench.is_counted().await;
    let (_, open) = bench.open("Stand-up").await;
    let kept = open.kept.unwrap();
    let cut = key(3, 22, 9);
    let wish = titled("Later");
    let client = bench.world.client.clone();
    let plan = client.plan_cut(&bench.world.calendar, &kept, cut, Some(&wish));
    let my_mail_model::CutStart::Cut(plan) = plan.await.unwrap() else {
        panic!("nothing to cut")
    };
    match &bench.world.fake {
        Fake::Microsoft(fake) => {
            let old = format!("/events/{}", open.event.id.as_str());
            let trouble = graph::Trouble::Refused(403, "ErrorAccessDenied");
            fake.mailbox().write_fails(&old, 99, trouble);
        }
        Fake::Google(fake) => {
            let fault = my_mail_google::fake::Fault::status(403, "forbidden");
            fake.fail("PATCH", 99, fault);
        }
        Fake::Dav(_) => unreachable!(),
    }
    let work = EventWork::Cut {
        seen: EventSeen {
            id: open.event.id,
            occurrence: Some(cut),
        },
        wish: Box::new(wish),
        key: new_key(),
    };
    bench
        .does(telling(bench.call(work)), Some(plan.kept), Duration::ZERO)
        .await;
    bench.ends(ItemEnd::Failed).await;
    let waiting = bench.waiting().await;
    assert_eq!(waiting[0].state, ItemState::Failed);
    let problem = waiting[0].problem.as_deref().unwrap();
    assert_eq!(
        my_mail_sync::WhyNot::of(problem),
        my_mail_sync::WhyNot::NotAllowed
    );
    tokio::time::sleep(bench.config.changes_every * 3).await;
    assert_eq!(bench.world.count(), 1);
    // What Ben got of the later part, in order. Google's fake keeps no mails.
    let mails = |bench: &Bench| -> Vec<String> {
        let Fake::Microsoft(fake) = &bench.world.fake else {
            return Vec::new();
        };
        let mut mailbox = fake.mailbox();
        let mails = mailbox.calendar().mails.iter();
        let later = mails.filter(|mail| mail.subject == "Later");
        later.map(|mail| mail.kind.clone()).collect()
    };
    let is_microsoft = bench.world.is_microsoft();
    let expected = |kinds: &[&str]| -> Vec<String> {
        let kinds = kinds.iter().filter(|_| is_microsoft);
        kinds.map(|kind| (*kind).to_owned()).collect()
    };
    assert_eq!(mails(&bench), expected(&["invitation", "cancellation"]));

    // The server lets it by now, and the user presses "Try again": it is made under another key, and once.
    match &bench.world.fake {
        Fake::Microsoft(fake) => fake.mailbox().heal(),
        Fake::Google(fake) => fake.mend(),
        Fake::Dav(_) => unreachable!(),
    }
    let made_under = |call: &ItemCall| match call {
        ItemCall::Event(EventCall {
            work: EventWork::Cut { key, .. },
            ..
        }) => *key,
        other => panic!("{other:?}"),
    };
    let before = made_under(&waiting[0].call);
    let id = waiting[0].id;
    bench.store().retry_item_change(id).await.unwrap();
    let again = bench.waiting().await;
    if let Some(again) = again.first() {
        assert_ne!(made_under(&again.call), before);
    }
    bench.engine().changed();
    bench.ends(ItemEnd::Over).await;
    assert_eq!(bench.waiting().await, []);
    assert_eq!(bench.world.count(), 2);
    let kinds = ["invitation", "cancellation", "invitation"];
    assert_eq!(mails(&bench), expected(&kinds));
}

/// Between the plan and its turn the user's own change of a later occurrence goes out, which a cut loses at Microsoft: that is
/// asked about, and nothing is cut.
async fn cuts_what_would_be_lost(undo: Duration) {
    let mut bench = Bench::ready(World::microsoft().await).await;
    bench
        .creates(hour(3, 15, 9), weekly("Stand-up"), Duration::ZERO)
        .await;
    bench.ends(ItemEnd::Over).await;
    bench.is_current().await;
    // Its days are counted beside everything else, and nobody counts once the engine is stopped.
    bench.is_counted().await;
    bench.stop().await;
    let (_, open) = bench.open("Stand-up").await;
    let kept = open.kept.unwrap();
    let cut = key(3, 22, 9);
    let wish = titled("Later");
    let client = bench.world.client.clone();
    let plan = client.plan_cut(&bench.world.calendar, &kept, cut, Some(&wish));
    let my_mail_model::CutStart::Cut(plan) = plan.await.unwrap() else {
        panic!("nothing to cut")
    };
    assert!(plan.losses.is_empty());
    bench
        .series_change_within(undo, Some(key(3, 29, 9)), titled("Only this"))
        .await;
    let work = EventWork::Cut {
        seen: EventSeen {
            id: open.event.id.clone(),
            occurrence: Some(cut),
        },
        wish: Box::new(wish),
        key: new_key(),
    };
    bench.does(bench.call(work), Some(plan.kept), undo).await;
    bench.catches_up();
    bench.start();
    bench.ends(ItemEnd::Over).await;
    bench.ends(ItemEnd::Question).await;
    let waiting = bench.waiting().await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].problem.as_deref(), Some(LOSES_SOMETHING));
    // Nothing goes on by itself, and the series is whole.
    let writes = bench.world.writes();
    tokio::time::sleep(bench.config.changes_every * 3).await;
    assert_eq!(bench.world.writes(), writes);
    assert_eq!(bench.world.count(), 1);
    let gone = bench.store().let_item_change_go(waiting[0].id).await;
    assert!(gone.unwrap());
    bench.engine().changed();
    let whole = [
        "03-15 09:00 Stand-up",
        "03-22 09:00 Stand-up",
        "03-29 09:00 Only this",
    ];
    bench.shows(&whole).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_cut_that_would_lose_something_now_is_asked_about() {
    cuts_what_would_be_lost(Duration::ZERO).await;
    // The server is read before anything is sent.
    cuts_what_would_be_lost(Duration::from_secs(2)).await;
}

/// A meeting of Google's goes to a calendar of Microsoft's, after a change of it that is still to be sent.
async fn moved_after(change: EventWish) -> (Bench, Bench) {
    let home = Arc::new(Home::new().await);
    let from = World::google().await;
    let id = from.put_review(false);
    let mut here = Bench::at(Arc::clone(&home), from, 1).await;
    let mut there = Bench::at(home, World::microsoft().await, 2).await;
    for bench in [&mut here, &mut there] {
        bench.start();
        bench.is_current().await;
        bench.stop().await;
    }
    let (_, open) = here.open("Design review").await;
    let (client, other) = (here.world.client.clone(), there.world.client.clone());
    let to = there.world.calendar.clone();
    let kept = open.kept.unwrap();
    let plan = client.plan_move(&here.world.calendar, &kept, &to, Some(&other));
    let MoveStart::Ready(plan) = plan.await.unwrap() else {
        panic!("it cannot be moved")
    };
    assert!(!plan.has_to_be_asked());
    here.others.knows(there.account, other);
    here.changes("Design review", change).await;
    let call = ItemCall::Move(MoveCall {
        from: here.world.calendar.clone(),
        event: id,
        account: Some(there.account),
        to,
        key: new_key(),
        telling: Telling::Nobody,
        called_off: None,
        at: at("2027-03-01T08:00:00Z"),
    });
    here.does(call, Some(plan.kept), Duration::ZERO).await;
    here.catches_up();
    (here, there)
}

/// There is a guest now, who would get mails about it: the user did not agree to that.
#[tokio::test]
async fn a_move_that_would_tell_somebody_now_is_asked_about() {
    let ben = my_mail_model::Invitee {
        address: "ben@example.com".parse().unwrap(),
        name: "Ben".to_owned(),
        kind: my_mail_model::AttendeeKind::Required,
    };
    let change = EventWish {
        people: Some(vec![ben]),
        ..EventWish::default()
    };
    let (mut here, there) = moved_after(change).await;
    here.start();
    here.ends(ItemEnd::Over).await;
    here.ends(ItemEnd::Question).await;
    let waiting = here.waiting().await;
    assert_eq!(waiting[0].problem.as_deref(), Some(LOSES_SOMETHING));
    assert_eq!((here.world.count(), there.world.count()), (1, 0));
    here.stop().await;
}

/// It cannot be planned anew, as the organisation forbids to look: no wait changes that, and the user hears of it.
#[tokio::test]
async fn a_move_that_may_not_be_planned_fails() {
    let (mut here, there) = moved_after(titled("Review")).await;
    // The change goes out while the other account is signed out, and the move after it.
    let other = here.others.clients.lock().unwrap().drain().next();
    here.start();
    here.ends(ItemEnd::Over).await;
    here.stop().await;
    here.others.clients.lock().unwrap().extend(other);
    let policy = my_mail_google::fake::Fault::status(403, "domainPolicy");
    google(&here).fail("/events/", 100_000, policy);
    here.start();
    here.ends(ItemEnd::Failed).await;
    assert_eq!(there.world.count(), 0);
    here.stop().await;
}

// ----- Two accounts -----

/// An event goes to another account's calendar, and waits while that one is signed out.
#[tokio::test]
async fn a_move_waits_for_the_other_account() {
    let home = Arc::new(Home::new().await);
    let from = World::microsoft().await;
    let id = from.put_review(false);
    let mut here = Bench::at(Arc::clone(&home), from, 1).await;
    let mut there = Bench::at(Arc::clone(&home), World::google().await, 2).await;
    for bench in [&mut here, &mut there] {
        bench.start();
        bench.is_current().await;
    }
    let (_, open) = here.open("Design review").await;
    let kept = open.kept.unwrap();
    let (client, other) = (here.world.client.clone(), there.world.client.clone());
    let to = there.world.calendar.clone();
    let plan = client.plan_move(&here.world.calendar, &kept, &to, Some(&other));
    let MoveStart::Ready(plan) = plan.await.unwrap() else {
        panic!("it cannot be moved")
    };
    let call = ItemCall::Move(MoveCall {
        from: here.world.calendar.clone(),
        event: id,
        account: Some(there.account),
        to,
        key: new_key(),
        telling: Telling::Nobody,
        called_off: None,
        at: at("2027-03-01T08:00:00Z"),
    });
    // Another change does not wait for it, and both are there when it starts.
    here.stop().await;
    here.config.changes_every = Duration::from_secs(600);
    here.does(call, Some(plan.kept), Duration::ZERO).await;
    here.creates(hour(3, 17, 13), titled("Other"), Duration::ZERO)
        .await;
    while here.notices.try_recv().is_ok() {}
    here.start();
    here.ends(ItemEnd::Over).await;
    assert_eq!((here.world.count(), there.world.count()), (2, 0));
    assert_eq!(here.waiting().await.len(), 1);
    // It is signed in again.
    here.others
        .clients
        .lock()
        .unwrap()
        .insert(there.account, other);
    here.engine().changed();
    here.ends(ItemEnd::Over).await;
    assert_eq!((here.world.count(), there.world.count()), (1, 1));
    assert!(here.others.changed.lock().unwrap().contains(&there.account));
    assert_eq!(here.waiting().await, []);
    let calendar = there.calendar().await;
    let rows = here.rows().await;
    let moved = rows
        .iter()
        .find(|row| row.title.as_str() == "Design review");
    assert_eq!(moved.unwrap().calendar, calendar);
}

/// While the other account's server is busy only the move waits, and that server is not asked in a loop.
#[tokio::test]
async fn a_move_leaves_a_busy_server_alone() {
    let home = Arc::new(Home::new().await);
    let from = World::google().await;
    let id = from.put_review(false);
    let mut here = Bench::at(Arc::clone(&home), from, 1).await;
    here.config.offline_backoff = Backoff {
        first: Duration::from_secs(600),
        longest: Duration::from_secs(600),
    };
    let mut there = Bench::at(home, World::microsoft().await, 2).await;
    here.start();
    here.is_current().await;
    there.start();
    there.is_current().await;
    there.stop().await;
    let (_, open) = here.open("Design review").await;
    let kept = open.kept.unwrap();
    let (client, other) = (here.world.client.clone(), there.world.client.clone());
    let to = there.world.calendar.clone();
    let plan = client.plan_move(&here.world.calendar, &kept, &to, Some(&other));
    let MoveStart::Ready(plan) = plan.await.unwrap() else {
        panic!("it cannot be moved")
    };
    here.others
        .clients
        .lock()
        .unwrap()
        .insert(there.account, other);
    let busy = wiremock::ResponseTemplate::new(503).insert_header("retry-after", "600");
    there.world.graph().mailbox().fail("/", 100_000, busy);
    let asked = there.world.graph().mailbox().requests.len();
    let call = ItemCall::Move(MoveCall {
        from: here.world.calendar.clone(),
        event: id,
        account: Some(there.account),
        to,
        key: new_key(),
        telling: Telling::Nobody,
        called_off: None,
        at: at("2027-03-01T08:00:00Z"),
    });
    here.does(call, Some(plan.kept), Duration::ZERO).await;
    here.creates(hour(3, 17, 13), titled("Other"), Duration::ZERO)
        .await;
    here.ends(ItemEnd::Over).await;
    // Time enough for a loop to show.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = there.world.graph().mailbox().requests.len() - asked;
    assert!((1..10).contains(&asked), "{asked} requests");
    assert_eq!((here.world.count(), there.world.count()), (2, 0));
    let waiting = here.waiting().await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].state, ItemState::Ready);
}

// ----- Trouble -----

#[tokio::test]
async fn without_a_network_nothing_is_asked_and_series_are_still_counted() {
    for world in World::all().await {
        let mut bench = Bench::ready(world).await;
        bench.network.send_replace(Connectivity::Offline);
        let is_offline = |notice: &CalendarNotice| {
            matches!(notice, CalendarNotice::Status(status)
                if matches!(status.activity, Activity::Offline { retry_at: None }))
        };
        bench.hears("offline", is_offline).await;
        let before = bench.world.writes();
        bench
            .creates(hour(3, 15, 9), weekly("Stand-up"), Duration::ZERO)
            .await;
        bench
            .shows(&[
                "03-15 09:00 Stand-up",
                "03-22 09:00 Stand-up",
                "03-29 09:00 Stand-up",
            ])
            .await;
        assert_eq!(bench.world.writes(), before);
        bench.network.send_replace(Connectivity::Online);
        bench.ends(ItemEnd::Over).await;
        assert_eq!(bench.world.count(), 1, "{}", bench.world.name);
    }
}

/// A refused sign-in is told once, and nothing is asked until there is a new engine. No change is given up for it.
#[tokio::test]
async fn a_refused_sign_in_ends_no_change() {
    let world = World::microsoft().await;
    let Fake::Microsoft(_) = &world.fake else {
        unreachable!()
    };
    let mut bench = Bench::new(world).await;
    let tokens = Arc::new(graph::FakeTokens::default());
    *tokens.problem.lock().unwrap() = Some(my_mail_graph::TokenProblem::SignInAgain);
    let Fake::Microsoft(fake) = &bench.world.fake else {
        unreachable!()
    };
    let client = my_mail_graph::GraphClient::new(fake.config(), Arc::clone(&tokens)).unwrap();
    let kind = my_mail_model::AccountKind::WorkOrSchool;
    let world = Arc::get_mut(&mut bench.world).unwrap();
    world.client = Client::microsoft(client, kind);
    bench.start();
    let is_told = |notice: &CalendarNotice| matches!(notice, CalendarNotice::SignInAgain { .. });
    bench.hears("sign in again", is_told).await;
    let needs = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if status.activity == Activity::NeedsSignIn);
    bench.hears("the status", needs).await;
    bench.engine().refresh();
    bench.engine().woke(None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    while let Ok((_, notice)) = bench.notices.try_recv() {
        assert!(!is_told(&notice));
    }
}

/// The computer is in another zone now: whole days and what has no zone are shown where they are there.
#[tokio::test]
async fn another_zone_counts_everything_again() {
    for mut world in World::all().await {
        let time = EventTime::AllDay {
            first: day(3, 16),
            until: day(3, 17),
        };
        world
            .create(time, titled("Holiday"), Telling::Nobody)
            .await
            .unwrap();
        let mut bench = Bench::ready(world).await;
        bench.shows(&["03-16 all day Holiday"]).await;
        bench.engine().woke(Some("America/New_York".to_owned()));
        bench.is_current().await;
        bench.shows(&["03-16 all day Holiday"]).await;
        // A name nobody knows changes nothing.
        bench.engine().woke(Some("Nowhere/Town".to_owned()));
        bench.engine().refresh();
        bench.shows(&["03-16 all day Holiday"]).await;
        bench.stop().await;
    }
}

// ----- What comes in by itself -----

/// A colleague's calendar is on no list. It goes when its own server says twice that it is not there, and not before.
#[tokio::test]
async fn a_colleagues_calendar_goes_only_when_it_is_really_gone() {
    let world = World::microsoft().await;
    let who = world::LENA.parse().unwrap();
    world
        .graph()
        .mailbox()
        .calendar()
        .add_colleague(world::LENA, false);
    let opened = world.client.open(&who).await.unwrap();
    let my_mail_provider::calendar::Opened::Calendar(record) = opened else {
        panic!("not shared")
    };
    let mut bench = Bench::ready(world).await;
    let account = bench.account;
    bench.store().open_calendar(account, *record).await.unwrap();
    bench.engine().refresh();
    bench.is_current().await;
    // It is read like the others.
    let time = |hour: u8| serde_json::json!({"dateTime": format!("2027-03-16T{hour}:00:00"), "timeZone": "UTC"});
    let event = serde_json::json!({"subject": "Their day", "start": time(12), "end": time(13)});
    let of = format!("c-of-{}", world::LENA);
    bench.world.graph().mailbox().calendar().put(&of, &event);
    bench.engine().refresh();
    bench.shows(&["03-16 13:00 Their day"]).await;
    let refuse = |bench: &Bench, status: u16, code: &str, times: u32| {
        let body = serde_json::json!({"error": {"code": code, "message": "A made-up message."}});
        let answer = wiremock::ResponseTemplate::new(status).set_body_json(body);
        bench.world.graph().mailbox().fail("/users/", times, answer);
    };
    // They no longer let the user in, or a rule of the company's does not just now: that is told of this calendar, and what was
    // read stays.
    refuse(&bench, 403, "ErrorAccessDenied", 5);
    bench.heard.clear();
    bench.engine().refresh();
    let theirs = bench.store().calendars().await.unwrap();
    let theirs = theirs.iter().find(|one| one.is_opened).unwrap().id;
    let is_told = |notice: &CalendarNotice| *notice == CalendarNotice::Closed(vec![theirs]);
    bench.hears("no access", is_told).await;
    bench.shows(&["03-16 13:00 Their day"]).await;
    // It is tried again by itself, and told once.
    let is_open = |notice: &CalendarNotice| *notice == CalendarNotice::Closed(Vec::new());
    bench.hears("access again", is_open).await;
    let told = bench.heard.iter().filter(|one| is_told(one)).count();
    assert_eq!(told, 1);
    // The account has no trouble because of it.
    let is_trouble = |notice: &CalendarNotice| matches!(notice, CalendarNotice::Status(status) if matches!(status.activity, Activity::Problem { .. }));
    assert!(!bench.heard.iter().any(is_trouble), "{:?}", bench.heard);
    // Once is not believed.
    refuse(&bench, 404, "ErrorItemNotFound", 1);
    let later = serde_json::json!({"subject": "Their evening", "start": time(17), "end": time(18)});
    bench.world.graph().mailbox().calendar().put(&of, &later);
    bench.engine().refresh();
    // The list comes before it is tried again. What is new there is only seen when it did not go then.
    bench
        .shows(&["03-16 13:00 Their day", "03-16 18:00 Their evening"])
        .await;
    refuse(&bench, 404, "ErrorItemNotFound", 1000);
    bench.engine().refresh();
    bench.has_calendar(world::LENA, false).await;
    bench.shows(&[]).await;
    assert_eq!(bench.remotes().await.len(), 1);
}

/// One that is taken out of the list while it can't be read is not spoken of any more.
#[tokio::test]
async fn a_closed_calendar_that_leaves_the_list_is_told_no_more() {
    let world = World::microsoft().await;
    let who = world::LENA.parse().unwrap();
    world
        .graph()
        .mailbox()
        .calendar()
        .add_colleague(world::LENA, false);
    let my_mail_provider::calendar::Opened::Calendar(record) =
        world.client.open(&who).await.unwrap()
    else {
        panic!("not shared")
    };
    let of = format!("c-of-{}", world::LENA);
    let mut bench = Bench::ready(world).await;
    let opened = bench.store().open_calendar(bench.account, *record).await;
    let opened = opened.unwrap();
    bench.world.graph().mailbox().calendar().closed.insert(of);
    bench.engine().refresh();
    let is_told = |notice: &CalendarNotice| *notice == CalendarNotice::Closed(vec![opened]);
    bench.hears("no access", is_told).await;
    assert!(bench.store().close_calendar(opened).await.unwrap());
    bench.engine().look(None);
    let is_none = |notice: &CalendarNotice| *notice == CalendarNotice::Closed(Vec::new());
    bench.hears("nothing about it", is_none).await;
    bench.stop().await;
}

impl World {
    fn graph(&self) -> &graph::FakeGraph {
        let Fake::Microsoft(fake) = &self.fake else {
            panic!("{}", self.name)
        };
        fake
    }
}

/// An event that has to be read whole is, without anybody asking for it. One the server does not give is not asked for in a loop.
#[tokio::test]
async fn an_event_that_is_not_whole_is_read() {
    for world in World::all().await {
        let id = world.put_review(false);
        let mut bench = Bench::ready(world).await;
        let is_read = async |bench: &Bench| {
            let read = tokio::time::timeout(PATIENCE, async {
                while !bench.store().events_to_read(9).await.unwrap().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
            assert!(read.await.is_ok(), "{}", bench.world.name);
        };
        bench.home.sql("UPDATE events SET to_read = 1;");
        bench.engine().changed();
        is_read(&bench).await;
        bench.shows(&["03-16 13:00 Design review"]).await;
        // It is gone by now: that is news as well.
        bench.stop().await;
        bench.world.delete_elsewhere(&id).await;
        bench.home.sql("UPDATE events SET to_read = 1;");
        bench.start();
        is_read(&bench).await;
        bench.shows(&[]).await;
    }
}

/// What is handed out of another account, which nobody works for just now, does not stand before this one's.
#[tokio::test]
async fn another_account_holds_up_nobody() {
    let home = Arc::new(Home::new().await);
    let mut first = Bench::at(Arc::clone(&home), World::google().await, 1).await;
    first.start();
    first.is_current().await;
    first.stop().await;
    for hour_of in 0..20 {
        let time = hour(3, 15, 2 + hour_of);
        first.creates(time, weekly("Theirs"), Duration::ZERO).await;
    }
    assert_eq!(first.rows().await.len(), 0);
    let mut second = Bench::at(home, World::google().await, 2).await;
    second.start();
    second.is_current().await;
    second
        .creates(hour(3, 15, 9), weekly("Mine"), Duration::ZERO)
        .await;
    second
        .shows(&["03-15 09:00 Mine", "03-22 09:00 Mine", "03-29 09:00 Mine"])
        .await;
    second.ends(ItemEnd::Over).await;
}

/// The same for events that have to be read whole: more of another account's than are handed out at once stand first.
#[tokio::test]
async fn another_accounts_events_hold_up_nobody() {
    let home = Arc::new(Home::new().await);
    let mut first = Bench::at(Arc::clone(&home), World::google().await, 1).await;
    let Fake::Google(fake) = &first.world.fake else {
        unreachable!()
    };
    for number in 0..40 {
        let event = serde_json::json!({
            "summary": "Theirs", "start": {"dateTime": "2027-06-01T09:00:00Z"},
            "end": {"dateTime": "2027-06-01T10:00:00Z"},
        });
        fake.put_event(
            my_mail_google::fake::ADDRESS,
            &format!("theirs{number}"),
            &event,
        );
    }
    first.start();
    first.is_current().await;
    first.stop().await;
    let world = World::google().await;
    world.put_review(false);
    let mut second = Bench::at(home, world, 2).await;
    second.start();
    second.is_current().await;
    second.stop().await;
    second.home.sql("UPDATE events SET to_read = 1;");
    second.start();
    let is_read = tokio::time::timeout(PATIENCE, async {
        loop {
            let left = second.store().events_to_read(1_000).await.unwrap();
            if left.iter().all(|one| one.account == first.account) {
                return left.len();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert_eq!(is_read.await.unwrap(), 40);
}

// ----- How much it can take -----

/// What this process has in memory now, and the most it had since the last call, in MB.
#[cfg(target_os = "linux")]
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let of = |name: &str| {
        let line = status.lines().find(|line| line.starts_with(name)).unwrap();
        let size: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        size / 1024
    };
    let found = (of("VmRSS:"), of("VmHWM:"));
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    found
}

/// The server of [`a_large_calendar`], in a process of its own: says where it is, and renames an event for each line it gets.
#[cfg(target_os = "linux")]
#[expect(clippy::print_stdout, reason = "it is a measurement")]
async fn large_server() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    fake.pages_of(2500);
    let start = at("2021-01-01T08:00:00Z").unix_millis();
    for number in 0..100_000_i64 {
        let is_series = number % 50 == 0;
        // Ten years in steps of about 54 minutes; the series begin in the first of them.
        let step = if is_series { 5 } else { 54 };
        let from = jiff::Timestamp::from_millisecond(start + number * step * 60_000).unwrap();
        let until = from + jiff::SignedDuration::from_mins(30);
        let mut event = serde_json::json!({
            "summary": format!("Meeting {number}"), "location": "Room 4",
            "description": "Bring the drawings and what is left of the last time.",
            "start": {"dateTime": from.to_string(), "timeZone": BERLIN},
            "end": {"dateTime": until.to_string(), "timeZone": BERLIN},
        });
        if is_series {
            event["recurrence"] = serde_json::json!(["RRULE:FREQ=WEEKLY"]);
        }
        fake.put_event(
            my_mail_google::fake::ADDRESS,
            &format!("event{number}"),
            &event,
        );
    }
    println!("\nserver at {}", world::google_address(fake));
    tokio::task::block_in_place(|| {
        for line in std::io::stdin().lines() {
            world.rename_elsewhere(&line.unwrap().parse().unwrap(), "Changed");
        }
    });
}

/// 98,000 single events over ten years and 2,000 series that never end, each week. Nothing is asserted but that it works: the
/// numbers are printed, and the memory is that of this side alone.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "a measurement: --release -- --ignored --nocapture a_large_calendar"]
#[expect(clippy::print_stdout, reason = "it is a measurement")]
async fn a_large_calendar() {
    use std::io::{BufRead as _, Write as _};

    const IS_SERVER: &str = "MY_MAIL_TEST_LARGE_SERVER";
    if std::env::var_os(IS_SERVER).is_some() {
        return large_server().await;
    }
    let mut server = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["a_large_calendar", "--exact", "--ignored", "--nocapture"])
        .env(IS_SERVER, "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = std::io::BufReader::new(server.stdout.take().unwrap()).lines();
    // It is kept to the end: the server's last words need somebody who listens.
    let address = said
        .find_map(|line| Some(line.unwrap().strip_prefix("server at ")?.parse().unwrap()))
        .unwrap();
    let mut world = World::google().await;
    world.client = world.google_at(&address).in_zone(BERLIN).unwrap();
    let _ = memory();
    println!("before: {:?} MB", memory());
    let mut bench = Bench::new(world).await;
    let begins = std::time::Instant::now();
    let took = |what: &str| println!("{what}: {:?}, memory {:?} MB", begins.elapsed(), memory());
    bench.start();
    bench.is_current().await;
    took("read and stored");
    bench.is_counted().await;
    took("counted");
    let week = ViewSpan {
        from: at("2027-03-15T00:00:00Z"),
        until: at("2027-03-22T00:00:00Z"),
        first: day(3, 15),
        end: day(3, 22),
    };
    let look = async |bench: &Bench, what: &str| {
        let begins = std::time::Instant::now();
        let view = bench.store().calendar_view(week).await.unwrap();
        println!("{what}: {} rows in {:?}", view.rows.len(), begins.elapsed());
        view.rows.len()
    };
    let rows = look(&bench, "a week").await;
    assert!(rows > 2000);
    look(&bench, "the week again").await;
    // One change made elsewhere.
    let begins = std::time::Instant::now();
    writeln!(server.stdin.as_ref().unwrap(), "event60001").unwrap();
    bench.engine().refresh();
    bench.is_read().await;
    println!("one change is read: {:?}", begins.elapsed());
    // One of the user's.
    let begins = std::time::Instant::now();
    bench
        .creates(hour(3, 16, 13), titled("Garden"), Duration::ZERO)
        .await;
    println!("a new event is stored: {:?}", begins.elapsed());
    bench.ends(ItemEnd::Over).await;
    println!("and at the server: {:?}", begins.elapsed());
    // Another zone has everything counted again.
    let begins = std::time::Instant::now();
    bench.engine().woke(Some("America/New_York".to_owned()));
    bench.is_read().await;
    bench.is_counted().await;
    println!(
        "another zone: {:?}, memory {:?} MB",
        begins.elapsed(),
        memory()
    );
    look(&bench, "the week there").await;
    bench.stop().await;
    bench.zone = "America/New_York".to_owned();
    let begins = std::time::Instant::now();
    bench.start();
    bench.is_current().await;
    println!(
        "a new start: {:?}, memory {:?} MB",
        begins.elapsed(),
        memory()
    );
    bench.stop().await;
    let size: u64 = std::fs::read_dir(bench.home.dir.path())
        .unwrap()
        .filter_map(|file| Some(file.ok()?.metadata().ok()?.len()))
        .sum();
    println!("on the disk: {} MB", size / 1_048_576);
    // Without a line to wait for it ends.
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}

/// The user was told that a whole series loses nothing, and then a meeting of it is changed: by them, or by somebody else.
#[tokio::test]
async fn a_whole_series_that_would_lose_something_now_is_asked_about() {
    for is_own_change in [true, false] {
        let mut bench = Bench::ready(World::microsoft().await).await;
        bench
            .creates(hour(3, 15, 9), weekly("Stand-up"), Duration::ZERO)
            .await;
        bench.ends(ItemEnd::Over).await;
        bench.is_current().await;
        bench.is_counted().await;
        bench.stop().await;
        let (_, open) = bench.open("Stand-up").await;
        let one = Some(key(3, 29, 9));
        if is_own_change {
            bench.series_change(one, titled("Only this")).await;
        }
        let later = EventWish {
            time: Some(hour(3, 15, 10)),
            ..EventWish::default()
        };
        bench.series_change(None, later.clone()).await;
        if !is_own_change {
            let id = format!("{}_2027-03-29", open.event.id.as_str());
            let words = serde_json::json!({"subject": "Only this"});
            let fake = bench.world.graph();
            fake.mailbox().calendar().change_elsewhere(&id, &words);
        }
        bench.catches_up();
        bench.start();
        if is_own_change {
            bench.ends(ItemEnd::Over).await;
        }
        bench.ends(ItemEnd::Question).await;
        let waiting = bench.waiting().await;
        assert_eq!(waiting.len(), 1, "own {is_own_change}");
        assert_eq!(waiting[0].problem.as_deref(), Some(LOSES_SOMETHING));
        let writes = bench.world.writes();
        tokio::time::sleep(bench.config.changes_every * 3).await;
        assert_eq!(bench.world.writes(), writes, "nothing goes on by itself");

        // The user is shown what goes, and agrees.
        let kept = bench.store().item_kept(waiting[0].id).await.unwrap();
        let kept = kept.unwrap();
        let client = bench.world.client.clone();
        let start = client.plan_whole(&bench.world.calendar, &kept, &later);
        let my_mail_model::WholeStart::Ready(losses) = start.await.unwrap() else {
            panic!("own {is_own_change}: another series")
        };
        assert_eq!(losses.changed.len(), 1);
        let ItemCall::Event(mut call) = waiting[0].call.clone() else {
            panic!("a change")
        };
        let EventWork::Change { loses, .. } = &mut call.work else {
            panic!("a change")
        };
        **loses = losses;
        let call = ItemCall::Event(call);
        let changed = bench
            .store()
            .replace_item_change(waiting[0].id, call, Some(kept));
        assert!(changed.await.unwrap());
        bench.engine().changed();
        bench.ends(ItemEnd::Over).await;
        let whole = [
            "03-15 10:00 Stand-up",
            "03-22 10:00 Stand-up",
            "03-29 10:00 Stand-up",
        ];
        bench.shows(&whole).await;
        bench.stop().await;
    }
}

/// A file the store has a copy of, for an event that is being written.
async fn copied(bench: &Bench) -> my_mail_model::NewEventFile {
    let store = bench.store().clone();
    let copied = store
        .copy_for_draft(&mut &b"plan"[..], 100, &|| true)
        .unwrap();
    let file = my_mail_model::NewEventFile {
        copy: copied.stored().to_owned(),
        name: "Plan.pdf".to_owned(),
        size: copied.size(),
        sha256: copied.sha256().unwrap(),
    };
    let row = my_mail_store::EventDraftRow {
        id: None,
        account: bench.account,
        calendar: Some(bench.calendar().await),
        event: None,
        is_change: false,
        fields: "{}".to_owned(),
        time: OccurrenceTime::Timed(spring().from, spring().until),
        files: vec![file.copy.clone()],
        changed_at: spring().from,
    };
    store
        .keep_event_draft_with(row, vec![copied])
        .await
        .unwrap();
    file
}

fn with(file: &my_mail_model::NewEventFile) -> EventWish {
    EventWish {
        files: Some(my_mail_model::FilesWish {
            add: vec![file.clone()],
            ..my_mail_model::FilesWish::default()
        }),
        ..titled("Site visit")
    }
}

/// Its file is refused, and taking the new event back too. That is tried a few times, and then nobody says that nothing was made.
#[tokio::test]
async fn an_event_that_could_not_be_taken_back_may_be_there() {
    let mut bench = Bench::ready(World::microsoft().await).await;
    let file = copied(&bench).await;
    for (part, status, code) in [
        ("/attachments", 400, "ErrorInvalidArgument"),
        ("DELETE", 403, "ErrorAccessDenied"),
    ] {
        let trouble = graph::Trouble::Refused(status, code);
        let mut mailbox = bench.world.graph().mailbox();
        mailbox.write_fails(part, 99, trouble);
    }
    bench
        .creates(hour(3, 16, 13), with(&file), Duration::ZERO)
        .await;
    bench.ends(ItemEnd::Failed).await;
    let waiting = bench.waiting().await;
    assert_eq!(waiting[0].state, ItemState::Failed);
    let problem = waiting[0].problem.as_deref().unwrap();
    assert_eq!(
        my_mail_sync::WhyNot::of(problem),
        my_mail_sync::WhyNot::NotSeen
    );
    assert_eq!(bench.world.count(), 1, "made once, and still there");
    let tries = bench.world.graph().mailbox().wrote("DELETE");
    assert_eq!(tries, usize::try_from(my_mail_store::MOST_TRIES).unwrap());
}

/// The store knows where a copy is, and the server has the file before the change is over.
#[tokio::test]
async fn a_file_goes_along_with_the_event() {
    let mut bench = Bench::ready(World::microsoft().await).await;
    let file = copied(&bench).await;
    bench
        .creates(hour(3, 16, 13), with(&file), Duration::ZERO)
        .await;
    bench.ends(ItemEnd::Over).await;
    bench.is_all_sent().await;
    let files = || {
        let mut mailbox = bench.world.graph().mailbox();
        let book = mailbox.calendar();
        let id = book.event_named("c-main", "Site visit");
        id.map(|id| book.files_on(&id))
    };
    assert_eq!(files().unwrap(), ["Plan.pdf"]);

    // One the store does not have ends the change before anything is sent.
    let lost = my_mail_model::NewEventFile {
        copy: "never made".to_owned(),
        ..file
    };
    bench.changes("Site visit", with(&lost)).await;
    bench.ends(ItemEnd::Failed).await;
    let waiting = bench.waiting().await;
    let problem = waiting[0].problem.as_deref().unwrap();
    assert_eq!(
        my_mail_sync::WhyNot::of(problem),
        my_mail_sync::WhyNot::FileGone
    );
}
