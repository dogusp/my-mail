//! A server that is away for a moment behind its proxy, fails with one event only, answers about another calendar, or
//! never says who invites people: nothing is lost by it, and nothing is stuck for ever without a word.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test ends where something is not as it should be"
)]

mod common;

use std::time::Duration;

use common::{Account, MINE, THEIRS, calendars, event, known, name, saved, summary, text, with};
use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_dav::{
    Changes, Choice, DavError, Deleted, Fetched, Homes, Invitations, Kind, Known, Outcome, Problem,
    Split, Telling, Told, Waiting,
};
use my_mail_ical::{Answer, Calendar};

fn multi(inside: &str) -> Fault {
    Fault::body(format!(
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\">{inside}</D:multistatus>"
    ))
}

async fn with_events(count: usize) -> Account {
    let account = calendars(Manner::default()).await;
    for number in 0..count {
        let id = number.to_string();
        account
            .fake
            .put("work", &format!("{id}.ics"), text(&id, "SUMMARY:Old\r\n"));
    }
    account
}

async fn round(account: &Account, known: &Known) -> Changes {
    let changes = account.dav.changes(&account.at, None, known);
    changes.await.unwrap()
}

fn numbers(fetched: &Fetched<Calendar>) -> [usize; 4] {
    [
        fetched.items.len(),
        fetched.gone.len(),
        fetched.unreadable.len(),
        fetched.unknown.len(),
    ]
}

/// A proxy whose server restarts says `404` to everything, or to all but the calendar itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_passing_404_loses_no_event() {
    for methods in [
        &["REPORT", "GET", "PROPFIND"][..],
        &["REPORT", "GET"],
        &["GET"],
    ] {
        let account = with_events(60).await;
        let changes = round(&account, &Known::new()).await;
        // Two of them are really gone meanwhile.
        account.fake.remove("work", "7.ics");
        account.fake.remove("work", "8.ics");
        if methods.len() == 1 {
            account.fake.fail("REPORT", "", Fault::status(403), 99);
        }
        for method in methods {
            account.fake.fail(method, "", Fault::status(404), 999);
        }
        let fetched = account.dav.fetch(&account.at, &changes.changed);
        let fetched: Fetched<Calendar> = fetched.await.unwrap();
        let is_listed = !methods.contains(&"PROPFIND");
        if is_listed {
            assert!(fetched.gone.len() <= 2, "{methods:?}");
        } else {
            assert_eq!(fetched.gone, [], "{methods:?}");
        }
        assert_eq!(fetched.unknown.len() + fetched.gone.len(), 60);
        assert!(account.fake.count("GET") <= 40, "it is not asked for ever");

        account.fake.recover();
        let later = jiff::Timestamp::now() + Duration::from_hours(1);
        let again = account
            .dav
            .fetch_again::<Calendar>(&account.at, &fetched.unknown, later)
            .await
            .unwrap();
        assert_eq!(numbers(&again), [58, 2 - fetched.gone.len(), 0, 0]);
    }
}

/// Many that are really gone, at a server that knows only one question at a time.
#[tokio::test(flavor = "multi_thread")]
async fn many_that_are_gone_are_gone() {
    for multiget in [false, true] {
        let account = with_events(60).await;
        account.fake.behave(|manner| manner.multiget = multiget);
        let changes = round(&account, &Known::new()).await;
        for number in 0..50 {
            account.fake.remove("work", &format!("{number}.ics"));
        }
        let fetched = account.dav.fetch(&account.at, &changes.changed);
        assert_eq!(numbers(&fetched.await.unwrap()), [10, 50, 0, 0]);
    }
}

/// The same in a round, about one that the list left out.
#[tokio::test(flavor = "multi_thread")]
async fn a_passing_404_is_no_news_of_what_a_list_left_out() {
    let account = with_events(2).await;
    let items = account.read().await;
    account.fake.behave(|manner| manner.syncs = false);
    for is_gone in [false, true] {
        if is_gone {
            account.fake.remove("work", "1.ics");
        }
        // A list that was cut short without a word, and then the proxy for this one.
        let short = multi(
            "<D:response><D:href>/calendars/ann@example.org/work/</D:href><D:propstat><D:prop><D:resourcetype>\
             <D:collection/><C:calendar/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>\
             </D:response>",
        );
        account.fake.recover();
        account.fake.fail("REPORT", "", Fault::status(403), 9);
        for file in ["0.ics", "1.ics"] {
            account.fake.fail("PROPFIND", file, Fault::status(404), 9);
        }
        account.fake.fail("PROPFIND", "/work/", short.clone(), 2);
        let changes = round(&account, &known(&items)).await;
        assert_eq!(changes.gone.len(), usize::from(is_gone));
        assert_eq!(changes.doubtful, 2 - usize::from(is_gone));
        assert_eq!(changes.mark, None);
    }
}

/// A list that is not whole, or not this calendar's, does not make a `404` true.
#[tokio::test(flavor = "multi_thread")]
async fn a_doubtful_list_proves_nothing() {
    let itself = |status: u16| {
        format!(
            "<D:response><D:href>/calendars/ann@example.org/work/</D:href>\
             <D:status>HTTP/1.1 {status} x</D:status></D:response>"
        )
    };
    let one = |path: &str| {
        format!(
            "<D:response><D:href>/calendars/{path}</D:href><D:status>HTTP/1.1 200 OK</D:status></D:response>"
        )
    };
    let other = one("ann@example.org/work/other.ics");
    for (list, is_gone) in [
        (itself(200) + &other, true),
        (other.clone(), false),
        (itself(507) + &other, false),
        (itself(200) + &one("ann@example.org/home/0.ics"), false),
        (itself(200) + "<D:response/>", false),
        (itself(200) + &one("ann@example.org/work/0.ics"), false),
    ] {
        let account = with_events(1).await;
        let changes = round(&account, &Known::new()).await;
        account.fake.fail("GET", "", Fault::status(404), 9);
        account.fake.fail("PROPFIND", "", multi(&list), 9);
        let fetched = account.dav.fetch(&account.at, &changes.changed);
        let fetched: Fetched<Calendar> = fetched.await.unwrap();
        assert_eq!(fetched.gone.len(), usize::from(is_gone), "{list}");
    }
}

/// The word about another one, asked for by its own address, says nothing of this.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_of_another_event_is_not_taken() {
    let account = with_events(2).await;
    let there = known(&account.read().await);
    account.fake.behave(|manner| {
        manner.syncs = false;
        manner.hides.insert("1.ics".into());
    });
    let other = "<D:response><D:href>/calendars/ann@example.org/work/0.ics</D:href><D:propstat><D:prop>\
        <D:getetag>\"77\"</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
    account.fake.fail("REPORT", "", Fault::status(403), 9);
    account.fake.fail("PROPFIND", "1.ics", multi(other), 1);
    let changes = round(&account, &there).await;
    assert_eq!((changes.changed.len(), changes.doubtful), (0, 1));
}

/// "Deleted" or "gone" is only said when it is so.
#[tokio::test(flavor = "multi_thread")]
async fn a_passing_404_deletes_nothing() {
    for is_listed in [true, false] {
        let account = with_events(1).await;
        account.fake.add_collection(Kind::Calendars, "home", "Home");
        let item = account.only().await;
        let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
        let list = dav.collections(homes, &[]).await.unwrap().list;
        let home = list.iter().find(|one| one.name == "Home").unwrap();
        for method in ["DELETE", "PUT", "GET", "MOVE", "PROPFIND", "REPORT"] {
            if is_listed && method == "PROPFIND" {
                continue;
            }
            account.fake.fail(method, "", Fault::status(404), 99);
        }
        let unknown = DavError::OutcomeUnknown;
        let new = with(&item, |event| event.set_summary("New"));
        let error = dav.delete(homes, &item, Telling::Nobody).await;
        assert_eq!(error.unwrap_err(), unknown);
        let error = dav.change(homes, at, &item, &new, Telling::Nobody).await;
        assert_eq!(error.unwrap_err(), unknown);
        let error = dav.move_to(homes, &item, home, "0.ics").await;
        assert_eq!(error.unwrap_err(), unknown);
        let split = dav.split(homes, at, &item, &new, &new, "b.ics", Telling::Nobody);
        assert_eq!(split.await.unwrap_err(), unknown);
        assert_eq!(dav.delete_collection(at).await, Err(unknown));
        assert_eq!(account.fake.names("work"), ["0.ics"]);

        // The same calls when the server is there again, and once more when it is done.
        account.fake.recover();
        let now = saved(
            dav.change(homes, at, &item, &new, Telling::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(summary(&now.item.file), "New");
        for _ in 0..2 {
            let gone = dav.delete(homes, &now.item, Telling::Nobody).await.unwrap();
            assert!(matches!(gone, Deleted::Done(_)));
        }
        let gone = dav.change(homes, at, &item, &new, Telling::Nobody).await;
        assert!(matches!(gone.unwrap(), Outcome::Gone));
        let split = dav.split(homes, at, &item, &new, &new, "b.ics", Telling::Nobody);
        assert!(matches!(split.await.unwrap(), Split::Gone));
        for _ in 0..2 {
            assert_eq!(dav.delete_collection(at).await, Ok(()));
        }
    }
}

/// One event the server fails with or keeps back for a while: it is waited for, longer and longer, and comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_lone_error_is_tried_again() {
    for (status, problem) in [
        (500, Some(Problem::ServerFails)),
        (502, Some(Problem::ServerFails)),
        (403, Some(Problem::NotAllowed)),
        (400, Some(Problem::ServerFails)),
        (404, None),
    ] {
        let account = with_events(3).await;
        let changes = round(&account, &Known::new()).await;
        account.fake.fail("REPORT", "", Fault::status(500), 999);
        account
            .fake
            .fail("GET", "1.ics", Fault::status(status), 999);
        let fetched = account.dav.fetch(&account.at, &changes.changed);
        let mut fetched: Fetched<Calendar> = fetched.await.unwrap();
        assert_eq!(numbers(&fetched), [2, 0, 0, 1], "{status}");
        let mut now = jiff::Timestamp::now();
        let mut pauses = Vec::new();
        for tries in 1..10 {
            let one: Waiting = fetched.unknown.remove(0);
            assert_eq!((one.problem, one.tries), (problem, tries));
            assert_eq!(one.is_stuck(), tries >= 5);
            pauses.push(one.next.duration_since(now).as_mins());
            // Too early: nobody is asked.
            account.fake.clear_requests();
            let early = one.next - Duration::from_secs(1);
            let waiting = std::slice::from_ref(&one);
            fetched = account
                .dav
                .fetch_again(&account.at, waiting, early)
                .await
                .unwrap();
            assert_eq!(account.fake.requests().len(), 0);
            assert_eq!(fetched.unknown, waiting);
            now = one.next;
            fetched = account
                .dav
                .fetch_again(&account.at, waiting, now)
                .await
                .unwrap();
        }
        // The first is counted from a moment before.
        assert_eq!(pauses[1..], [4, 16, 64, 256, 1024, 1440, 1440, 1440]);
        account.fake.recover();
        let next = fetched.unknown[0].next;
        let came = account
            .dav
            .fetch_again::<Calendar>(&account.at, &fetched.unknown, next)
            .await
            .unwrap();
        assert_eq!(numbers(&came), [1, 0, 0, 0]);
        // It has the version it was listed with, so no round names it again.
        assert_eq!(came.items[0].listed(), next_listed(&changes, "1.ics"));
    }
}

/// "Busy" for one alone, and for all: only then it is the server.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_is_always_busy_keeps_no_other() {
    let account = with_events(3).await;
    let changes = round(&account, &Known::new()).await;
    account.fake.fail("REPORT", "", Fault::status(403), 999);
    account.fake.fail("GET", "1.ics", Fault::status(503), 999);
    let fetched = account.dav.fetch(&account.at, &changes.changed);
    let fetched: Fetched<Calendar> = fetched.await.unwrap();
    assert_eq!(numbers(&fetched), [2, 0, 0, 1]);
    account.fake.fail("PROPFIND", "", Fault::status(503), 999);
    let error = account
        .dav
        .fetch::<Calendar>(&account.at, &changes.changed)
        .await;
    assert!(matches!(error.unwrap_err(), DavError::Busy { .. }));
}

fn next_listed<'a>(changes: &'a Changes, name: &str) -> Option<&'a str> {
    let one = changes
        .changed
        .iter()
        .find(|one| one.href.as_str().ends_with(name));
    one.unwrap().listed.as_deref()
}

/// Those that were not asked for, after too many in a row, have not failed.
#[tokio::test(flavor = "multi_thread")]
async fn who_was_not_asked_for_is_next() {
    let account = with_events(30).await;
    let changes = round(&account, &Known::new()).await;
    account.fake.fail("REPORT", "", Fault::status(403), 999);
    account.fake.fail("GET", "", Fault::status(403), 999);
    let fetched = account.dav.fetch(&account.at, &changes.changed);
    let fetched: Fetched<Calendar> = fetched.await.unwrap();
    let asked = |fetched: &Fetched<Calendar>, tries| {
        let all = fetched.unknown.iter();
        all.filter(|one| one.tries == tries).count()
    };
    assert_eq!((asked(&fetched, 1), asked(&fetched, 0)), (20, 10));
    // It is time for these alone.
    let now = jiff::Timestamp::now();
    account.fake.clear_requests();
    let again = account.dav.fetch_again(&account.at, &fetched.unknown, now);
    let again: Fetched<Calendar> = again.await.unwrap();
    assert_eq!(account.fake.count("GET"), 10);
    assert_eq!((asked(&again, 1), asked(&again, 0)), (30, 0));
}

/// A whole answer, but about another calendar: from a cache, or a server that mixed them up.
#[tokio::test(flavor = "multi_thread")]
async fn a_mark_of_another_calendar_is_not_taken() {
    let calendar = "<D:propstat><D:prop><D:resourcetype><D:collection/><C:calendar/></D:resourcetype>\
        <D:sync-token>http://fake/99</D:sync-token><D:supported-report-set><D:supported-report><D:report>\
        <D:sync-collection/></D:report></D:supported-report></D:supported-report-set></D:prop>\
        <D:status>HTTP/1.1 200 OK</D:status></D:propstat>";
    let itself = |name: &str| {
        format!(
            "<D:response><D:href>/calendars/ann@example.org/{name}/</D:href>{calendar}</D:response>"
        )
    };
    let one = |name: &str| {
        format!(
            "<D:response><D:href>/calendars/ann@example.org/{name}/1.ics</D:href><D:propstat><D:prop>\
             <D:getetag>\"77\"</D:getetag><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>\
             </D:response>"
        )
    };
    let gone = "<D:response><D:href>/calendars/ann@example.org/home/1.ics</D:href>\
        <D:status>HTTP/1.1 404 no</D:status></D:response>";
    let end = "<D:sync-token>http://fake/99</D:sync-token>";
    for (number, answer) in [
        format!("{}{}{end}", itself("home"), one("home")),
        format!("{gone}{end}"),
        format!("{}{end}", one("home")),
        // Partly about this one.
        format!("{}{gone}{end}", itself("work")),
        format!("{}{end}", itself("home")),
    ]
    .iter()
    .enumerate()
    {
        for method in ["REPORT", "PROPFIND"] {
            for times in [1, 2] {
                let account = with_events(3).await;
                let first = round(&account, &Known::new()).await;
                let mut known = known(&account.read().await);
                let new = text("1", "SUMMARY:New\r\n");
                account.fake.put("work", "1.ics", new);
                account.fake.fail(method, "/work/", multi(answer), times);
                let case = format!("{number} {method} {times}");
                let mark = if method == "REPORT" { first.mark } else { None };
                let now = account.dav.changes(&account.at, mark.as_ref(), &known);
                let mut mark = mark.clone();
                let mut changed = Vec::new();
                if let Ok(now) = now.await {
                    let is_doubtful = method == "PROPFIND" && [0, 4].contains(&number);
                    assert!(!is_doubtful || now.mark.is_none(), "{case}");
                    assert_eq!(now.gone, [], "{case}");
                    changed.extend(now.changed);
                    mark = now.mark;
                }
                account.fake.recover();
                let taken: Fetched<Calendar> =
                    account.dav.fetch(&account.at, &changed).await.unwrap();
                known.extend(common::known(&taken.items));
                let later = account.dav.changes(&account.at, mark.as_ref(), &known);
                let later = later.await.unwrap();
                let more = account.dav.fetch(&account.at, &later.changed).await;
                let more: Fetched<Calendar> = more.unwrap();
                let mut all = taken.items.iter().chain(&more.items);
                assert!(all.any(|item| summary(&item.file) == "New"), "{case}");
            }
        }
    }
}

/// A server that would invite people and never says so.
async fn silent() -> (FakeDav, my_mail_dav::Dav, Homes, my_mail_dav::Collection) {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.fail("OPTIONS", "", Fault::status(405), 999);
    let dav = fake.client(Kind::Calendars).await;
    let homes = dav.homes().await.unwrap();
    assert_eq!(homes.abilities().invitations, Invitations::Unknown);
    let at = dav.collections(&homes, &[]).await.unwrap().list.remove(0);
    // Whatever the user chose, the server is asked once more first.
    for telling in [
        Telling::People,
        Telling::Nobody,
        Telling::Chosen(Choice::ByMail),
        Telling::Chosen(Choice::Nobody),
    ] {
        let error = dav
            .create(&homes, &at, "x.ics", &event("x", MINE), telling)
            .await;
        assert_eq!(error.unwrap_err(), DavError::InvitationsUnknown);
    }
    let homes = dav.homes().await.unwrap();
    assert_eq!(homes.abilities().invitations, Invitations::Undecided);
    (fake, dav, homes, at)
}

const MAIL: Telling = Telling::Chosen(Choice::ByMail);
const QUIET: Telling = Telling::Chosen(Choice::Nobody);

fn undecided(server_may_tell: bool) -> DavError {
    let error = DavError::InvitationsUndecided { server_may_tell };
    assert!(!error.is_temporary(), "only the user can help");
    error
}

/// A new meeting: what was chosen is kept, whoever the server is.
#[tokio::test(flavor = "multi_thread")]
async fn the_user_decides_who_is_told_of_a_new_meeting() {
    let (fake, dav, homes, at) = silent().await;
    let new = event("a", MINE);
    let error = dav.create(&homes, &at, "a.ics", &new, Telling::People);
    assert_eq!(error.await.unwrap_err(), undecided(false));
    assert_eq!(fake.count("PUT"), 0);
    // Without other people nothing is asked.
    let own = event("own", "SUMMARY:Dentist\r\n");
    let own = dav.create(&homes, &at, "own.ics", &own, Telling::People);
    assert_eq!(saved(own.await.unwrap()).told, Told::Nobody);

    for (id, telling, told) in [
        ("a", MAIL, Told::ByMail),
        ("b", QUIET, Told::Nobody),
        ("c", Telling::Nobody, Told::Nobody),
    ] {
        let made = dav
            .create(&homes, &at, &name(id), &event(id, MINE), telling)
            .await;
        let made = saved(made.unwrap());
        assert_eq!((made.told, made.is_as_wished), (told, true));
        // Everything later is my-mail's as well, and whether they hear of it is asked each time.
        let error = dav.delete(&homes, &made.item, Telling::People).await;
        assert_eq!(error.unwrap_err(), undecided(false));
        let later = with(&made.item, |event| event.set_summary("Later"));
        let later = dav.change(&homes, &at, &made.item, &later, telling);
        let later = saved(later.await.unwrap());
        let sent = dav.delete(&homes, &later.item, MAIL).await;
        assert!(matches!(sent.unwrap(), Deleted::Done(Told::ByMail)));
    }

    // People come to an event that had none.
    let own = saved(
        dav.create(
            &homes,
            &at,
            "d.ics",
            &event("d", "SUMMARY:x\r\n"),
            Telling::Nobody,
        )
        .await
        .unwrap(),
    );
    let more = event("d", MINE);
    let error = dav.change(&homes, &at, &own.item, &more, Telling::People);
    assert_eq!(error.await.unwrap_err(), undecided(false));
    let sent = dav.change(&homes, &at, &own.item, &more, MAIL).await;
    assert_eq!(saved(sent.unwrap()).told, Told::ByMail);
    assert_eq!(fake.told(), [""; 0], "the server left all of them alone");
}

/// People are in it already: nobody can promise that the server keeps quiet, and that is said.
#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_the_server_has_can_be_told_twice() {
    for telling in [MAIL, QUIET] {
        let (fake, dav, homes, at) = silent().await;
        for (id, people) in [("a", MINE), ("b", THEIRS), ("c", THEIRS)] {
            fake.put("work", &name(id), text(id, people));
        }
        let account = Account {
            fake,
            dav,
            homes,
            at,
        };
        let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
        let items = account.read().await;
        let find = |id: &str| items.iter().find(|item| item.uid() == id).unwrap();
        let told = if telling == MAIL {
            Told::ByMail
        } else {
            Told::Nobody
        };

        let moved = with(find("a"), |event| event.set_summary("Later"));
        let answered = with(find("b"), |event| {
            event.set_answer(
                &my_mail_ical::Address::mailbox("ann@example.org"),
                Answer::Accepted,
            );
        });
        for (item, file) in [(find("a"), &moved), (find("b"), &answered)] {
            for unsaid in [Telling::People, Telling::Nobody] {
                let error = dav.change(homes, at, item, file, unsaid).await;
                assert_eq!(error.unwrap_err(), undecided(true));
            }
            let now = dav.change(homes, at, item, file, telling).await;
            let now = saved(now.unwrap());
            assert_eq!(now.told, told);
            // To take the server's hands off it would be a cancellation.
            assert!(!now.item.file.to_text().contains("SCHEDULE-AGENT"));
        }
        // A change of one's own asks nothing.
        let meeting = account.again(find("a")).await;
        let red = with(&meeting, |event| event.set_categories(&["Red"]));
        let red = dav.change(homes, at, &meeting, &red, Telling::Nobody).await;
        let red = saved(red.unwrap());

        let error = dav.delete(homes, &red.item, Telling::People).await;
        assert_eq!(error.unwrap_err(), undecided(true));
        let gone = dav.delete(homes, &red.item, telling).await.unwrap();
        assert!(matches!(gone, Deleted::Done(by) if by == told));
        // An invitation can always go without an answer.
        let before = account.fake.told().len();
        let gone = dav.delete(homes, find("c"), QUIET).await.unwrap();
        assert!(matches!(gone, Deleted::Done(Told::Nobody)));
        assert_eq!(account.fake.told().len(), before);
    }
}

/// The server says it after all, and the choice was remembered.
#[tokio::test(flavor = "multi_thread")]
async fn a_choice_says_whether_and_not_who() {
    let (fake, dav, homes, at) = silent().await;
    // Made while it was silent, and the answer was lost.
    fake.fail("PUT", "a.ics", Fault::LostAnswer, 1);
    fake.fail("GET", "a.ics", Fault::status(500), 9);
    let new = event("a", &format!("DTSTAMP:20261202T000000Z\r\n{MINE}"));
    let error = dav.create(&homes, &at, "a.ics", &new, MAIL).await;
    assert_eq!(error.unwrap_err(), DavError::OutcomeUnknown);
    fake.recover();
    let homes = dav.homes().await.unwrap();
    assert_eq!(homes.abilities().invitations, Invitations::ByServer);
    // The server was told to leave them: they are named, and hear of it by mail.
    let made = dav.create(&homes, &at, "a.ics", &new, MAIL).await;
    let Told::ByServer { not_reached } = saved(made.unwrap()).told else {
        panic!("it says so now")
    };
    assert_eq!(not_reached.len(), 1);
    assert_eq!(not_reached[0].email().as_deref(), Some("ben@example.com"));
    assert_eq!(fake.told(), [""; 0]);

    // From now on it is the server's, and nobody else tells.
    let made = dav
        .create(&homes, &at, "b.ics", &event("b", MINE), MAIL)
        .await;
    let made = saved(made.unwrap());
    let not_reached = Vec::new();
    assert_eq!(made.told, Told::ByServer { not_reached });
    assert_eq!(fake.told(), ["REQUEST ben@example.com"]);
    // "Nobody" stays that.
    let quiet = dav
        .create(&homes, &at, "c.ics", &event("c", MINE), QUIET)
        .await;
    assert_eq!(saved(quiet.unwrap()).told, Told::Nobody);
    let changed = with(&made.item, |event| event.set_summary("Later"));
    let error = dav.change(&homes, &at, &made.item, &changed, QUIET).await;
    assert_eq!(error.unwrap_err(), DavError::WouldTell);
    assert_eq!(fake.told().len(), 1);

    // One silence after that is the first again.
    fake.fail("OPTIONS", "", Fault::status(500), 1);
    let homes = dav.homes().await.unwrap();
    assert_eq!(homes.abilities().invitations, Invitations::Unknown);
}

/// What can't be moved without a word is not moved, and what an earlier call made is taken back.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_moves_only_what_nobody_hears_of() {
    let (fake, dav, homes, at) = silent().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    fake.behave(|manner| manner.moves = false);
    let list = dav.collections(&homes, &[]).await.unwrap().list;
    let home = list.iter().find(|one| one.name == "Home").unwrap();
    fake.put("work", "a.ics", text("a", MINE));
    let account = Account {
        fake,
        dav,
        homes,
        at,
    };
    let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
    let meeting = account.only().await;
    let error = dav.move_to(homes, &meeting, home, "a.ics").await;
    assert_eq!(error.unwrap_err(), DavError::Unsupported);
    let ours = dav
        .create(homes, at, "b.ics", &event("b", MINE), MAIL)
        .await;
    let ours = saved(ours.unwrap());
    let moved = dav.move_to(homes, &ours.item, home, "b.ics").await;
    assert_eq!(saved(moved.unwrap()).told, Told::Nobody);
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    assert_eq!(account.fake.told(), [""; 0]);
}

/// The second half of a series that was cut, and somebody changed the series: it is taken back there too.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_made_is_taken_back_at_a_silent_server() {
    let (fake, dav, homes, at) = silent().await;
    let series =
        |id: &str, more: &str| event(id, &format!("RRULE:FREQ=DAILY;COUNT=6\r\n{more}{MINE}"));
    let old = dav
        .create(&homes, &at, "a.ics", &series("a", ""), MAIL)
        .await;
    let old = saved(old.unwrap());
    let before = with(&old.item, |event| event.set_summary("Until Friday"));
    let after = series("b", "SUMMARY:From Saturday\r\n");
    saved(
        dav.create(&homes, &at, "b.ics", &after, MAIL)
            .await
            .unwrap(),
    );
    fake.put("work", "a.ics", series("a", "SUMMARY:Theirs\r\n").to_text());
    let split = dav.split(&homes, &at, &old.item, &before, &after, "b.ics", MAIL);
    assert!(matches!(split.await.unwrap(), Split::ChangedElsewhere(_)));
    assert_eq!(fake.names("work"), ["a.ics"]);
    assert_eq!(fake.told(), [""; 0]);
}
