//! The client against real servers on this computer. Not run by default:
//!
//! ```sh
//! sh crates/dav/tests/servers/run.sh
//! ```
//!
//! The script starts Radicale, Cyrus and Nextcloud one after the other and runs these tests against each. The end has
//! to be the same whatever the server can do.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "what a server can do is worth seeing when it is run by hand"
)]

mod common;

use common::{elsewhere, event, saved, summary, with};
use my_mail_dav::fake::real;
use my_mail_dav::{
    CardVersions, Changes, Collection, Dav, DavError, Deleted, Entry, Fetched, File, Finder,
    Following, Found, Homes, Invitations, Kind, Known, Limits, Look, Mark, Outcome, Service, Split,
    Telling, Told, name_for,
};
use my_mail_ical::{Address, Calendar, CardVersion, Contact};
use my_mail_net::Credential;

const REASON: &str = "needs a server on this computer: tests/servers/run.sh";

fn set(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name}: {REASON}"))
}

struct Server {
    which: String,
    dav: Dav,
    homes: Homes,
}

async fn service(kind: Kind) -> (my_mail_dav::TestNetwork, Service) {
    let network = real(set("MY_MAIL_DAV_PORT").parse().unwrap()).await;
    let finder = Finder::for_tests(network.clone()).await.unwrap();
    // Only the name, as a user types it.
    let found = finder.typed(kind, "dav.example.org").await.unwrap();
    let Found::Ready(service) = found else {
        panic!("the user typed it: {found:?}");
    };
    (network, service)
}

async fn server(kind: Kind) -> Server {
    server_as(kind, &set("MY_MAIL_DAV_USER")).await
}

async fn server_as(kind: Kind, user: &str) -> Server {
    let (network, service) = service(kind).await;
    println!("{kind:?} at {}", service.base());
    let credential = Credential::password(user, set("MY_MAIL_DAV_PASSWORD").into()).unwrap();
    let dav = Dav::for_tests(network, service, credential, Limits::default())
        .await
        .unwrap();
    let homes = dav.homes().await.unwrap();
    println!("{:?}", homes.abilities());
    Server {
        which: set("MY_MAIL_DAV"),
        dav,
        homes,
    }
}

impl Server {
    /// A new one, unlike any other.
    async fn make(&self, name: &str) -> Collection {
        let last = uuid::Uuid::new_v4().to_string();
        let look = Look {
            name: Some(name.to_owned()),
            colour: Some("#0082c9".to_owned()),
        };
        let made = self
            .dav
            .create_collection(&self.homes, &last, &look)
            .await
            .unwrap();
        // As after a lost answer.
        let again = self
            .dav
            .create_collection(&self.homes, &last, &look)
            .await
            .unwrap();
        assert_eq!(made.href, again.href);
        assert_eq!(made.name, name);
        made
    }

    async fn list(&self) -> Vec<Collection> {
        self.dav.collections(&self.homes, &[]).await.unwrap().list
    }

    /// The titles of the meetings the test made, as this user has them, and whether they were called off. Servers put examples
    /// and birthdays beside them.
    async fn meetings(&self) -> Vec<String> {
        let mut titles = Vec::new();
        for at in self.list().await {
            let changes = self.dav.changes(&at, None, &Known::new()).await.unwrap();
            let fetched = self
                .dav
                .fetch::<Calendar>(&at, &changes.changed, &[], jiff::Timestamp::now())
                .await;
            let items = fetched.unwrap().items;
            for item in items
                .iter()
                .filter(|item| item.uid().starts_with("meeting") || item.uid() == "quiet")
            {
                let is_off = item.to_text().contains("STATUS:CANCELLED");
                let end = if is_off { ", called off" } else { "" };
                titles.push(format!("{}{end}", summary(&item.file)));
            }
        }
        titles
    }

    async fn round<F: File>(
        &self,
        at: &Collection,
        known: &mut Known,
        mark: &mut Option<Mark>,
    ) -> (Changes, Fetched<F>) {
        let changes = self.dav.changes(at, mark.as_ref(), known).await.unwrap();
        assert_eq!(changes.doubtful, 0);
        let fetched = self
            .dav
            .fetch::<F>(at, &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap();
        assert_eq!(fetched.unreadable, []);
        for item in &fetched.items {
            known.insert(item.href.clone(), item.listed().map(str::to_owned));
        }
        for href in &changes.gone {
            known.remove(href);
        }
        mark.clone_from(&changes.mark);
        assert!(mark.is_some());
        (changes, fetched)
    }

    async fn create<F: File>(&self, at: &Collection, id: &str, file: &F) -> my_mail_dav::Item<F> {
        let name = name_for::<F>(id);
        let create = || {
            self.dav
                .create(&self.homes, at, &name, file, Telling::Nobody)
        };
        let first = saved(create().await.unwrap()).item;
        // The same call again, as after a crash, makes no second one.
        let again = saved(create().await.unwrap()).item;
        assert_eq!(first.href, again.href);
        again
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
async fn a_wrong_password_is_refused() {
    let (network, service) = service(Kind::Calendars).await;
    let user = set("MY_MAIL_DAV_USER");
    // The Cyrus of the tests takes every password but this one.
    let credential = Credential::password(&user, "bad".into()).unwrap();
    let dav = Dav::for_tests(network, service, credential, Limits::default())
        .await
        .unwrap();
    assert_eq!(dav.homes().await.unwrap_err(), DavError::SignInRefused);
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
async fn calendars_themselves() {
    let server = server(Kind::Calendars).await;
    let abilities = server.homes.abilities();
    let by_server = server.which != "radicale";
    assert_eq!(abilities.invitations == Invitations::ByServer, by_server);
    assert_eq!(abilities.free_busy, by_server);
    let before = server.list().await;
    println!("{before:?}");
    let made = server.make("Caf\u{e9} & <Work>").await;
    assert_eq!(made.colour.as_deref(), Some("#0082c9"));
    assert_eq!(made.following(), Following::Changes);
    assert!(made.takes_events && made.rights.add && made.rights.change && made.rights.delete);
    assert_eq!(server.list().await.len(), before.len() + 1);
    let look = Look {
        name: Some("Two".into()),
        colour: Some("#ff2968".into()),
    };
    let changed = server.dav.change_collection(&made, &look).await.unwrap();
    assert_eq!(
        (&*changed.name, changed.colour.as_deref()),
        ("Two", Some("#ff2968"))
    );
    server.dav.delete_collection(&made).await.unwrap();
    server.dav.delete_collection(&made).await.unwrap();
    let after = server
        .dav
        .collections(&server.homes, std::slice::from_ref(&made.href))
        .await
        .unwrap();
    assert_eq!((after.list.len(), after.gone.len()), (before.len(), 1));
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
#[allow(clippy::too_many_lines, reason = "one story, each step on the last")]
async fn events_from_the_first_to_the_last() {
    let server = server(Kind::Calendars).await;
    let at = server.make("Events").await;
    let (mut known, mut mark) = (Known::new(), None);
    let (changes, _) = server.round::<Calendar>(&at, &mut known, &mut mark).await;
    assert_eq!(changes.changed, []);

    // Letters of every kind, a long line, and a property nobody knows.
    let long = "Gr\u{fc}\u{df}e, \u{65e5}\u{672c}; ".repeat(20) + "end";
    let first = server
        .create(&at, "a", &event("a", "X-MY-OWN:kept\r\nSUMMARY:One\r\n"))
        .await;
    let second = with(&first, |event| event.set_summary(&long));
    let change = |item, file| {
        let (server, at) = (&server, &at);
        async move {
            server
                .dav
                .change(&server.homes, at, item, file, Telling::Nobody)
                .await
        }
    };
    let newest = saved(change(&first, &second).await.unwrap()).item;
    assert_eq!(summary(&newest.file), long);
    assert!(newest.file.to_text().contains("X-MY-OWN:kept"));

    // Somebody still has the first and changes that: refused, and the newer one shown.
    let theirs = with(&first, |event| event.set_summary("Theirs"));
    let newer = elsewhere(change(&first, &theirs).await.unwrap());
    assert_eq!(summary(&newer.file), long);
    // The same change once more is no second one.
    saved(change(&first, &second).await.unwrap());

    let (changes, fetched) = server.round::<Calendar>(&at, &mut known, &mut mark).await;
    assert_eq!((changes.changed.len(), fetched.items.len()), (1, 1));
    let (changes, _) = server.round::<Calendar>(&at, &mut known, &mut mark).await;
    assert!(changes.changed.is_empty() && changes.gone.is_empty());

    // A name that is taken is somebody else's.
    let outcome = server
        .dav
        .create(
            &server.homes,
            &at,
            "a.ics",
            &event("other", "SUMMARY:Other\r\n"),
            Telling::Nobody,
        )
        .await;
    assert!(
        matches!(outcome, Ok(Outcome::ChangedElsewhere(_))),
        "{outcome:?}"
    );

    // Many, in portions; one goes and one changes meanwhile.
    for number in 0..70 {
        let id = format!("n{number}");
        let name = name_for::<Calendar>(&id);
        saved(
            server
                .dav
                .create(
                    &server.homes,
                    &at,
                    &name,
                    &event(&id, "SUMMARY:Many\r\n"),
                    Telling::Nobody,
                )
                .await
                .unwrap(),
        );
    }
    let (_, fetched) = server.round::<Calendar>(&at, &mut known, &mut mark).await;
    assert_eq!(fetched.items.len(), 70);
    let deleted = server
        .dav
        .delete(&server.homes, &fetched.items[0], Telling::Nobody)
        .await;
    assert!(
        matches!(deleted, Ok(Deleted::Done(Told::Nobody))),
        "{deleted:?}"
    );
    // Again: it is gone, as wished.
    let deleted = server
        .dav
        .delete(&server.homes, &fetched.items[0], Telling::Nobody)
        .await;
    assert!(matches!(deleted, Ok(Deleted::Done(_))), "{deleted:?}");
    // One that somebody changed is not deleted.
    let deleted = server
        .dav
        .delete(&server.homes, &first, Telling::Nobody)
        .await;
    assert!(
        matches!(deleted, Ok(Deleted::ChangedElsewhere(_))),
        "{deleted:?}"
    );
    let (changes, _) = server.round::<Calendar>(&at, &mut known, &mut mark).await;
    assert_eq!((changes.changed.len(), changes.gone.len()), (0, 1));

    // A mark the server doesn't know: the whole list, and the same end.
    let mut strange = Some(Mark::Changes("http://example.org/ns/sync/none".into()));
    let (changes, _) = server
        .round::<Calendar>(&at, &mut known, &mut strange)
        .await;
    assert_eq!((changes.changed.len(), changes.gone.len()), (0, 0));
    // Without anything known, everything.
    let (changes, _) = server
        .round::<Calendar>(&at, &mut Known::new(), &mut None)
        .await;
    assert_eq!(changes.changed.len(), 70);

    // One that is not there any more, among others.
    let mut entries: Vec<Entry> = changes.changed.into_iter().take(3).collect();
    entries.push(Entry {
        href: fetched.items[0].href.clone(),
        listed: None,
    });
    let some = server
        .dav
        .fetch::<Calendar>(&at, &entries, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!((some.items.len(), some.gone.len()), (3, 1));
    server.dav.delete_collection(&at).await.unwrap();
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
async fn moving_and_splitting() {
    let server = server(Kind::Calendars).await;
    let (from, to) = (server.make("From").await, server.make("To").await);
    let item = server
        .create(
            &from,
            "a",
            &event("a", "SUMMARY:One\r\nRRULE:FREQ=DAILY;COUNT=6\r\n"),
        )
        .await;
    let relocate = || server.dav.move_to(&server.homes, &item, &to, "moved.ics");
    let there = saved(relocate().await.unwrap()).item;
    assert_eq!(there.uid(), "a");
    // Again, as after a lost answer.
    assert_eq!(saved(relocate().await.unwrap()).item.href, there.href);
    let count = async |at: &Collection| {
        let changes = server.dav.changes(at, None, &Known::new()).await.unwrap();
        changes.changed.len()
    };
    assert_eq!((count(&from).await, count(&to).await), (0, 1));

    let zone = jiff::tz::TimeZone::UTC;
    let series = &there.file.series[0];
    let window = my_mail_ical::Window {
        from: "2026-12-01T00:00:00Z".parse().unwrap(),
        until: "2027-01-01T00:00:00Z".parse().unwrap(),
        zone: zone.clone(),
        most: 10,
    };
    let third = series.expand(&window).instances[2].id;
    let now = "2026-12-10T08:00:00Z".parse().unwrap();
    let (before, after) = series.split_at(third, "b", now, &zone).unwrap();
    let (before, after) = (before.to_calendar(), after.to_calendar());
    for _ in 0..2 {
        let split = server
            .dav
            .split(
                &server.homes,
                &to,
                &there,
                &before,
                &after,
                "b.ics",
                Telling::Nobody,
            )
            .await
            .unwrap();
        assert!(matches!(split, Split::Done { .. }), "{split:?}");
        assert_eq!(count(&to).await, 2);
    }
    for at in [&from, &to] {
        server.dav.delete_collection(at).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
async fn meetings_tell_only_who_should_hear() {
    let server = server(Kind::Calendars).await;
    let at = server.make("Meetings").await;
    let own = server.homes.addresses().iter().find_map(Address::email);
    println!("addresses: {}", server.homes.addresses().len());
    let is_known = own.is_some();
    let me = own.unwrap_or_else(|| "ann@example.org".into());
    let meeting = |id: &str| {
        event(
            id,
            &format!(
                "SUMMARY:Plan\r\nORGANIZER:mailto:{me}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:{me}\r\n\
                 ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:ben@example.org\r\n"
            ),
        )
    };
    let create = async |id: &str, telling| {
        let (name, meeting) = (name_for::<Calendar>(id), meeting(id));
        let made = server
            .dav
            .create(&server.homes, &at, &name, &meeting, telling);
        saved(made.await.unwrap())
    };
    // Whoever is invited has an account there as well, at a server that tells people.
    let ben = match std::env::var("MY_MAIL_DAV_OTHER") {
        Ok(user) => Some(server_as(Kind::Calendars, &user).await),
        Err(_) => None,
    };
    let heard = async |expected: &[&str]| {
        if let Some(ben) = &ben {
            assert_eq!(ben.meetings().await, expected);
        }
    };
    // An import: nobody hears of it.
    let quiet = create("quiet", Telling::Nobody).await;
    assert_eq!(quiet.told, Told::Nobody);
    heard(&[]).await;
    let told = create("meeting", Telling::People).await;
    println!("{:?}", told.told);
    if server.homes.abilities().invitations == Invitations::ByServer && is_known {
        assert!(matches!(told.told, Told::ByServer { .. }));
        heard(&["Plan"]).await;
        let change = async |lines: &str, telling| {
            let item = &told.item;
            let text = item.to_text().replace("SUMMARY:Plan\r\n", lines);
            let file = Calendar::read(text.as_bytes()).unwrap();
            let change = server.dav.change(&server.homes, &at, item, &file, telling);
            change.await
        };
        let refused = change("SUMMARY:Other\r\n", Telling::Nobody).await;
        assert_eq!(refused.unwrap_err(), DavError::WouldTell);
        heard(&["Plan"]).await;
        let own = saved(change("SUMMARY:Other\r\n", Telling::People).await.unwrap()).item;
        heard(&["Other"]).await;
        let delete = async |telling| server.dav.delete(&server.homes, &own, telling).await;
        assert_eq!(
            delete(Telling::Nobody).await.unwrap_err(),
            DavError::WouldTell
        );
        heard(&["Other"]).await;
        delete(Telling::People).await.unwrap();
        heard(&["Other, called off"]).await;
    } else {
        assert_eq!(told.told, Told::ByMail);
    }
    if server.homes.abilities().free_busy {
        let span = (
            "2026-12-15T00:00:00Z".parse().unwrap(),
            "2026-12-16T00:00:00Z".parse().unwrap(),
        );
        let people = [
            Address::mailbox(&me),
            Address::mailbox("nobody@example.com"),
        ];
        let id = uuid::Uuid::new_v4().to_string();
        let found = server
            .dav
            .free_busy(&server.homes, &people, span, &id, span.0)
            .await
            .unwrap();
        println!(
            "known: {:?}",
            found
                .iter()
                .map(|one| one.times.is_some())
                .collect::<Vec<_>>()
        );
        assert_eq!(found.len(), 2);
        assert!(found[1].times.is_none(), "nobody knows them");
    }
    server.dav.delete_collection(&at).await.unwrap();
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers/run.sh"]
async fn contacts_from_the_first_to_the_last() {
    let server = server(Kind::Contacts).await;
    println!("{:?}", server.list().await);
    let at = server.make("People").await;
    println!("{:?}", at.card_versions);
    let CardVersions { v4, .. } = at.card_versions;
    let (mut known, mut mark) = (Known::new(), None);
    server.round::<Contact>(&at, &mut known, &mut mark).await;
    for version in [CardVersion::V3, CardVersion::V4] {
        if version == CardVersion::V4 && !v4 {
            continue;
        }
        let id = format!("c-{version:?}").to_lowercase();
        let mut card = Contact::new(&id, version);
        card.set_note("Gr\u{fc}\u{df}e; one, two");
        let item = server.create(&at, &id, &card).await;
        let mut second = item.file.clone();
        second.set_note("two");
        let change = |file: Contact| {
            let (server, at, item) = (&server, &at, &item);
            async move {
                server
                    .dav
                    .change(&server.homes, at, item, &file, Telling::Nobody)
                    .await
                    .unwrap()
            }
        };
        let newest = saved(change(second).await).item;
        assert_eq!(newest.file.note(), "two");
        let mut third = item.file.clone();
        third.set_note("three");
        assert_eq!(elsewhere(change(third).await).file.note(), "two");
        let (changes, fetched) = server.round::<Contact>(&at, &mut known, &mut mark).await;
        assert_eq!((changes.changed.len(), fetched.items.len()), (1, 1));
        assert_eq!(fetched.items[0].file.note(), "two");
        // Where 4.0 is kept everything is asked for in it, so that nothing is left out for the older one.
        let read = if v4 { CardVersion::V4 } else { version };
        assert_eq!(fetched.items[0].file.version(), read);
        let deleted = server
            .dav
            .delete(&server.homes, &newest, Telling::Nobody)
            .await;
        assert!(matches!(deleted, Ok(Deleted::Done(_))), "{deleted:?}");
        let (changes, _) = server.round::<Contact>(&at, &mut known, &mut mark).await;
        assert_eq!((changes.changed.len(), changes.gone.len()), (0, 1));
    }
    server.dav.delete_collection(&at).await.unwrap();
}
