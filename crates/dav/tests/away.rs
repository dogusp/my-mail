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
    Second, Split, Telling, Told, Waiting,
};
use my_mail_ical::{Answer, Calendar, Contact};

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
        let fetched = account
            .dav
            .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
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
            .fetch::<Calendar>(&account.at, &[], &fetched.unknown, later)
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
        let fetched = account
            .dav
            .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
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
        let fetched = account
            .dav
            .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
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
        let fetched = account
            .dav
            .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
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
                .fetch(&account.at, &[], waiting, early)
                .await
                .unwrap();
            assert_eq!(account.fake.requests().len(), 0);
            assert_eq!(fetched.unknown, waiting);
            now = one.next;
            fetched = account
                .dav
                .fetch(&account.at, &[], waiting, now)
                .await
                .unwrap();
        }
        // The first is counted from a moment before.
        assert_eq!(pauses[1..], [4, 16, 64, 256, 1024, 1440, 1440, 1440]);
        account.fake.recover();
        let next = fetched.unknown[0].next;
        let came = account
            .dav
            .fetch::<Calendar>(&account.at, &[], &fetched.unknown, next)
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
    let fetched = account
        .dav
        .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
    let fetched: Fetched<Calendar> = fetched.await.unwrap();
    assert_eq!(numbers(&fetched), [2, 0, 0, 1]);
    account.fake.fail("PROPFIND", "", Fault::status(503), 999);
    let error = account
        .dav
        .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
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
    let fetched = account
        .dav
        .fetch(&account.at, &changes.changed, &[], jiff::Timestamp::now());
    let fetched: Fetched<Calendar> = fetched.await.unwrap();
    let asked = |fetched: &Fetched<Calendar>, tries| {
        let all = fetched.unknown.iter();
        all.filter(|one| one.tries == tries).count()
    };
    assert_eq!((asked(&fetched, 1), asked(&fetched, 0)), (20, 10));
    // It is time for these alone.
    let now = jiff::Timestamp::now();
    account.fake.clear_requests();
    let again = account.dav.fetch(&account.at, &[], &fetched.unknown, now);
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
                let taken: Fetched<Calendar> = account
                    .dav
                    .fetch(&account.at, &changed, &[], jiff::Timestamp::now())
                    .await
                    .unwrap();
                known.extend(common::known(&taken.items));
                let later = account.dav.changes(&account.at, mark.as_ref(), &known);
                let later = later.await.unwrap();
                let more = account
                    .dav
                    .fetch(&account.at, &later.changed, &[], jiff::Timestamp::now())
                    .await;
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
    assert!(matches!(
        split.await.unwrap(),
        Split::ChangedElsewhere { .. }
    ));
    assert_eq!(fake.names("work"), ["a.ics"]);
    assert_eq!(fake.told(), [""; 0]);
}

/// Where my-mail writes to people itself, it does so only after a cut. So one that is refused was heard of by nobody, and that is said.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_that_is_refused_at_a_silent_server_was_heard_of_by_nobody() {
    let (fake, dav, homes, at) = silent().await;
    let series =
        |id: &str, more: &str| event(id, &format!("RRULE:FREQ=DAILY;COUNT=6\r\n{more}{MINE}"));
    let old = dav
        .create(&homes, &at, "a.ics", &series("a", ""), MAIL)
        .await;
    let old = saved(old.unwrap());
    let before = with(&old.item, |event| event.set_summary("Until Friday"));
    let after = series("b", "SUMMARY:From Saturday\r\n");
    fake.fail("PUT", "a.ics", Fault::status(507), 99);
    let split = dav.split(&homes, &at, &old.item, &before, &after, "b.ics", MAIL);
    let Split::Refused { error, second } = split.await.unwrap() else {
        panic!("it was refused")
    };
    assert_eq!(
        (error, second),
        (DavError::Full, Second::TakenBack(Told::ByMail))
    );
    assert_eq!(fake.names("work"), ["a.ics"]);
    assert_eq!(fake.told(), [""; 0]);
}

/// A meeting was made while the server said that it invites people, and the answer was lost. The same call is made again
/// when it doesn't say so any more, and the user has chosen what is done then.
#[tokio::test(flavor = "multi_thread")]
async fn who_was_invited_already_is_not_invited_again() {
    let marked = |ben: &str| {
        let with = format!("PARTSTAT=NEEDS-ACTION{ben}:mailto:ben@");
        text(
            "a",
            &MINE.replace("PARTSTAT=NEEDS-ACTION:mailto:ben@", &with),
        )
    };
    let by_server = |not_reached: &[&str]| Told::ByServer {
        not_reached: not_reached
            .iter()
            .map(|who| my_mail_ical::Address::mailbox(who))
            .collect(),
    };
    let ben = "ben@example.com";
    for is_lost_again in [false, true] {
        for (there, by_mail, quiet) in [
            // The server says nothing about them: it may have told them, or it doesn't do so.
            (None, Told::Unknown, Told::Unknown),
            (Some(marked("")), Told::Unknown, Told::Unknown),
            (
                Some(marked(";SCHEDULE-AGENT=NONE")),
                Told::Unknown,
                Told::Unknown,
            ),
            (
                Some(marked(";SCHEDULE-STATUS=\"1.1;Sent\"")),
                by_server(&[]),
                by_server(&[]),
            ),
            (
                Some(marked(";SCHEDULE-STATUS=5.1")),
                by_server(&[ben]),
                by_server(&[ben]),
            ),
            // It was left alone, whatever stands beside it.
            (
                Some(marked(";SCHEDULE-AGENT=CLIENT")),
                Told::ByMail,
                Told::Nobody,
            ),
            (
                Some(marked(";SCHEDULE-AGENT=CLIENT;SCHEDULE-STATUS=1.1")),
                Told::ByMail,
                Told::Nobody,
            ),
        ] {
            for (choice, told) in [(MAIL, by_mail), (QUIET, quiet)] {
                let account = calendars(Manner {
                    schedules: true,
                    ..Manner::default()
                })
                .await;
                let (dav, fake, at) = (&account.dav, &account.fake, &account.at);
                fake.fail("PUT", "a.ics", Fault::LostAnswer, 1);
                fake.fail("GET", "a.ics", Fault::status(500), 9);
                let new = event("a", MINE);
                let error = dav.create(&account.homes, at, "a.ics", &new, Telling::People);
                assert_eq!(error.await.unwrap_err(), DavError::OutcomeUnknown);
                assert_eq!(fake.told(), ["REQUEST ben@example.com"]);
                fake.recover();
                if let Some(there) = &there {
                    fake.put("work", "a.ics", there.clone());
                }
                fake.fail("OPTIONS", "", Fault::status(405), 9);
                dav.homes().await.unwrap();
                let homes = dav.homes().await.unwrap();
                assert_eq!(homes.abilities().invitations, Invitations::Undecided);
                if is_lost_again {
                    fake.fail("PUT", "a.ics", Fault::LostRequest, 1);
                }
                let again = dav.create(&homes, at, "a.ics", &new, choice).await;
                assert_eq!(saved(again.unwrap()).told, told, "{there:?}");
                assert_eq!(fake.told().len(), 1);
            }
        }
    }
}

/// Marks that came with a file from another server prove nothing about this one.
#[tokio::test(flavor = "multi_thread")]
async fn old_marks_tell_nobody() {
    let (fake, dav, homes, at) = silent().await;
    let marked = event(
        "a",
        &MINE.replace("=NEEDS-ACTION", "=NEEDS-ACTION;SCHEDULE-STATUS=1.1"),
    );
    let made = dav.create(&homes, &at, "a.ics", &marked, MAIL).await;
    assert_eq!(saved(made.unwrap()).told, Told::ByMail);
    let account = calendars(Manner::default()).await;
    account.fake.put("work", "b.ics", marked.to_text());
    let there = account.only().await;
    let later = with(&there, |event| event.set_summary("Later"));
    let sent = account
        .dav
        .change(&account.homes, &account.at, &there, &later, Telling::People)
        .await;
    assert_eq!(saved(sent.unwrap()).told, Told::ByMail);
    assert_eq!(fake.told(), [""; 0]);
}

/// The new half of a series that was cut, made by an earlier call and changed since.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_half_that_is_there_says_who_was_told() {
    for (mark, told) in [
        ("", Told::Unknown),
        (";SCHEDULE-AGENT=CLIENT", Told::ByMail),
        (
            ";SCHEDULE-STATUS=1.1",
            Told::ByServer {
                not_reached: Vec::new(),
            },
        ),
    ] {
        let (fake, dav, homes, at) = silent().await;
        let series =
            |id: &str, more: &str| event(id, &format!("RRULE:FREQ=DAILY;COUNT=6\r\n{more}{MINE}"));
        let old = dav
            .create(&homes, &at, "a.ics", &series("a", ""), MAIL)
            .await;
        let old = saved(old.unwrap());
        let before = with(&old.item, |event| event.set_summary("Until Friday"));
        let after = series("b", "SUMMARY:From Saturday\r\n");
        let theirs = series("b", "SUMMARY:Theirs\r\n").to_text();
        let theirs = theirs
            .replace("20261201T000000Z", "20261203T000000Z")
            .replace("=NEEDS-ACTION", &format!("=NEEDS-ACTION{mark}"));
        fake.put("work", "b.ics", theirs);
        let split = dav.split(&homes, &at, &old.item, &before, &after, "b.ics", MAIL);
        let Split::Done { after, .. } = split.await.unwrap() else {
            panic!("nobody changed the old one")
        };
        assert_eq!(after.told, told, "{mark}");
    }
}

/// Every way in which a server can fail with `one` alone, and what is said of it.
fn troubles(one: &str) -> Vec<(&'static str, Fault, Option<Problem>)> {
    let with = |status: u16, name: &str, value: &str| Fault::Answer {
        status,
        headers: vec![(name.into(), value.into())],
        body: Vec::new(),
    };
    let fails = Some(Problem::ServerFails);
    vec![
        (
            "another host",
            Fault::redirect(302, "https://example.net/"),
            Some(Problem::Elsewhere),
        ),
        ("a circle", Fault::redirect(302, one), fails),
        ("nowhere", Fault::status(301), None),
        ("full", Fault::status(507), fails),
        ("busy", with(503, "retry-after", "3600"), fails),
        ("too many", with(429, "retry-after", "3600"), fails),
        ("busy for ever", with(503, "retry-after", "99999999"), fails),
        ("unsupported", Fault::status(501), fails),
        ("too large", Fault::status(413), fails),
        ("no sign-in", Fault::status(401), Some(Problem::NotAllowed)),
        ("lost", Fault::LostRequest, fails),
    ]
}

fn one_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Calendars => "1.ics",
        Kind::Contacts => "1.vcf",
    }
}

/// Three of a kind, and how to reach the second.
async fn three(kind: Kind, manner: Manner) -> (Account, &'static str) {
    let account = common::account(kind, manner).await;
    for id in ["0", "1", "2"] {
        if kind == Kind::Calendars {
            account.fake.put("work", &name(id), text(id, ""));
        } else {
            let card = format!(
                "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{id}\r\nFN:Ann\r\nN:;Ann;;;\r\nEND:VCARD\r\n"
            );
            account.fake.put("people", &format!("{id}.vcf"), card);
        }
    }
    (account, one_of(kind))
}

/// Whatever the server says about one, the others come, and that one is stuck in the end, also where each round names
/// everything because there are no versions.
async fn one_keeps_back_only_itself<F: my_mail_dav::File>(kind: Kind, has_versions: bool) {
    for (what, fault, problem) in troubles(one_of(kind)) {
        let manner = Manner {
            has_versions,
            syncs: has_versions,
            has_ctag: has_versions,
            ..Manner::default()
        };
        let (account, one) = three(kind, manner).await;
        // Asked for together with the others it fails in the same way.
        account.fake.fail("REPORT", "", fault.clone(), 9999);
        account.fake.fail("GET", one, fault, 9999);
        let mut known = Known::new();
        let mut waiting: Vec<Waiting> = Vec::new();
        let start = jiff::Timestamp::now();
        let mut now = start;
        let mut stuck = None;
        for number in 1..=7 {
            let changes = round(&account, &known).await;
            let fetched = account
                .dav
                .fetch::<F>(&account.at, &changes.changed, &waiting, now);
            let fetched = fetched
                .await
                .unwrap_or_else(|error| panic!("{what}: {error:?}"));
            let items = if number == 1 || !has_versions { 2 } else { 0 };
            assert_eq!(fetched.items.len(), items, "{what}");
            assert_eq!(
                (fetched.gone.len(), fetched.unreadable.len()),
                (0, 0),
                "{what}"
            );
            assert_eq!(fetched.unknown.len(), 1, "{what}");
            waiting = fetched.unknown;
            let waits = &waiting[0];
            assert_eq!(
                (waits.problem, waits.tries, waits.since),
                (problem, number, start),
                "{what}"
            );
            known = changes
                .changed
                .into_iter()
                .map(|one| (one.href, one.listed))
                .chain(known)
                .collect();
            let pause = waits.next.duration_since(now).as_mins();
            let least = match what {
                "busy" | "too many" => 60,
                "busy for ever" => 1440,
                _ => 1,
            };
            assert_eq!(pause, least.max(4_i64.pow(number - 1)).min(1440), "{what}");
            if waits.is_stuck() {
                stuck.get_or_insert(now.duration_since(start).as_hours());
            }

            // A round before its time asks for it no more, though it is named again.
            account.fake.clear_requests();
            let changes = round(&account, &known).await;
            assert_eq!(changes.changed.len(), if has_versions { 0 } else { 3 });
            let early = waits.next - Duration::from_secs(1);
            let fetched = account
                .dav
                .fetch::<F>(&account.at, &changes.changed, &waiting, early);
            assert_eq!(fetched.await.unwrap().unknown, waiting, "{what}");
            let asked = account.fake.requests();
            assert!(
                !asked
                    .iter()
                    .any(|request| request.method == "GET" && request.path.ends_with(one)),
                "{what}"
            );
            now = waiting[0].next;
        }
        assert!(stuck.is_some_and(|hours| hours <= 24), "{what}: {stuck:?}");
        account.fake.recover();
        let came = account
            .dav
            .fetch::<F>(&account.at, &[], &waiting, now)
            .await
            .unwrap();
        assert_eq!((came.items.len(), came.unknown.len()), (1, 0), "{what}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_event_keeps_back_only_itself() {
    one_keeps_back_only_itself::<Calendar>(Kind::Calendars, true).await;
    one_keeps_back_only_itself::<Calendar>(Kind::Calendars, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_contact_keeps_back_only_itself() {
    one_keeps_back_only_itself::<Contact>(Kind::Contacts, true).await;
    one_keeps_back_only_itself::<Contact>(Kind::Contacts, false).await;
}

/// The same trouble with everything is the server's, and is said so.
#[tokio::test(flavor = "multi_thread")]
async fn trouble_with_everything_is_the_servers() {
    for (what, fault, problem) in troubles("1.ics") {
        let (account, _) = three(Kind::Calendars, Manner::default()).await;
        let changes = round(&account, &Known::new()).await;
        for method in ["REPORT", "GET", "PROPFIND"] {
            account.fake.fail(method, "", fault.clone(), 9999);
        }
        let now = jiff::Timestamp::now();
        let fetched = account
            .dav
            .fetch::<Calendar>(&account.at, &changes.changed, &[], now);
        match fetched.await {
            Err(_) => {}
            Ok(fetched) => {
                // A stranger's answers: they say nothing about anything.
                assert_eq!(problem, None, "{what}");
                assert_eq!(numbers(&fetched), [0, 0, 0, 3], "{what}");
            }
        }
    }
}

/// A new version is asked for at once, and what it failed before still counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_does_not_wait() {
    let account = with_events(1).await;
    account.fake.fail("GET", "", Fault::status(507), 99);
    let mut waiting: Vec<Waiting> = Vec::new();
    let now = jiff::Timestamp::now();
    for tries in 1..=5 {
        account.fake.put("work", "0.ics", text("0", ""));
        let changes = round(&account, &Known::new()).await;
        let named = &changes.changed;
        let fetched = account
            .dav
            .fetch::<Calendar>(&account.at, named, &waiting, now);
        waiting = fetched.await.unwrap().unknown;
        assert_eq!((waiting.len(), waiting[0].tries), (1, tries));
        assert_eq!(waiting[0].entry, named[0]);
    }
    assert!(waiting[0].is_stuck());
}

/// Those that failed most are asked for last: twenty of them in a row keep no new one from coming.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_one_comes_before_those_that_fail() {
    let account = with_events(25).await;
    account.fake.behave(|manner| manner.multiget = false);
    account.fake.fail("GET", "", Fault::status(403), 9999);
    let mut now = jiff::Timestamp::now();
    let changes = round(&account, &Known::new()).await;
    let mut waiting: Vec<Waiting> = Vec::new();
    for _ in 0..3 {
        let named = &changes.changed;
        let fetched = account
            .dav
            .fetch::<Calendar>(&account.at, named, &waiting, now);
        waiting = fetched.await.unwrap().unknown;
        now = waiting.iter().map(|one| one.next).max().unwrap();
    }
    account.fake.recover();
    account.fake.fail("GET", "", Fault::status(403), 9999);
    account.fake.put("work", "new.ics", text("new", ""));
    let changes = round(&account, &Known::new()).await;
    // Whichever is named last.
    let mut named = changes.changed.clone();
    named.sort_by_key(|entry| entry.href.as_str().ends_with("new.ics"));
    account.fake.clear_requests();
    let fetched = account
        .dav
        .fetch::<Calendar>(&account.at, &named, &waiting, now);
    fetched.await.unwrap();
    let asked = account.fake.requests();
    let first = asked
        .iter()
        .find(|request| request.method == "GET")
        .unwrap();
    assert!(first.path.ends_with("new.ics"));
}

/// The same in a round: one that the list left out and that fails by its own address is open, and the round goes on.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_fails_does_not_end_a_round() {
    for kind in [Kind::Calendars, Kind::Contacts] {
        for (what, fault, _) in troubles(one_of(kind)) {
            let (account, one) = three(kind, Manner::default()).await;
            let there = round(&account, &Known::new()).await.changed;
            let known: Known = there
                .into_iter()
                .map(|one| (one.href, one.listed))
                .collect();
            account.fake.behave(|manner| {
                manner.syncs = false;
                manner.hides.insert(one.into());
            });
            let (at, new) = if kind == Kind::Calendars {
                ("work", "2.ics")
            } else {
                ("people", "2.vcf")
            };
            let now = account.fake.text(at, new).unwrap();
            account.fake.put(at, new, now);
            account.fake.fail("REPORT", "", fault.clone(), 9);
            account.fake.fail("PROPFIND", one, fault.clone(), 99);
            let changes = account.dav.changes(&account.at, None, &known).await;
            let changes = changes.unwrap_or_else(|error| panic!("{what}: {error:?}"));
            assert_eq!(
                (changes.changed.len(), changes.gone.len()),
                (1, 0),
                "{what}"
            );
            assert_eq!((changes.doubtful, changes.mark), (1, None), "{what}");

            // With everything it is the server's.
            account.fake.recover();
            account.fake.fail("REPORT", "", fault.clone(), 9);
            account.fake.fail("PROPFIND", "", fault, 99);
            assert!(
                account
                    .dav
                    .changes(&account.at, None, &known)
                    .await
                    .is_err()
            );
        }
    }
}

/// "Come back in an hour" for one event that is written keeps nothing else from being written.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_that_has_to_wait_keeps_no_other() {
    let account = with_events(2).await;
    let items = account.read().await;
    let busy = Fault::Answer {
        status: 503,
        headers: vec![("retry-after".into(), "3600".into())],
        body: Vec::new(),
    };
    let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
    account.fake.fail(
        "PUT",
        items[0].href.as_str().rsplit('/').next().unwrap(),
        busy.clone(),
        9,
    );
    for (item, is_busy) in [(&items[0], true), (&items[1], false)] {
        let new = with(item, |event| event.set_summary("New"));
        match dav.change(homes, at, item, &new, Telling::Nobody).await {
            Err(DavError::Busy { retry_after }) => {
                assert!(is_busy);
                assert_eq!(retry_after, Some(Duration::from_hours(1)));
            }
            other => assert!(!is_busy && summary(&saved(other.unwrap()).item.file) == "New"),
        }
    }
    // Said about the calendar it holds for all of the server.
    account.fake.recover();
    account.fake.fail("PROPFIND", "/work/", busy, 1);
    assert!(dav.changes(at, None, &Known::new()).await.is_err());
    account.fake.clear_requests();
    let new = with(&items[1], |event| event.set_summary("Newer"));
    let error = dav
        .change(homes, at, &items[1], &new, Telling::Nobody)
        .await;
    assert!(matches!(error.unwrap_err(), DavError::Busy { .. }));
    assert_eq!(account.fake.requests().len(), 0);
}

/// What the server fails with one after another is not asked for without an end, and when the calendar goes away in the
/// middle, that is no doubt about single events.
#[tokio::test(flavor = "multi_thread")]
async fn a_round_gives_up_in_time() {
    let account = with_events(30).await;
    let known = known(&account.read().await);
    account.fake.behave(|manner| {
        manner.syncs = false;
        manner
            .hides
            .extend((0..30).map(|number| format!("{number}.ics")));
    });
    account.fake.fail("REPORT", "", Fault::status(403), 9);
    account
        .fake
        .fail("PROPFIND", ".ics", Fault::status(500), 999);
    account.fake.clear_requests();
    let changes = round(&account, &known).await;
    assert_eq!((changes.doubtful, changes.mark), (30, None));
    let asked = account.fake.requests();
    let asked = asked.iter().filter(|request| !request.path.ends_with('/'));
    assert_eq!(asked.count(), 20);

    let account = with_events(1).await;
    let known = common::known(&account.read().await);
    account.fake.behave(|manner| manner.syncs = false);
    let itself = multi(
        "<D:response><D:href>/calendars/ann@example.org/work/</D:href><D:propstat><D:prop><D:resourcetype>\
         <D:collection/><C:calendar/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>\
         </D:response>",
    );
    account.fake.fail("REPORT", "", multi(""), 1);
    account.fake.fail("PROPFIND", ".ics", Fault::status(500), 9);
    account.fake.fail("PROPFIND", "/work/", itself, 2);
    account
        .fake
        .fail("PROPFIND", "/work/", Fault::status(502), 9);
    let error = account.dav.changes(&account.at, None, &known).await;
    assert_eq!(error.unwrap_err(), DavError::Server(500));
}

/// A clock that was years ahead and is put right: what waits is asked for now and not in years.
#[tokio::test(flavor = "multi_thread")]
async fn a_clock_that_jumps_back_makes_nothing_wait() {
    let day = jiff::SignedDuration::from_hours(24);
    let right = jiff::Timestamp::now();
    for (ahead, is_asked) in [
        (day * 1460, true),
        (day * 2, true),
        (jiff::SignedDuration::from_hours(23), false),
    ] {
        let account = with_events(1).await;
        let changes = round(&account, &Known::new()).await;
        account.fake.fail("GET", "", Fault::status(403), 99);
        let named = &changes.changed;
        let first = account
            .dav
            .fetch::<Calendar>(&account.at, named, &[], right + ahead);
        let waiting = first.await.unwrap().unknown;
        account.fake.recover();
        account.fake.clear_requests();
        let again = account
            .dav
            .fetch::<Calendar>(&account.at, &[], &waiting, right)
            .await
            .unwrap();
        let came = usize::from(is_asked);
        assert_eq!(numbers(&again), [came, 0, 0, 1 - came], "{ahead}");
    }
}
