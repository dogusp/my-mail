//! The calendars and address books themselves: finding, listing, making, renaming and deleting them, and asking when
//! others are free.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::{Account, account, calendars};
use my_mail_dav::fake::{FakeDav, Fault, Manner, PASSWORD};
use my_mail_dav::{BadAnswer, Collections, DavError, Href, Invitations, Kind, Look, Service};
use my_mail_ical::Address;

fn look(name: &str, colour: &str) -> Look {
    Look {
        name: Some(name.to_owned()),
        colour: Some(colour.to_owned()),
    }
}

fn names(found: &Collections) -> Vec<&str> {
    found.list.iter().map(|one| &*one.name).collect()
}

async fn list(account: &Account, known: &[Href]) -> Collections {
    account
        .dav
        .collections(&account.homes, known)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn both_kinds_are_found_and_kept_apart() {
    let calendars = calendars(Manner::default()).await;
    assert_eq!(names(&list(&calendars, &[]).await), ["Work"]);
    assert_eq!(calendars.at.colour.as_deref(), Some("#ff2968"));
    assert_eq!(calendars.homes.addresses().len(), 2);
    let abilities = calendars.homes.abilities();
    assert_eq!(abilities.invitations, Invitations::ByMail);
    assert!(abilities.new_collections && !abilities.free_busy);

    let contacts = account(
        Kind::Contacts,
        Manner {
            schedules: true,
            ..Manner::default()
        },
    )
    .await;
    assert_eq!(names(&list(&contacts, &[]).await), ["People"]);
    assert_eq!(contacts.at.colour, None);
    let abilities = contacts.homes.abilities();
    assert_eq!(abilities.invitations, Invitations::ByMail);
    assert!(abilities.new_collections && !abilities.free_busy);

    let telling = common::calendars(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    let abilities = telling.homes.abilities();
    assert_eq!(abilities.invitations, Invitations::ByServer);
    assert!(abilities.free_busy);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_invites_says_where_invitations_arrive() {
    let schedules = || Manner {
        schedules: true,
        ..Manner::default()
    };
    let account = calendars(schedules()).await;
    let named = account.dav.invitations_calendar(&account.homes).await;
    assert_eq!(named, Ok(Some(account.at.href.clone())));
    let refused = account.dav.delete_collection(&account.at).await;
    let Err(DavError::Refused { conditions, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(conditions, ["default-calendar-needed"]);
    account.fake.set_main("work", false);
    let named = account.dav.invitations_calendar(&account.homes).await;
    assert_eq!(named, Ok(None));

    let plain = calendars(Manner::default()).await;
    let named = plain.dav.invitations_calendar(&plain.homes).await;
    assert_eq!(named, Ok(None));
}

#[tokio::test(flavor = "multi_thread")]
async fn rights_are_the_servers_word() {
    let account = calendars(Manner::default()).await;
    account.fake.set_privileges("work", &["read"]);
    let found = list(&account, &[]).await;
    let rights = found.list[0].rights;
    assert!(rights.read && !rights.add && !rights.change && !rights.delete && !rights.rename);
}

/// Some tests of the crates above start hundreds of them: what one has open goes with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_fake_server_leaves_nothing_open() {
    let fake = FakeDav::start(Manner::default()).await;
    let network = fake.network();
    let port = network.ports[&443];
    let another = fake.clone();
    drop(fake);
    let dav = another.client(Kind::Calendars).await;
    assert!(dav.homes().await.is_ok(), "a clone keeps it");
    drop((dav, another));
    // The tasks end when it is their turn.
    let is_closed = async {
        let pause = || tokio::time::sleep(Duration::from_millis(10));
        let web = ("127.0.0.1", port);
        while tokio::net::TcpStream::connect(web).await.is_ok() {
            pause().await;
        }
        while tokio::net::UdpSocket::bind(network.dns).await.is_err() {
            pause().await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(20), is_closed).await;
    assert!(waited.is_ok(), "both ports are closed");
}

/// The address the user has can be one calendar's own.
#[tokio::test(flavor = "multi_thread")]
async fn one_calendar_by_its_own_address() {
    let fake = FakeDav::start(Manner {
        is_mute: true,
        ..Manner::default()
    })
    .await;
    let service = Service::of_account(
        Kind::Calendars,
        "https://dav.example.org/calendars/ann@example.org/work/",
        false,
        Vec::new(),
    )
    .unwrap();
    let dav = fake.client_with(service, PASSWORD).await;
    let homes = dav.homes().await.unwrap();
    assert!(!homes.abilities().new_collections);
    let found = dav.collections(&homes, &[]).await.unwrap();
    assert_eq!(names(&found), ["Work"]);
    let error = dav
        .create_collection(&homes, "x", &Look::default())
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Unsupported);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_calendars_says_so() {
    let fake = FakeDav::start(Manner {
        is_mute: true,
        ..Manner::default()
    })
    .await;
    let dav = fake.client(Kind::Calendars).await;
    assert_eq!(dav.homes().await.unwrap_err(), DavError::NoHome);
    // A web page is no calendar server either, whatever its status.
    for fault in [
        Fault::body("<html><body>Welcome</body></html>"),
        Fault::Answer {
            status: 200,
            headers: Vec::new(),
            body: b"Welcome".to_vec(),
        },
        Fault::status(404),
        Fault::status(405),
    ] {
        let fake = FakeDav::start(Manner::default()).await;
        let dav = fake.client(Kind::Calendars).await;
        fake.fail("PROPFIND", "", fault, 99);
        assert_eq!(dav.homes().await.unwrap_err(), DavError::NoHome);
    }
}

/// The address leads to a page, and the usual place still names the service.
#[tokio::test(flavor = "multi_thread")]
async fn the_usual_place_is_asked_when_the_address_says_nothing() {
    let fake = FakeDav::start(Manner::default()).await;
    let service = Service::of_account(
        Kind::Calendars,
        "https://dav.example.org/nothing/",
        false,
        Vec::new(),
    );
    let dav = fake.client_with(service.unwrap(), PASSWORD).await;
    assert!(dav.homes().await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_calendar_is_gone_only_when_the_server_says_so() {
    let account = calendars(Manner::default()).await;
    account.fake.add_collection(Kind::Calendars, "home", "Home");
    let known: Vec<Href> = list(&account, &[])
        .await
        .list
        .into_iter()
        .map(|one| one.href)
        .collect();
    assert_eq!(known.len(), 2);

    account.fake.remove_collection("home");
    let found = list(&account, &known).await;
    assert_eq!(
        (names(&found), found.gone.len(), found.doubtful),
        (vec!["Work"], 1, 0)
    );

    // The list leaves one out that is there.
    account.fake.add_collection(Kind::Calendars, "home", "Home");
    let only_home = "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/calendars/ann@example.org/</D:href>\
        <D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop>\
        <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>";
    account.fake.fail("PROPFIND", "", Fault::body(only_home), 1);
    let found = list(&account, &known).await;
    assert_eq!(
        (found.list.len(), found.gone.len(), found.doubtful),
        (2, 0, 0)
    );

    // Nobody can say anything about one of them.
    account.fake.fail("PROPFIND", "", Fault::body(only_home), 1);
    account
        .fake
        .fail("PROPFIND", "/home/", Fault::status(500), 1);
    let found = list(&account, &known).await;
    assert_eq!(
        (found.list.len(), found.gone.len(), found.doubtful),
        (1, 0, 1)
    );

    // The network goes in between: no half result.
    account.fake.fail("PROPFIND", "", Fault::body(only_home), 1);
    account.fake.fail("PROPFIND", "", Fault::LostRequest, 99);
    let error = account
        .dav
        .collections(&account.homes, &known)
        .await
        .unwrap_err();
    assert!(error.is_temporary());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_list_is_no_account_without_calendars() {
    let account = calendars(Manner {
        lists_nothing: false,
        ..Manner::default()
    })
    .await;
    account.fake.behave(|manner| manner.lists_nothing = true);
    let error = account
        .dav
        .collections(&account.homes, &[])
        .await
        .unwrap_err();
    assert_eq!(error, DavError::BadAnswer(BadAnswer::Incomplete));
    // An account that has none says so with its own place in the list.
    account.fake.behave(|manner| manner.lists_nothing = false);
    account.fake.remove_collection("work");
    assert_eq!(list(&account, &[]).await.list, []);
}

#[tokio::test(flavor = "multi_thread")]
async fn making_one_twice_makes_one() {
    let accidents = [
        None,
        Some(Fault::LostRequest),
        Some(Fault::LostAnswer),
        Some(Fault::Cut(5)),
        Some(Fault::Late(Duration::from_secs(8))),
        Some(Fault::status(500)),
    ];
    for kind in [Kind::Calendars, Kind::Contacts] {
        for accident in &accidents {
            let account = account(kind, Manner::default()).await;
            let method = match kind {
                Kind::Calendars => "MKCALENDAR",
                Kind::Contacts => "MKCOL",
            };
            if let Some(fault) = accident {
                account.fake.fail(method, "", fault.clone(), 1);
            }
            let wished = look("A & B <c>", "#0082c9");
            let make = || {
                account
                    .dav
                    .create_collection(&account.homes, "new-1", &wished)
            };
            // As the core does it: again while nobody knows or the server had a bad moment.
            let new = match make().await {
                Err(error) if error.is_temporary() => make().await,
                other => other,
            }
            .unwrap();
            assert_eq!(new.name, "A & B <c>", "{accident:?}");
            if kind == Kind::Calendars {
                assert_eq!(new.colour.as_deref(), Some("#0082c9"));
            }
            assert_eq!(list(&account, &[]).await.list.len(), 2, "{accident:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_makes_none_says_why() {
    let account = calendars(Manner::default()).await;
    let wished = look("x", "#000000");
    let make = || {
        account
            .dav
            .create_collection(&account.homes, "new-1", &wished)
    };
    account.fake.fail("MKCALENDAR", "", Fault::status(403), 1);
    assert!(matches!(make().await.unwrap_err(), DavError::Forbidden(_)));
    account.fake.fail("MKCALENDAR", "", Fault::status(501), 1);
    assert_eq!(make().await.unwrap_err(), DavError::Unsupported);
    // Neither made nor to be looked at.
    account.fake.fail("MKCALENDAR", "", Fault::LostAnswer, 1);
    account
        .fake
        .fail("PROPFIND", "new-1", Fault::status(500), 1);
    assert_eq!(make().await.unwrap_err(), DavError::OutcomeUnknown);
    assert_eq!(make().await.unwrap().name, "x");
}

#[tokio::test(flavor = "multi_thread")]
async fn renaming_and_recolouring() {
    let account = calendars(Manner::default()).await;
    let changed = account
        .dav
        .change_collection(&account.at, &look("Büro", "#123456"))
        .await
        .unwrap();
    assert_eq!(
        (&*changed.name, changed.colour.as_deref()),
        ("Büro", Some("#123456"))
    );
    // Only one of them.
    let only = Look {
        name: Some("Two".into()),
        colour: None,
    };
    let changed = account
        .dav
        .change_collection(&account.at, &only)
        .await
        .unwrap();
    assert_eq!(
        (&*changed.name, changed.colour.as_deref()),
        ("Two", Some("#123456"))
    );
    // Nothing to change is no request that changes.
    account.fake.clear_requests();
    account
        .dav
        .change_collection(&account.at, &Look::default())
        .await
        .unwrap();
    assert_eq!(account.fake.count("PROPPATCH"), 0);
    // The answer is lost, and it is done all the same.
    account.fake.fail("PROPPATCH", "", Fault::LostAnswer, 1);
    let changed = account
        .dav
        .change_collection(&account.at, &look("Three", "#000000"))
        .await
        .unwrap();
    assert_eq!(changed.name, "Three");
    // Refused inside an answer that is a success from the outside.
    let refused = "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/calendars/ann@example.org/work/</D:href>\
        <D:propstat><D:prop><D:displayname/></D:prop><D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>\
        </D:response></D:multistatus>";
    account.fake.fail("PROPPATCH", "", Fault::body(refused), 1);
    let error = account
        .dav
        .change_collection(&account.at, &only)
        .await
        .unwrap_err();
    assert!(matches!(error, DavError::Forbidden(_)), "{error:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_one() {
    for fault in [
        None,
        Some(Fault::LostAnswer),
        Some(Fault::LostRequest),
        Some(Fault::status(500)),
    ] {
        let account = calendars(Manner::default()).await;
        if let Some(fault) = &fault {
            account.fake.fail("DELETE", "", fault.clone(), 1);
        }
        let delete = || account.dav.delete_collection(&account.at);
        match delete().await {
            Err(error) if error.is_temporary() => delete().await.unwrap(),
            other => other.unwrap(),
        }
        assert_eq!(list(&account, &[]).await.list, [], "{fault:?}");
        // It is gone, whoever deleted it.
        delete().await.unwrap();
    }
    let account = calendars(Manner::default()).await;
    account.fake.fail("DELETE", "", Fault::status(403), 1);
    let error = account
        .dav
        .delete_collection(&account.at)
        .await
        .unwrap_err();
    assert!(matches!(error, DavError::Forbidden(_)));
    // Some of what was in it stayed.
    account.fake.fail(
        "DELETE",
        "",
        Fault::body("<D:multistatus xmlns:D=\"DAV:\"/>"),
        1,
    );
    let error = account
        .dav
        .delete_collection(&account.at)
        .await
        .unwrap_err();
    assert!(matches!(error, DavError::Forbidden(_)));
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_when_others_are_free_tells_nobody() {
    let account = calendars(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    account
        .fake
        .set_busy("ben@example.com", "20261215T090000Z/PT1H");
    let people = [
        Address::mailbox("cem@example.com"),
        Address::mailbox("Ben@example.com"),
    ];
    let time = |text: &str| text.parse::<jiff::Timestamp>().unwrap();
    let span = (time("2026-12-15T00:00:00Z"), time("2026-12-16T00:00:00Z"));
    let ask = |people: Vec<Address>| {
        let account = &account;
        async move {
            account
                .dav
                .free_busy(
                    &account.homes,
                    &people,
                    span,
                    "q-1",
                    time("2026-12-10T00:00:00Z"),
                )
                .await
        }
    };
    let found = ask(people.to_vec()).await.unwrap();
    assert_eq!(found.len(), 2);
    // Nothing known is not "free".
    assert!(found[0].times.is_none());
    assert!(found[1].times.is_some());
    assert!(found[1].who.is_same(&people[1]));
    assert_eq!(account.fake.told(), [""; 0]);
    assert_eq!(account.fake.names("work"), [""; 0]);

    account.fake.clear_requests();
    assert!(ask(Vec::new()).await.unwrap().is_empty());
    assert_eq!(account.fake.requests(), []);
    let many = (0..101)
        .map(|number| Address::mailbox(&format!("p{number}@example.com")))
        .collect();
    assert_eq!(ask(many).await.unwrap_err(), DavError::Unsupported);
    account.fake.fail("POST", "", Fault::status(403), 1);
    assert!(matches!(
        ask(people.to_vec()).await.unwrap_err(),
        DavError::Forbidden(_)
    ));

    // A server that sends nothing can't be asked.
    let silent = calendars(Manner::default()).await;
    let error = silent
        .dav
        .free_busy(&silent.homes, &people, span, "q-1", span.0)
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Unsupported);
}
