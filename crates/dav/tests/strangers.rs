//! Answers that are not the calendar server's, and servers that don't say what they are asked: nothing is taken for
//! saved, deleted, gone or unreadable because of them, and nobody is invited on a guess.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test ends where something is not as it should be"
)]

mod common;

use std::time::Duration;

use common::{Account, MINE, calendars, event, known, name, saved, summary, text, with};
use my_mail_dav::fake::{FakeDav, Fault, Manner, PASSWORD, USER};
use my_mail_dav::{
    BadAnswer, Dav, DavError, Deleted, Fetched, Homes, Href, Invitations, Kind, Known, Limits,
    Telling, Told,
};
use my_mail_ical::Calendar;
use my_mail_net::Credential;

/// A page to sign in at, as a proxy puts it before a server.
fn page() -> Fault {
    Fault::Answer {
        status: 200,
        headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
        body: b"<!DOCTYPE html><html><body>Please sign in</body></html>".to_vec(),
    }
}

fn multi(inside: &str) -> Fault {
    Fault::body(format!(
        "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\">{inside}</D:multistatus>"
    ))
}

/// Every request of these methods in the calendar comes to a stranger, the second way after a redirect at the same host.
fn lead_astray(account: &Account, way: usize, methods: &[&str]) {
    account.fake.recover();
    for method in methods {
        if way == 0 {
            account.fake.fail(method, "/work/", page(), 99);
        } else {
            let away = Fault::redirect(302, "/login?to=there");
            account.fake.fail(method, "/work/", away, 99);
            let there = match way {
                1 => page(),
                2 => Fault::status(204),
                _ => Fault::status(404),
            };
            account.fake.fail(method, "/login", there, 99);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_saved_or_deleted_at_a_stranger() {
    for way in 0..4 {
        for methods in [&["PUT", "DELETE", "MOVE", "GET"][..], &["PUT", "DELETE"]] {
            let account = calendars(Manner {
                schedules: true,
                ..Manner::default()
            })
            .await;
            account
                .fake
                .put("work", "a.ics", text("a", "SUMMARY:Old\r\n"));
            let item = account.only().await;
            let new = event("b", MINE);
            let changed = with(&item, |event| event.set_summary("New"));
            let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
            let create = async || dav.create(homes, at, "b.ics", &new, Telling::People).await;
            let change = async || {
                dav.change(homes, at, &item, &changed, Telling::Nobody)
                    .await
            };
            lead_astray(&account, way, methods);
            let case = format!("{way} {methods:?}");
            assert!(create().await.unwrap_err().is_temporary(), "{case}");
            assert!(change().await.unwrap_err().is_temporary(), "{case}");
            assert!(
                dav.delete(homes, &item, Telling::Nobody).await.is_err(),
                "{case}"
            );
            assert_eq!(account.fake.names("work"), ["a.ics"], "{case}");
            assert_eq!(account.fake.told(), [""; 0], "{case}");
            // The very same calls, once the server is there again.
            account.fake.recover();
            let made = saved(create().await.unwrap());
            assert!(made.is_as_wished);
            assert_eq!(account.fake.told(), ["REQUEST ben@example.com"], "{case}");
            let now = saved(change().await.unwrap());
            assert_eq!(summary(&now.item.file), "New");
            let gone = dav.delete(homes, &now.item, Telling::Nobody).await.unwrap();
            assert!(matches!(gone, Deleted::Done(_)));
            assert_eq!(account.fake.names("work"), ["b.ics"]);
        }
    }
}

/// A move, and the calendar itself.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_moved_or_removed_at_a_stranger() {
    for way in 0..4 {
        let account = calendars(Manner::default()).await;
        account.fake.add_collection(Kind::Calendars, "home", "Home");
        account.fake.put("work", "a.ics", text("a", ""));
        let item = account.only().await;
        let list = account.dav.collections(&account.homes, &[]).await.unwrap();
        let home = list.list.iter().find(|one| one.name == "Home").unwrap();
        lead_astray(&account, way, &["MOVE", "DELETE", "PROPFIND", "GET"]);
        let moved = account
            .dav
            .move_to(&account.homes, &item, home, "a.ics")
            .await;
        assert_eq!(moved.unwrap_err(), DavError::OutcomeUnknown, "{way}");
        let deleted = account.dav.delete_collection(&account.at).await;
        assert_eq!(deleted, Err(DavError::OutcomeUnknown), "{way}");
        assert_eq!(account.fake.names("work"), ["a.ics"]);
        assert_eq!(account.fake.names("home"), [""; 0]);
        account.fake.recover();
        // It answers `200` to a deletion that it did.
        account.fake.fail("DELETE", "", Fault::DoneBut(200), 1);
        assert_eq!(account.dav.delete_collection(&account.at).await, Ok(()));
    }
}

/// A server that did what was asked and says so in its own way is asked what is there.
#[tokio::test(flavor = "multi_thread")]
async fn an_unusual_yes_is_proved_by_reading() {
    for status in [200, 202, 207, 503] {
        let account = calendars(Manner {
            schedules: true,
            ..Manner::default()
        })
        .await;
        for method in ["PUT", "DELETE"] {
            account
                .fake
                .fail(method, "a.ics", Fault::DoneBut(status), 9);
        }
        let new = event("a", MINE);
        let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
        let made = dav.create(homes, at, "a.ics", &new, Telling::People).await;
        let made = saved(made.unwrap());
        assert!(made.is_as_wished, "{status}");
        let changed = with(&made.item, |event| event.set_summary("Two"));
        let now = dav.change(homes, at, &made.item, &changed, Telling::People);
        let now = saved(now.await.unwrap());
        assert_eq!(summary(&now.item.file), "Two", "{status}");
        assert_eq!(account.fake.count("PUT"), 2, "{status}");
        let gone = dav.delete(homes, &now.item, Telling::People).await.unwrap();
        assert!(matches!(gone, Deleted::Done(_)), "{status}");
        assert_eq!(account.fake.count("DELETE"), 1, "{status}");
        let told = ["REQUEST", "REQUEST", "CANCEL"].map(|word| format!("{word} ben@example.com"));
        assert_eq!(account.fake.told(), told, "{status}");
    }
}

/// "Created" without a version, and then nobody can read it: a version proves it, else it is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_yes_without_a_version_is_read_again() {
    let account = calendars(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    let new = event("a", MINE);
    let create = async |name: &str| {
        let (homes, at) = (&account.homes, &account.at);
        account
            .dav
            .create(homes, at, name, &new, Telling::People)
            .await
    };
    account.fake.fail("GET", "a.ics", page(), 1);
    account.fake.fail("REPORT", "/work/", page(), 1);
    assert_eq!(create("a.ics").await.unwrap_err(), DavError::OutcomeUnknown);
    assert!(saved(create("a.ics").await.unwrap()).is_as_wished);
    assert_eq!(account.fake.told(), ["REQUEST ben@example.com"]);

    let with_version = Fault::Answer {
        status: 201,
        headers: vec![("etag".into(), "\"9\"".into())],
        body: Vec::new(),
    };
    account.fake.fail("PUT", "b.ics", with_version, 1);
    account.fake.fail("GET", "b.ics", page(), 1);
    assert_eq!(saved(create("b.ics").await.unwrap()).item.version(), None);
}

/// It was saved under another name, the answer was lost, and a stranger answers the question for it.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_may_be_there_is_not_sent_again() {
    let account = calendars(Manner {
        schedules: true,
        renames: true,
        unique: false,
        ..Manner::default()
    })
    .await;
    account.fake.fail("PUT", "a.ics", Fault::LostAnswer, 1);
    account.fake.fail("REPORT", "/work/", page(), 1);
    let new = event("a", MINE);
    let error = account
        .dav
        .create(&account.homes, &account.at, "a.ics", &new, Telling::People)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::OutcomeUnknown);
    assert_eq!(account.fake.names("work"), ["server-a.ics"]);
    assert_eq!(account.fake.told(), ["REQUEST ben@example.com"]);
}

/// A method, a part of the path, what goes wrong and how often.
type Trouble = (&'static str, &'static str, Fault, usize);

/// The faults after which nobody knows how the server invites.
fn silences() -> Vec<(&'static str, Vec<Trouble>)> {
    let place = "<D:response><D:href>/x/</D:href><D:propstat><D:prop><C:calendar-home-set>\
         <D:href>/calendars/ann@example.org/</D:href></C:calendar-home-set><D:current-user-principal>\
         <D:href>/principals/ann%40example.org/</D:href></D:current-user-principal></D:prop></D:propstat></D:response>";
    vec![
        ("500", vec![("OPTIONS", "", Fault::status(500), 1)]),
        ("405", vec![("OPTIONS", "", Fault::status(405), 1)]),
        ("404", vec![("OPTIONS", "", Fault::status(404), 1)]),
        ("a page", vec![("OPTIONS", "", page(), 1)]),
        ("no word", vec![("OPTIONS", "", Fault::status(200), 1)]),
        ("no addresses", vec![("PROPFIND", "", multi(place), 2)]),
        (
            "no principal",
            vec![
                ("PROPFIND", "/dav/", multi(place), 1),
                ("PROPFIND", "/principals/", Fault::status(500), 1),
            ],
        ),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_invited_on_a_guess() {
    for (silence, faults) in silences() {
        let fake = FakeDav::start(Manner {
            schedules: true,
            ..Manner::default()
        })
        .await;
        let dav = fake.client(Kind::Calendars).await;
        for (method, path, fault, times) in faults {
            fake.fail(method, path, fault, times);
        }
        let homes = dav.homes().await.unwrap();
        fake.recover();
        assert_eq!(
            homes.abilities().invitations,
            Invitations::Unknown,
            "{silence}"
        );
        let at = dav.collections(&homes, &[]).await.unwrap().list.remove(0);
        let create = async |homes: &Homes, id: &str, lines: &str, telling| {
            dav.create(homes, &at, &name(id), &event(id, lines), telling)
                .await
        };
        for telling in [Telling::Nobody, Telling::People] {
            let error = create(&homes, "a", MINE, telling).await.unwrap_err();
            assert_eq!(error, DavError::InvitationsUnknown, "{silence}");
            assert!(error.is_temporary());
        }
        assert_eq!(fake.count("PUT"), 0, "{silence}");

        // What concerns nobody else is saved all the same.
        let own = create(&homes, "own", "SUMMARY:Dentist\r\n", Telling::Nobody).await;
        saved(own.unwrap());
        fake.put("work", "b.ics", text("b", MINE));
        let known = Known::new();
        let changes = dav.changes(&at, None, &known).await.unwrap();
        let there = dav
            .fetch::<Calendar>(&at, &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap();
        let meeting = there.items.iter().find(|item| item.uid() == "b").unwrap();
        let deleted = dav.delete(&homes, meeting, Telling::Nobody).await;
        assert_eq!(deleted.unwrap_err(), DavError::InvitationsUnknown);
        let to = dav.collections(&homes, &[]).await.unwrap().list.remove(0);
        fake.behave(|manner| manner.moves = false);
        let moved = dav.move_to(&homes, meeting, &to, "c.ics").await;
        assert_eq!(moved.unwrap_err(), DavError::InvitationsUnknown);
        let alarm = with(meeting, |event| event.set_categories(&["Red"]));
        let private = dav.change(&homes, &at, meeting, &alarm, Telling::Nobody);
        saved(private.await.unwrap());
        assert_eq!(fake.told().len(), 1, "the fake tells of every change");

        // Once it is known, it is done, and once.
        let homes = dav.homes().await.unwrap();
        assert_eq!(homes.abilities().invitations, Invitations::ByServer);
        let before = fake.told().len();
        let quiet = create(&homes, "a", MINE, Telling::Nobody).await;
        assert_eq!(saved(quiet.unwrap()).told, Told::Nobody);
        assert_eq!(fake.told().len(), before, "{silence}");
        let sent = create(&homes, "d", MINE, Telling::People).await;
        assert!(matches!(saved(sent.unwrap()).told, Told::ByServer { .. }));
        assert_eq!(fake.told().len(), before + 1);
    }
}

/// A calendar is gone when the server says it of this very one, and on no other word.
#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_with_trouble_is_not_gone() {
    let about = |inside: &str| {
        format!(
            "<D:response><D:href>/calendars/ann@example.org/home/</D:href>{inside}</D:response>"
        )
    };
    let status = |status: u16| about(&format!("<D:status>HTTP/1.1 {status} x</D:status>"));
    let properties = |status: u16| {
        about(&format!(
            "<D:propstat><D:prop><D:resourcetype/><D:displayname/></D:prop><D:status>HTTP/1.1 {status} x</D:status>\
             </D:propstat>"
        ))
    };
    let other =
        "<D:response><D:href>/other/</D:href><D:status>HTTP/1.1 404 x</D:status></D:response>";
    let type_of_other = "<D:propstat><D:prop><D:resourcetype/></D:prop></D:propstat>";
    let plain = "<D:response><D:href>/calendars/ann@example.org/</D:href><D:propstat><D:prop><D:resourcetype>\
        <D:collection/></D:resourcetype></D:prop></D:propstat></D:response>";
    for (number, (answer, is_gone)) in [
        (multi(&status(500)), false),
        (multi(&status(403)), false),
        (multi(&status(401)), false),
        (multi(&status(507)), false),
        (multi(&properties(500)), false),
        (multi(&properties(403)), false),
        (multi(&properties(404)), false),
        (multi(&about("<D:status>what</D:status>")), false),
        (multi(&about("")), false),
        (multi(""), false),
        (multi(other), false),
        (
            multi(&other.replace("<D:status>HTTP/1.1 404 x</D:status>", type_of_other)),
            false,
        ),
        (page(), false),
        (Fault::redirect(302, "/nowhere"), false),
        (Fault::status(200), false),
        (Fault::status(403), false),
        (Fault::status(404), true),
        (Fault::status(410), true),
        (multi(&status(404)), true),
        (multi(&status(410)), true),
        // Something else is there now: the last one.
        (multi(&properties(200)), true),
    ]
    .into_iter()
    .enumerate()
    {
        for is_listed_with_trouble in [false, true] {
            let account = calendars(Manner::default()).await;
            account.fake.add_collection(Kind::Calendars, "home", "Home");
            let all = account.dav.collections(&account.homes, &[]).await.unwrap();
            let before: Vec<Href> = all.list.into_iter().map(|one| one.href).collect();
            let listed = if is_listed_with_trouble {
                format!("{plain}{}", properties(500))
            } else {
                plain.to_owned()
            };
            let case = format!("{number} {is_listed_with_trouble}");
            // The list, and then each by itself: the first rule that fits is taken.
            account.fake.fail("PROPFIND", "/home/", answer.clone(), 99);
            account.fake.fail("PROPFIND", "", multi(&listed), 1);
            let now = account.dav.collections(&account.homes, &before).await;
            let now = now.unwrap();
            assert_eq!(now.list.len(), 1, "{case}");
            // That takes a list without trouble that leaves it out as well.
            if is_gone && !(number == 20 && is_listed_with_trouble) {
                assert_eq!(now.gone, [before[0].clone()], "{case}");
            } else {
                assert_eq!(now.gone, [], "{case}");
                assert!(now.doubtful > 0, "{case}");
            }
        }
    }
}

/// The session at a proxy ends between the list and the fetching.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_makes_no_event_unreadable() {
    let account = calendars(Manner::default()).await;
    for number in 0..30 {
        account.fake.put(
            "work",
            &format!("{number}.ics"),
            text(&number.to_string(), ""),
        );
    }
    let nothing = Known::new();
    let round = account.dav.changes(&account.at, None, &nothing).await;
    let round = round.unwrap();
    let fetch = async |entries: &[_]| -> Fetched<Calendar> {
        account
            .dav
            .fetch(&account.at, entries, &[], jiff::Timestamp::now())
            .await
            .unwrap()
    };
    account.fake.fail("REPORT", "", page(), 99);
    account.fake.fail("GET", "", page(), 99);
    account.fake.clear_requests();
    let fetched = fetch(&round.changed).await;
    assert_eq!(fetched.unreadable, []);
    assert_eq!((fetched.items.len(), fetched.gone.len()), (0, 0));
    assert_eq!(fetched.unknown.len(), 30);
    assert_eq!(account.fake.count("GET"), 20, "it is not asked for ever");
    account.fake.recover();
    let waiting: Vec<_> = fetched.unknown.into_iter().map(|one| one.entry).collect();
    let again = fetch(&waiting).await;
    assert_eq!((again.items.len(), again.unknown.len()), (30, 0));

    // One that a page always comes for keeps back only itself.
    account.fake.fail("REPORT", "", Fault::status(403), 99);
    account.fake.fail("GET", "/7.ics", page(), 99);
    let fetched = fetch(&round.changed).await;
    assert_eq!((fetched.items.len(), fetched.unknown.len()), (29, 1));
    // Many of them, but not in a row: each is asked for.
    let mut order = round.changed.clone();
    let place = |entry: &my_mail_dav::Entry| {
        let number = entry.href.as_str().rsplit('/').next().unwrap();
        let number: u32 = number.trim_end_matches(".ics").parse().unwrap();
        match number {
            1 | 2 | 10..=19 => number,
            3..=8 => 100 + number,
            20..=27 => 200 + number,
            _ => 300 + number,
        }
    };
    order.sort_by_key(place);
    account.fake.recover();
    account.fake.fail("REPORT", "", Fault::status(403), 99);
    account.fake.fail("GET", "/work/1", page(), 99);
    account.fake.fail("GET", "/work/2", page(), 99);
    let fetched = fetch(&order).await;
    assert_eq!((fetched.items.len(), fetched.unknown.len()), (8, 22));

    // A proxy that forbids everything says nothing about an event either.
    account.fake.recover();
    for method in ["REPORT", "GET", "PROPFIND"] {
        account.fake.fail(method, "", Fault::status(403), 99);
    }
    let fetched =
        account
            .dav
            .fetch::<Calendar>(&account.at, &round.changed, &[], jiff::Timestamp::now());
    assert!(matches!(fetched.await.unwrap_err(), DavError::Forbidden(_)));

    // And in a round nothing is gone because of one.
    account.fake.recover();
    let known = known(&again.items);
    for method in ["REPORT", "GET", "PROPFIND"] {
        account.fake.fail(method, "", page(), 99);
    }
    let round = account
        .dav
        .changes(&account.at, round.mark.as_ref(), &known)
        .await;
    assert_eq!(
        round.unwrap_err(),
        DavError::BadAnswer(BadAnswer::SomethingElse)
    );
}

/// An answer that says "gone" of something else says nothing of the event.
#[tokio::test(flavor = "multi_thread")]
async fn an_event_is_gone_by_its_own_address() {
    let account = calendars(Manner {
        syncs: false,
        ..Manner::default()
    })
    .await;
    account.fake.put("work", "a.ics", text("a", ""));
    let there = known(&[account.only().await]);
    account.fake.put("work", "b.ics", text("b", ""));
    account.fake.behave(|manner| {
        manner.hides.insert("a.ics".into());
    });
    for (about, is_gone) in [("/other.ics", 0), ("a.ics", 1)] {
        let word = format!(
            "<D:response><D:href>{about}</D:href><D:status>HTTP/1.1 404 x</D:status></D:response>"
        );
        account.fake.recover();
        account.fake.fail("REPORT", "", Fault::status(403), 9);
        account.fake.fail("PROPFIND", "a.ics", multi(&word), 1);
        let round = account.dav.changes(&account.at, None, &there).await;
        let round = round.unwrap();
        assert_eq!(round.gone.len(), is_gone, "{about}");
        assert_eq!(round.doubtful, 1 - is_gone);
    }
}

fn refused() -> Fault {
    Fault::Answer {
        status: 401,
        headers: vec![("www-authenticate".into(), "Basic realm=\"x\"".into())],
        body: Vec::new(),
    }
}

/// A shared calendar the user may not see any more closes only itself.
#[tokio::test(flavor = "multi_thread")]
async fn one_closed_calendar_closes_no_other() {
    let account = calendars(Manner::default()).await;
    let shared: Href = "https://dav.example.org/calendars/eva/shared/"
        .parse()
        .unwrap();
    account.fake.fail("PROPFIND", "/shared/", refused(), 99);
    for _ in 0..2 {
        account.fake.clear_requests();
        let now = account
            .dav
            .collections(&account.homes, std::slice::from_ref(&shared))
            .await
            .unwrap();
        assert_eq!((now.list.len(), now.gone.len(), now.doubtful), (1, 0, 1));
        assert_eq!(account.fake.requests().len(), 3);
    }

    // The question whether the password is still good finds nobody: nothing is held against it.
    let mut closed = account.at.clone();
    closed.href = shared;
    for (other, expected) in [
        (Fault::status(500), DavError::Server(500)),
        (page(), DavError::BadAnswer(BadAnswer::SomethingElse)),
        (
            Fault::status(207),
            DavError::BadAnswer(BadAnswer::SomethingElse),
        ),
    ] {
        account.fake.fail("PROPFIND", "/ann@example.org/", other, 1);
        let round = account.dav.changes(&closed, None, &Known::new()).await;
        assert_eq!(round.unwrap_err(), expected);
        assert!(account.dav.collections(&account.homes, &[]).await.is_ok());
    }
}

/// While it is found out whether the password is still good, nobody else shows it.
#[tokio::test(flavor = "multi_thread")]
async fn a_doubtful_password_is_not_shown_meanwhile() {
    let account = calendars(Manner::default()).await;
    account.fake.set_password("new");
    let slowly = Fault::Late(Duration::from_millis(600));
    account
        .fake
        .fail("PROPFIND", "/ann@example.org/", slowly, 1);
    let ask = || {
        let (dav, at) = (account.dav.clone(), account.at.clone());
        let entry = my_mail_dav::Entry {
            href: format!("{}a.ics", at.href.as_str()).parse().unwrap(),
            listed: None,
        };
        async move {
            dav.fetch::<Calendar>(&at, &[entry], &[], jiff::Timestamp::now())
                .await
                .unwrap_err()
        }
    };
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(ask());
    while account.fake.requests().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for _ in 0..3 {
        tasks.spawn(ask());
    }
    for error in tasks.join_all().await {
        assert_eq!(error, DavError::SignInRefused);
    }
    assert_eq!(account.fake.requests().len(), 2);
}

/// The password is changed while several questions are on their way: it is shown to the own place once more, and never
/// again.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_password_is_noticed_anywhere() {
    let unknown = multi(
        "<D:response><D:href>/calendars/ann@example.org/</D:href><D:propstat><D:prop><D:current-user-principal>\
         <D:unauthenticated/></D:current-user-principal></D:prop></D:propstat></D:response>",
    );
    for lets_everybody_in in [false, true] {
        let account = calendars(Manner::default()).await;
        account.fake.set_password("new");
        if lets_everybody_in {
            account
                .fake
                .fail("PROPFIND", "ann@example.org/", unknown.clone(), 9);
            account.fake.fail("REPORT", "", refused(), 9);
        }
        let entries = |number: u32| my_mail_dav::Entry {
            href: format!("https://dav.example.org/calendars/ann@example.org/work/{number}.ics")
                .parse()
                .unwrap(),
            listed: None,
        };
        let mut tasks = tokio::task::JoinSet::new();
        for number in 0..8 {
            let (dav, at) = (account.dav.clone(), account.at.clone());
            let entry = entries(number);
            tasks.spawn(async move {
                dav.fetch::<Calendar>(&at, &[entry], &[], jiff::Timestamp::now())
                    .await
                    .unwrap_err()
            });
        }
        for error in tasks.join_all().await {
            assert_eq!(error, DavError::SignInRefused);
        }
        // Four at once, and one question.
        assert!(account.fake.requests().len() <= 5);
        account.fake.clear_requests();
        let error = account.dav.collections(&account.homes, &[]).await;
        assert_eq!(error.unwrap_err(), DavError::SignInRefused);
        assert_eq!(account.fake.requests().len(), 0);
        account
            .dav
            .replace_credential(Credential::password(USER, "new".into()).unwrap());
        account.fake.recover();
        assert!(account.dav.homes().await.is_ok());
    }
}

/// An answer without an end is not read to it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_is_too_large_is_not_read() {
    let account = calendars(Manner::default()).await;
    account.fake.put("work", "a.ics", text("a", ""));
    for (size, is_read) in [(600, false), (100_000, true)] {
        let credential = Credential::password(USER, PASSWORD.into()).unwrap();
        let service = account.fake.service(Kind::Calendars);
        let dav = Dav::for_tests(
            account.fake.network(),
            service,
            credential,
            with_answer(size),
        )
        .await
        .unwrap();
        let round = dav.changes(&account.at, None, &Known::new()).await;
        match round {
            Ok(round) => assert!(is_read && round.changed.len() == 1),
            Err(error) => {
                assert_eq!(error, DavError::BadAnswer(BadAnswer::TooLarge));
                assert!(!is_read);
            }
        }
    }
}

fn with_answer(answer: usize) -> Limits {
    let mut limits = Limits::default();
    limits.answer = answer;
    limits
}

/// Not even a user's yes leads a stranger's word into their own network.
#[tokio::test(flavor = "multi_thread")]
async fn a_number_named_by_a_server_is_never_asked() {
    for to in [
        "https://192.168.1.20/dav/",
        "https://[fd00::1]/",
        "https://nas/",
    ] {
        let fake = FakeDav::start(Manner::default()).await;
        let dav = fake.client(Kind::Calendars).await;
        fake.fail("PROPFIND", "", Fault::redirect(302, to), 1);
        assert_eq!(dav.homes().await.unwrap_err(), DavError::NotPublic);
        assert_eq!(fake.requests().len(), 1);
    }
    // An account of before, for which one was agreed to.
    let fake = FakeDav::start(Manner::default()).await;
    let private = my_mail_net::Host::new("192.168.1.20").unwrap();
    let base = "https://dav.example.org/dav/";
    let others = vec![(private, 443)];
    let service = my_mail_dav::Service::of_account(Kind::Calendars, base, true, others).unwrap();
    let dav = fake.client_with(service, PASSWORD).await;
    let away = Fault::redirect(302, "https://192.168.1.20/dav/");
    fake.fail("PROPFIND", "", away, 1);
    assert_eq!(dav.homes().await.unwrap_err(), DavError::NotPublic);
}

/// Somebody is faster between the look at a series and its end: the second one is taken back, and whoever heard of it hears so.
#[tokio::test(flavor = "multi_thread")]
async fn an_event_changed_while_it_is_cut_in_two_is_left_whole() {
    for is_deleted in [false, true] {
        let account = calendars(Manner {
            schedules: true,
            ..Manner::default()
        })
        .await;
        let old = text("a", &format!("RRULE:FREQ=DAILY;COUNT=6\r\n{MINE}"));
        account.fake.put("work", "a.ics", old.clone());
        let item = account.only().await;
        let series = &item.file.series[0];
        let zone = jiff::tz::TimeZone::UTC;
        let window = my_mail_ical::Window {
            from: "2026-12-01T00:00:00Z".parse().unwrap(),
            until: "2027-01-01T00:00:00Z".parse().unwrap(),
            zone: zone.clone(),
            most: 10,
        };
        let at = series.expand(&window).instances[2].id;
        let now = "2026-12-10T08:00:00Z".parse().unwrap();
        let (before, after) = series.split_at(at, "b", now, &zone).unwrap();
        // It is still the old one when it is looked at, and another one when it is written.
        let still = Fault::Answer {
            status: 200,
            headers: vec![("etag".into(), item.version().unwrap().into())],
            body: old.clone().into_bytes(),
        };
        if is_deleted {
            account.fake.remove("work", "a.ics");
        } else {
            let theirs = old.replace("DAILY", "WEEKLY");
            account.fake.put("work", "a.ics", theirs);
        }
        account.fake.fail("GET", "a.ics", still, 1);
        let split = account
            .dav
            .split(
                &account.homes,
                &account.at,
                &item,
                &before.to_calendar(),
                &after.to_calendar(),
                "b.ics",
                Telling::People,
            )
            .await
            .unwrap();
        let expected: &[&str] = if is_deleted {
            assert!(matches!(split, my_mail_dav::Split::Gone));
            &[]
        } else {
            assert!(matches!(
                split,
                my_mail_dav::Split::ChangedElsewhere {
                    is_taken_back: true,
                    ..
                }
            ));
            &["a.ics"]
        };
        assert_eq!(account.fake.names("work"), expected);
        assert_eq!(
            account.fake.told(),
            ["REQUEST ben@example.com", "CANCEL ben@example.com"]
        );
    }
}
