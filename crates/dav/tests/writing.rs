//! Creating, changing, moving, splitting and deleting: nothing twice, nothing over somebody else's change, nobody told
//! without the user's word.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test ends where something is not as it should be"
)]

mod common;

use std::time::Duration;

use common::{
    Account, MINE, THEIRS, calendars, elsewhere, event, master, name, saved, summary, text, with,
};
use my_mail_dav::fake::{Fault, Manner};
use my_mail_dav::{
    BadAnswer, DavError, Deleted, Item, Kind, Outcome, Second, Split, Telling, Told, name_for,
};
use my_mail_ical::{Address, Answer, Calendar, CardVersion, Contact};

const NOW: &str = "2026-12-10T08:00:00Z";

fn scheduling() -> Manner {
    Manner {
        schedules: true,
        ..Manner::default()
    }
}

/// What can happen to a request on its way.
fn accidents() -> Vec<(&'static str, Fault)> {
    vec![
        ("lost before", Fault::LostRequest),
        ("lost after", Fault::LostAnswer),
        ("cut", Fault::Cut(9)),
        ("late", Fault::Late(Duration::from_secs(8))),
        ("500", Fault::status(500)),
        ("502", Fault::status(502)),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_event_is_there_once_whatever_happens() {
    for (accident, fault) in accidents() {
        let account = calendars(scheduling()).await;
        account.fake.fail("PUT", "new.ics", fault, 1);
        let new = event("new", &format!("SUMMARY:New\r\n{MINE}"));
        let made = account
            .dav
            .create(
                &account.homes,
                &account.at,
                &name("new"),
                &new,
                Telling::People,
            )
            .await
            .unwrap();
        let made = saved(made);
        assert!(made.is_as_wished, "{accident}");
        assert!(made.item.version().is_some());
        assert_eq!(account.fake.names("work"), ["new.ics"], "{accident}");
        assert_eq!(
            account.fake.told(),
            ["REQUEST ben@example.com"],
            "{accident}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_creation_that_ended_without_an_answer_is_settled_by_the_same_call() {
    let account = calendars(scheduling()).await;
    account.fake.fail("PUT", "new.ics", Fault::LostAnswer, 1);
    // Nobody can say either what is there now.
    account.fake.fail("GET", "new.ics", Fault::LostRequest, 100);
    let new = event("new", MINE);
    let error = account
        .dav
        .create(
            &account.homes,
            &account.at,
            "new.ics",
            &new,
            Telling::People,
        )
        .await
        .unwrap_err();
    assert_eq!(error, DavError::OutcomeUnknown);
    // A new start of my-mail: another client, and a server that answers again.
    account.fake.recover();
    let made = calendars_again(&account)
        .await
        .create(
            &account.homes,
            &account.at,
            "new.ics",
            &new,
            Telling::People,
        )
        .await;
    saved(made.unwrap());
    assert_eq!(account.fake.names("work").len(), 1);
    assert_eq!(account.fake.told(), ["REQUEST ben@example.com"]);
}

async fn calendars_again(account: &Account) -> my_mail_dav::Dav {
    account.fake.client(Kind::Calendars).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_renames_and_loses_the_answer_makes_no_second_one() {
    for unique in [true, false] {
        let account = calendars(Manner {
            renames: true,
            unique,
            ..scheduling()
        })
        .await;
        account.fake.fail("PUT", "new.ics", Fault::LostAnswer, 1);
        let made = account
            .dav
            .create(
                &account.homes,
                &account.at,
                "new.ics",
                &event("new", MINE),
                Telling::People,
            )
            .await
            .unwrap();
        assert!(saved(made).item.href.as_str().ends_with("/server-new.ics"));
        assert_eq!(account.fake.names("work"), ["server-new.ics"], "{unique}");
        assert_eq!(account.fake.told().len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_that_is_there_already_is_not_written_over() {
    let account = calendars(Manner::default()).await;
    // Written by another program at another time.
    let theirs = text("a", "SUMMARY:Theirs\r\n").replace("20261201T000000Z", "20261130T000000Z");
    account.fake.put("work", "a.ics", theirs);
    let create = async |name: &str, lines: &str| {
        account
            .dav
            .create(
                &account.homes,
                &account.at,
                name,
                &event("a", lines),
                Telling::Nobody,
            )
            .await
            .unwrap()
    };
    // At the same address, and with the same `UID` under another name.
    for name in ["a.ics", "b.ics"] {
        let there = elsewhere(create(name, "SUMMARY:Mine\r\n").await);
        assert_eq!(summary(&there.file), "Theirs");
        // The same event, an import done twice for instance, is there and that is all.
        saved(create(name, "SUMMARY:Theirs\r\n").await);
    }
    // Under a name that is not ours, the same time stamp proves nothing either.
    account
        .fake
        .put("work", "a.ics", text("a", "SUMMARY:Theirs\r\n"));
    elsewhere(create("b.ics", "SUMMARY:Mine\r\n").await);
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    assert!(
        account
            .fake
            .text("work", "a.ics")
            .unwrap()
            .contains("Theirs")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_is_written_once_whatever_happens() {
    for (accident, fault) in accidents() {
        let account = calendars(scheduling()).await;
        account.fake.put("work", "a.ics", text("a", MINE));
        let item = account.only().await;
        account.fake.fail("PUT", "a.ics", fault, 1);
        let changed = with(&item, |event| {
            event.set_summary("Changed");
            event.touch(NOW.parse().unwrap(), true);
        });
        let done = account
            .dav
            .change(
                &account.homes,
                &account.at,
                &item,
                &changed,
                Telling::People,
            )
            .await
            .unwrap();
        let done = saved(done);
        assert!(done.is_as_wished, "{accident}");
        assert_eq!(
            done.told,
            Told::ByServer {
                not_reached: Vec::new()
            }
        );
        assert_eq!(
            account.fake.told(),
            ["REQUEST ben@example.com"],
            "{accident}"
        );
        assert_eq!(
            account.again(&item).await.version(),
            done.item.version(),
            "the version is that of what is there"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_from_an_old_record_writes_nothing() {
    let account = calendars(Manner::default()).await;
    account
        .fake
        .put("work", "a.ics", text("a", "SUMMARY:One\r\n"));
    let old = account.only().await;
    account.fake.put(
        "work",
        "a.ics",
        text("a", "SUMMARY:One\r\nLOCATION:Room 5\r\n"),
    );
    let changed = with(&old, |event| event.set_summary("Two"));
    let change = || {
        account
            .dav
            .change(&account.homes, &account.at, &old, &changed, Telling::Nobody)
    };
    // The first time and every other.
    for _ in 0..2 {
        let there = elsewhere(change().await.unwrap());
        assert_eq!(there.file.series[0].any().unwrap().location(), "Room 5");
    }
    let there = account.fake.text("work", "a.ics").unwrap();
    assert!(there.contains("Room 5") && there.contains("SUMMARY:One"));
    // Deleting is a change too.
    let deleted = account
        .dav
        .delete(&account.homes, &old, Telling::Nobody)
        .await
        .unwrap();
    assert!(matches!(deleted, Deleted::ChangedElsewhere(_)));
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    // Gone is gone, and is not made again.
    account.fake.remove("work", "a.ics");
    assert!(matches!(change().await.unwrap(), Outcome::Gone));
    assert_eq!(account.fake.names("work"), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_came_between_the_lost_answer_and_the_question_is_kept() {
    let account = calendars(Manner::default()).await;
    account
        .fake
        .put("work", "a.ics", text("a", "SUMMARY:One\r\n"));
    let item = account.only().await;
    let wished = with(&item, |event| event.set_summary("Two"));
    // Ours was done, and then somebody changed something else.
    account.fake.put(
        "work",
        "a.ics",
        text("a", "SUMMARY:Two\r\nLOCATION:Hall\r\n"),
    );
    let done = account
        .dav
        .change(&account.homes, &account.at, &item, &wished, Telling::Nobody)
        .await
        .unwrap();
    assert_eq!(
        saved(done).item.file.series[0].any().unwrap().location(),
        "Hall"
    );
    assert!(account.fake.text("work", "a.ics").unwrap().contains("Hall"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_version_of_the_same_is_no_change() {
    for manner in [
        Manner {
            lists_other_versions: true,
            multiget: true,
            ..Manner::default()
        },
        Manner {
            weak: true,
            ..Manner::default()
        },
        Manner::default(),
    ] {
        let account = calendars(manner).await;
        account.fake.put("work", "a.ics", text("a", MINE));
        let item = account.only().await;
        // The server wrote down that somebody was told.
        account.fake.put(
            "work",
            "a.ics",
            text(
                "a",
                &MINE.replace("NEEDS-ACTION", "NEEDS-ACTION;SCHEDULE-STATUS=1.2"),
            ),
        );
        let changed = with(&item, |event| event.set_summary("Two"));
        let done = account
            .dav
            .change(
                &account.homes,
                &account.at,
                &item,
                &changed,
                Telling::People,
            )
            .await
            .unwrap();
        assert!(saved(done).is_as_wished);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_versions_nothing_is_changed() {
    let account = calendars(Manner {
        has_versions: false,
        ..Manner::default()
    })
    .await;
    account.fake.put("work", "a.ics", text("a", ""));
    let item = account.only().await;
    let changed = with(&item, |event| event.set_summary("Two"));
    let error = account
        .dav
        .change(
            &account.homes,
            &account.at,
            &item,
            &changed,
            Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert_eq!(error, DavError::NoVersion);
    let error = account
        .dav
        .delete(&account.homes, &item, Telling::Nobody)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::NoVersion);
    assert_eq!(account.fake.count("PUT") + account.fake.count("DELETE"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_keeps_less_or_more_is_told_apart() {
    let account = calendars(Manner {
        adds: true,
        ..Manner::default()
    })
    .await;
    let new = event("a", "SUMMARY:One\r\nLOCATION:Hall\r\n");
    let create = async |name: &str| {
        saved(
            account
                .dav
                .create(&account.homes, &account.at, name, &new, Telling::Nobody)
                .await
                .unwrap(),
        )
    };
    let more = create("a.ics").await;
    assert!(more.is_as_wished);
    assert!(
        more.item.to_text().contains("X-FAKE"),
        "what is there counts"
    );
    account.fake.remove("work", "a.ics");
    account
        .fake
        .behave(|manner| manner.drops = vec!["LOCATION".into()]);
    let less = create("b.ics").await;
    assert!(!less.is_as_wished);
    assert_eq!(less.item.file.series[0].any().unwrap().location(), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_uninvited_because_they_could_not_be_read() {
    let account = calendars(scheduling()).await;
    let odd = "ATTENDEE;CN=\"Room 5\":urn:uuid:7f3c\r\nATTENDEE;X-ODD=1;PARTSTAT=PERHAPS:mailto:cem@example.com\r\n\
               ATTENDEE:tel:+49-30-1\r\nATTENDEE:\r\nX-UNKNOWN;A=B:kept\r\n";
    account
        .fake
        .put("work", "a.ics", text("a", &format!("{MINE}{odd}")));
    let item = account.only().await;
    let mut file = item.file.clone();
    let event = master(&mut file);
    event.set_summary("Two");
    // The list of people as a window shows it, with one more.
    let mut people = event.attendees();
    people.push(my_mail_ical::Attendee::new(
        Address::mailbox("dan@example.com"),
        "Dan",
    ));
    event.set_attendees(&people);
    account
        .dav
        .change(&account.homes, &account.at, &item, &file, Telling::People)
        .await
        .unwrap();
    let there = account
        .fake
        .text("work", "a.ics")
        .unwrap()
        .replace("\r\n ", "");
    for kept in [
        "urn:uuid:7f3c",
        "cem@example.com",
        "tel:+49-30-1",
        "ben@example.com",
        "dan@example.com",
        "X-UNKNOWN;A=B:kept",
    ] {
        assert!(there.contains(kept), "{kept} is missing in {there}");
    }
    assert!(
        !account
            .fake
            .told()
            .iter()
            .any(|told| told.starts_with("CANCEL"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_not_read_whole_is_not_written() {
    let account = calendars(Manner::default()).await;
    // A line that is none: writing the event again would lose it.
    account
        .fake
        .put("work", "a.ics", text("a", "this is no line at all\r\n"));
    let item = account.only().await;
    assert!(!item.is_whole());
    let changed = with(&item, |event| event.set_summary("Two"));
    let error = account
        .dav
        .change(
            &account.homes,
            &account.at,
            &item,
            &changed,
            Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert_eq!(error, DavError::NotReadWhole);
    assert_eq!(account.fake.count("PUT"), 0);
    // It stays so in the store.
    let stored = Item::<Calendar>::of_stored(
        item.href.clone(),
        item.version().map(str::to_owned),
        None,
        &item.to_text(),
        item.is_whole(),
    )
    .unwrap();
    assert!(!stored.is_whole());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_is_done_whatever_happens() {
    for (accident, fault) in accidents() {
        let account = calendars(scheduling()).await;
        account.fake.put("work", "a.ics", text("a", MINE));
        let item = account.only().await;
        account.fake.fail("DELETE", "a.ics", fault, 1);
        let deleted = account
            .dav
            .delete(&account.homes, &item, Telling::People)
            .await
            .unwrap();
        assert!(matches!(deleted, Deleted::Done(Told::ByServer { .. })));
        assert!(account.fake.names("work").is_empty(), "{accident}");
        assert_eq!(
            account.fake.told(),
            ["CANCEL ben@example.com"],
            "{accident}"
        );
    }
}

/// Somebody deleted the whole calendar: what was in it is gone, and nobody asks for ever. A server that is away for a moment says `404` to
/// everything, which proves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn what_was_in_a_deleted_calendar_is_gone_with_it() {
    let account = calendars(Manner::default()).await;
    account.fake.add_collection(Kind::Calendars, "home", "Home");
    account.fake.put("work", "a.ics", text("a", ""));
    let item = account.only().await;
    let (dav, homes, at) = (&account.dav, &account.homes, &account.at);
    let wished = event("a", "SUMMARY:Other");
    let delete = || dav.delete(homes, &item, Telling::Nobody);
    let change = || dav.change(homes, at, &item, &wished, Telling::Nobody);
    account.fake.fail("", "", Fault::status(404), usize::MAX);
    assert_eq!(delete().await.unwrap_err(), DavError::OutcomeUnknown);
    assert_eq!(change().await.unwrap_err(), DavError::OutcomeUnknown);
    account.fake.recover();
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    account.fake.remove_collection("work");
    assert!(matches!(delete().await, Ok(Deleted::Done(_))));
    assert!(matches!(change().await, Ok(Outcome::Gone)));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_hears_of_anything_without_the_users_word() {
    let account = calendars(scheduling()).await;
    // An import.
    let made = account
        .dav
        .create(
            &account.homes,
            &account.at,
            "a.ics",
            &event("a", MINE),
            Telling::Nobody,
        )
        .await
        .unwrap();
    assert_eq!(saved(made).told, Told::Nobody);
    // A meeting people know of: one's own reminder is one's own, its title is not.
    account.fake.put("work", "b.ics", text("b", MINE));
    account.fake.put("work", "c.ics", text("c", THEIRS));
    let items = account.read().await;
    let find = |uid: &str| items.iter().find(|item| item.uid() == uid).unwrap();
    let change = async |item: &Item<Calendar>, file: &Calendar, telling| {
        account
            .dav
            .change(&account.homes, &account.at, item, file, telling)
            .await
    };
    let meeting = find("b");
    let title = with(meeting, |event| event.set_summary("Two"));
    assert_eq!(
        change(meeting, &title, Telling::Nobody).await.unwrap_err(),
        DavError::WouldTell
    );
    let error = account
        .dav
        .delete(&account.homes, meeting, Telling::Nobody)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::WouldTell);
    assert_eq!(account.fake.told(), [""; 0]);

    // An invitation is answered through the server when the user answers, and deleted in silence when they say so.
    let invitation = find("c");
    let yes = with(invitation, |event| {
        assert!(event.set_answer(&Address::mailbox("ann@example.org"), Answer::Accepted));
    });
    assert_eq!(
        change(invitation, &yes, Telling::Nobody).await.unwrap_err(),
        DavError::WouldTell
    );
    let deleted = account
        .dav
        .delete(&account.homes, invitation, Telling::Nobody)
        .await
        .unwrap();
    assert!(matches!(deleted, Deleted::Done(Told::Nobody)));
    assert_eq!(account.fake.told(), [""; 0]);
    account.fake.put("work", "c.ics", text("c", THEIRS));
    let invitation = account.again(invitation).await;
    saved(change(&invitation, &yes, Telling::People).await.unwrap());
    assert_eq!(account.fake.told(), ["REPLY ben@example.com"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_tells_nobody_leaves_it_to_mail() {
    let account = calendars(Manner::default()).await;
    let made = account
        .dav
        .create(
            &account.homes,
            &account.at,
            "a.ics",
            &event("a", MINE),
            Telling::People,
        )
        .await
        .unwrap();
    assert_eq!(saved(made).told, Told::ByMail);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_server_refuses_is_named_and_not_repeated() {
    let account = calendars(Manner::default()).await;
    account.fake.put("work", "a.ics", text("a", ""));
    let item = account.only().await;
    let changed = with(&item, |event| event.set_summary("Two"));
    let change = || {
        account.dav.change(
            &account.homes,
            &account.at,
            &item,
            &changed,
            Telling::Nobody,
        )
    };
    let busy = Fault::Answer {
        status: 503,
        headers: vec![("retry-after".into(), "120".into())],
        body: Vec::new(),
    };
    account.fake.fail("PUT", "a.ics", busy, 1);
    assert!(change().await.unwrap_err().is_temporary());
    assert_eq!(account.fake.count("PUT"), 1);
    account.fake.fail("PUT", "a.ics", Fault::status(507), 1);
    // The server asked for two minutes; another client knows nothing of that.
    let dav = calendars_again(&account).await;
    let error = dav
        .change(
            &account.homes,
            &account.at,
            &item,
            &changed,
            Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Full);
    account.fake.set_privileges("work", &["read"]);
    let error = dav
        .change(
            &account.homes,
            &account.at,
            &item,
            &changed,
            Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DavError::Forbidden(_)), "{error:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_too_large_is_not_sent() {
    let account = calendars(Manner::default()).await;
    account.fake.set_max_size("work", 100);
    let at = account
        .dav
        .collections(&account.homes, &[])
        .await
        .unwrap()
        .list
        .remove(0);
    let error = account
        .dav
        .create(
            &account.homes,
            &at,
            "a.ics",
            &event("a", ""),
            Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert_eq!(error, DavError::TooLarge { limit: Some(100) });
    assert_eq!(account.fake.count("PUT"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_never_leads_out_of_the_calendar() {
    let account = calendars(Manner::default()).await;
    for name in [
        "",
        "..",
        "../x.ics",
        "a/b.ics",
        ".",
        "%2e%2e",
        "a%2Fb",
        "a?b",
        "a\\b",
        "\u{e4}.ics",
    ] {
        let error = account
            .dav
            .create(
                &account.homes,
                &account.at,
                name,
                &event("a", ""),
                Telling::Nobody,
            )
            .await
            .unwrap_err();
        assert_eq!(error, DavError::Unsupported, "{name}");
    }
    assert_eq!(account.fake.count("PUT"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_loses_nothing_and_tells_nobody() {
    for moves in [true, false] {
        let mut faults = vec![("none", "", Fault::status(200))];
        for (accident, fault) in accidents() {
            for method in ["MOVE", "PUT", "DELETE"] {
                faults.push((accident, method, fault.clone()));
            }
        }
        for (accident, method, fault) in faults {
            // A server that can't move and tells people is another matter.
            let account = calendars(Manner {
                moves,
                schedules: moves,
                ..Manner::default()
            })
            .await;
            account.fake.add_collection(Kind::Calendars, "home", "Home");
            account.fake.put("work", "a.ics", text("a", MINE));
            let item = account.only().await;
            let to = account
                .dav
                .collections(&account.homes, &[])
                .await
                .unwrap()
                .list
                .into_iter()
                .find(|at| at.name == "Home")
                .unwrap();
            account.fake.fail(method, "ics", fault, 1);
            let moved = account
                .dav
                .move_to(&account.homes, &item, &to, "moved.ics")
                .await;
            let moved = saved(moved.unwrap());
            assert!(moved.is_as_wished);
            assert_eq!(moved.told, Told::Nobody);
            assert!(account.fake.names("work").is_empty(), "{accident} {method}");
            assert_eq!(account.fake.names("home"), ["moved.ics"]);
            assert!(account.fake.told().is_empty(), "{accident} {method}");
            // The same call after a crash finds that it is done.
            let again = account
                .dav
                .move_to(&account.homes, &item, &to, "moved.ics")
                .await;
            saved(again.unwrap());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_would_invite_everybody_again_is_refused() {
    let account = calendars(Manner {
        moves: false,
        ..scheduling()
    })
    .await;
    account.fake.add_collection(Kind::Calendars, "home", "Home");
    account.fake.put("work", "a.ics", text("a", MINE));
    let item = account.only().await;
    let mut to = account.at.clone();
    to.href = to.href.as_str().replace("work", "home").parse().unwrap();
    let error = account
        .dav
        .move_to(&account.homes, &item, &to, "a.ics")
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Unsupported);
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    assert_eq!(account.fake.names("home"), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_of_something_changed_elsewhere_leaves_it_where_it_is() {
    for moves in [true, false] {
        let account = calendars(Manner {
            moves,
            ..Manner::default()
        })
        .await;
        account.fake.add_collection(Kind::Calendars, "home", "Home");
        account
            .fake
            .put("work", "a.ics", text("a", "SUMMARY:One\r\n"));
        let item = account.only().await;
        account
            .fake
            .put("work", "a.ics", text("a", "SUMMARY:Two\r\n"));
        let mut to = account.at.clone();
        to.href = to.href.as_str().replace("work", "home").parse().unwrap();
        let outcome = account
            .dav
            .move_to(&account.homes, &item, &to, "a.ics")
            .await
            .unwrap();
        assert_eq!(summary(&elsewhere(outcome).file), "Two");
        assert_eq!(account.fake.names("work"), ["a.ics"]);
        assert!(account.fake.names("home").is_empty(), "no copy is left");
    }
}

/// Radicale behind a proxy that does not say what it is called outside takes every destination for another server's.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_takes_itself_for_another_moves_by_copying() {
    for tells in [false, true] {
        let account = calendars(Manner {
            schedules: tells,
            ..Manner::default()
        })
        .await;
        account.fake.add_collection(Kind::Calendars, "home", "Home");
        account.fake.put("work", "a.ics", text("a", MINE));
        let item = account.only().await;
        let mut to = account.at.clone();
        to.href = to.href.as_str().replace("work", "home").parse().unwrap();
        account.fake.fail("MOVE", "", Fault::status(502), 99);
        let outcome = account
            .dav
            .move_to(&account.homes, &item, &to, "a.ics")
            .await;
        if tells {
            assert_eq!(outcome.unwrap_err(), DavError::Unsupported);
            assert_eq!(account.fake.names("work"), ["a.ics"]);
            assert_eq!(account.fake.names("home"), [""; 0]);
        } else {
            saved(outcome.unwrap());
            assert_eq!(account.fake.names("work"), [""; 0]);
            assert_eq!(account.fake.names("home"), ["a.ics"]);
        }
        assert_eq!(account.fake.told(), [""; 0]);
    }
}

/// A meeting each day, cut at the third.
async fn cut(account: &Account) -> (Item<Calendar>, Calendar, Calendar) {
    account.fake.put(
        "work",
        "a.ics",
        text("a", &format!("RRULE:FREQ=DAILY;COUNT=6\r\n{MINE}")),
    );
    let item = account.only().await;
    let zone = jiff::tz::TimeZone::UTC;
    let series = &item.file.series[0];
    let at = series
        .expand(&my_mail_ical::Window {
            from: "2026-12-01T00:00:00Z".parse().unwrap(),
            until: "2027-01-01T00:00:00Z".parse().unwrap(),
            zone: zone.clone(),
            most: 10,
        })
        .instances[2]
        .id;
    let (before, after) = series
        .split_at(at, "b", NOW.parse().unwrap(), &zone)
        .unwrap();
    (item, before.to_calendar(), after.to_calendar())
}

/// The next cut gets as far as the new series: the server breaks off each time the old one is to end.
fn cut_off(account: &Account) {
    account.fake.fail("PUT", "a.ics", Fault::status(500), 3);
}

/// A cut that can be made again and again, as after a crash.
struct Cutting {
    account: Account,
    item: Item<Calendar>,
    before: Calendar,
    after: Calendar,
}

impl Cutting {
    async fn new() -> Self {
        let account = calendars(scheduling()).await;
        let (item, before, after) = cut(&account).await;
        Self {
            account,
            item,
            before,
            after,
        }
    }

    async fn split(&self) -> Result<Split, DavError> {
        let account = &self.account;
        let split = account.dav.split(
            &account.homes,
            &account.at,
            &self.item,
            &self.before,
            &self.after,
            "b.ics",
            Telling::People,
        );
        split.await
    }

    /// Refused for good: why, and what became of the new series.
    async fn refused(&self) -> (DavError, Second) {
        match self.split().await.unwrap() {
            Split::Refused { error, second } => (error, second),
            other => panic!("{other:?}"),
        }
    }

    fn names(&self) -> Vec<String> {
        self.account.fake.names("work")
    }
}

const BOTH: [&str; 2] = ["REQUEST ben@example.com", "CANCEL ben@example.com"];

/// The server takes the new series and never lets the old one end: nobody is left with all later meetings twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_that_is_refused_for_good_leaves_the_old_series_alone() {
    for status in [403, 413, 507] {
        // The new series is made by the call that is refused, or by one before it.
        for is_there in [false, true] {
            let cutting = Cutting::new().await;
            let fake = &cutting.account.fake;
            let whole = fake.text("work", "a.ics");
            if is_there {
                cut_off(&cutting.account);
                assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
                assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
            }
            fake.fail("PUT", "a.ics", Fault::status(status), 99);
            let (error, second) = cutting.refused().await;
            assert!(error.is_final(), "{error:?}");
            let told = Told::ByServer {
                not_reached: Vec::new(),
            };
            assert_eq!(second, Second::TakenBack(told), "{status} {is_there}");
            assert_eq!(cutting.names(), ["a.ics"]);
            assert_eq!(fake.text("work", "a.ics"), whole);
            assert_eq!(fake.told(), BOTH, "{status} {is_there}");
            // The server thinks better of it.
            fake.recover();
            assert!(matches!(cutting.split().await.unwrap(), Split::Done { .. }));
            assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
        }
    }
}

/// A server that writes in its own way what it is given: what it made of the new series is known to the call that sent it, and to no other one.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_server_added_itself_is_nobody_elses_work() {
    for is_there in [false, true] {
        let cutting = Cutting::new().await;
        let fake = &cutting.account.fake;
        fake.behave(|manner| manner.adds = true);
        if is_there {
            cut_off(&cutting.account);
            assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
        }
        fake.fail("PUT", "a.ics", Fault::status(403), 99);
        let (_, second) = cutting.refused().await;
        if is_there {
            assert_eq!(second, Second::Unsure);
            assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
        } else {
            assert!(matches!(second, Second::TakenBack(_)), "{second:?}");
            assert_eq!(cutting.names(), ["a.ics"]);
        }
    }
}

/// The new series is refused itself. One an earlier call made goes too, as nothing will ever end the old one.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_series_that_is_refused_leaves_nothing_behind() {
    let cutting = Cutting::new().await;
    let fake = &cutting.account.fake;
    fake.fail("PUT", "b.ics", Fault::status(507), 1);
    assert_eq!(cutting.refused().await, (DavError::Full, Second::Missing));
    assert_eq!(cutting.names(), ["a.ics"]);
    assert_eq!(fake.told(), [""; 0]);

    cut_off(&cutting.account);
    assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
    fake.fail("PUT", "b.ics", Fault::status(507), 1);
    let (error, second) = cutting.refused().await;
    assert_eq!(error, DavError::Full);
    assert!(matches!(second, Second::TakenBack(_)), "{second:?}");
    assert_eq!(cutting.names(), ["a.ics"]);
    assert_eq!(fake.told(), BOTH);
}

/// The request that ends the old series may still arrive when nobody heard what came of it: the new one is all there would be then.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_taken_back_after_a_request_nobody_knows_the_outcome_of() {
    for unknown in [Fault::LostRequest, Fault::status(502)] {
        let cutting = Cutting::new().await;
        let fake = &cutting.account.fake;
        fake.fail("PUT", "a.ics", unknown, 1);
        fake.fail("PUT", "a.ics", Fault::status(403), 99);
        assert_eq!(cutting.split().await.unwrap_err(), DavError::OutcomeUnknown);
        assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
        assert_eq!(fake.told(), BOTH[..1]);
        // The next call sees that it did not end, and is told so without a doubt.
        let (error, second) = cutting.refused().await;
        assert!(matches!(error, DavError::Forbidden(_)), "{error:?}");
        assert!(matches!(second, Second::TakenBack(_)), "{second:?}");
        assert_eq!(cutting.names(), ["a.ics"]);
        assert_eq!(fake.told(), BOTH);
    }
    // It did arrive.
    let cutting = Cutting::new().await;
    let fake = &cutting.account.fake;
    fake.fail("PUT", "a.ics", Fault::LostAnswer, 1);
    fake.fail("PUT", "a.ics", Fault::status(403), 99);
    assert!(matches!(cutting.split().await.unwrap(), Split::Done { .. }));
    assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
}

/// Where the new series is somebody else's work by now, can't be deleted or can't be looked at, it stays, and that is said.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_series_that_has_to_stay_is_told_as_a_doubt() {
    for case in ["theirs", "undeletable", "unseen", "ended"] {
        let cutting = Cutting::new().await;
        let fake = &cutting.account.fake;
        let old = fake.text("work", "a.ics").unwrap();
        match case {
            "theirs" => {
                cut_off(&cutting.account);
                assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
                let made = fake.text("work", "b.ics").unwrap();
                let theirs = made.replace("END:VEVENT", "LOCATION:Theirs\r\nEND:VEVENT");
                fake.put("work", "b.ics", theirs);
            }
            "undeletable" => fake.fail("DELETE", "b.ics", Fault::status(403), 99),
            "unseen" => {
                cut_off(&cutting.account);
                assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
                fake.fail("PUT", "b.ics", Fault::status(403), 99);
                fake.fail("GET", "b.ics", Fault::status(403), 99);
            }
            _ => {
                // It is the old one when it is looked at first, and repeats in another way when the new one is to go.
                let still = Fault::Answer {
                    status: 200,
                    headers: vec![("etag".into(), cutting.item.version().unwrap().into())],
                    body: old.clone().into_bytes(),
                };
                fake.put("work", "a.ics", old.replace("DAILY", "WEEKLY"));
                fake.fail("GET", "a.ics", still, 1);
            }
        }
        fake.fail("PUT", "a.ics", Fault::status(403), 99);
        let (error, second) = cutting.refused().await;
        assert!(matches!(error, DavError::Forbidden(_)), "{case}: {error:?}");
        assert_eq!(second, Second::Unsure, "{case}");
        assert_eq!(cutting.names(), ["a.ics", "b.ics"], "{case}");
        assert_eq!(fake.told(), BOTH[..1], "{case}: nobody gets a cancellation");
    }
}

/// Somebody else changed the old series, or deleted it, and the new one of this cut has to go again: a server that refuses that for good, or won't
/// show the new one, is told as that, each time, and is not asked for ever what became of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_series_that_cannot_go_after_somebody_else_was_faster_is_told() {
    for case in ["before", "between", "deleted between", "unseen"] {
        let cutting = Cutting::new().await;
        let fake = &cutting.account.fake;
        let old = fake.text("work", "a.ics").unwrap();
        let theirs = old.replace("END:VEVENT", "LOCATION:Theirs\r\nEND:VEVENT");
        // It is the old one when it is looked at first, and another one when it is to end.
        let still = Fault::Answer {
            status: 200,
            headers: vec![("etag".into(), cutting.item.version().unwrap().into())],
            body: old.into_bytes(),
        };
        match case {
            "before" | "unseen" => {
                cut_off(&cutting.account);
                assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
                fake.put("work", "a.ics", theirs);
            }
            "between" => {
                fake.put("work", "a.ics", theirs);
                fake.fail("GET", "a.ics", still, 1);
            }
            _ => {
                fake.remove("work", "a.ics");
                fake.fail("GET", "a.ics", still, 1);
            }
        }
        let refused = if case == "unseen" { "GET" } else { "DELETE" };
        fake.fail(refused, "b.ics", Fault::status(403), 99);
        let (error, second) = cutting.refused().await;
        assert!(matches!(error, DavError::Forbidden(_)), "{case}: {error:?}");
        assert_eq!(second, Second::Unsure, "{case}");
        assert!(cutting.names().contains(&"b.ics".to_owned()), "{case}");
        assert_eq!(fake.told(), BOTH[..1], "{case}: nobody gets a cancellation");
        if case == "deleted between" {
            // From now on the new one is all there is.
            assert!(matches!(cutting.split().await.unwrap(), Split::Gone));
            continue;
        }
        let (_, second) = cutting.refused().await;
        assert_eq!(second, Second::Unsure, "{case}, once more");
        // A server that is only away is asked again, and in the end the new one goes.
        fake.recover();
        fake.fail(refused, "b.ics", Fault::status(503), 9);
        let error = cutting.split().await.unwrap_err();
        assert!(!error.is_final(), "{case}: {error:?}");
        fake.recover();
        let split = cutting.split().await.unwrap();
        let is_taken_back = matches!(
            split,
            Split::ChangedElsewhere {
                is_taken_back: true,
                ..
            }
        );
        assert!(is_taken_back, "{case}: {split:?}");
        assert_eq!(cutting.names(), ["a.ics"], "{case}");
        assert_eq!(fake.told(), BOTH, "{case}");
    }
}

/// The old series can't be looked at right before the new one is to go: that is a doubt too, and no plain refusal.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_series_that_is_not_shown_any_more_keeps_the_new_one() {
    let cutting = Cutting::new().await;
    let fake = &cutting.account.fake;
    let still = Fault::Answer {
        status: 200,
        headers: vec![("etag".into(), cutting.item.version().unwrap().into())],
        body: fake.text("work", "a.ics").unwrap().into_bytes(),
    };
    fake.fail("GET", "a.ics", still, 1);
    fake.fail("GET", "a.ics", Fault::status(403), 99);
    fake.fail("PUT", "a.ics", Fault::status(403), 99);
    let (error, second) = cutting.refused().await;
    assert!(matches!(error, DavError::Forbidden(_)), "{error:?}");
    assert_eq!(second, Second::Unsure);
    assert_eq!(cutting.names(), ["a.ics", "b.ics"]);
    assert_eq!(fake.told(), BOTH[..1]);
}

/// An earlier call made the new series and deleted it again, and nobody heard of that. To the guests' programs it is news only with a higher
/// `SEQUENCE`. One that is there is asked for as it was sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_series_that_is_not_there_any_more_is_made_as_a_later_version() {
    let mut cutting = Cutting::new().await;
    let mut later = cutting.after.clone();
    let now = "2026-12-01T09:00:00Z".parse().unwrap();
    for event in later.series[0].events_mut() {
        event.touch(now, true);
    }
    let version = async |cutting: &Cutting| {
        let Account { dav, at, .. } = &cutting.account;
        let version = dav
            .version_to_split(at, "b.ics", &cutting.after, &later)
            .await;
        version.cloned()
    };
    assert_eq!(version(&cutting).await.unwrap().to_text(), later.to_text());
    // The one that was sent is there.
    cut_off(&cutting.account);
    assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
    let sent = cutting.after.to_text();
    assert_eq!(version(&cutting).await.unwrap().to_text(), sent);
    // The later one is, from a try in between.
    cutting.account.fake.remove("work", "b.ics");
    cutting.after = later.clone();
    cut_off(&cutting.account);
    assert_eq!(cutting.split().await.unwrap_err(), DavError::Server(500));
    cutting.after = Calendar::read(sent.as_bytes()).unwrap();
    assert_eq!(version(&cutting).await.unwrap().to_text(), later.to_text());
    // What is refused for good is said by the cut itself; what passes is waited for.
    let fake = &cutting.account.fake;
    fake.fail("GET", "b.ics", Fault::status(403), 99);
    assert_eq!(version(&cutting).await.unwrap().to_text(), sent);
    fake.recover();
    fake.fail("GET", "b.ics", Fault::status(503), 99);
    assert!(!version(&cutting).await.unwrap_err().is_final());
}

/// While the server is only away or busy the new series stays, and the same call goes on from it.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_in_trouble_takes_nothing_back() {
    for status in [429, 503] {
        let cutting = Cutting::new().await;
        let fake = &cutting.account.fake;
        fake.fail("PUT", "a.ics", Fault::status(status), 99);
        let error = cutting.split().await.unwrap_err();
        assert!(!error.is_final(), "{status}: {error:?}");
        assert_eq!(cutting.names(), ["a.ics", "b.ics"], "{status}");
        fake.recover();
        assert!(matches!(cutting.split().await.unwrap(), Split::Done { .. }));
        assert_eq!(fake.told().len(), 2, "{status}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_is_split_once_whatever_happens() {
    for (accident, fault) in accidents() {
        for part in ["a.ics", "b.ics"] {
            let account = calendars(scheduling()).await;
            let (item, before, after) = cut(&account).await;
            account.fake.fail("PUT", part, fault.clone(), 1);
            let split = || {
                account.dav.split(
                    &account.homes,
                    &account.at,
                    &item,
                    &before,
                    &after,
                    "b.ics",
                    Telling::People,
                )
            };
            // And once more, as after a crash.
            for _ in 0..2 {
                assert!(matches!(split().await.unwrap(), Split::Done { .. }));
                assert_eq!(account.fake.names("work"), ["a.ics", "b.ics"], "{accident}");
                assert_eq!(account.fake.told().len(), 2, "{accident} {part}");
            }
            let count = |name| {
                let text = account.fake.text("work", name).unwrap();
                let calendar = Calendar::read(text.as_bytes()).unwrap();
                calendar.series[0]
                    .expand(&my_mail_ical::Window {
                        from: "2026-12-01T00:00:00Z".parse().unwrap(),
                        until: "2027-01-01T00:00:00Z".parse().unwrap(),
                        zone: jiff::tz::TimeZone::UTC,
                        most: 10,
                    })
                    .instances
                    .len()
            };
            assert_eq!((count("a.ics"), count("b.ics")), (2, 4));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_series_changed_elsewhere_is_not_left_split_in_half() {
    let account = calendars(scheduling()).await;
    let (item, before, after) = cut(&account).await;
    cut_off(&account);
    let split = async || {
        account
            .dav
            .split(
                &account.homes,
                &account.at,
                &item,
                &before,
                &after,
                "b.ics",
                Telling::People,
            )
            .await
    };
    assert_eq!(split().await.unwrap_err(), DavError::Server(500));
    assert_eq!(account.fake.names("work"), ["a.ics", "b.ics"]);
    // Before the second try somebody writes another title: the series has all its meetings, and the second one is taken back.
    let theirs = |rule: &str| text("a", &format!("{rule}\r\nSUMMARY:Theirs\r\n{MINE}"));
    account
        .fake
        .put("work", "a.ics", theirs("RRULE:FREQ=DAILY;COUNT=6"));
    let split = split().await.unwrap();
    let is_taken_back = matches!(
        split,
        Split::ChangedElsewhere {
            is_taken_back: true,
            ..
        }
    );
    assert!(is_taken_back, "{split:?}");
    assert_eq!(account.fake.names("work"), ["a.ics"]);
    assert_eq!(
        account.fake.told(),
        ["REQUEST ben@example.com", "CANCEL ben@example.com"],
        "who was told of it hears that it is not"
    );
}

/// The series repeats in another way, or is gone, when the call is made again. The cut may have ended long ago, before an older database was
/// brought back, and then the second one alone has its meetings: nothing is deleted, and nobody is told anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_series_stays_where_the_first_does_not_have_its_meetings() {
    for is_deleted in [false, true] {
        let account = calendars(scheduling()).await;
        let (item, before, after) = cut(&account).await;
        cut_off(&account);
        let split = async || {
            account
                .dav
                .split(
                    &account.homes,
                    &account.at,
                    &item,
                    &before,
                    &after,
                    "b.ics",
                    Telling::People,
                )
                .await
        };
        assert_eq!(split().await.unwrap_err(), DavError::Server(500));
        let second = account.fake.text("work", "b.ics");
        let told = account.fake.told();
        if is_deleted {
            account.fake.remove("work", "a.ics");
            assert!(matches!(split().await.unwrap(), Split::Gone));
            assert_eq!(account.fake.names("work"), ["b.ics"]);
        } else {
            let theirs = text("a", &format!("RRULE:FREQ=WEEKLY;COUNT=6\r\n{MINE}"));
            account.fake.put("work", "a.ics", theirs);
            assert!(matches!(
                split().await.unwrap(),
                Split::ChangedElsewhere { .. }
            ));
            assert_eq!(account.fake.names("work"), ["a.ics", "b.ics"]);
        }
        assert_eq!(account.fake.text("work", "b.ics"), second);
        assert_eq!(account.fake.told(), told);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_contact_is_made_changed_and_deleted() {
    for (accident, fault) in accidents() {
        let account = common::account(Kind::Contacts, Manner::default()).await;
        let name = name_for::<Contact>("c");
        assert_eq!(name, "c.vcf");
        let mut card = Contact::new("c", CardVersion::V3);
        card.set_note("one");
        account.fake.fail("PUT", "c.vcf", fault.clone(), 1);
        let made = saved(
            account
                .dav
                .create(&account.homes, &account.at, &name, &card, Telling::Nobody)
                .await
                .unwrap(),
        );
        card.set_note("two");
        account.fake.fail("PUT", "c.vcf", fault, 1);
        let changed = saved(
            account
                .dav
                .change(
                    &account.homes,
                    &account.at,
                    &made.item,
                    &card,
                    Telling::Nobody,
                )
                .await
                .unwrap(),
        );
        assert!(changed.is_as_wished, "{accident}");
        assert!(
            account
                .fake
                .text("people", "c.vcf")
                .unwrap()
                .contains("NOTE:two")
        );
        // From the old one nothing is deleted.
        let stale = account
            .dav
            .delete(&account.homes, &made.item, Telling::Nobody)
            .await
            .unwrap();
        assert!(matches!(stale, Deleted::ChangedElsewhere(_)));
        let deleted = account
            .dav
            .delete(&account.homes, &changed.item, Telling::Nobody)
            .await
            .unwrap();
        assert!(matches!(deleted, Deleted::Done(Told::Nobody)));
        assert_eq!(account.fake.names("people"), [""; 0]);
    }
}

/// A version that can't be said in a request must not lead to one without a condition.
#[tokio::test(flavor = "multi_thread")]
async fn no_change_goes_without_a_version() {
    for listed in ["a&#10;b", "*", "&#xe9;", ""] {
        for is_newer in [false, true] {
            let account = calendars(Manner::default()).await;
            account.fake.put("work", "a.ics", text("a", ""));
            let body = format!(
                "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:response><D:href>\
                 {}</D:href><D:propstat><D:prop><D:getetag>{listed}</D:getetag><C:calendar-data><![CDATA[{}]]>\
                 </C:calendar-data></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>\
                 </D:multistatus>",
                "/calendars/ann@example.org/work/a.ics",
                text("a", "")
            );
            let entry = |name: &str| my_mail_dav::Entry {
                href: format!("https://dav.example.org/calendars/ann@example.org/work/{name}")
                    .parse()
                    .unwrap(),
                listed: None,
            };
            account.fake.fail("REPORT", "/work/", Fault::body(body), 1);
            let fetched = account
                .dav
                .fetch::<my_mail_ical::Calendar>(
                    &account.at,
                    &[entry("a.ics"), entry("b.ics")],
                    &[],
                    jiff::Timestamp::now(),
                )
                .await
                .unwrap();
            let item = &fetched.items[0];
            if is_newer {
                account
                    .fake
                    .put("work", "a.ics", text("a", "SUMMARY:Theirs\r\n"));
            }
            let mine = with(item, |event| event.set_summary("Mine"));
            let outcome = account
                .dav
                .change(&account.homes, &account.at, item, &mine, Telling::Nobody)
                .await
                .unwrap();
            if is_newer {
                assert_eq!(summary(&elsewhere(outcome).file), "Theirs");
            } else {
                assert_eq!(summary(&saved(outcome).item.file), "Mine");
            }
            for request in account.fake.requests() {
                if request.method == "PUT" {
                    let version = request.header("if-match").unwrap();
                    assert!(version.starts_with('"'), "{version}");
                }
            }
        }
    }
}

/// The time stamps are the same for all that a program writes in one second, so they never say that another event is
/// the wished one.
#[tokio::test(flavor = "multi_thread")]
async fn another_event_under_the_chosen_name_is_never_taken_for_it() {
    let account = calendars(scheduling()).await;
    let (item, before, after) = cut(&account).await;
    let stamp = after.series[0].master().unwrap().component();
    let stamp = stamp.property("DTSTAMP").unwrap().value().to_owned();
    let other = text("x", "SUMMARY:Another\r\n").replace("20261201T000000Z", &stamp);
    account.fake.put("work", "b.ics", other.clone());
    let create = account.dav.create(
        &account.homes,
        &account.at,
        "b.ics",
        &after,
        Telling::Nobody,
    );
    assert_eq!(elsewhere(create.await.unwrap()).uid(), "x");
    // The series does not end when nothing goes on after it.
    let split = async || {
        account
            .dav
            .split(
                &account.homes,
                &account.at,
                &item,
                &before,
                &after,
                "b.ics",
                Telling::People,
            )
            .await
    };
    let whole = account.fake.text("work", "a.ics");
    assert_eq!(split().await.unwrap_err(), DavError::NameTaken);
    assert_eq!(account.fake.text("work", "a.ics"), whole);
    // Nor is the other one deleted when the series is another one now.
    account
        .fake
        .put("work", "a.ics", text("a", "SUMMARY:Theirs\r\n"));
    assert!(matches!(
        split().await.unwrap(),
        Split::ChangedElsewhere { .. }
    ));
    assert_eq!(account.fake.text("work", "b.ics"), Some(other));
    assert_eq!(account.fake.told(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_event_is_found_by_the_name_everybody_has_for_it() {
    let account = calendars(Manner::default()).await;
    // The server gives every one whose name has the letters in it.
    for (file, uid) in [("a.ics", "one-more"), ("b.ics", "one"), ("c.ics", "a<b")] {
        let lines = format!("SUMMARY:{file}\r\n");
        account.fake.put("work", file, text(uid, &lines));
    }
    let find = async |uid: &str| account.dav.event_with_uid(&account.at, uid).await;
    for (uid, file) in [("one", "b.ics"), ("one-more", "a.ics"), ("a<b", "c.ics")] {
        let found = find(uid).await.unwrap().unwrap();
        assert!(found.href.as_str().ends_with(file), "{uid}");
    }
    assert!(find("on").await.unwrap().is_none());
    // Of many with the letters only some are looked at: then it is not known whether there is one, and never "none".
    for number in 0..6 {
        let uid = format!("many-{number}");
        let file = format!("{uid}.ics");
        account.fake.put("work", &file, text(&uid, ""));
        let found = find("many").await;
        if number < 5 {
            assert!(found.unwrap().is_none(), "{number}");
        } else {
            assert_eq!(found.unwrap_err(), BadAnswer::Incomplete.into());
        }
    }
    // Neither does a list that was cut short say it, nor one that names what my-mail may not go to.
    let list = |href: &str, status: &str| {
        let reply = format!(
            "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{href}</D:href>{status}</D:response></D:multistatus>"
        );
        account.fake.fail("REPORT", "", Fault::body(reply), 1);
    };
    list(
        "/calendars/ann@example.org/work/",
        "<D:status>HTTP/1.1 507 Insufficient Storage</D:status>",
    );
    assert_eq!(find("on").await.unwrap_err(), BadAnswer::Incomplete.into());
    list(
        "https://elsewhere.example.net/a.ics",
        "<D:propstat><D:prop><D:getetag>\"1\"</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>",
    );
    assert_eq!(find("on").await.unwrap_err(), BadAnswer::Incomplete.into());
    // One that matches and cannot be read could be it.
    account.fake.fail("GET", "b.ics", Fault::status(500), 1);
    assert!(find("one").await.is_err());
    // A server that knows no such question has not said that there is none.
    for status in [400, 403, 501] {
        account.fake.fail("REPORT", "", Fault::status(status), 1);
        assert_eq!(
            find("one").await.unwrap_err(),
            DavError::Unsupported,
            "{status}"
        );
    }
    account.fake.fail("REPORT", "", Fault::LostRequest, 100);
    assert!(!matches!(
        find("one").await,
        Err(DavError::Unsupported) | Ok(_)
    ));
}

/// A card can be at another address by now: it is found by its `UID`, and written there.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_is_found_where_it_is_now() {
    let account = common::account(Kind::Contacts, Manner::default()).await;
    for (file, uid) in [("a.vcf", "one-more"), ("b.vcf", "one")] {
        let card = format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:Ann\r\nN:;Ann;;;\r\nEND:VCARD\r\n"
        );
        account.fake.put("people", file, card);
    }
    let find = async |uid: &str| account.dav.card_with_uid(&account.at, uid).await;
    let one = find("one").await.unwrap().unwrap();
    assert!(one.href.as_str().ends_with("b.vcf"));
    let more = find("one-more").await.unwrap().unwrap();
    assert!(more.href.as_str().ends_with("a.vcf"));
    assert!(find("on").await.unwrap().is_none());
    account.fake.fail("REPORT", "", Fault::status(403), 1);
    assert_eq!(find("one").await.unwrap_err(), DavError::Unsupported);

    // What was read elsewhere goes along, and no version: that one was of the other address.
    let file = one.file.clone();
    let moved = one.at(more.href.clone());
    assert_eq!(moved.href, more.href);
    assert_eq!(moved.file, file);
}
