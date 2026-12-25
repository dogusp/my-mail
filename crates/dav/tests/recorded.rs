//! Whole conversations with providers nobody can test against without an account: from the first question to the events.
//!
//! **The answers are written by hand**, after the standards, what the makers of the servers and of other programs say
//! about them, and the answers of the three servers `tests/servers.rs` runs against. Nothing in them was recorded at a
//! provider, and every name is made up. What a real account answers is for the live tests to show.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test ends where something is not as it should be"
)]

mod common;

use my_mail_dav::fake::{FakeDav, Fault, Manner, PASSWORD};
use my_mail_dav::{Collection, Dav, Homes, Invitations, Kind, Known, Service};
use my_mail_ical::{Address, Calendar, Contact};

const HERE: [u8; 4] = [127, 0, 0, 1];
const XML: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";

/// A provider: `method, part of the path, body` in the order in which they are looked through.
struct Provider {
    base: &'static str,
    hosts: &'static [&'static str],
    kind: Kind,
    answers: Vec<(&'static str, &'static str, String)>,
}

impl Provider {
    async fn sign_in(&self) -> (FakeDav, Dav, Homes) {
        let fake = FakeDav::start(Manner::default()).await;
        for host in self.hosts {
            fake.host(host, HERE);
        }
        for (method, path, body) in &self.answers {
            fake.fail(
                method,
                path,
                Fault::body(format!("{XML}{body}")),
                usize::MAX,
            );
        }
        let service = Service::of_account(self.kind, self.base, true, Vec::new()).unwrap();
        let dav = fake.client_with(service, PASSWORD).await;
        let homes = dav.homes().await.unwrap();
        (fake, dav, homes)
    }
}

/// What the user would see of each: name, colour, what may be done, whether events go in.
fn shown(list: &[my_mail_dav::Collection]) -> Vec<(&str, Option<&str>, &'static str, bool)> {
    list.iter()
        .map(|one| {
            let rights = match (one.rights.add, one.is_subscribed) {
                (_, true) => "copy",
                (true, _) => "write",
                (false, _) => "read",
            };
            (&*one.name, one.colour.as_deref(), rights, one.takes_events)
        })
        .collect()
}

fn ics(uid: &str, title: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\n\
         DTSTAMP:20261201T000000Z\r\nDTSTART:20261215T090000Z\r\nDTEND:20261215T100000Z\r\nSUMMARY:{title}\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// The answer with the last thing in it once more, called `two` where it was `one`: a server is asked for several at once.
fn with_two(answer: &str, response: &str) -> String {
    let end = format!("</{response}>");
    let from = answer.rfind(&format!("<{response}>")).unwrap();
    let to = answer.rfind(&end).unwrap() + end.len();
    let two = answer[from..to]
        .replace("one.ics", "two.ics")
        .replace("UID:one", "UID:two");
    format!("{}{two}{}", &answer[..to], &answer[to..])
}

/// One round over a calendar: how many changed, how many are gone, the titles.
async fn round(dav: &Dav, at: &my_mail_dav::Collection) -> (usize, usize, Vec<String>) {
    let changes = dav.changes(at, None, &Known::new()).await.unwrap();
    let fetched = dav
        .fetch::<Calendar>(at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!(fetched.unreadable, []);
    let titles = fetched
        .items
        .iter()
        .map(|item| common::summary(&item.file).clone())
        .collect();
    (changes.changed.len(), changes.gone.len(), titles)
}

/// The calendar listed: what is gone is not in it.
const ICLOUD_HOME: &str = "<multistatus xmlns=\"DAV:\"><response><href>/1000000001/calendars/home/</href><propstat><prop><resourcetype>\
                 <collection/><calendar xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response><response>\
                 <href>/1000000001/calendars/home/a%40b.ics</href><propstat><prop><getetag>\"mirtagp1\"</getetag></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>";

/// The answers have the default namespace, the home is at a numbered host with its port, colours have eight digits, and
/// the home also holds lists of tasks, an inbox and an outbox.
#[tokio::test(flavor = "multi_thread")]
async fn icloud_calendars() {
    let icloud = Provider {
        base: "https://caldav.icloud.com/",
        hosts: &["caldav.icloud.com", "p42-caldav.icloud.com"],
        kind: Kind::Calendars,
        answers: vec![
            (
                "PROPFIND",
                "/1000000001/principal/",
                "<multistatus xmlns=\"DAV:\"><response><href>/1000000001/principal/</href><propstat><prop>\
                 <calendar-home-set xmlns=\"urn:ietf:params:xml:ns:caldav\"><href xmlns=\"DAV:\">\
                 https://p42-caldav.icloud.com:443/1000000001/calendars/</href></calendar-home-set>\
                 <calendar-user-address-set xmlns=\"urn:ietf:params:xml:ns:caldav\">\
                 <href preferred=\"1\" xmlns=\"DAV:\">mailto:ann@example.org</href>\
                 <href xmlns=\"DAV:\">/1000000001/principal/</href><href xmlns=\"DAV:\">urn:uuid:1000000001</href>\
                 </calendar-user-address-set></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                    .into(),
            ),
            ("PROPFIND", "/1000000001/calendars/home/", ICLOUD_HOME.into()),
            (
                "PROPFIND",
                "/1000000001/calendars/",
                "<multistatus xmlns=\"DAV:\">\
                 <response><href>/1000000001/calendars/</href><propstat><prop><displayname>Ann</displayname>\
                 <resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/calendars/home/</href><propstat><prop><displayname>Home</displayname>\
                 <resourcetype><collection/><calendar xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype>\
                 <calendar-color xmlns=\"http://apple.com/ns/ical/\" symbolic-color=\"red\">#FF2968FF</calendar-color>\
                 <supported-calendar-component-set xmlns=\"urn:ietf:params:xml:ns:caldav\"><comp name=\"VEVENT\"/>\
                 </supported-calendar-component-set><current-user-privilege-set><privilege><all/></privilege>\
                 <privilege><read/></privilege><privilege><write/></privilege></current-user-privilege-set>\
                 <sync-token>HwoQEgwAAAA</sync-token><getctag xmlns=\"http://calendarserver.org/ns/\">HwoQEgwAAAA</getctag>\
                 <supported-report-set><supported-report><report><sync-collection/></report></supported-report>\
                 </supported-report-set></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/calendars/tasks/</href><propstat><prop><displayname>Reminders</displayname>\
                 <resourcetype><collection/><calendar xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype>\
                 <supported-calendar-component-set xmlns=\"urn:ietf:params:xml:ns:caldav\"><comp name=\"VTODO\"/>\
                 </supported-calendar-component-set></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/calendars/inbox/</href><propstat><prop><resourcetype><collection/>\
                 <schedule-inbox xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/calendars/outbox/</href><propstat><prop><resourcetype><collection/>\
                 <schedule-outbox xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                    .into(),
            ),
            (
                "PROPFIND",
                "/",
                "<multistatus xmlns=\"DAV:\"><response><href>/</href><propstat><prop><current-user-principal>\
                 <href>/1000000001/principal/</href></current-user-principal></prop><status>HTTP/1.1 200 OK</status>\
                 </propstat><propstat><prop><resourcetype/></prop><status>HTTP/1.1 404 Not Found</status></propstat>\
                 </response></multistatus>"
                    .into(),
            ),
        ],
    };
    let (fake, dav, homes) = icloud.sign_in().await;
    let is_ann = |own: &Address| own.is_same(&Address::mailbox("ann@example.org"));
    assert!(homes.addresses().iter().any(is_ann));
    let list = dav.collections(&homes, &[]).await.unwrap();
    assert_eq!((list.doubtful, list.gone.len()), (0, 0));
    assert_eq!(
        shown(&list.list),
        [
            ("Home", Some("#ff2968"), "write", true),
            ("Reminders", None, "write", false)
        ]
    );
    // Its events are at the numbered host, and are asked for there with the password.
    fake.fail(
        "REPORT",
        "/home/",
        Fault::body(format!(
            "{XML}<multistatus xmlns=\"DAV:\"><response><href>/1000000001/calendars/home/a%40b.ics</href><propstat><prop>\
             <getetag>\"mirtagp1\"</getetag><calendar-data xmlns=\"urn:ietf:params:xml:ns:caldav\"><![CDATA[{}]]>\
             </calendar-data></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
             <response><href>/1000000001/calendars/home/gone.ics</href><status>HTTP/1.1 404 Not Found</status></response>\
             </multistatus>",
            ics("a@b", "One & two")
        )),
        usize::MAX,
    );
    let entries = ["a@b.ics", "gone.ics"].map(|name| my_mail_dav::Entry {
        href: format!("https://p42-caldav.icloud.com/1000000001/calendars/home/{name}")
            .parse()
            .unwrap(),
        listed: None,
    });
    let fetched = dav
        .fetch::<Calendar>(&list.list[0], &entries, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!((fetched.items.len(), fetched.gone.len()), (1, 1));
    assert_eq!(common::summary(&fetched.items[0].file), "One & two");
    assert_eq!(fetched.items[0].version(), Some("\"mirtagp1\""));
    assert!(fake.requests().iter().all(|request| {
        request.host.ends_with("caldav.icloud.com") && request.header("authorization").is_some()
    }));
}

/// One address book with one group, at another numbered host. Nothing says which vCard: then it is 3.0.
#[tokio::test(flavor = "multi_thread")]
async fn icloud_contacts() {
    let icloud = Provider {
        base: "https://contacts.icloud.com/",
        hosts: &["contacts.icloud.com", "p42-contacts.icloud.com"],
        kind: Kind::Contacts,
        answers: vec![
            (
                "REPORT",
                "/card/",
                "<multistatus xmlns=\"DAV:\">\
                 <response><href>/1000000001/carddavhome/card/ann.vcf</href><propstat><prop><getetag>\"C=1@U=2\"</getetag>\
                 <address-data xmlns=\"urn:ietf:params:xml:ns:carddav\">BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ann\r\n\
                 N:Example;Ben;;;\r\nFN:Ben Example\r\nitem1.TEL;type=pref:+1 555 0100\r\nitem1.X-ABLabel:_$!&lt;Home&gt;!$_\r\n\
                 END:VCARD\r\n</address-data></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/carddavhome/card/group.vcf</href><propstat><prop><getetag>\"C=3@U=4\"</getetag>\
                 <address-data xmlns=\"urn:ietf:params:xml:ns:carddav\">BEGIN:VCARD\r\nVERSION:3.0\r\nUID:group\r\n\
                 N:Friends\r\nFN:Friends\r\nX-ADDRESSBOOKSERVER-KIND:group\r\n\
                 X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:ann\r\nEND:VCARD\r\n</address-data></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                    .into(),
            ),
            (
                "PROPFIND",
                "/1000000001/principal/",
                "<multistatus xmlns=\"DAV:\"><response><href>/1000000001/principal/</href><propstat><prop>\
                 <addressbook-home-set xmlns=\"urn:ietf:params:xml:ns:carddav\"><href xmlns=\"DAV:\">\
                 https://p42-contacts.icloud.com:443/1000000001/carddavhome/</href></addressbook-home-set></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                    .into(),
            ),
            (
                "PROPFIND",
                "/carddavhome/",
                "<multistatus xmlns=\"DAV:\"><response><href>/1000000001/carddavhome/</href><propstat><prop>\
                 <resourcetype><collection/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                 <response><href>/1000000001/carddavhome/card/</href><propstat><prop><resourcetype><collection/>\
                 <addressbook xmlns=\"urn:ietf:params:xml:ns:carddav\"/></resourcetype>\
                 <max-resource-size xmlns=\"urn:ietf:params:xml:ns:carddav\">262144</max-resource-size></prop>\
                 <status>HTTP/1.1 200 OK</status></propstat><propstat><prop><displayname/></prop>\
                 <status>HTTP/1.1 404 Not Found</status></propstat></response></multistatus>"
                    .into(),
            ),
            (
                "PROPFIND",
                "/",
                "<multistatus xmlns=\"DAV:\"><response><href>/</href><propstat><prop><current-user-principal>\
                 <href>/1000000001/principal/</href></current-user-principal></prop><status>HTTP/1.1 200 OK</status>\
                 </propstat></response></multistatus>"
                    .into(),
            ),
        ],
    };
    let (_fake, dav, homes) = icloud.sign_in().await;
    let list = dav.collections(&homes, &[]).await.unwrap().list;
    let [book] = &list[..] else {
        panic!("one address book")
    };
    assert_eq!(book.max_size, Some(262_144));
    assert!(book.card_versions.v3 && !book.card_versions.v4);
    let entries: Vec<_> = ["ann.vcf", "group.vcf"]
        .iter()
        .map(|name| my_mail_dav::Entry {
            href: format!("{}{name}", book.href.as_str()).parse().unwrap(),
            listed: None,
        })
        .collect();
    let fetched = dav
        .fetch::<Contact>(book, &entries, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    assert_eq!((fetched.items.len(), fetched.unreadable.len()), (2, 0));
    assert_eq!(fetched.items[0].file.phones().len(), 1);
    // A line nobody here knows goes back as it came.
    assert!(
        fetched.items[1]
            .to_text()
            .contains("X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:ann")
    );
}

fn list_of(prefix: &str, home: &str, inside: &str) -> String {
    format!(
        "<{prefix}:multistatus xmlns:{prefix}=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\" \
         xmlns:s=\"http://calendarserver.org/ns/\" xmlns:x=\"http://apple.com/ns/ical/\"><{prefix}:response>\
         <{prefix}:href>{home}</{prefix}:href><{prefix}:propstat><{prefix}:prop><{prefix}:resourcetype>\
         <{prefix}:collection/></{prefix}:resourcetype></{prefix}:prop><{prefix}:status>HTTP/1.1 200 OK</{prefix}:status>\
         </{prefix}:propstat></{prefix}:response>{inside}</{prefix}:multistatus>"
    )
}

fn calendar(prefix: &str, href: &str, properties: &str) -> String {
    format!(
        "<{prefix}:response><{prefix}:href>{href}</{prefix}:href><{prefix}:propstat><{prefix}:prop><{prefix}:resourcetype>\
         <{prefix}:collection/><c:calendar/></{prefix}:resourcetype>{properties}</{prefix}:prop>\
         <{prefix}:status>HTTP/1.1 200 OK</{prefix}:status></{prefix}:propstat></{prefix}:response>"
    )
}

/// The user's address is in every path, where `@` is escaped in one answer and not in the next.
#[tokio::test(flavor = "multi_thread")]
async fn fastmail() {
    let home = "/dav/calendars/user/ann@example.org/";
    let fastmail = Provider {
        base: "https://caldav.fastmail.com/",
        hosts: &["caldav.fastmail.com"],
        kind: Kind::Calendars,
        answers: vec![
            (
                "PROPFIND",
                "/dav/principals/",
                "<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:response>\
                 <D:href>/dav/principals/user/ann%40example.org/</D:href><D:propstat><D:prop><C:calendar-home-set>\
                 <D:href>/dav/calendars/user/ann@example.org/</D:href></C:calendar-home-set>\
                 <C:calendar-user-address-set><D:href>mailto:ann@example.org</D:href><D:href>mailto:ann@example.net</D:href>\
                 </C:calendar-user-address-set><C:schedule-outbox-URL>\
                 <D:href>/dav/calendars/user/ann%40example.org/Outbox/</D:href></C:schedule-outbox-URL></D:prop>\
                 <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"
                    .into(),
            ),
            (
                "PROPFIND",
                "/dav/calendars/",
                list_of(
                    "D",
                    home,
                    &(calendar(
                        "D",
                        "/dav/calendars/user/ann%40example.org/1a2b/",
                        "<D:displayname>Work</D:displayname><x:calendar-color>#3a87ad</x:calendar-color>\
                         <D:sync-token>https://cyrusimap.org/ns/sync/1-2</D:sync-token><D:supported-report-set>\
                         <D:supported-report><D:report><D:sync-collection/></D:report></D:supported-report>\
                         </D:supported-report-set><D:current-user-privilege-set><D:privilege><D:read/></D:privilege>\
                         <D:privilege><D:bind/></D:privilege><D:privilege><D:unbind/></D:privilege>\
                         <D:privilege><D:write-content/></D:privilege></D:current-user-privilege-set>",
                    ) + &calendar(
                        "D",
                        "/dav/calendars/user/ann%40example.org/shared/",
                        "<D:displayname>Ben</D:displayname><D:owner><D:href>/dav/principals/user/ben@example.org/</D:href></D:owner>\
                         <D:current-user-privilege-set><D:privilege><D:read/>\
                         </D:privilege></D:current-user-privilege-set>",
                    )),
                ),
            ),
            (
                "PROPFIND",
                "/",
                "<D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>/</D:href><D:propstat><D:prop>\
                 <D:current-user-principal><D:href>/dav/principals/user/ann@example.org/</D:href>\
                 </D:current-user-principal></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>\
                 </D:multistatus>"
                    .into(),
            ),
        ],
    };
    let (_fake, dav, homes) = fastmail.sign_in().await;
    assert_eq!(homes.addresses().len(), 2);
    let list = dav.collections(&homes, &[]).await.unwrap().list;
    let whose = |one: &Collection| one.owner.as_ref().and_then(|owner| homes.is_me(owner));
    assert_eq!(
        list.iter().map(whose).collect::<Vec<_>>(),
        [None, Some(false)]
    );
    assert_eq!(
        shown(&list),
        [
            ("Work", Some("#3a87ad"), "write", true),
            ("Ben", None, "read", true)
        ]
    );
    assert!(!list[0].rights.rename);
}

/// What `SabreDAV` answers below `root`, where Ann's calendars are in `home`.
fn sabre_answers(root: &'static str, home: &str) -> Vec<(&'static str, &'static str, String)> {
    vec![
                (
                    "REPORT",
                    "/personal/",
                    with_two(&format!(
                        "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><d:response>\
                         <d:href>{home}personal/one.ics</d:href><d:propstat><d:prop><d:getetag>&quot;aa11&quot;</d:getetag>\
                         <c:calendar-data>{}</c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>\
                         </d:response><d:sync-token>http://sabre.io/ns/sync/7</d:sync-token></d:multistatus>",
                        ics("one", "Lunch &amp; talk").replace('\r', "&#13;")
                    ), "d:response"),
                ),
                (
                    "PROPFIND",
                    "/personal/",
                    with_two(&format!(
                        "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><d:response>\
                         <d:href>{home}personal/</d:href><d:propstat><d:prop>\
                         <d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status>\
                         </d:propstat></d:response><d:response><d:href>{home}personal/one.ics</d:href><d:propstat><d:prop>\
                         <d:getetag>&quot;aa11&quot;</d:getetag><d:resourcetype/></d:prop><d:status>HTTP/1.1 200 OK</d:status>\
                         </d:propstat></d:response></d:multistatus>"
                    ), "d:response"),
                ),
                (
                    "PROPFIND",
                    "/principals/",
                    format!(
                        "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><d:response>\
                         <d:href>{root}principals/ann/</d:href><d:propstat><d:prop><c:calendar-home-set><d:href>{home}</d:href>\
                         </c:calendar-home-set><c:calendar-user-address-set><d:href>mailto:ann@example.org</d:href>\
                         <d:href>{root}principals/ann/</d:href></c:calendar-user-address-set><c:schedule-outbox-URL>\
                         <d:href>{home}outbox/</d:href></c:schedule-outbox-URL></d:prop>\
                         <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"
                    ),
                ),
                (
                    "PROPFIND",
                    "/calendars/",
                    list_of(
                        "d",
                        home,
                        &(calendar(
                            "d",
                            &format!("{home}personal/"),
                            "<d:displayname>Personal</d:displayname><x:calendar-color>#0082C9</x:calendar-color>\
                             <s:getctag>http://sabre.io/ns/sync/7</s:getctag><d:sync-token>http://sabre.io/ns/sync/7\
                             </d:sync-token><d:supported-report-set><d:supported-report><d:report><d:sync-collection/>\
                             </d:report></d:supported-report></d:supported-report-set><c:supported-calendar-component-set>\
                             <c:comp name=\"VEVENT\"/><c:comp name=\"VTODO\"/></c:supported-calendar-component-set>",
                        )
                        .replace(
                            "</d:propstat></d:response>",
                            "</d:propstat><d:propstat><d:prop><c:calendar-description/><x:calendar-order/></d:prop>\
                             <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response>",
                        ) + &format!(
                            "<d:response><d:href>{home}trashbin/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/>\
                             <n:trash-bin xmlns:n=\"http://nextcloud.com/ns\"/></d:resourcetype></d:prop>\
                             <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response><d:response>\
                             <d:href>{home}holidays/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><s:subscribed/>\
                             </d:resourcetype><d:displayname>Holidays</d:displayname></d:prop>\
                             <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                        )),
                    ),
                ),
                (
                    "PROPFIND",
                    root,
                    format!(
                        "<d:multistatus xmlns:d=\"DAV:\"><d:response><d:href>{root}</d:href><d:propstat><d:prop>\
                         <d:current-user-principal><d:href>{root}principals/ann/</d:href></d:current-user-principal></d:prop>\
                         <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"
                    ),
                ),
            ]
}

/// `SabreDAV`: what is not known comes in a second part with `404`, versions are quoted with `&quot;`, and the home also has a
/// bin and calendars from elsewhere. Baïkal asks for a digest, which `tests/signing_in.rs` covers.
#[tokio::test(flavor = "multi_thread")]
async fn nextcloud_and_baikal() {
    for (base, root, home) in [
        (
            "https://dav.example.org/remote.php/dav/",
            "/remote.php/dav/",
            "/remote.php/dav/calendars/ann/",
        ),
        (
            "https://dav.example.org/dav.php/",
            "/dav.php/",
            "/dav.php/calendars/ann/",
        ),
    ] {
        let sabre = Provider {
            base,
            hosts: &[],
            kind: Kind::Calendars,
            answers: sabre_answers(root, home),
        };
        let (_fake, dav, homes) = sabre.sign_in().await;
        assert_eq!(homes.addresses().len(), 2);
        let list = dav.collections(&homes, &[]).await.unwrap();
        assert_eq!(list.doubtful, 0);
        assert_eq!(
            shown(&list.list)[0],
            ("Personal", Some("#0082c9"), "write", true)
        );
        assert!(
            !shown(&list.list)
                .iter()
                .any(|one| one.2 == "write" && one.0 != "Personal")
        );
        assert_eq!(
            round(&dav, &list.list[0]).await,
            (2, 0, vec!["Lunch & talk".to_owned(); 2])
        );
    }
}

/// Yahoo, Radicale and Synology in what they have in common here: no record of changes that can be used, versions
/// without quotes, answers with whole addresses, calendars and address books beside each other.
#[tokio::test(flavor = "multi_thread")]
async fn servers_that_only_list() {
    for (base, home) in [
        (
            "https://caldav.calendar.yahoo.com/",
            "/dav/ann%40example.com/Calendar/",
        ),
        ("https://dav.example.org/ann/", "/ann/"),
        ("https://dav.example.org/caldav/ann/", "/caldav/ann/"),
    ] {
        let origin = base.split('/').take(3).collect::<Vec<_>>().join("/");
        let lister = Provider {
            base,
            hosts: &["caldav.calendar.yahoo.com"],
            kind: Kind::Calendars,
            answers: vec![
                (
                    "PROPFIND",
                    "/work/",
                    with_two(
                        &format!(
                            "<multistatus xmlns=\"DAV:\"><response><href>{origin}{home}work/</href><propstat><prop><resourcetype>\
                         <collection/><calendar xmlns=\"urn:ietf:params:xml:ns:caldav\"/></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                         <response><href>{origin}{home}work/one.ics</href><propstat><prop><getetag>1-2</getetag><resourcetype/>\
                         </prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                        ),
                        "response",
                    ),
                ),
                (
                    "REPORT",
                    "/work/",
                    with_two(
                        &format!(
                            "<multistatus xmlns=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><response>\
                         <href>{home}work/one.ics</href><propstat><prop><getetag>1-2</getetag><C:calendar-data>{}\
                         </C:calendar-data></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>",
                            ics("one", "Walk")
                        ),
                        "response",
                    ),
                ),
                (
                    "PROPFIND",
                    "/",
                    format!(
                        "<multistatus xmlns=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\" \
                         xmlns:A=\"urn:ietf:params:xml:ns:carddav\"><response><href>{home}</href><propstat><prop>\
                         <current-user-principal><href>{home}</href></current-user-principal><C:calendar-home-set>\
                         <href>{home}</href></C:calendar-home-set><resourcetype><principal/><collection/></resourcetype>\
                         </prop><status>HTTP/1.1 200 OK</status></propstat></response>\
                         <response><href>{home}work/</href><propstat><prop><resourcetype><C:calendar/><collection/>\
                         </resourcetype><displayname>Work</displayname></prop><status>HTTP/1.1 200 OK</status></propstat>\
                         </response><response><href>{home}people/</href><propstat><prop><resourcetype><A:addressbook/>\
                         <collection/></resourcetype><displayname>People</displayname></prop>\
                         <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"
                    ),
                ),
            ],
        };
        let (fake, dav, homes) = lister.sign_in().await;
        let list = dav.collections(&homes, &[]).await.unwrap().list;
        assert_eq!(shown(&list), [("Work", None, "write", true)], "{base}");
        assert_eq!(
            round(&dav, &list[0]).await,
            (2, 0, vec!["Walk".to_owned(); 2])
        );
        // A version without quotes goes back as it was given.
        let changes = dav.changes(&list[0], None, &Known::new()).await.unwrap();
        let item = dav
            .fetch::<Calendar>(&list[0], &changes.changed, &[], jiff::Timestamp::now())
            .await
            .unwrap()
            .items
            .remove(0);
        assert_eq!(item.version(), Some("1-2"));
        let _ = dav
            .delete(&homes, &item, my_mail_dav::Telling::Nobody)
            .await;
        let request = fake
            .requests()
            .into_iter()
            .find(|one| one.method == "DELETE");
        assert_eq!(request.unwrap().header("if-match"), Some("1-2"));
        assert_eq!(homes.abilities().invitations, Invitations::ByMail);
    }
}
