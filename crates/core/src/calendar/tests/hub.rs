//! The hub with its engines over a real store. The accounts are at made-up servers: a `CalDAV` one, Google, or Microsoft.

use std::collections::VecDeque;
use std::future::{Future, ready};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use my_mail_auth::AccessToken;
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_dav::{Dav, Kind};
use my_mail_google::fake::{ADDRESS, FakeGoogle};
use my_mail_graph::{AccessTokens, GraphConfig, GraphEndpoint, RetryPolicy, TokenUnavailable};
use my_mail_model::{
    AccountId, AppRegistration, Capabilities, ConfirmedFolders, DavServer, Day, DisplayName,
    Identity, NewAccess, NewAccount, Permissions,
};
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{KeptAgenda, Store};
use my_mail_sync::{Backoff, CalendarConfig, Connectivity};
use serde_json::json;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use super::super::clients::{CalendarsAt, NoCalendars};
use super::super::days::tests::day;
use super::super::places::Places;
use super::super::*;
use super::{local, zone};
use crate::Settings;
use crate::accounts::tokens::Mailboxes;
use crate::agenda::tests::hub::{FakeDesktop, ManualClock};
use crate::agenda::{Known, Trouble};
use crate::event::EventSink;
use crate::mail::clients::Clients;
use crate::mail::{At, Mailbox};
use crate::protection::OnlyMarks;
use crate::{Event, Events};

/// Everything of Google's calendar.
const CALENDAR: &str = "https://www.googleapis.com/auth/calendar";
const PATIENCE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_millis(300);

/// Where an account's calendars are.
#[derive(Clone)]
enum Where {
    Dav(Dav),
    Google(Arc<FakeGoogle>),
    Microsoft,
    Nowhere,
    NoPassword,
    Locked,
}

struct Sign {
    place: Mutex<Where>,
    refused: Mutex<usize>,
}

/// What signs in for an account.
#[derive(Clone)]
struct Tokens(Arc<Sign>);

impl Tokens {
    fn at(place: Where) -> Self {
        Self(Arc::new(Sign {
            place: Mutex::new(place),
            refused: Mutex::new(0),
        }))
    }

    fn goes_to(&self, place: Where) {
        *self.0.place.lock().unwrap() = place;
    }
}

impl AccessTokens for Tokens {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> {
        let hour = std::time::SystemTime::now() + Duration::from_hours(1);
        ready(Ok(AccessToken::new("FAKE-token".to_owned(), hour)))
    }

    async fn reject(&self, _refused: &AccessToken) {}
}

impl Mailbox for Tokens {
    fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    fn at(&self) -> At {
        match *self.0.place.lock().unwrap() {
            // Its mail is at a server of its own, and nothing is known of that here.
            Where::Dav(_) => At::Unknown,
            // Mail and calendars have one sign-in.
            _ => At::Microsoft,
        }
    }

    fn refused(&self, _claims: Option<String>) {
        *self.0.refused.lock().unwrap() += 1;
    }

    fn calendars_at(
        &self,
        _: Option<&DavServer>,
    ) -> impl Future<Output = Result<CalendarsAt, NoCalendars>> {
        let place = self.0.place.lock().unwrap().clone();
        ready(match place {
            Where::Dav(client) => Ok(CalendarsAt::Server(Box::new(client))),
            Where::Google(fake) => Ok(CalendarsAt::Google(
                Box::new(fake.calendar_config()),
                AnyTokens::new(fake.tokens()),
            )),
            Where::Microsoft => Ok(CalendarsAt::Microsoft),
            Where::Nowhere => Err(NoCalendars::Nowhere),
            Where::NoPassword => Err(NoCalendars::SignInAgain),
            Where::Locked => Err(NoCalendars::KeyringLocked),
        })
    }
}

fn event(uid: &str, lines: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//example.org//Made up//EN\r\nBEGIN:VEVENT\r\n\
         UID:{uid}@example.org\r\nDTSTAMP:20261201T080000Z\r\nSUMMARY:{uid}\r\n{lines}\r\nEND:VEVENT\r\n\
         END:VCALENDAR\r\n"
    )
}

/// At half past nine in Berlin, for half an hour.
fn at_half_past_nine(uid: &str, date: &str) -> String {
    event(
        uid,
        &format!("DTSTART:{date}T083000Z\r\nDTEND:{date}T090000Z"),
    )
}

/// Two hours later: whatever is at the same minute has no order of its own.
fn at_half_past_eleven(uid: &str, date: &str) -> String {
    event(
        uid,
        &format!("DTSTART:{date}T103000Z\r\nDTEND:{date}T110000Z"),
    )
}

async fn dav() -> FakeDav {
    let fake = FakeDav::start(Manner::default()).await;
    fake.put(
        "work",
        "stand-up.ics",
        at_half_past_nine("stand-up", "20261222"),
    );
    fake
}

async fn at_dav(fake: &FakeDav) -> Where {
    Where::Dav(fake.patient_client(Kind::Calendars).await)
}

async fn add_account(store: &Store, number: u8, permissions: Permissions) -> AccountId {
    let new = NewAccount {
        identity: Identity::Google(format!("10000000000000000000{number}").parse().unwrap()),
        address: format!("me{number}@example.com").parse().unwrap(),
        display_name: DisplayName::new("Test Person"),
        registration: AppRegistration::MyMail,
        access: NewAccess::Gmail,
        capabilities: Some(Capabilities::GMAIL),
        permissions,
        folders: ConfirmedFolders::default(),
    };
    store.add_account(new).await.unwrap().id
}

fn config() -> CalendarConfig {
    let mut config = CalendarConfig::default();
    config.soon = Duration::from_millis(20);
    config.stop_within = Duration::from_millis(300);
    config.backoff = Backoff {
        first: Duration::from_millis(20),
        longest: Duration::from_millis(100),
    };
    config.offline_backoff = config.backoff;
    config
}

struct Bench {
    store: Store,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    settings: watch::Sender<Settings>,
    places: Places,
    clock: ManualClock,
    desktop: FakeDesktop,
    /// To whom the user always encrypts: nobody at first.
    marks: Arc<OnlyMarks>,
    notes: mpsc::UnboundedReceiver<Note>,
    /// What came of the card and the reminders while something else was waited for.
    ahead: VecDeque<CalendarEvent>,
    /// What came before the answer that was waited for: it is heard next.
    before: VecDeque<CalendarEvent>,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    hub: JoinHandle<()>,
    request: u64,
    /// Whom one could write to about what was done last.
    whom: Vec<my_mail_model::Mailbox>,
    dir: tempfile::TempDir,
}

impl Bench {
    /// An account at each place, at eight o'clock on Tuesday 22 December in Berlin.
    async fn new(places: Vec<Where>) -> Self {
        Self::with(places, |_| {}, GraphConfig::default()).await
    }

    async fn with(
        accounts: Vec<Where>,
        change: impl FnOnce(&mut CalendarConfig),
        graph: GraphConfig,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).await.unwrap();
        let mut boxes = Vec::new();
        for (number, place) in (1..).zip(accounts) {
            let granted = Permissions::new(CALENDAR);
            let id = add_account(&store, number, granted).await;
            boxes.push((id, Tokens::at(place)));
        }
        let mailboxes = watch::Sender::new(boxes);
        let network = watch::Sender::new(Connectivity::Unknown);
        let clock = ManualClock::new(local("2026-12-22T08:00"), zone("Europe/Berlin"));
        let places = Places::default();
        let settings = watch::Sender::new(Settings::default());
        let desktop = FakeDesktop::default();
        let marks = Arc::<OnlyMarks>::default();
        marks.are(&[]);
        let (tx, rx) = mpsc::unbounded_channel();
        let mut config = config();
        change(&mut config);
        let opened = open(Parts {
            store: store.clone(),
            clients: Clients::new(graph, store.clone()),
            mailboxes: mailboxes.subscribe(),
            places: places.clone(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            config,
            cache: Some(dir.path().join("cache")),
            desktop: desktop.clone(),
            clock: clock.clone(),
            protects: Some(marks.clone()),
            events: EventSink::new(tx),
        });
        Self {
            store,
            mailboxes,
            network,
            settings,
            places,
            clock,
            desktop,
            marks,
            notes: opened.notes,
            ahead: VecDeque::new(),
            before: VecDeque::new(),
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            request: 0,
            whom: Vec::new(),
            dir,
        }
    }

    fn send(&self, command: CalendarCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn show(&mut self, view: View, goal: Goal) {
        self.request += 1;
        self.send(CalendarCommand::Show {
            request: self.request,
            view,
            goal,
            fits: Fits {
                days: 7,
                columns: 3,
                month: Room::Lines(3),
            },
        });
    }

    fn press(&self, press: Press) {
        self.send(CalendarCommand::Press { press, screen: 600 });
    }

    async fn any_event(&mut self) -> CalendarEvent {
        if let Some(event) = self.before.pop_front() {
            return event;
        }
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        match event.expect("an event in time").unwrap() {
            Event::Calendar(event) => event,
            other => panic!("{other:?}"),
        }
    }

    /// The next event, but for the card and the reminders, which come whatever is on the screen.
    async fn event(&mut self) -> CalendarEvent {
        loop {
            let event = self.any_event().await;
            if is_ahead(&event) {
                self.ahead.push_back(event);
            } else {
                return event;
            }
        }
    }

    async fn view(&mut self, wanted: impl Fn(&ShownView) -> bool) -> ShownView {
        let mut last = None;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let CalendarEvent::Shown(view) = self.event().await {
                    if wanted(&view) {
                        return *view;
                    }
                    last = Some(view);
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last one was {last:?}"))
    }

    /// The view once it has these events, and nothing is missing.
    async fn has(&mut self, titles: &[&str]) -> ShownView {
        self.view(|view| view.known == Known::Current && names(view) == titles)
            .await
    }

    async fn chosen(&mut self) -> Cursor {
        loop {
            if let CalendarEvent::Chosen(cursor) = self.event().await {
                return cursor;
            }
        }
    }

    /// Lets everything on its way arrive.
    async fn settle(&mut self) -> Vec<CalendarEvent> {
        let mut heard = Vec::from(std::mem::take(&mut self.before));
        while let Ok(event) = tokio::time::timeout(QUIET, self.events.recv()).await {
            match event {
                Some(Event::Calendar(event)) if is_ahead(&event) => self.ahead.push_back(event),
                Some(Event::Calendar(event)) => heard.push(event),
                _ => {}
            }
        }
        heard
    }

    fn account(&self, place: usize) -> AccountId {
        self.mailboxes.borrow()[place].0
    }

    fn mailbox(&self, place: usize) -> Tokens {
        self.mailboxes.borrow()[place].1.clone()
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        self.hub.await.unwrap();
    }
}

fn is_ahead(event: &CalendarEvent) -> bool {
    matches!(
        event,
        CalendarEvent::Card(_)
            | CalendarEvent::Reminder(_)
            | CalendarEvent::Missed(_)
            | CalendarEvent::MoreReminders(_)
    )
}

fn names(view: &ShownView) -> Vec<&str> {
    view.rows.iter().map(|row| row.title.as_str()).collect()
}

fn tuesday() -> Day {
    day(2026, 12, 22)
}

async fn is_let_go(old: &Weak<Sign>) {
    let waiting = async {
        while old.strong_count() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = tokio::time::timeout(PATIENCE, waiting).await;
    waited.expect("nobody signs in with the old one any more");
}

#[tokio::test]
async fn the_open_view_shows_what_the_server_has_and_follows_it() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::WorkWeek, Goal::Today);
    let view = bench.has(&["stand-up"]).await;
    assert_eq!((view.request, view.days.len()), (1, 5));
    assert_eq!(view.rows[0].account, bench.account(0));
    assert_eq!(view.chosen.unwrap().day, 1, "today");

    fake.put("work", "walk.ics", at_half_past_nine("walk", "20261223"));
    bench.send(CalendarCommand::Refresh);
    bench.has(&["stand-up", "walk"]).await;
    fake.remove("work", "stand-up.ics");
    bench.send(CalendarCommand::Refresh);
    bench.has(&["walk"]).await;

    // Nothing is told twice, and nothing at all once the calendar is closed.
    bench.settle().await;
    bench.send(CalendarCommand::Refresh);
    let again = bench.settle().await;
    let shown = again
        .iter()
        .filter(|event| matches!(event, CalendarEvent::Shown(_)));
    assert_eq!(shown.count(), 0, "{again:?}");
    bench.send(CalendarCommand::Hide);
    fake.put("work", "run.ics", at_half_past_nine("run", "20261223"));
    bench.send(CalendarCommand::Refresh);
    assert_eq!(bench.settle().await, []);
    bench.stop().await;
}

#[tokio::test]
async fn the_calendars_come_with_a_look_that_is_kept() {
    let fake = dav().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let listed = loop {
        if let CalendarEvent::Calendars(all) = bench.event().await
            && all.len() == 2
        {
            break all;
        }
    };
    assert_ne!(listed[0].look, listed[1].look);
    bench.settle().await;
    let kept = bench.store.calendars().await.unwrap();
    assert!(kept.iter().all(|one| one.own_shape.is_some()));
    assert!(
        kept.iter().all(|one| one.own_colour.is_none()),
        "the server has one"
    );
    bench.stop().await;
}

#[tokio::test]
async fn the_keys_bring_the_view_on() {
    let fake = dav().await;
    fake.put("work", "trip.ics", at_half_past_nine("trip", "20261228"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::WorkWeek, Goal::Day(day(2026, 12, 25)));
    let view = bench.has(&["stand-up"]).await;
    assert_eq!(view.chosen.unwrap().day, 4);
    bench.press(Press::Home);
    assert_eq!(bench.chosen().await.minute, 480);
    // Past Friday comes Monday.
    bench.press(Press::Right);
    let view = bench.has(&["trip"]).await;
    assert_eq!((view.request, view.days[0].day), (1, day(2026, 12, 28)));
    let cursor = bench.chosen().await;
    assert_eq!((cursor.day, cursor.minute), (0, 480));
    bench.press(Press::NextEvent);
    assert_eq!(bench.chosen().await.on, On::Event(0));
    bench.press(Press::Left);
    let view = bench
        .view(|view| view.days[4].day == day(2026, 12, 25))
        .await;
    assert_eq!(view.chosen.unwrap().day, 4);

    // With the pointer, and longer.
    let free = Pointed::Free {
        day: tuesday(),
        from: 905,
        until: 905,
    };
    bench.settle().await;
    bench.send(CalendarCommand::Point(free));
    assert_eq!(
        bench.chosen().await.on,
        On::Free {
            from: 900,
            until: 930
        }
    );
    bench.send(CalendarCommand::Stretch { longer: true });
    let longer = On::Free {
        from: 900,
        until: 960,
    };
    assert_eq!(bench.chosen().await.on, longer);
    // What comes in meanwhile changes nothing of it.
    fake.put("work", "walk.ics", at_half_past_nine("walk", "20261223"));
    bench.send(CalendarCommand::Refresh);
    let view = bench.has(&["stand-up", "walk"]).await;
    assert_eq!(view.chosen.unwrap().on, longer);
    bench.stop().await;
}

#[tokio::test]
async fn it_goes_on_by_a_view_a_week_or_a_month_and_comes_back_to_where_it_was() {
    let mut bench = Bench::new(vec![Where::Nowhere]).await;
    bench.show(View::Day, Goal::Here);
    assert_eq!(bench.view(|_| true).await.title, Title::Day(tuesday()));
    let go = |direction, by| Goal::Go { direction, by };
    for (goal, expected) in [
        (go(Direction::Later, By::View), day(2026, 12, 23)),
        (go(Direction::Later, By::Week), day(2026, 12, 30)),
        (go(Direction::Later, By::Month), day(2027, 1, 30)),
        // February ends before.
        (go(Direction::Later, By::Month), day(2027, 2, 28)),
        (go(Direction::Earlier, By::Week), day(2027, 2, 21)),
        (go(Direction::Earlier, By::View), day(2027, 2, 20)),
    ] {
        bench.show(View::Day, goal);
        let request = bench.request;
        let view = bench.view(|view| view.request == request).await;
        assert_eq!(view.title, Title::Day(expected));
    }
    bench.send(CalendarCommand::Hide);
    bench.show(View::Day, Goal::Here);
    let view = bench.view(|view| view.request == 8).await;
    assert_eq!(view.title, Title::Day(day(2027, 2, 20)));
    bench.stop().await;
}

#[tokio::test]
async fn a_month_and_the_list_of_a_day() {
    let fake = dav().await;
    for number in 0..5 {
        let name = format!("more-{number}");
        let lines = format!("DTSTART:20261222T1{number}0000Z\r\nDTEND:20261222T1{number}3000Z");
        fake.put("work", &format!("{name}.ics"), event(&name, &lines));
    }
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Month, Goal::Today);
    let on = |view: &ShownView| {
        let today = view.days.iter().find(|day| day.is_today);
        today.unwrap().events
    };
    let view = bench
        .view(|view| on(view) == 6 && view.known == Known::Current)
        .await;
    assert!(view.rows.len() < 6, "what has no room is only counted");
    let list = CalendarCommand::ListDay {
        day: Some(tuesday()),
    };
    bench.send(list);
    let all = loop {
        if let CalendarEvent::DayList(list) = bench.event().await {
            break list;
        }
    };
    assert_eq!((all.list.day, all.rows.len()), (tuesday(), 6));
    // It follows as the view does.
    fake.remove("work", "more-0.ics");
    bench.send(CalendarCommand::Refresh);
    loop {
        if let CalendarEvent::DayList(list) = bench.event().await
            && list.rows.len() == 5
        {
            break;
        }
    }
    bench.send(CalendarCommand::ListDay { day: None });
    fake.remove("work", "more-1.ics");
    bench.send(CalendarCommand::Refresh);
    let mut heard = Vec::new();
    loop {
        let event = bench.event().await;
        let is_it = matches!(&event, CalendarEvent::Shown(view) if on(view) == 4);
        heard.push(event);
        if is_it {
            break;
        }
    }
    heard.extend(bench.settle().await);
    // The list was closed before: it does not follow any more.
    assert!(
        !heard
            .iter()
            .any(|event| matches!(event, CalendarEvent::DayList(list) if list.rows.len() < 5))
    );
    bench.stop().await;
}

#[tokio::test]
async fn without_the_network_it_says_what_it_has() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.network.send_replace(Connectivity::Offline);
    let is_offline = |known: &Known| matches!(known, Known::AsOf { offline: true, .. });
    let view = bench.view(|view| is_offline(&view.known)).await;
    assert_eq!(names(&view), ["stand-up"]);
    assert_eq!(view.troubles[0].trouble, Trouble::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.has(&["stand-up"]).await;
    bench.stop().await;

    let mut bench = Bench::new(Vec::new()).await;
    bench.show(View::Day, Goal::Today);
    bench.view(|view| view.known == Known::NoCalendar).await;
    bench.network.send_replace(Connectivity::Offline);
    let account = add_account(&bench.store, 1, Permissions::default()).await;
    let there = Tokens::at(at_dav(&fake).await);
    bench.mailboxes.send_replace(vec![(account, there)]);
    let nothing = Known::Unavailable { offline: true };
    bench.view(|view| view.known == nothing).await;
    bench.stop().await;
}

/// One calendar was read and the other one never answered when the network went away: what is shown is not called current.
#[tokio::test]
async fn what_was_read_in_part_is_not_current_without_the_network() {
    let fake = dav().await;
    // They are read in the order of their names.
    fake.add_collection(Kind::Calendars, "yoga", "Yoga");
    let late = Fault::Late(Duration::from_hours(1));
    fake.fail("REPORT", "yoga", late.clone(), usize::MAX);
    fake.fail("PROPFIND", "yoga", late, usize::MAX);
    let client = fake.client(Kind::Calendars).await;
    let mut bench = Bench::new(vec![Where::Dav(client)]).await;
    bench.show(View::Day, Goal::Today);
    bench.view(|view| names(view) == ["stand-up"]).await;
    bench.network.send_replace(Connectivity::Offline);
    let is_offline = |known: &Known| matches!(known, Known::AsOf { offline: true, .. });
    let view = bench.view(|view| is_offline(&view.known)).await;
    assert_eq!(names(&view), ["stand-up"]);
    bench.stop().await;
}

#[tokio::test]
async fn what_keeps_an_account_out_is_said_and_gone_after_it_is_over() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![Where::NoPassword, Where::Locked]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.view(|view| view.troubles.len() == 2).await;
    let troubles: Vec<Trouble> = view.troubles.iter().map(|one| one.trouble).collect();
    assert_eq!(troubles, [Trouble::SignInAgain, Trouble::KeyringLocked]);
    assert_eq!(view.known, Known::Unavailable { offline: false });
    // The keyring is looked at again by itself; a password comes with a refresh, or with another sign-in.
    bench.mailbox(1).goes_to(at_dav(&fake).await);
    let view = bench.view(|view| names(view) == ["stand-up"]).await;
    assert!(
        view.troubles
            .iter()
            .any(|one| one.trouble == Trouble::SignInAgain)
    );
    bench.mailbox(0).goes_to(Where::Nowhere);
    bench.send(CalendarCommand::Refresh);
    let without = bench
        .view(|view| view.troubles.len() == 1 && view.troubles[0].trouble == Trouble::NoCalendar);
    without.await;
    bench.stop().await;
}

#[tokio::test]
async fn a_password_the_calendars_refuse_stops_only_them() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    fake.set_password("another");
    bench.show(View::Day, Goal::Today);
    let is_asked = |view: &ShownView| {
        let mut troubles = view.troubles.iter();
        troubles.any(|one| one.trouble == Trouble::SignInAgain)
    };
    bench.view(is_asked).await;
    assert_eq!(*bench.mailbox(0).0.refused.lock().unwrap(), 0);
    bench.stop().await;

    // Google has one sign-in for both.
    let google = Arc::new(FakeGoogle::start().await);
    let refused = my_mail_google::fake::Fault::status(401, "authError");
    google.fail("GET", 1000, refused);
    let mut bench = Bench::new(vec![Where::Google(google)]).await;
    bench.show(View::Day, Goal::Today);
    bench.view(is_asked).await;
    assert!(*bench.mailbox(0).0.refused.lock().unwrap() > 0);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_signs_in_again_begins_anew_and_one_that_leaves_is_let_go() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    second.put("work", "walk.ics", at_half_past_eleven("walk", "20261222"));
    let mut bench = Bench::new(vec![at_dav(&first).await, at_dav(&second).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up", "walk"]).await;

    let old = Arc::downgrade(&bench.mailbox(0).0);
    let new = Tokens::at(at_dav(&first).await);
    bench.mailboxes.send_modify(|all| all[0].1 = new);
    is_let_go(&old).await;
    first.remove("work", "stand-up.ics");
    first.put("work", "run.ics", at_half_past_eleven("run", "20261222"));
    bench.send(CalendarCommand::Refresh);
    let view = bench.view(|view| names(view).contains(&"run")).await;
    assert_eq!(view.rows.len(), 2);

    let old = Arc::downgrade(&bench.mailbox(1).0);
    let left = bench
        .mailboxes
        .send_replace(vec![(bench.account(0), bench.mailbox(0))]);
    drop(left);
    is_let_go(&old).await;
    bench.view(|view| names(view) == ["run"]).await;
    // It comes back at once.
    second.clear_requests();
    let (id, all) = (
        bench.store.accounts().await.unwrap()[1].id,
        bench.mailbox(0),
    );
    let back = Tokens::at(at_dav(&second).await);
    let first = bench.account(0);
    bench.mailboxes.send_replace(vec![(first, all), (id, back)]);
    let view = bench.view(|view| view.rows.len() == 2).await;
    assert!(names(&view).contains(&"walk"));
    bench.stop().await;
}

#[tokio::test]
async fn nobody_works_with_a_server_that_is_changed() {
    let (first, second) = (dav().await, FakeDav::start(Manner::default()).await);
    // Another server, with other calendars.
    second.remove_collection("work");
    second.add_collection(Kind::Calendars, "private", "Private");
    second.put("private", "walk.ics", at_half_past_nine("walk", "20261222"));
    let mut bench = Bench::new(vec![at_dav(&first).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    let account = bench.account(0);
    let changing = bench.places.change(account, PATIENCE).await.unwrap();
    first.clear_requests();
    bench.send(CalendarCommand::Refresh);
    bench.settle().await;
    assert_eq!(first.requests().len(), 0);
    bench.mailbox(0).goes_to(at_dav(&second).await);
    drop(changing);
    bench.has(&["walk"]).await;
    assert_eq!(first.requests().len(), 0);
    bench.stop().await;
}

/// The organisation forbids it: that is said, and not that the server gives no answer.
async fn may_not_be_read() {
    let google = Arc::new(FakeGoogle::start().await);
    let policy = my_mail_google::fake::Fault::status(403, "domainPolicy");
    google.fail("GET", 1000, policy);
    let mut bench = Bench::new(vec![Where::Google(google)]).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.view(|view| !view.troubles.is_empty()).await;
    assert_eq!(view.troubles[0].trouble, Trouble::Forbidden);
    bench.stop().await;
}

#[tokio::test]
async fn google_and_microsoft_are_reached_where_they_are() {
    let google = Arc::new(FakeGoogle::start().await);
    google.put_event(
        ADDRESS,
        "planning",
        &json!({
            "summary": "planning",
            "start": {"dateTime": "2026-12-22T10:00:00Z"},
            "end": {"dateTime": "2026-12-22T11:00:00Z"}
        }),
    );
    let mut bench = Bench::new(vec![Where::Google(Arc::clone(&google))]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["planning"]).await;
    // One who left the box for the calendar empty has none.
    let account = add_account(&bench.store, 2, Permissions::default()).await;
    let first = (bench.account(0), bench.mailbox(0));
    let second = (account, Tokens::at(Where::Google(google)));
    bench.mailboxes.send_replace(vec![first, second]);
    let view = bench.view(|view| !view.troubles.is_empty()).await;
    assert_eq!(view.troubles[0].account, account);
    assert_eq!(view.troubles[0].trouble, Trouble::NoCalendar);
    bench.stop().await;
    may_not_be_read().await;

    let server = wiremock::MockServer::start().await;
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let graph = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(0, Duration::ZERO, Duration::ZERO));
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, graph).await;
    bench.show(View::Day, Goal::Today);
    bench.view(|view| !view.troubles.is_empty()).await;
    let asked = server.received_requests().await.unwrap();
    let mut paths = asked.iter().map(|request| request.url.path());
    assert!(paths.any(|path| path.starts_with("/v1.0/me/calendars")));
    bench.stop().await;
}

#[tokio::test]
async fn another_time_zone_moves_the_view_and_midnight_brings_the_day() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Week, Goal::Today);
    let start = |view: &ShownView| match &view.body {
        ViewBody::Hours(grid) => grid.days[1].blocks[0].from,
        other => panic!("{other:?}"),
    };
    let view = bench.has(&["stand-up"]).await;
    assert_eq!((start(&view), view.now.unwrap().minute), (570, 480));
    // The line of the present goes with the minutes.
    bench.clock.pass(60_000, false);
    bench.view(|view| view.now.unwrap().minute == 481).await;
    bench.clock.travel(zone("Europe/London"));
    // Nobody tells a program of that: it is seen with the next minute.
    bench.clock.pass(60_000, false);
    let view = bench
        .view(|view| view.now.is_some_and(|now| now.minute == 422))
        .await;
    assert_eq!(start(&view), 510);
    // Asleep past midnight.
    bench.clock.pass(20 * 3_600_000, true);
    let view = bench.view(|view| view.days[2].is_today).await;
    assert!(!view.days[1].is_today);
    bench.stop().await;
}

#[tokio::test]
async fn a_meeting_that_came_by_mail_is_forgotten_a_year_after_it_ended() {
    let bench = Bench::new(vec![Where::Nowhere]).await;
    let account = bench.account(0);
    let ended = |at: &str| my_mail_store::MeetingByMail {
        series: Some("BEGIN:VCALENDAR".to_owned()),
        delegates: String::new(),
        is_checked: true,
        answer: None,
        last_at: Some(local(at)),
    };
    // A year has 366 days here: tomorrow the first one is over it.
    for (uid, at) in [("old", "2025-12-22T07:00"), ("new", "2026-12-21T09:00")] {
        let now = local("2026-12-22T08:00");
        let store = &bench.store;
        assert!(
            store
                .remember_meeting(account, uid.to_owned(), ended(at), now)
                .await
                .unwrap()
        );
    }
    let is_there = async |uid: &str| {
        let meeting = bench.store.meeting_by_mail(account, uid.to_owned()).await;
        meeting.unwrap().is_some()
    };
    assert!(is_there("old").await);
    bench.clock.pass(24 * 3_600_000, true);
    tokio::time::timeout(PATIENCE, async {
        while is_there("old").await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("it is forgotten the next day");
    assert!(is_there("new").await);
    bench.stop().await;
}

#[tokio::test]
async fn what_was_kept_before_is_shown_until_the_calendars_are_here() {
    let fake = dav().await;
    // Whatever is asked, nothing comes.
    fake.fail("PROPFIND", "", Fault::status(503), usize::MAX);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let account = bench.account(0);
    let kept = |name: &str, answer| my_mail_store::CalendarEntry {
        server_id: name.parse().unwrap(),
        series: None,
        uid: None,
        title: name.to_owned(),
        time: my_mail_store::CalendarTime::Timed {
            start: local("2026-12-22T12:00"),
            end: local("2026-12-22T13:00"),
        },
        location: String::new(),
        join_link: None,
        web_link: None,
        preview: String::new(),
        organiser: None,
        people: Vec::new(),
        answer,
        facts: my_mail_store::CalendarFacts {
            busy: true,
            ..my_mail_store::CalendarFacts::default()
        },
    };
    let read_at = local("2026-12-22T07:00");
    let agenda = KeptAgenda {
        account,
        from: local("2026-12-22T00:00"),
        until: local("2026-12-29T00:00"),
        read_at,
        entries: vec![
            kept("lunch", my_mail_store::CalendarAnswer::Accepted),
            kept("declined", my_mail_store::CalendarAnswer::Declined),
        ],
    };
    bench.store.keep_agenda(agenda).await.unwrap();
    bench.show(View::Day, Goal::Today);
    let view = bench.view(|view| names(view) == ["lunch"]).await;
    assert!(matches!(view.rows[0].key, Key::Old(_)));
    assert!(matches!(view.known, Known::AsOf { read_at: then, .. } if then == read_at));
    // The calendars are here, and what was kept before is no more.
    fake.recover();
    bench.send(CalendarCommand::Refresh);
    let view = bench.has(&["stand-up"]).await;
    assert!(matches!(view.rows[0].key, Key::Stored { .. }));
    bench.stop().await;
}

#[tokio::test]
async fn a_mail_about_a_meeting_has_the_calendar_read() {
    let fake = dav().await;
    let mut bench = Bench::with(
        vec![at_dav(&fake).await],
        |config| config.changes_every = PATIENCE * 10,
        GraphConfig::default(),
    )
    .await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.settle().await;
    fake.put("work", "walk.ics", at_half_past_nine("walk", "20261222"));
    assert_eq!(bench.settle().await, []);
    let account = bench.account(0);
    bench.inputs.send(Input::MeetingMail(account)).unwrap();
    bench.view(|view| view.rows.len() == 2).await;
    bench.stop().await;
}

#[test]
fn without_accounts_every_view_is_empty() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let fits = Fits {
        days: 7,
        columns: 3,
        month: Room::Marks,
    };
    let show = CalendarCommand::Show {
        request: 3,
        view: View::Month,
        goal: Goal::Day(tuesday()),
        fits,
    };
    let events = EventSink::new(tx);
    answer_without_mail(&show, &events);
    answer_without_mail(&CalendarCommand::Hide, &events);
    let Ok(Event::Calendar(CalendarEvent::Shown(view))) = rx.try_recv() else {
        panic!("it is answered");
    };
    assert_eq!((view.request, view.known), (3, Known::NoCalendar));
    assert_eq!(view.title, Title::Month(day(2026, 12, 1)));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn whoever_asks_is_answered_and_only_views_with_places_take_the_keys() {
    let mut bench = Bench::new(vec![Where::Nowhere]).await;
    bench.show(View::Day, Goal::Today);
    bench.settle().await;
    let shown = |heard: &[CalendarEvent]| {
        let all = heard.iter();
        all.filter(|event| matches!(event, CalendarEvent::Shown(_)))
            .count()
    };
    // The same once more, with the same number.
    bench.request -= 1;
    bench.show(View::Day, Goal::Today);
    assert_eq!(shown(&bench.settle().await), 1);
    bench.press(Press::Down);
    bench.chosen().await;
    bench.show(View::Agenda, Goal::Today);
    assert_eq!(shown(&bench.settle().await), 1);
    bench.press(Press::Down);
    bench.send(CalendarCommand::Stretch { longer: true });
    assert_eq!(bench.settle().await, []);
    bench.stop().await;
}

#[tokio::test]
async fn what_cannot_be_read_from_the_database_is_read_later() {
    let mut bench = Bench::new(vec![Where::Nowhere]).await;
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database.busy_timeout(PATIENCE).unwrap();
    let rename = |from: &str, to: &str| {
        let text = format!("ALTER TABLE {from} RENAME TO {to}");
        database.execute_batch(&text).unwrap();
    };
    rename("occurrences", "away");
    bench.show(View::Day, Goal::Today);
    let heard = bench.settle().await;
    let is_shown = |event: &CalendarEvent| matches!(event, CalendarEvent::Shown(_));
    assert!(!heard.iter().any(is_shown), "{heard:?}");
    rename("away", "occurrences");
    bench.view(|view| view.request == 1).await;
    bench.stop().await;
}

#[tokio::test]
async fn days_far_away_are_read_when_they_are_looked_at() {
    let fake = dav().await;
    fake.put(
        "work",
        "jubilee.ics",
        at_half_past_nine("jubilee", "20350515"),
    );
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.show(View::Day, Goal::Day(day(2035, 5, 15)));
    bench.has(&["jubilee"]).await;
    bench.stop().await;
}

#[tokio::test]
async fn many_changes_are_a_few_readings() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.settle().await;
    let calendar = bench.store.calendars().await.unwrap()[0].id;
    let begins = std::time::Instant::now();
    for number in 0..60_u32 {
        let look = my_mail_store::CalendarLook {
            is_hidden: number % 2 == 0,
            own_shape: Some(0),
            own_colour: None,
        };
        bench.store.set_calendar_look(calendar, look).await.unwrap();
        // The accounts are looked at again, and with them what is shown.
        bench.mailboxes.send_modify(|_| {});
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let most = begins.elapsed().as_millis() / 100 + 2;
    let heard = bench.settle().await;
    let all = heard.iter();
    let shown = all.filter(|event| matches!(event, CalendarEvent::Shown(_)));
    let shown = shown.count();
    assert!((1..=most).contains(&(shown as u128)), "{shown} of {most}");
    bench.stop().await;
}

#[tokio::test]
async fn what_has_no_zone_stays_at_its_hour_in_another_one() {
    let fake = FakeDav::start(Manner::default()).await;
    let lines = "DTSTART:20261222T093000\r\nDTEND:20261222T100000";
    fake.put("work", "pills.ics", event("pills", lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    let start = |view: &ShownView| match &view.body {
        ViewBody::Hours(grid) => grid.days[0].blocks.first().map(|block| block.from),
        other => panic!("{other:?}"),
    };
    assert_eq!(start(&bench.has(&["pills"]).await), Some(570));
    bench.clock.travel(zone("America/New_York"));
    bench.clock.pass(60_000, false);
    // Two o'clock in the morning there.
    let is_there = |view: &ShownView| {
        view.now.is_some_and(|now| now.minute == 121) && start(view) == Some(570)
    };
    bench.view(is_there).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_clock_that_was_set_back_makes_nothing_look_new() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    for method in ["PROPFIND", "REPORT", "GET"] {
        fake.fail(method, "", Fault::status(503), usize::MAX);
    }
    bench.clock.pass(-3_600_000, true);
    let is_old = |known: &Known| matches!(known, Known::AsOf { offline: false, .. });
    let view = bench.view(|view| is_old(&view.known)).await;
    assert_eq!(names(&view), ["stand-up"]);
    bench.stop().await;
}

/// The next meeting and the reminders.
mod ahead;

/// The changes the server does not have yet, and what the user decides about them.
mod waiting;

/// What the user does with events, from the first question to the server.
mod acting;

/// Looking at one event, and answering an invitation.
mod details;

/// Proposing another time for somebody else's meeting.
mod proposing;

/// The mails to guests whose server tells them nothing.
mod mailed;

/// Writing an event in its form.
mod form;

/// The files of events: attached, opened and saved.
mod files;

/// When everybody can, the places used before, and what was written and not sent in the grid.
mod free;

/// The calendars themselves and the small month.
mod pane;

/// Colleagues' calendars that are opened by their address.
mod shared;

/// The user's week, what new events have by themselves, and the search.
mod preferences;

/// A whole series at Microsoft, and what its guests are told.
mod whole;

/// A change is on its way when the user signs in again, and the answer to the old sign-in is a refusal.
#[tokio::test]
async fn a_late_refusal_is_not_charged_to_the_new_sign_in() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    let list = include_str!("../../../../graph/tests/fixtures/calendar-list.json");
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendars"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(list, "application/json"))
        .mount(&server)
        .await;
    let challenge = r#"Bearer error="insufficient_claims", claims="eyJhIjoxfQ==""#;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("WWW-Authenticate", challenge)
                .set_body_json(
                    json!({"error": {"code": "InvalidAuthenticationToken", "message": "x"}}),
                )
                .set_delay(Duration::from_millis(150)),
        )
        .mount(&server)
        .await;
    let base = url::Url::parse(&format!("{}/v1.0", server.uri())).unwrap();
    let graph = GraphConfig::default()
        .with_endpoint(GraphEndpoint::at(base).unwrap())
        .with_retry(RetryPolicy::new(0, Duration::ZERO, Duration::ZERO));
    let mut bench = Bench::with(vec![Where::Microsoft], |_| {}, graph).await;
    let now = my_mail_model::Timestamp::now();
    let call = my_mail_store::ItemCall::Calendar(my_mail_model::CalendarCall {
        work: my_mail_model::CalendarWork::Create {
            key: my_mail_model::NewItemKey::random(now),
            name: "Trips".to_owned(),
            colour: None,
            known: Vec::new(),
        },
        at: now,
    });
    let change = my_mail_store::NewItemChange {
        account: bench.account(0),
        call,
        kept: None,
    };
    let added = bench.store.add_item_changes(vec![change], None).await;
    assert!(matches!(added.unwrap(), my_mail_store::ItemsAdded::Step(_)));
    bench.show(View::Day, Goal::Today);
    let posted = async {
        loop {
            let asked = server.received_requests().await.unwrap();
            if asked.iter().any(|one| one.method.as_str() == "POST") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), posted)
        .await
        .expect("it is posted");
    let old = bench.mailbox(0);
    // Nothing else is refused: the new sign-in is a good one.
    let new = Tokens::at(Where::Nowhere);
    let account = bench.account(0);
    bench.mailboxes.send_replace(vec![(account, new.clone())]);
    tokio::time::sleep(Duration::from_millis(800)).await;
    bench.stop().await;
    assert_eq!(*old.0.refused.lock().unwrap(), 1);
    let charged = *new.0.refused.lock().unwrap();
    assert_eq!(charged, 0, "the new sign-in is said to be refused");
}
