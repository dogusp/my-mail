//! Rounds: what changed, what is gone, what nobody can say, and fetching it. Every server has to lead to the same end.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::{Account, account, calendars, summary, text};
use my_mail_dav::fake::{Fault, Manner};
use my_mail_dav::{
    BadAnswer, Changes, DavError, Fetched, Following, Href, Kind, Known, Mark, Network, Problem,
};
use my_mail_ical::{Calendar, Contact};

/// What a program keeps between the rounds.
#[derive(Default)]
struct Store {
    known: Known,
    mark: Option<Mark>,
    summaries: BTreeMap<String, String>,
}

impl Store {
    /// One round, stored as the core would.
    async fn round(&mut self, account: &Account) -> (Changes, Fetched<Calendar>) {
        let changes = account
            .dav
            .changes(&account.at, self.mark.as_ref(), &self.known)
            .await
            .unwrap();
        let fetched = account
            .dav
            .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap();
        for item in &fetched.items {
            self.known
                .insert(item.href.clone(), item.listed().map(str::to_owned));
            self.summaries.insert(last(&item.href), summary(&item.file));
        }
        for one in &fetched.unreadable {
            self.known
                .insert(one.entry.href.clone(), one.entry.listed.clone());
        }
        for one in &fetched.unknown {
            self.known
                .insert(one.entry.href.clone(), one.entry.listed.clone());
        }
        for href in changes.gone.iter().chain(&fetched.gone) {
            self.known.remove(href);
            self.summaries.remove(&last(href));
        }
        self.mark.clone_from(&changes.mark);
        (changes, fetched)
    }

    fn names(&self) -> Vec<&str> {
        self.summaries.keys().map(String::as_str).collect()
    }
}

fn last(href: &Href) -> String {
    href.as_str().rsplit('/').next().unwrap().to_owned()
}

fn put(account: &Account, name: &str, shown: &str) {
    let uid = name.trim_end_matches(".ics");
    account
        .fake
        .put("work", name, text(uid, &format!("SUMMARY:{shown}\r\n")));
}

/// Every kind of server that follows changes in its own way.
fn servers() -> Vec<(&'static str, Manner)> {
    let usual = Manner::default;
    vec![
        ("keeps a record", usual()),
        ("one change at a time", Manner { page: 1, ..usual() }),
        (
            "a version of the whole",
            Manner {
                syncs: false,
                ..usual()
            },
        ),
        (
            "neither",
            Manner {
                syncs: false,
                has_ctag: false,
                ..usual()
            },
        ),
        (
            "no versions at all",
            Manner {
                has_versions: false,
                ..usual()
            },
        ),
        (
            "weak versions",
            Manner {
                weak: true,
                ..usual()
            },
        ),
        (
            "other versions in lists",
            Manner {
                lists_other_versions: true,
                ..usual()
            },
        ),
        (
            "one by one",
            Manner {
                multiget: false,
                ..usual()
            },
        ),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn every_server_leads_to_the_same_end() {
    for (which, manner) in servers() {
        let account = calendars(manner).await;
        let mut store = Store::default();
        for name in ["a.ics", "b.ics", "c.ics", "d.ics"] {
            put(&account, name, "One");
        }
        store.round(&account).await;
        assert_eq!(
            store.names(),
            ["a.ics", "b.ics", "c.ics", "d.ics"],
            "{which}"
        );
        assert!(store.mark.is_some() || which == "neither", "{which}");

        put(&account, "a.ics", "Two");
        account.fake.remove("work", "b.ics");
        put(&account, "e.ics", "New");
        // Made and taken away between two rounds: nobody has to hear of it.
        put(&account, "f.ics", "Short");
        account.fake.remove("work", "f.ics");
        let (changes, _) = store.round(&account).await;
        assert_eq!(
            store.names(),
            ["a.ics", "c.ics", "d.ics", "e.ics"],
            "{which}"
        );
        assert_eq!(store.summaries["a.ics"], "Two", "{which}");
        assert_eq!(changes.gone.len(), 1, "{which}");
        assert_eq!(changes.doubtful, 0, "{which}");

        // What did not change is not fetched again, unless nobody could tell.
        let (changes, _) = store.round(&account).await;
        let is_blind =
            which == "no versions at all" && account.at.following() != Following::Changes;
        assert!(changes.changed.is_empty() || is_blind, "{which}");
        assert_eq!(changes.gone, [], "{which}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calm_round_is_one_question() {
    for (manner, method) in [
        (Manner::default(), "REPORT"),
        (
            Manner {
                syncs: false,
                ..Manner::default()
            },
            "PROPFIND",
        ),
    ] {
        let account = calendars(manner).await;
        put(&account, "a.ics", "One");
        let mut store = Store::default();
        store.round(&account).await;
        account.fake.clear_requests();
        store.round(&account).await;
        assert_eq!(account.fake.requests().len(), 1);
        assert_eq!(account.fake.count(method), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mark_the_server_forgot_leads_to_the_whole_list() {
    let account = calendars(Manner::default()).await;
    let mut store = Store::default();
    for name in ["a.ics", "b.ics", "c.ics"] {
        put(&account, name, "One");
    }
    store.round(&account).await;
    account.fake.remove("work", "a.ics");
    put(&account, "b.ics", "Two");
    account.fake.forget_marks("work");
    let (changes, _) = store.round(&account).await;
    assert_eq!(changes.changed.len(), 1);
    assert_eq!(store.names(), ["b.ics", "c.ics"]);
    assert_eq!(store.summaries["b.ics"], "Two");
    // And from here on by marks again.
    account.fake.clear_requests();
    put(&account, "c.ics", "Three");
    store.round(&account).await;
    assert_eq!(store.summaries["c.ics"], "Three");
    assert_eq!(account.fake.count("PROPFIND"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_changes_its_ways_is_followed_on() {
    let account = calendars(Manner::default()).await;
    let mut store = Store::default();
    put(&account, "a.ics", "One");
    store.round(&account).await;
    for (syncs, has_ctag) in [(false, true), (false, false), (true, true), (false, true)] {
        account.fake.behave(|manner| {
            manner.syncs = syncs;
            manner.has_ctag = has_ctag;
        });
        let shown = format!("{syncs} {has_ctag}");
        put(&account, "a.ics", &shown);
        store.round(&account).await;
        assert_eq!(store.summaries["a.ics"], shown);
    }
}

/// The report fails in every way there is; the list says it all the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_cannot_be_used_costs_only_time() {
    let empty = "<D:multistatus xmlns:D=\"DAV:\"/>";
    for fault in [
        Fault::status(400),
        Fault::status(403),
        Fault::status(404),
        Fault::status(405),
        Fault::status(410),
        Fault::status(500),
        Fault::status(501),
        Fault::status(507),
        Fault::body("<html><body>Hello</body></html>"),
        Fault::body("not a word of it"),
        // Without a new mark an empty answer says nothing.
        Fault::body(empty),
        Fault::status(200),
    ] {
        let account = calendars(Manner::default()).await;
        let mut store = Store::default();
        put(&account, "a.ics", "One");
        put(&account, "b.ics", "One");
        store.round(&account).await;
        put(&account, "a.ics", "Two");
        account.fake.remove("work", "b.ics");
        account.fake.fail("REPORT", "/work/", fault.clone(), 1);
        store.round(&account).await;
        assert_eq!(store.names(), ["a.ics"], "{fault:?}");
        assert_eq!(store.summaries["a.ics"], "Two", "{fault:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_was_cut_is_never_taken_for_the_whole() {
    for syncs in [true, false] {
        let account = calendars(Manner {
            syncs,
            ..Manner::default()
        })
        .await;
        let mut store = Store::default();
        for name in ["a.ics", "b.ics", "c.ics"] {
            put(&account, name, "One");
        }
        store.round(&account).await;
        put(&account, "c.ics", "Two");
        let method = if syncs { "REPORT" } else { "PROPFIND" };
        account.fake.fail(method, "/work/", Fault::Cut(300), 9);
        let error = account
            .dav
            .changes(&account.at, store.mark.as_ref(), &store.known)
            .await
            .unwrap_err();
        assert!(
            matches!(error, DavError::Offline(Network::Broken)),
            "{error:?}"
        );
        account.fake.recover();
        // The same without a broken connection: the server itself ends too early.
        let half = "<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\"><D:response>\
            <D:href>/calendars/ann@example.org/work/a.ics</D:href>";
        account.fake.fail(method, "/work/", Fault::body(half), 9);
        let answer = account
            .dav
            .changes(&account.at, store.mark.as_ref(), &store.known)
            .await;
        if syncs {
            // The list says it instead.
            let changes = answer.unwrap();
            assert_eq!((changes.changed.len(), changes.gone.len()), (1, 0));
        } else {
            let error = answer.unwrap_err();
            assert!(matches!(error, DavError::BadAnswer(_)), "{error:?}");
        }
        account.fake.recover();
        store.round(&account).await;
        assert_eq!(store.summaries["c.ics"], "Two");
        assert_eq!(store.names(), ["a.ics", "b.ics", "c.ics"]);
    }
}

/// An empty or partial list is not "nothing there".
#[tokio::test(flavor = "multi_thread")]
async fn missing_in_a_list_is_not_gone() {
    let account = calendars(Manner {
        syncs: false,
        ..Manner::default()
    })
    .await;
    let mut store = Store::default();
    for name in ["a.ics", "b.ics", "c.ics"] {
        put(&account, name, "One");
    }
    store.round(&account).await;

    // It leaves one out, as a server does with what is far ahead, and another one is really gone.
    account.fake.behave(|manner| {
        manner.hides.insert("a.ics".into());
    });
    account.fake.remove("work", "b.ics");
    let (changes, _) = store.round(&account).await;
    assert_eq!(changes.gone.iter().map(last).collect::<Vec<_>>(), ["b.ics"]);
    assert_eq!(store.names(), ["a.ics", "c.ics"]);
    // What changes in a hidden one is found all the same, as soon as anything makes the round look.
    put(&account, "a.ics", "Two");
    store.round(&account).await;
    assert_eq!(store.summaries["a.ics"], "Two");

    // Nothing but the calendar itself.
    account
        .fake
        .behave(|manner| manner.lists_only_itself = true);
    put(&account, "c.ics", "Two");
    let (changes, _) = store.round(&account).await;
    assert_eq!(changes.gone, []);
    assert_eq!(store.names(), ["a.ics", "c.ics"]);

    // Not even that.
    account.fake.behave(|manner| manner.lists_nothing = true);
    put(&account, "c.ics", "Three");
    let error = account
        .dav
        .changes(&account.at, store.mark.as_ref(), &store.known)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::BadAnswer(BadAnswer::Incomplete));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_says_gone_is_asked_again() {
    let account = calendars(Manner::default()).await;
    let mut store = Store::default();
    put(&account, "a.ics", "One");
    store.round(&account).await;
    // The report has it as gone, and it is there.
    let lie = "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/calendars/ann%40example.org/work/a.ics</D:href>\
        <D:status>HTTP/1.1 404 Not Found</D:status></D:response><D:sync-token>http://fake/9</D:sync-token>\
        </D:multistatus>";
    account.fake.fail("REPORT", "/work/", Fault::body(lie), 1);
    let (changes, _) = store.round(&account).await;
    assert_eq!(changes.gone, []);
    assert_eq!(store.names(), ["a.ics"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_nobody_can_say_stays_and_the_next_round_begins_again() {
    let account = calendars(Manner {
        syncs: false,
        ..Manner::default()
    })
    .await;
    let mut store = Store::default();
    put(&account, "a.ics", "One");
    put(&account, "b.ics", "One");
    store.round(&account).await;
    account.fake.behave(|manner| {
        manner.hides.insert("a.ics".into());
    });
    put(&account, "b.ics", "Two");
    // Neither the question for several nor the one for it alone is answered.
    account.fake.fail("REPORT", "/work/", Fault::status(500), 1);
    account
        .fake
        .fail("PROPFIND", "a.ics", Fault::status(500), 1);
    let (changes, _) = store.round(&account).await;
    assert_eq!((changes.gone.len(), changes.doubtful), (0, 1));
    assert_eq!(changes.mark, None);
    assert_eq!(store.names(), ["a.ics", "b.ics"]);
    assert_eq!(store.summaries["b.ics"], "Two");
    // The calendar did not change since; without a mark it is looked at all the same.
    account.fake.remove("work", "a.ics");
    let (changes, _) = store.round(&account).await;
    assert_eq!(changes.gone.len(), 1);
    assert!(changes.mark.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_is_gone_deletes_nothing_by_itself() {
    let account = calendars(Manner::default()).await;
    let mut store = Store::default();
    put(&account, "a.ics", "One");
    store.round(&account).await;
    account.fake.remove_collection("work");
    let error = account
        .dav
        .changes(&account.at, store.mark.as_ref(), &store.known)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::NotFound);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_calendar_comes_in_portions() {
    let account = calendars(Manner {
        page: 30,
        ..Manner::default()
    })
    .await;
    let mut store = Store::default();
    store.round(&account).await;
    for number in 0..120 {
        put(&account, &format!("{number:03}.ics"), "One");
    }
    account.fake.clear_requests();
    store.round(&account).await;
    assert_eq!(store.names().len(), 120);
    // Four reports of changes, the rest fetches; nobody asked for each by itself.
    let count = account.fake.count("REPORT");
    assert!((6..12).contains(&count), "{count}");
    assert_eq!(account.fake.count("GET"), 0);
}

/// One bad event stops nothing, and is not asked for in every round.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_makes_the_server_fail_costs_only_itself() {
    let account = calendars(Manner {
        poison: Some("013.ics".into()),
        ..Manner::default()
    })
    .await;
    for number in 0..40 {
        put(&account, &format!("{number:03}.ics"), "One");
    }
    let mut store = Store::default();
    let (_, fetched) = store.round(&account).await;
    assert_eq!(store.names().len(), 39);
    assert_eq!(fetched.unreadable, []);
    assert_eq!(fetched.unknown.len(), 1);
    assert_eq!(fetched.unknown[0].problem, Some(Problem::ServerFails));
    // Halving, not forty questions.
    assert!(account.fake.count("REPORT") < 15);

    account.fake.clear_requests();
    let (_, fetched) = store.round(&account).await;
    assert_eq!(fetched.unreadable, []);
    assert_eq!(account.fake.requests().len(), 1);

    // It is mended, and noticed.
    account.fake.behave(|manner| manner.poison = None);
    put(&account, "013.ics", "Mended");
    store.round(&account).await;
    assert_eq!(store.summaries["013.ics"], "Mended");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_is_no_event_is_named_and_the_others_come() {
    for multiget in [true, false] {
        let account = calendars(Manner {
            multiget,
            ..Manner::default()
        })
        .await;
        put(&account, "a.ics", "One");
        account.fake.put("work", "b.ics", "this is no calendar");
        account.fake.put("work", "c.ics", "");
        put(&account, "d.ics", "One");
        let mut store = Store::default();
        let (_, fetched) = store.round(&account).await;
        assert_eq!(store.names(), ["a.ics", "d.ics"]);
        assert_eq!(fetched.unreadable.len(), 2);
        let (changes, _) = store.round(&account).await;
        assert_eq!(changes.changed, []);
    }
}

/// Letters that are no UTF-8 are read from the event itself, not from the answer they were broken in.
#[tokio::test(flavor = "multi_thread")]
async fn letters_an_answer_broke_are_read_from_the_event() {
    let account = calendars(Manner::default()).await;
    let mut old = text("a", "SUMMARY:Gr").into_bytes();
    let at = old.windows(2).position(|two| two == b"Gr").unwrap() + 2;
    old.splice(at..at, *b"\xfc\xdfe\r\n");
    account.fake.put("work", "a.ics", old);
    put(&account, "b.ics", "One");
    let mut store = Store::default();
    store.round(&account).await;
    assert_eq!(store.summaries["a.ics"], "Gr\u{fc}\u{df}e");
    assert_eq!(store.summaries["b.ics"], "One");
    assert_eq!(account.fake.count("GET"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_goes_while_it_is_fetched_is_gone() {
    for multiget in [true, false] {
        let account = calendars(Manner {
            multiget,
            ..Manner::default()
        })
        .await;
        put(&account, "a.ics", "One");
        put(&account, "b.ics", "One");
        let changes = account
            .dav
            .changes(&account.at, None, &Known::new())
            .await
            .unwrap();
        account.fake.remove("work", "a.ics");
        let fetched = account
            .dav
            .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap();
        assert_eq!(fetched.gone.iter().map(last).collect::<Vec<_>>(), ["a.ics"]);
        assert_eq!(fetched.items.len(), 1);
    }
}

/// What the answer says nothing about is asked for by itself.
#[tokio::test(flavor = "multi_thread")]
async fn every_entry_is_accounted_for() {
    let account = calendars(Manner::default()).await;
    for name in ["a.ics", "b.ics", "c.ics"] {
        put(&account, name, "One");
    }
    let changes = account
        .dav
        .changes(&account.at, None, &Known::new())
        .await
        .unwrap();
    let nothing = "<D:multistatus xmlns:D=\"DAV:\"/>";
    account
        .fake
        .fail("REPORT", "/work/", Fault::body(nothing), 1);
    let fetched = account
        .dav
        .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!(fetched.items.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_fails_with_everything_marks_nothing_unreadable() {
    let account = calendars(Manner::default()).await;
    put(&account, "a.ics", "One");
    put(&account, "b.ics", "One");
    let changes = account
        .dav
        .changes(&account.at, None, &Known::new())
        .await
        .unwrap();
    for method in ["REPORT", "GET", "PROPFIND"] {
        account.fake.fail(method, "", Fault::status(500), 99);
    }
    let error = account
        .dav
        .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Server(500));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_breaks_once_is_not_noticed() {
    let account = calendars(Manner::default()).await;
    put(&account, "a.ics", "One");
    account.fake.fail("PROPFIND", "", Fault::LostRequest, 1);
    account.fake.fail("REPORT", "", Fault::LostAnswer, 1);
    account
        .fake
        .fail("REPORT", "", Fault::Late(Duration::from_millis(50)), 1);
    let mut store = Store::default();
    store.round(&account).await;
    assert_eq!(store.names(), ["a.ics"]);
}

/// A list names things elsewhere: another calendar, another host, itself in other letters.
#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_leads_elsewhere_is_not_followed() {
    let account = calendars(Manner {
        syncs: false,
        ..Manner::default()
    })
    .await;
    put(&account, "a.ics", "One");
    let one = |href: &str| {
        format!(
            "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:getetag>\"1\"</D:getetag></D:prop>\
             <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
        )
    };
    let list = [
        "/calendars/ann@example.org/work/",
        "a.ics",
        "../other/b.ics",
        "/calendars/ann@example.org/work/deeper/c.ics",
        "https://example.net/calendars/ann@example.org/work/d.ics",
        "file:///etc/passwd",
        "/calendars/ann@example.org/work/../../../x.ics",
    ]
    .map(one)
    .concat();
    let body = format!("<D:multistatus xmlns:D=\"DAV:\">{list}</D:multistatus>");
    // The first question is about the calendar, the second is the list.
    account
        .fake
        .fail("PROPFIND", "nothing", Fault::status(500), 1);
    let mark = "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:response>\
        <D:href>/calendars/ann@example.org/work/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/>\
        <C:calendar/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>\
        </D:multistatus>";
    account
        .fake
        .fail("PROPFIND", "/work/", Fault::body(mark), 1);
    account
        .fake
        .fail("PROPFIND", "/work/", Fault::body(body), 1);
    let changes = account
        .dav
        .changes(&account.at, None, &Known::new())
        .await
        .unwrap();
    let names: Vec<_> = changes
        .changed
        .iter()
        .map(|entry| last(&entry.href))
        .collect();
    assert_eq!(names, ["a.ics"]);
    // Two could not be read as anything of this server's, and two are about something outside of this calendar.
    assert_eq!(changes.doubtful, 4);
    assert_eq!(changes.mark, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_come_the_same_way() {
    let card = |uid: &str, version: &str| {
        format!("BEGIN:VCARD\r\nVERSION:{version}\r\nUID:{uid}\r\nFN:Ben Example\r\nEND:VCARD\r\n")
    };
    let account = account(Kind::Contacts, Manner::default()).await;
    account.fake.put("people", "a.vcf", card("a", "3.0"));
    account.fake.put("people", "b.vcf", card("b", "4.0"));
    account.fake.put("people", "c.vcf", "no card");
    let changes = account
        .dav
        .changes(&account.at, None, &Known::new())
        .await
        .unwrap();
    let fetched = account
        .dav
        .fetch::<Contact>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!(fetched.items.len(), 2);
    assert_eq!(fetched.unreadable.len(), 1);
    // The one kind is never read as the other.
    let error = account
        .dav
        .fetch::<Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Unsupported);
}
