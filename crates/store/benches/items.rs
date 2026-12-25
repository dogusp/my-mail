//! How long the store takes over calendars: 50 000 events in 8 calendars, 2 000 of them series, half of it at a server that
//! counts occurrences itself and half counted here. While one of these runs the store answers nobody else.
//!
//!   cargo bench -p my-mail-store --bench items

// A benchmark reports on standard output and may stop at the first thing that fails.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    missing_docs
)]

use std::path::Path;
use std::time::{Duration, Instant};

use my_mail_model::{
    AppRegistration, CalendarId, CalendarRecord, CalendarRights, Clock, DavOrigin, DavServer,
    DavServers, Day, Description, DisplayName, Encryption, EventCall, EventDraft, EventKind,
    EventNews, EventOutcome, EventRecord, EventSaved, EventSeen, EventTime, EventWish, EventWork,
    Identity, IdentityKey, Kept, LocalTime, MailServer, MailServers, NewAccess, NewAccount,
    ObjectId, OccurrenceKey, OccurrenceRow, OccurrenceTime, Origin, RemoteCalendar, RepeatEnd,
    RepeatOn, RepeatRule, Repeats, StoredEvent, Telling, Timestamp, Told,
};
use my_mail_store::{
    CalendarPage, Counted, EventSearch, ItemCall, ItemOutcome, ItemsAdded, MonthSpan,
    NewItemChange, Store, ToCount, ViewSpan, WindowWish,
};

const EVENTS: i64 = 50_000;
const CALENDARS: i64 = 8;
/// Every so many events one is a series.
const SERIES: i64 = 25;
/// So many times a series takes place in the window, once a week.
const TIMES: i64 = 52;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// The window: a year and a half.
const DAYS: i64 = 550;
const PAGE: usize = 250;

fn account(number: u8) -> NewAccount {
    let mut bytes = [0x55; 16];
    bytes[15] = number;
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new(&format!("User {number}")),
        AppRegistration::MyMail,
    );
    if number == 1 {
        return new;
    }
    let server = |port: u16| {
        MailServer::new(
            "mail.example.com",
            port.try_into().unwrap(),
            Encryption::Tls,
            "me",
        )
        .unwrap()
    };
    let mail = MailServers::new(server(993), server(465), Origin::Typed);
    NewAccount {
        identity: Identity::Mailbox(mail.mailbox()),
        access: NewAccess::Imap {
            mail: Box::new(mail),
            dav: Box::new(dav("https://cal.example.com/")),
        },
        ..new
    }
}

fn dav(address: &str) -> DavServers {
    DavServers {
        calendars: Some(DavServer::new(address, "me", DavOrigin::Typed).unwrap()),
        contacts: None,
    }
}

fn moment(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn time(from: i64) -> EventTime {
    let at = |millis| (LocalTime::in_utc(moment(millis)).unwrap(), Clock::Utc);
    EventTime::Timed {
        start: at(from),
        end: at(from + HOUR),
    }
}

fn draft(number: i64, from: i64) -> EventDraft {
    EventDraft {
        time: time(from),
        says: EventWish {
            title: Some(format!("Meeting {} about subject {number}", number % 700)),
            description: Some(Description::Plain(
                "What there is to say about it. ".repeat(20),
            )),
            ..EventWish::default()
        },
    }
}

fn begins(number: i64) -> i64 {
    (number * 7_919) % (DAYS * 24) * HOUR
}

fn stored(event: EventRecord, name: &str, version: i64) -> EventNews {
    EventNews::Event(Box::new(StoredEvent {
        event: EventRecord {
            version: Some(version.to_string().parse().unwrap()),
            ..event
        },
        // About what a server's own form of an event takes.
        kept: Some(Kept::new(format!("{name}|{version}|{}", "x".repeat(1_500)))),
        kept_with: None,
    }))
}

/// Everything a server says of an event: a series at a server that counts comes with its occurrences.
fn news(number: i64, is_counted_there: bool, version: i64) -> Vec<EventNews> {
    let name = format!("event{number}");
    let is_series = number % SERIES == 0;
    let from = if is_series {
        number % 7 * DAY
    } else {
        begins(number)
    };
    let mut event = EventRecord::of_draft(name.parse().unwrap(), &draft(number, from), &[]);
    if !is_series {
        return vec![stored(event, &name, version)];
    }
    event.kind = EventKind::Series(Repeats::By(RepeatRule {
        every: 7,
        on: RepeatOn::Days,
        ends: RepeatEnd::After(u32::try_from(TIMES).unwrap()),
    }));
    let mut news = vec![stored(event, &name, version)];
    if is_counted_there {
        for week in 0..TIMES {
            let at = from + week * 7 * DAY;
            let part = format!("{name}-{week}");
            let mut one = EventRecord::of_draft(part.parse().unwrap(), &draft(number, at), &[]);
            one.description = None;
            one.kind = EventKind::Occurrence {
                series: name.parse().unwrap(),
                key: OccurrenceKey::at(moment(at)).unwrap(),
                differs: false,
            };
            news.push(stored(one, &part, version));
        }
    }
    news
}

fn calendar(number: i64) -> CalendarRecord {
    CalendarRecord {
        calendar: RemoteCalendar {
            id: format!("calendar{number}").parse().unwrap(),
            version: None,
            name: format!("Calendar {number}"),
            colour: None,
            is_main: number < 2,
            is_own: true,
            rights: CalendarRights::default(),
        },
        keeps_colour: false,
        usual_reminders: Vec::new(),
        makes_links: None,
    }
}

struct Times(Vec<Duration>);

impl Times {
    fn say(mut self, what: &str) {
        self.0.sort_unstable();
        let all: Duration = self.0.iter().sum();
        let at = |share: usize| self.0[(self.0.len() - 1) * share / 100];
        println!(
            "{what:<62} {:>6} times  half {:>9.2?}  95 % {:>9.2?}  slowest {:>9.2?}  all {:>8.2?}",
            self.0.len(),
            at(50),
            at(95),
            at(100),
            all
        );
    }
}

async fn timed<T>(times: &mut Times, work: impl Future<Output = T>) -> T {
    let began = Instant::now();
    let done = work.await;
    times.0.push(began.elapsed());
    done
}

fn count(what: &ToCount) -> Vec<OccurrenceRow> {
    let my_mail_model::Counting::Series { event, waiting } = &what.what else {
        panic!("only series are counted");
    };
    let (from, _) = event.event.moments.unwrap();
    let moved = i64::try_from(waiting.len()).unwrap() * HOUR;
    (0..TIMES)
        .map(|week| {
            let at = from.unix_millis() + week * 7 * DAY;
            OccurrenceRow {
                key: OccurrenceKey::at(moment(at)).unwrap(),
                time: OccurrenceTime::Timed(moment(at + moved), moment(at + moved + HOUR)),
                said_by: None,
            }
        })
        .collect()
}

async fn count_all(store: &Store, what: &str) {
    let (mut asking, mut putting) = (Times(Vec::new()), Times(Vec::new()));
    loop {
        let to_count = timed(&mut asking, store.events_to_count(20)).await.unwrap();
        if to_count.is_empty() {
            break;
        }
        for one in to_count {
            let counted = Counted {
                rows: count(&one),
                is_cut_off: false,
                is_unknown: false,
            };
            let put = store.put_occurrences(one.event, one.revision, counted);
            assert!(timed(&mut putting, put).await.unwrap());
        }
    }
    asking.say(&format!("{what}: asking for 20 to count"));
    putting.say(&format!("{what}: storing {TIMES} occurrences"));
}

fn span(from: i64, days: i64) -> ViewSpan {
    ViewSpan {
        from: moment(from * DAY),
        until: moment((from + days) * DAY),
        first: Day::from_epoch_days(from).unwrap(),
        end: Day::from_epoch_days(from + days).unwrap(),
    }
}

async fn fill(store: &Store) -> Vec<CalendarId> {
    let mut calendars = Vec::new();
    for number in 1..=2 {
        let account = store.add_account(account(number)).await.unwrap().id;
        let first = i64::from(number - 1);
        let records = (0..CALENDARS / 2)
            .map(|one| calendar(first + one * 2))
            .collect();
        store
            .put_calendars(account, records, 0, moment(0))
            .await
            .unwrap();
        let shown = store.calendars().await.unwrap();
        calendars.extend(
            shown
                .iter()
                .filter(|one| one.account == account)
                .map(|one| one.id),
        );
    }
    let (mut pages, mut meanwhile) = (Times(Vec::new()), Times(Vec::new()));
    for (place, calendar) in (0..).zip(&calendars) {
        let wish = WindowWish {
            from: moment(0),
            until: moment(DAYS * DAY),
            zone: "Etc/UTC".to_owned(),
            rules: "1".to_owned(),
            is_main: true,
            begins_anew: false,
        };
        let window = store
            .put_calendar_window(*calendar, wish, moment(0))
            .await
            .unwrap()[0]
            .id;
        let mut all: Vec<_> = (0..EVENTS)
            .filter(|number| number / SERIES % CALENDARS == place)
            .flat_map(|number| news(number, place < CALENDARS / 2, 1))
            .collect();
        let mut begins = true;
        while !all.is_empty() {
            let rest = all.split_off(PAGE.min(all.len()));
            let page = CalendarPage {
                news: std::mem::replace(&mut all, rest),
                cursor: "cursor".to_owned(),
                is_full: true,
                begins: std::mem::take(&mut begins),
                unnamed: 0,
                has_more: !all.is_empty(),
                stuck: Vec::new(),
            };
            let put = store.apply_calendar_page(window, page, moment(1));
            let looks = look(store, 100, 7, &mut meanwhile);
            let (put, _) = tokio::join!(timed(&mut pages, put), looks);
            assert!(put.unwrap());
        }
    }
    pages.say(&format!("a page of {PAGE} events, the first time"));
    meanwhile.say("a week looked at while such a page is written");
    calendars
}

/// The days of a month, and so many events a day as a large window has room for.
const GRID: i64 = 42;
const ROOM: usize = 6;

fn month(from: i64) -> MonthSpan {
    MonthSpan {
        first: Day::from_epoch_days(from).unwrap(),
        begins: (from..from + GRID).map(|day| moment(day * DAY)).collect(),
        until: moment((from + GRID) * DAY),
        most: ROOM,
    }
}

/// Looks at a day, a week or a month; how many events it has.
async fn look(store: &Store, from: i64, days: i64, times: &mut Times) -> usize {
    if days == GRID {
        let view = timed(times, store.calendar_month(month(from)))
            .await
            .unwrap();
        return view.days.iter().map(|day| day.all).sum();
    }
    let view = timed(times, store.calendar_view(span(from, days))).await;
    view.unwrap().rows.len()
}

const VIEWS: [(&str, i64); 3] = [("day", 1), ("week", 7), ("month", GRID)];

async fn views(store: &Store, when: &str) {
    for (name, days) in VIEWS {
        let mut times = Times(Vec::new());
        let mut rows = 0;
        for from in (20..500).step_by(9) {
            rows += look(store, from, days, &mut times).await;
        }
        let rows = rows / times.0.len();
        times.say(&format!("a {name}{when}, {rows} events in it"));
    }
}

/// What is looked at first after a start, when nothing is in the program's memory yet.
async fn first_views(root: &Path, mut store: Store) -> Store {
    for (name, days) in VIEWS {
        let mut times = Times(Vec::new());
        for from in (20..500).step_by(48) {
            store.close().await.unwrap();
            store = Store::open(root.to_owned()).await.unwrap();
            look(&store, from, days, &mut times).await;
        }
        times.say(&format!("a {name}, the first thing after a start"));
    }
    store
}

async fn find_all(store: &Store) {
    let mut times = Times(Vec::new());
    while timed(&mut times, store.index_waiting()).await.unwrap() {}
    times.say("a piece of the search index");
    for words in ["subject", "meeting 123", "subject 41234", "nothing"] {
        let mut times = Times(Vec::new());
        for _ in 0..5 {
            timed(
                &mut times,
                store.search_events(EventSearch {
                    text: words.to_owned(),
                    calendar: None,
                    span: span(0, 700),
                    now: moment(300 * DAY),
                    today: Day::from_epoch_days(300).unwrap(),
                    most: 50,
                }),
            )
            .await
            .unwrap();
        }
        times.say(&format!("searching for \"{words}\""));
    }
}

/// What a user does: changes title, series, one occurrence. Every one is on the disk when it returns.
async fn change(store: &Store, calendars: &[CalendarId]) {
    let accounts: Vec<_> = store.calendars().await.unwrap();
    let mut times = [Times(Vec::new()), Times(Vec::new())];
    for from in (30..350).step_by(2) {
        let rows = store.calendar_view(span(from, 1)).await.unwrap().rows;
        let is_series = from % 4 == 0;
        let row = rows
            .iter()
            .find(|row| row.key.is_some() == is_series)
            .unwrap();
        let open = store.open_event(row.event, row.key).await.unwrap().unwrap();
        let place = accounts.iter().find(|one| one.id == row.calendar).unwrap();
        assert!(calendars.contains(&place.id));
        let call = EventCall {
            calendar: place.record.calendar.id.clone(),
            work: EventWork::Change {
                seen: EventSeen {
                    id: open.event.id.clone(),
                    occurrence: row.key,
                },
                wish: Box::new(EventWish {
                    title: Some("Another title".to_owned()),
                    ..EventWish::default()
                }),
                loses: Box::default(),
            },
            telling: Telling::Nobody,
            at: moment(5),
        };
        let change = NewItemChange {
            account: place.account,
            call: ItemCall::Event(call),
            kept: open.kept,
        };
        let add = store.add_item_changes(vec![change], None);
        let added = timed(&mut times[usize::from(is_series)], add)
            .await
            .unwrap();
        assert!(matches!(added, ItemsAdded::Step(_)), "{added:?}");
    }
    let [single, occurrence] = times;
    single.say("changing a single event");
    occurrence.say("changing one occurrence");
    let mut asking = Times(Vec::new());
    let due = timed(&mut asking, store.items_to_ask(moment(9)))
        .await
        .unwrap();
    asking.say(&format!("whose turn it is, of {} that wait", due.len()));
    let (mut asking, mut ending) = (Times(Vec::new()), Times(Vec::new()));
    for one in due {
        let asked = timed(&mut asking, store.ask_item_change(one.id, moment(9)))
            .await
            .unwrap()
            .unwrap();
        let ItemCall::Event(call) = asked.call else {
            panic!()
        };
        let seen = call.work.seen().unwrap();
        let mut event = EventRecord::of_draft(seen.id.clone(), &draft(1, 50 * DAY), &[]);
        if let Some(key) = seen.occurrence {
            let name = seen.id.as_str().split('-').next().unwrap();
            event.kind = EventKind::Occurrence {
                series: name.parse().unwrap(),
                key,
                differs: true,
            };
        }
        let saved = EventSaved {
            news: vec![stored(event, "event", 2)],
            told: Told::Nobody,
            is_as_wished: true,
        };
        let outcome = ItemOutcome::Event(EventOutcome::Done(saved));
        timed(
            &mut ending,
            store.item_change_done(one.id, outcome, None, moment(10)),
        )
        .await
        .unwrap();
    }
    asking.say("noting that the server is asked");
    ending.say("storing an outcome");
}

/// Events with files in them, as calendar servers keep them: each is dragged once.
async fn large(store: &Store, calendar: CalendarId) {
    let shown = store.calendars().await.unwrap();
    let place = shown.iter().find(|one| one.id == calendar).unwrap();
    let wish = WindowWish {
        from: moment(DAY),
        until: moment((DAYS + 1) * DAY),
        zone: "Etc/UTC".to_owned(),
        rules: "1".to_owned(),
        is_main: true,
        begins_anew: false,
    };
    let windows = store
        .put_calendar_window(calendar, wish, moment(DAY))
        .await
        .unwrap();
    for size in [1, 8, 64] {
        let name = format!("large{size}");
        let mut event = EventRecord::of_draft(name.parse().unwrap(), &draft(1, 9 * DAY), &[]);
        event.title = my_mail_model::Subject::new(&name);
        let page = CalendarPage {
            news: vec![EventNews::Event(Box::new(StoredEvent {
                event,
                kept: Some(Kept::new("x".repeat(size << 20))),
                kept_with: None,
            }))],
            cursor: "cursor".to_owned(),
            is_full: false,
            begins: false,
            unnamed: 0,
            has_more: false,
            stuck: Vec::new(),
        };
        let [mut taking, mut opening, mut adding, mut asking] = [0; 4].map(|_| Times(Vec::new()));
        let taken = store.apply_calendar_page(windows[0].id, page, moment(DAY));
        timed(&mut taking, taken).await.unwrap();
        let rows = store.calendar_view(span(9, 1)).await.unwrap().rows;
        let row = rows.iter().find(|row| row.title.as_str() == name).unwrap();
        let open = timed(&mut opening, store.open_event(row.event, None)).await;
        let open = open.unwrap().unwrap();
        let wish = EventWish {
            time: Some(time(9 * DAY + HOUR)),
            ..EventWish::default()
        };
        let seen = EventSeen {
            id: open.event.id,
            occurrence: None,
        };
        let change = NewItemChange {
            account: place.account,
            call: ItemCall::Event(EventCall {
                calendar: place.record.calendar.id.clone(),
                work: EventWork::Change {
                    seen,
                    wish: Box::new(wish),
                    loses: Box::default(),
                },
                telling: Telling::Nobody,
                at: moment(5),
            }),
            kept: open.kept,
        };
        timed(&mut adding, store.add_item_changes(vec![change], None))
            .await
            .unwrap();
        let due = store.items_to_ask(moment(9)).await.unwrap()[0].id;
        timed(&mut asking, store.ask_item_change(due, moment(9)))
            .await
            .unwrap()
            .unwrap();
        store.item_change_failed(due, String::new()).await.unwrap();
        assert!(store.let_item_change_go(due).await.unwrap());
        taking.say(&format!("an event of {size} MiB comes"));
        opening.say(&format!("an event of {size} MiB is opened"));
        adding.say(&format!("an event of {size} MiB is dragged"));
        asking.say(&format!("an event of {size} MiB is handed to be sent"));
    }
}

/// Another calendar server, in one transaction; and an account that is removed while somebody looks at a day.
async fn remove(store: &Store) {
    let accounts = store.accounts().await.unwrap();
    let mut times = Times(Vec::new());
    let other = store.set_dav_servers(accounts[1].id, dav("https://other.example.com/"), true);
    timed(&mut times, other).await.unwrap();
    times.say("another calendar server, for half of all events");
    let mut times = Times(Vec::new());
    while timed(&mut times, store.index_waiting()).await.unwrap() {}
    times.say("deleting what is left of the old one, a piece");
    store
        .set_removal_pending(accounts[0].id, true)
        .await
        .unwrap();
    let removal = {
        let (store, account) = (store.clone(), accounts[0].id);
        tokio::spawn(async move { store.remove_account(account).await.unwrap() })
    };
    let (mut waits, began) = (Times(Vec::new()), Instant::now());
    while !removal.is_finished() {
        timed(&mut waits, store.calendar_view(span(9, 1)))
            .await
            .unwrap();
    }
    println!(
        "removing the account with the other half took {:.2?}",
        began.elapsed()
    );
    waits.say("a day looked at meanwhile");
}

async fn reopen(root: &Path, store: Store) -> Store {
    store.close().await.unwrap();
    let mut times = Times(Vec::new());
    let store = timed(&mut times, Store::open(root.to_owned()))
        .await
        .unwrap();
    times.say("opening the database");
    store
}

#[tokio::main]
async fn main() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path().to_owned()).await.unwrap();
    println!("{EVENTS} events, one in {SERIES} a series of {TIMES}, in {CALENDARS} calendars");
    let calendars = fill(&store).await;
    count_all(&store, "at first").await;
    views(&store, "").await;
    find_all(&store).await;
    change(&store, &calendars).await;
    let mut times = Times(Vec::new());
    for calendar in &calendars {
        timed(
            &mut times,
            store.calendar_contents(*calendar, moment(50 * DAY)),
        )
        .await
        .unwrap();
    }
    times.say("what a calendar holds, before it is deleted");
    let store = reopen(root.path(), store).await;
    // The day after: the window moves on by a day, everything is read again and nothing is new.
    let (mut moving, mut pages) = (Times(Vec::new()), Times(Vec::new()));
    for (place, calendar) in (0..).zip(&calendars) {
        let wish = WindowWish {
            from: moment(DAY),
            until: moment((DAYS + 1) * DAY),
            zone: "Etc/UTC".to_owned(),
            rules: "1".to_owned(),
            is_main: true,
            begins_anew: false,
        };
        let put = store.put_calendar_window(*calendar, wish, moment(DAY));
        let window = timed(&mut moving, put).await.unwrap()[0].id;
        let numbers: Vec<_> = (0..EVENTS)
            .filter(|number| number / SERIES % CALENDARS == place)
            .collect();
        for piece in numbers.chunks(100) {
            let page = CalendarPage {
                news: piece
                    .iter()
                    .flat_map(|number| news(*number, place < CALENDARS / 2, 1))
                    .collect(),
                cursor: "cursor".to_owned(),
                is_full: true,
                begins: Some(&piece[0]) == numbers.first(),
                unnamed: 0,
                has_more: piece.last() != numbers.last(),
                stuck: Vec::new(),
            };
            timed(
                &mut pages,
                store.apply_calendar_page(window, page, moment(DAY)),
            )
            .await
            .unwrap();
        }
    }
    moving.say("moving a window on");
    pages.say("a page of 100 events that says nothing new");
    count_all(&store, "the day after").await;
    views(&store, " the day after").await;
    let store = first_views(root.path(), store).await;
    let events = store.events_to_read(1).await.unwrap();
    println!("{} to read whole", events.len());
    let store = reopen(root.path(), store).await;
    let size = std::fs::metadata(root.path().join("mail.db"))
        .unwrap()
        .len();
    println!("the database is {} MB", size / 1_000_000);
    large(&store, *calendars.last().unwrap()).await;
    remove(&store).await;
    store.close().await.unwrap();
}
