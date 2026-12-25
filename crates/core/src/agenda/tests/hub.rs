//! The hub over a real store, with a fake Microsoft Graph and a clock moved by hand.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail_auth::AccessToken;
use my_mail_graph::{
    AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenProblem, TokenUnavailable,
};
use my_mail_model::{AccountId, AppRegistration, DisplayName, IdentityKey, NewAccount};
use my_mail_store::Store;
use my_mail_sync::Connectivity;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::super::clock::{Clock, Now};
use super::super::view::*;
use super::super::{Input, Parts, open};
use super::*;
use crate::accounts::ParentWindow;
use crate::accounts::portal::BrowserError;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::reading::Desktop;
use crate::test_server::own_server;
use crate::{Event, Events, Settings};

const PATIENCE: Duration = Duration::from_secs(20);
const QUIET: Duration = Duration::from_millis(250);
const TEAMS: &str = "https://teams.microsoft.com/meet/1";

/// An account's tokens: each account has its own, so the fake Graph can tell them apart.
#[derive(Clone)]
struct Tokens(Arc<Source>);

struct Source {
    token: String,
    problem: Mutex<Option<TokenProblem>>,
    refused: Mutex<Vec<Option<String>>>,
    /// No token is given while this is so.
    held: watch::Sender<bool>,
}

impl Tokens {
    fn new(token: &str) -> Self {
        Self(Arc::new(Source {
            token: token.to_owned(),
            problem: Mutex::new(None),
            refused: Mutex::default(),
            held: watch::Sender::new(false),
        }))
    }

    /// Waits until somebody wants a token that is held back.
    async fn wanted(&self) {
        let waiting = async {
            while self.0.held.receiver_count() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, waiting).await.unwrap();
    }
}

impl AccessTokens for Tokens {
    async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
        let _ = self.0.held.subscribe().wait_for(|held| !held).await;
        let hour = std::time::SystemTime::now() + Duration::from_secs(3600);
        let problem = *self.0.problem.lock().unwrap();
        match problem {
            Some(problem) => Err(TokenUnavailable::bare(problem)),
            None => Ok(AccessToken::new(self.0.token.clone(), hour)),
        }
    }

    async fn reject(&self, _refused: &AccessToken) {}
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn refused(&self, claims: Option<String>) {
        self.0.refused.lock().unwrap().push(claims);
    }
}

/// A clock moved by hand. Moving it wakes whoever waits, like the real one.
#[derive(Clone)]
pub(crate) struct ManualClock(watch::Sender<(Now, TimeZone)>);

impl ManualClock {
    pub(crate) fn new(wall: Timestamp, zone: TimeZone) -> Self {
        Self(watch::Sender::new((Now { wall, steady: 0 }, zone)))
    }

    /// Time goes by; asleep, only on the wall.
    pub(crate) fn pass(&self, millis: i64, asleep: bool) {
        self.0.send_modify(|(now, _)| {
            now.wall = Timestamp::from_unix_millis(now.wall.unix_millis() + millis);
            if !asleep {
                now.steady += millis;
            }
        });
    }
}

impl ManualClock {
    /// The computer is somewhere else.
    pub(crate) fn travel(&self, zone: TimeZone) {
        self.0.send_modify(|(_, there)| *there = zone);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Now {
        self.0.borrow().0
    }

    fn zone(&self) -> impl Future<Output = TimeZone> + Send {
        std::future::ready(self.0.borrow().1.clone())
    }

    async fn until(&self, time: Timestamp) {
        let mut clock = self.0.subscribe();
        let start = clock.borrow_and_update().0;
        let done = |(now, _): &(Now, TimeZone)| now.wall >= time || now.jumped_since(start);
        let _ = clock.wait_for(done).await;
    }
}

/// Opens nothing, and notes what it was asked to.
#[derive(Clone, Default)]
struct FakeDesktop {
    opened: Arc<Mutex<Vec<String>>>,
    refuses: Arc<Mutex<bool>>,
}

impl Desktop for FakeDesktop {
    fn open_link(
        &self,
        url: String,
        _: ParentWindow,
    ) -> impl Future<Output = Result<(), BrowserError>> + Send {
        self.opened.lock().unwrap().push(url);
        let refuses = *self.refuses.lock().unwrap();
        std::future::ready(if refuses {
            Err(BrowserError::Refused(2))
        } else {
            Ok(())
        })
    }

    fn open_file(
        &self,
        _: &std::path::Path,
        _: std::fs::File,
        _: ParentWindow,
    ) -> impl Future<Output = Result<(), BrowserError>> + Send {
        std::future::ready(Err(BrowserError::Refused(2)))
    }
}

/// What the fake Graph answers one account.
type Answers = Arc<Mutex<Vec<(u16, Value)>>>;

/// Answers the first account from the first list and the second from the other; the last answer of
/// a list stays.
struct Calendars([Answers; 2]);

impl Respond for Calendars {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let second = request.headers["authorization"]
            .to_str()
            .unwrap()
            .ends_with('2');
        let mut answers = self.0[usize::from(second)].lock().unwrap();
        let (status, body) = if answers.len() > 1 {
            answers.remove(0)
        } else {
            answers[0].clone()
        };
        ResponseTemplate::new(status).set_body_json(body)
    }
}

fn utc(time: Timestamp) -> String {
    jiff::Timestamp::from_millisecond(time.unix_millis())
        .unwrap()
        .to_string()
        .trim_end_matches('Z')
        .to_owned()
}

/// An event as Graph has it, at Berlin's local times.
fn event(id: &str, start: &str, end: &str) -> Value {
    json!({
        "id": id,
        "subject": id,
        "isAllDay": false,
        "isCancelled": false,
        "showAs": "busy",
        "type": "singleInstance",
        "responseStatus": {"response": "accepted"},
        "onlineMeeting": {"joinUrl": TEAMS},
        "webLink": "https://outlook.office365.com/owa/?itemid=1",
        "start": {"dateTime": utc(local(&berlin(), start)), "timeZone": "UTC"},
        "end": {"dateTime": utc(local(&berlin(), end)), "timeZone": "UTC"}
    })
}

fn calendar(events: &[Value]) -> (u16, Value) {
    (200, json!({ "value": events }))
}

fn failure(status: u16, code: &str) -> (u16, Value) {
    (
        status,
        json!({"error": {"code": code, "message": "Made up."}}),
    )
}

fn morning() -> (u16, Value) {
    calendar(&[
        event("Stand-up", "2026-12-22T09:30", "2026-12-22T10:00"),
        event("Tomorrow", "2026-12-23T09:30", "2026-12-23T10:00"),
    ])
}

struct Bench {
    server: MockServer,
    answers: [Answers; 2],
    store: Store,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    settings: watch::Sender<Settings>,
    clock: ManualClock,
    desktop: FakeDesktop,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    dir: tempfile::TempDir,
}

impl Bench {
    /// `accounts` accounts whose calendars answer `first`, at 08:00 in Berlin.
    async fn new(accounts: u8, first: (u16, Value)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        for n in 1..=accounts {
            add_account(&store, n).await;
        }
        Self::over(dir, store, first, Connectivity::Unknown).await
    }

    async fn over(
        dir: tempfile::TempDir,
        store: Store,
        first: (u16, Value),
        connectivity: Connectivity,
    ) -> Self {
        let server = own_server().await;
        let answers: [Answers; 2] = [(); 2].map(|()| Arc::new(Mutex::new(vec![first.clone()])));
        Mock::given(method("GET"))
            .and(path("/v1.0/me/calendarView"))
            .respond_with(Calendars(answers.clone()))
            .mount(&server)
            .await;
        let mut boxes = Vec::new();
        for (n, account) in store.accounts().await.unwrap().into_iter().enumerate() {
            boxes.push((account.id, Tokens::new(&format!("FAKE-token-{}", n + 1))));
        }
        let clock = ManualClock::new(local(&berlin(), "2026-12-22T08:00"), berlin());
        let mailboxes = watch::Sender::new(boxes);
        let network = watch::Sender::new(connectivity);
        let settings = watch::Sender::new(Settings::default());
        let desktop = FakeDesktop::default();
        let (tx, rx) = mpsc::unbounded_channel();
        let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
        let once = RetryPolicy::new(0, Duration::ZERO, Duration::ZERO);
        let graph = GraphConfig::default()
            .with_endpoint(GraphEndpoint::at(base).unwrap())
            .with_retry(once);
        let opened = open(Parts {
            store: store.clone(),
            clients: Clients::new(graph, store.clone()),
            mailboxes: mailboxes.subscribe(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            desktop: desktop.clone(),
            clock: clock.clone(),
            events: EventSink::new(tx),
        });
        Self {
            server,
            answers,
            store,
            mailboxes,
            network,
            settings,
            clock,
            desktop,
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            dir,
        }
    }

    fn account(&self, index: usize) -> AccountId {
        self.mailboxes.borrow()[index].0
    }

    fn key(&self, event: &str) -> EventKey {
        EventKey {
            account: self.account(0),
            event: event.parse().unwrap(),
        }
    }

    fn send(&self, command: AgendaCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn answer(&self, account: usize, answers: Vec<(u16, Value)>) {
        *self.answers[account].lock().unwrap() = answers;
    }

    async fn requests(&self) -> usize {
        self.server.received_requests().await.unwrap().len()
    }

    async fn event(&mut self) -> AgendaEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv())
            .await
            .expect("an event in time")
            .unwrap();
        let Event::Agenda(event) = event else {
            panic!("{event:?}");
        };
        event
    }

    async fn agenda(&mut self, wanted: impl Fn(&Agenda) -> bool) -> Agenda {
        loop {
            if let AgendaEvent::Agenda(agenda) = self.event().await
                && wanted(&agenda)
            {
                return agenda;
            }
        }
    }

    async fn current(&mut self) -> Agenda {
        self.agenda(|agenda| agenda.known == Known::Current).await
    }

    async fn card(&mut self, wanted: impl Fn(&Card) -> bool) -> Card {
        loop {
            if let AgendaEvent::Card(card) = self.event().await
                && wanted(&card)
            {
                return card;
            }
        }
    }

    async fn details(&mut self, wanted: impl Fn(&EventDetails) -> bool) -> EventDetails {
        loop {
            if let AgendaEvent::Details(details) = self.event().await
                && wanted(&details)
            {
                return *details;
            }
        }
    }

    /// Lets everything on its way arrive.
    async fn settle(&mut self) -> Vec<AgendaEvent> {
        let mut heard = Vec::new();
        while let Ok(event) = tokio::time::timeout(QUIET, self.events.recv()).await {
            if let Some(Event::Agenda(event)) = event {
                heard.push(event);
            }
        }
        heard
    }

    /// Waits until this many requests were made in all, and no more come.
    async fn asked(&mut self, count: usize) {
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while self.requests().await < count {
            assert!(tokio::time::Instant::now() < deadline, "asks {count} times");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.settle().await;
        assert_eq!(self.requests().await, count);
    }

    async fn stop(self) -> (tempfile::TempDir, Store) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        self.hub.await.unwrap();
        (self.dir, self.store)
    }
}

async fn add_account(store: &Store, n: u8) {
    let guid = |tail: u8| format!("00000000-0000-4000-8000-0000000000{tail:02x}");
    store
        .add_account(NewAccount::microsoft(
            IdentityKey {
                tenant_id: guid(0xaa).parse().unwrap(),
                object_id: guid(n).parse().unwrap(),
            },
            "me@example.com".parse().unwrap(),
            DisplayName::new("Test Person"),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap();
}

fn titles(agenda: &Agenda) -> Vec<(u8, String)> {
    agenda
        .days
        .iter()
        .flat_map(|day| day.timed.iter().map(|row| (day.ahead, row.title.clone())))
        .collect()
}

fn row(ahead: u8, title: &str) -> (u8, String) {
    (ahead, title.to_owned())
}

fn trouble(agenda: &Agenda) -> Vec<Trouble> {
    agenda.troubles.iter().map(|one| one.trouble).collect()
}

const MINUTE: i64 = 60_000;

#[tokio::test]
async fn it_is_read_kept_and_there_without_a_connection() {
    let mut bench = Bench::new(1, morning()).await;
    assert!(matches!(
        bench.event().await,
        AgendaEvent::Agenda(Agenda { known: Known::Loading, ref days, .. }) if days.is_empty()
    ));
    assert!(matches!(
        bench.event().await,
        AgendaEvent::Card(Card {
            content: CardContent::Hidden,
            ..
        })
    ));
    let agenda = bench.current().await;
    assert_eq!(titles(&agenda), [row(0, "Stand-up"), row(1, "Tomorrow")]);
    let card = bench.card(|_| true).await;
    let CardContent::Meeting(next) = card.content else {
        panic!("{card:?}");
    };
    assert_eq!(
        (next.title.as_str(), next.countdown),
        ("Stand-up", Countdown::StartsAt)
    );
    // From yesterday's first moment to two weeks ahead, in the user's time zone.
    let asked = bench.server.received_requests().await.unwrap();
    let query: Vec<String> = asked[0]
        .url
        .query_pairs()
        .take(2)
        .map(|(_, value)| value.into_owned())
        .collect();
    assert_eq!(query, ["2026-12-20T23:00:00Z", "2027-01-05T23:00:00Z"]);

    let (dir, store) = bench.stop().await;
    let mut bench = Bench::over(dir, store, morning(), Connectivity::Offline).await;
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    let read_at = local(&berlin(), "2026-12-22T08:00");
    let as_of = Known::AsOf {
        read_at,
        offline: true,
    };
    assert_eq!((agenda.known, titles(&agenda).len()), (as_of, 2));
    let card = bench.card(|_| true).await;
    let said = AsOf {
        read_at,
        offline: true,
    };
    assert_eq!(card.as_of, Some(said));
    assert_eq!(bench.requests().await, 0);
    // The connection is back.
    bench.network.send_replace(Connectivity::Online);
    bench.current().await;
    assert_eq!(bench.requests().await, 1);
    bench.stop().await;
}

#[tokio::test]
async fn what_was_kept_too_long_ago_says_nothing_about_today() {
    let mut bench = Bench::new(1, morning()).await;
    bench.current().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.clock.pass(9 * 24 * 60 * MINUTE, true);
    let agenda = bench
        .agenda(|agenda| {
            agenda
                .days
                .first()
                .is_some_and(|day| day.day.date().2 == 31)
        })
        .await;
    assert!(matches!(agenda.known, Known::AsOf { offline: true, .. }));
    bench.clock.pass(9 * 24 * 60 * MINUTE, true);
    let agenda = bench
        .agenda(|agenda| !matches!(agenda.known, Known::AsOf { .. }))
        .await;
    assert_eq!(agenda.known, Known::Unavailable { offline: true });
    assert_eq!(agenda.days, [] as [AgendaDay; 0]);
    bench.stop().await;
}

#[tokio::test]
async fn it_is_read_every_few_minutes_and_told_only_when_it_changed() {
    let mut bench = Bench::new(1, morning()).await;
    bench.asked(1).await;
    bench.clock.pass(4 * MINUTE, false);
    bench.asked(1).await;
    bench.clock.pass(MINUTE, false);
    bench.asked(2).await;
    assert_eq!(bench.settle().await, []);
    bench.answer(
        0,
        vec![calendar(&[event(
            "New",
            "2026-12-22T11:00",
            "2026-12-22T12:00",
        )])],
    );
    bench.clock.pass(5 * MINUTE, false);
    let agenda = bench.current().await;
    assert_eq!(titles(&agenda), [row(0, "New")]);
    // News about a meeting: soon, and once for several.
    for _ in 0..3 {
        let account = bench.account(0);
        bench.inputs.send(Input::Changed(account)).unwrap();
    }
    bench.asked(3).await;
    bench.clock.pass(3_000, false);
    bench.asked(4).await;
    // "Try again" is at once; a look only when it was read a while ago.
    bench.send(AgendaCommand::Refresh);
    bench.asked(5).await;
    bench.inputs.send(Input::Looked).unwrap();
    bench.asked(5).await;
    bench.clock.pass(MINUTE, false);
    bench.send(AgendaCommand::Show { shown: true });
    bench.asked(6).await;
    bench.stop().await;
}

#[tokio::test]
async fn time_goes_by_on_the_screen_without_a_request() {
    let mut bench = Bench::new(1, morning()).await;
    bench.asked(1).await;
    // 09:18: twelve minutes to go. The readings in between say the same.
    bench.clock.pass(78 * MINUTE, false);
    let countdown = |wanted| move |card: &Card| matches!(&card.content, CardContent::Meeting(next) if next.countdown == wanted);
    bench.card(countdown(Countdown::StartsIn(12))).await;
    bench.clock.pass(MINUTE, false);
    bench.card(countdown(Countdown::StartsIn(11))).await;
    bench.clock.pass(11 * MINUTE, false);
    let agenda = bench
        .agenda(|agenda| agenda.days[0].timed[0].phase == Phase::Now)
        .await;
    assert!(agenda.days[0].timed[0].join);
    assert_eq!(agenda.begun, 1);
    bench.clock.pass(30 * MINUTE, false);
    bench
        .card(|card| card.content == CardContent::NothingElseToday)
        .await;
    // Midnight: tomorrow is today.
    bench.clock.pass(14 * 60 * MINUTE, false);
    let agenda = bench
        .agenda(|agenda| agenda.days[0].day.date().2 == 23)
        .await;
    assert_eq!(titles(&agenda), [row(0, "Tomorrow")]);
    bench.stop().await;
}

#[tokio::test]
async fn the_minute_is_told_only_while_the_agenda_is_shown() {
    let mut bench = Bench::new(1, morning()).await;
    bench.asked(1).await;
    let minutes = |heard: Vec<AgendaEvent>| -> Vec<i64> {
        heard
            .iter()
            .filter_map(|event| match event {
                AgendaEvent::Now(at) => Some(at.unix_millis()),
                _ => None,
            })
            .collect()
    };
    let eight = local(&berlin(), "2026-12-22T08:00").unix_millis();
    bench.clock.pass(20_000, false);
    assert_eq!(minutes(bench.settle().await), [] as [i64; 0]);
    bench.send(AgendaCommand::Show { shown: true });
    assert_eq!(minutes(bench.settle().await), [eight]);
    bench.clock.pass(30_000, false);
    assert_eq!(minutes(bench.settle().await), [] as [i64; 0]);
    bench.clock.pass(10_000, false);
    assert_eq!(minutes(bench.settle().await), [eight + MINUTE]);
    bench.send(AgendaCommand::Show { shown: false });
    bench.clock.pass(MINUTE, false);
    assert_eq!(minutes(bench.settle().await), [] as [i64; 0]);
    bench.stop().await;
}

#[tokio::test]
async fn sleep_and_another_time_zone_are_noticed() {
    let mut bench = Bench::new(1, morning()).await;
    bench.asked(1).await;
    bench.clock.pass(24 * 60 * MINUTE, true);
    let agenda = bench
        .agenda(|agenda| {
            agenda
                .days
                .first()
                .is_some_and(|day| day.day.date().2 == 23)
        })
        .await;
    assert_eq!(titles(&agenda), [row(0, "Tomorrow")]);
    bench.asked(2).await;
    // In Tokyo it is 16:00, and the meeting is at 17:30.
    bench.clock.0.send_modify(|(_, zone)| *zone = tokyo());
    bench.inputs.send(Input::Looked).unwrap();
    bench.settle().await;
    bench.clock.pass(8 * 60 * MINUTE, false);
    bench
        .agenda(|agenda| agenda.days[0].day.date().2 == 24)
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn an_account_without_a_calendar_is_no_trouble_for_the_other() {
    let mut bench = Bench::new(2, morning()).await;
    bench.current().await;
    bench.settle().await;
    bench.answer(1, vec![failure(403, "ErrorAccessDenied")]);
    bench.send(AgendaCommand::Refresh);
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    assert_eq!(agenda.known, Known::Current);
    assert_eq!(trouble(&agenda), [Trouble::NoCalendar]);
    assert_eq!(titles(&agenda).len(), 2);
    bench.settle().await;
    assert_eq!(bench.store.agendas().await.unwrap().len(), 1);
    // Asked again after an hour, not every five minutes; the other one is.
    let before = bench.requests().await;
    bench.clock.pass(5 * MINUTE, false);
    bench.asked(before + 1).await;
    bench.answer(0, vec![failure(404, "ErrorItemNotFound")]);
    bench.clock.pass(5 * MINUTE, false);
    let agenda = bench.agenda(|agenda| agenda.troubles.len() == 2).await;
    assert_eq!(agenda.known, Known::NoCalendar);
    bench.stop().await;
}

#[tokio::test]
async fn a_failing_calendar_is_asked_less_and_less() {
    let mut bench = Bench::new(1, failure(503, "ServiceNotAvailable")).await;
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    assert_eq!(agenda.known, Known::Unavailable { offline: false });
    bench.asked(1).await;
    bench.clock.pass(MINUTE, false);
    bench.asked(2).await;
    bench.clock.pass(MINUTE, false);
    bench.asked(2).await;
    bench.clock.pass(MINUTE, false);
    bench.asked(3).await;
    // "Try again" does not wait.
    bench.answer(0, vec![morning()]);
    bench.send(AgendaCommand::Refresh);
    let agenda = bench.current().await;
    assert_eq!(trouble(&agenda), []);
    // Later failures leave what is there, until it is old.
    bench.answer(0, vec![failure(503, "ServiceNotAvailable")]);
    bench.clock.pass(5 * MINUTE, false);
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    assert_eq!((agenda.known, titles(&agenda).len()), (Known::Current, 2));
    bench.clock.pass(10 * MINUTE, false);
    let agenda = bench.agenda(|agenda| agenda.known != Known::Current).await;
    assert!(matches!(agenda.known, Known::AsOf { offline: false, .. }));
    bench.stop().await;
}

#[tokio::test]
async fn a_refused_sign_in_waits_for_the_next() {
    let mut bench = Bench::new(1, failure(401, "InvalidAuthenticationToken")).await;
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    assert_eq!(trouble(&agenda), [Trouble::SignInAgain]);
    let tokens = bench.mailboxes.borrow()[0].1.clone();
    assert_eq!(*tokens.0.refused.lock().unwrap(), [None]);
    bench.settle().await;
    let asked = bench.requests().await;
    bench.send(AgendaCommand::Refresh);
    bench.clock.pass(24 * 60 * MINUTE, true);
    bench.asked(asked).await;
    bench.answer(0, vec![morning()]);
    let account = bench.account(0);
    bench
        .mailboxes
        .send_replace(vec![(account, Tokens::new("FAKE-new-1"))]);
    bench.current().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_locked_keyring_is_asked_only_by_the_user() {
    let mut bench = Bench::new(1, morning()).await;
    bench.current().await;
    let tokens = bench.mailboxes.borrow()[0].1.clone();
    *tokens.0.problem.lock().unwrap() = Some(TokenProblem::KeyringLocked);
    bench.clock.pass(5 * MINUTE, false);
    let agenda = bench.agenda(|agenda| !agenda.troubles.is_empty()).await;
    assert_eq!(trouble(&agenda), [Trouble::KeyringLocked]);
    *tokens.0.problem.lock().unwrap() = None;
    bench.settle().await;
    bench.clock.pass(5 * MINUTE, false);
    bench.asked(1).await;
    bench.send(AgendaCommand::Refresh);
    bench.agenda(|agenda| agenda.troubles.is_empty()).await;
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_leaves_takes_its_meetings_along() {
    let mut bench = Bench::new(2, morning()).await;
    bench.agenda(|agenda| titles(agenda).len() == 4).await;
    let first = bench.mailboxes.borrow()[0].clone();
    bench.mailboxes.send_replace(vec![first]);
    let agenda = bench.agenda(|agenda| titles(agenda).len() == 2).await;
    assert_eq!(agenda.known, Known::Current);
    bench.mailboxes.send_replace(Vec::new());
    let agenda = bench.agenda(|agenda| agenda.days.is_empty()).await;
    assert_eq!(agenda.known, Known::NoCalendar);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_leaves_is_not_read_to_the_end() {
    let mut bench = Bench::new(1, morning()).await;
    bench.asked(1).await;
    let tokens = bench.mailboxes.borrow()[0].1.clone();
    tokens.0.held.send_replace(true);
    bench.send(AgendaCommand::Refresh);
    tokens.wanted().await;
    bench.mailboxes.send_replace(Vec::new());
    bench.agenda(|agenda| agenda.days.is_empty()).await;
    tokens.0.held.send_replace(false);
    bench.asked(1).await;
    bench.stop().await;
}

#[tokio::test]
async fn the_card_can_be_turned_off() {
    let mut bench = Bench::new(1, morning()).await;
    bench.current().await;
    bench.settle().await;
    let off = Settings {
        next_meeting: false,
        ..Settings::default()
    };
    bench.settings.send_replace(off);
    let card = bench.card(|_| true).await;
    assert_eq!(card.content, CardContent::Hidden);
    bench.settings.send_replace(Settings::default());
    bench
        .card(|card| matches!(card.content, CardContent::Meeting(_)))
        .await;
    bench.stop().await;
}

fn series_of_stand_ups() -> (u16, Value) {
    let mut stand_up = event("Stand-up", "2026-12-22T09:30", "2026-12-22T10:00");
    stand_up["type"] = json!("occurrence");
    stand_up["seriesMasterId"] = json!("series");
    calendar(&[stand_up])
}

#[tokio::test]
async fn details_find_out_how_a_series_repeats_once() {
    let mut bench = Bench::new(1, series_of_stand_ups()).await;
    let mut master = event("Stand-up", "2026-12-01T09:30", "2026-12-01T10:00");
    master["type"] = json!("seriesMaster");
    master["recurrence"] = json!({
        "pattern": {
            "type": "weekly", "interval": 1, "firstDayOfWeek": "monday",
            "daysOfWeek": ["monday", "tuesday", "wednesday", "thursday", "friday"]
        },
        "range": {"type": "noEnd", "startDate": "2026-12-01"}
    });
    Mock::given(method("GET"))
        .and(path("/v1.0/me/events/series"))
        .respond_with(ResponseTemplate::new(200).set_body_json(master))
        .expect(1)
        .mount(&bench.server)
        .await;
    bench.current().await;
    let event = bench.key("Stand-up");
    bench.send(AgendaCommand::OpenDetails {
        event: event.clone(),
    });
    let details = bench.details(|_| true).await;
    assert_eq!(details.repeats, Repeats::Yes);
    assert_eq!(details.join_link.unwrap().0, TEAMS);
    let every_weekday = Repeats::Pattern(RepeatPattern::Weekly {
        every: 1,
        days: vec![0, 1, 2, 3, 4],
    });
    let known = |details: &EventDetails| details.repeats != Repeats::Yes;
    assert_eq!(bench.details(known).await.repeats, every_weekday);
    bench.settle().await;
    // Again, and after a restart without a connection.
    bench.send(AgendaCommand::CloseDetails);
    bench.send(AgendaCommand::OpenDetails {
        event: event.clone(),
    });
    assert_eq!(bench.details(|_| true).await.repeats, every_weekday);
    bench.server.verify().await;
    let (dir, store) = bench.stop().await;
    let mut bench = Bench::over(dir, store, morning(), Connectivity::Offline).await;
    bench.send(AgendaCommand::OpenDetails { event });
    assert_eq!(bench.details(|_| true).await.repeats, every_weekday);
    bench.stop().await;
}

#[tokio::test]
async fn details_go_with_their_meeting() {
    let mut bench = Bench::new(1, morning()).await;
    bench.current().await;
    let event = bench.key("Stand-up");
    bench.send(AgendaCommand::OpenDetails {
        event: event.clone(),
    });
    bench.details(|_| true).await;
    // Told again when asked, and when the countdown changes.
    bench.settle().await;
    bench.send(AgendaCommand::Query);
    bench.details(|_| true).await;
    bench.clock.pass(78 * MINUTE, false);
    bench
        .details(|details| details.countdown == Some(Countdown::StartsIn(12)))
        .await;
    let mut cancelled = self::event("Stand-up", "2026-12-22T09:30", "2026-12-22T10:00");
    cancelled["isCancelled"] = json!(true);
    bench.settle().await;
    bench.answer(0, vec![calendar(&[cancelled])]);
    bench.send(AgendaCommand::Refresh);
    let gone = AgendaEvent::DetailsGone {
        event: event.clone(),
    };
    while bench.event().await != gone {}
    bench.settle().await;
    bench.send(AgendaCommand::OpenDetails { event });
    assert_eq!(bench.settle().await, [gone]);
    bench.stop().await;
}

#[tokio::test]
async fn links_open_in_the_browser_or_are_given_back() {
    let mut elsewhere = event("Elsewhere", "2026-12-22T11:00", "2026-12-22T12:00");
    elsewhere["onlineMeeting"] = json!({"joinUrl": "https://meet.example.com/1"});
    elsewhere["webLink"] = json!("http://outlook.example.com/");
    let stand_up = event("Stand-up", "2026-12-22T09:30", "2026-12-22T10:00");
    // A service that is known, but not over https.
    let mut plain = event("Plain", "2026-12-22T13:00", "2026-12-22T14:00");
    plain["onlineMeeting"] = json!({"joinUrl": TEAMS.replace("https:", "http:")});
    let mut bench = Bench::new(1, calendar(&[stand_up, elsewhere, plain])).await;
    bench.current().await;
    let join = |event| AgendaCommand::Join {
        event,
        window: ParentWindow::default(),
    };
    let browse = |event| AgendaCommand::OpenInBrowser {
        event,
        window: ParentWindow::default(),
    };
    bench.send(join(bench.key("Stand-up")));
    bench.send(browse(bench.key("Stand-up")));
    // Neither has a link that may be opened.
    bench.send(join(bench.key("Elsewhere")));
    bench.send(browse(bench.key("Elsewhere")));
    bench.send(join(bench.key("Plain")));
    bench.settle().await;
    let mut opened = std::mem::take(&mut *bench.desktop.opened.lock().unwrap());
    opened.sort();
    assert_eq!(
        opened,
        ["https://outlook.office365.com/owa/?itemid=1", TEAMS]
    );
    *bench.desktop.refuses.lock().unwrap() = true;
    bench.send(join(bench.key("Stand-up")));
    let failed = AgendaEvent::LinkFailed {
        event: bench.key("Stand-up"),
        link: LinkText(TEAMS.to_owned()),
    };
    assert!(!format!("{failed:?}").contains("teams"));
    assert_eq!(bench.settle().await, [failed]);
    bench.send(join(bench.key("Nothing")));
    let gone = AgendaEvent::DetailsGone {
        event: bench.key("Nothing"),
    };
    assert_eq!(bench.settle().await, [gone]);
    bench.stop().await;
}

#[test]
fn without_mail_it_says_that_there_is_nothing() {
    let (tx, rx) = mpsc::unbounded_channel();
    let events = EventSink::new(tx);
    let event = EventKey {
        account: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
        event: "x".parse().unwrap(),
    };
    for command in [
        AgendaCommand::Query,
        AgendaCommand::Refresh,
        AgendaCommand::OpenDetails { event },
    ] {
        super::super::answer_without_mail(&command, &events);
    }
    let mut events = Events::new(rx);
    let kinds: Vec<&str> = std::iter::from_fn(|| events.try_recv())
        .map(|event| event.kind())
        .collect();
    assert_eq!(
        kinds,
        ["Agenda.Agenda", "Agenda.Card", "Agenda.DetailsGone"]
    );
}

/// What was asked before the network went away can still be answered. It is shown, and proves nothing about
/// the connection.
#[tokio::test]
async fn an_answer_from_before_the_drop_does_not_end_offline() {
    for status in [200, 500] {
        let mut bench = Bench::new(1, morning()).await;
        bench.current().await;
        let slow = ResponseTemplate::new(status)
            .set_body_json(morning().1)
            .set_delay(Duration::from_millis(400));
        Mock::given(method("GET"))
            .and(path("/v1.0/me/calendarView"))
            .respond_with(slow)
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&bench.server)
            .await;
        bench.clock.pass(6 * MINUTE, true);
        let deadline = tokio::time::Instant::now() + PATIENCE;
        while bench.requests().await < 2 {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        bench.network.send_replace(Connectivity::Offline);
        let offline = |known: &Known| matches!(known, Known::AsOf { offline: true, .. });
        bench.agenda(|agenda| offline(&agenda.known)).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        for event in bench.settle().await {
            if let AgendaEvent::Agenda(agenda) = event {
                assert!(offline(&agenda.known), "{status}: {:?}", agenda.known);
            }
        }
        assert_eq!(bench.requests().await, 2);
        // Nobody says any more whether there is a network: it is tried at once.
        bench.network.send_replace(Connectivity::Unknown);
        bench.current().await;
        assert_eq!(bench.requests().await, 3);
        bench.stop().await;
    }
}
