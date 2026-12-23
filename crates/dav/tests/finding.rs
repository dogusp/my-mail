//! From a domain or a typed server to the service, without a password and without saying whose it is.

#![allow(clippy::unwrap_used, clippy::panic)]

use my_mail_dav::fake::{FakeDav, Fault, Manner};
use my_mail_dav::{Certificate, Finder, Found, Kind, NotFound, Origin, Service, Unconfirmed};
use my_mail_net::Host;

const HERE: [u8; 4] = [127, 0, 0, 1];

struct Search {
    fake: FakeDav,
    finder: Finder,
}

async fn search() -> Search {
    let fake = FakeDav::start(Manner::default()).await;
    let finder = Finder::for_tests(fake.network()).await.unwrap();
    Search { fake, finder }
}

impl Search {
    async fn find(&self, domain: &str) -> Result<Found, NotFound> {
        self.finder.find(Kind::Calendars, domain, None).await
    }

    async fn typed(&self, text: &str) -> Result<Found, NotFound> {
        self.finder.typed(Kind::Calendars, text).await
    }

    fn names(&self, port: u16, host: &str, path: Option<&str>) {
        self.fake
            .service_record("_caldavs._tcp.example.org", port, host, path);
    }

    /// The paths that were asked for, and that no question said who asks.
    fn paths(&self) -> Vec<String> {
        let requests = self.fake.requests();
        for request in &requests {
            assert_eq!(request.method, "PROPFIND");
            assert_eq!(request.header("authorization"), None);
            let all = format!("{} {:?} {}", request.path, request.headers, request.body);
            assert!(!all.contains("ann"), "{all}");
        }
        requests.into_iter().map(|request| request.path).collect()
    }
}

fn ready(found: Result<Found, NotFound>) -> Service {
    match found {
        Ok(Found::Ready(service)) => service,
        other => panic!("not ready: {other:?}"),
    }
}

fn confirm(found: Result<Found, NotFound>) -> Unconfirmed {
    match found {
        Ok(Found::Confirm(unconfirmed)) => unconfirmed,
        other => panic!("nothing to confirm: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_known_provider_is_asked_nothing() {
    let search = search().await;
    let service = ready(search.find("icloud.com").await);
    assert_eq!(service.base(), "https://caldav.icloud.com/");
    // A domain of one's own at a provider is known by its mail server.
    let mail = Host::new("imap.fastmail.com").unwrap();
    let found = search
        .finder
        .find(Kind::Contacts, "example.org", Some((&mail, false)))
        .await;
    assert_eq!(ready(found).base(), "https://carddav.fastmail.com/");
    assert_eq!(search.paths(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn dns_names_a_server_and_the_user_confirms_it() {
    let search = search().await;
    search.fake.host("dav.example.net", HERE);
    search.names(443, "dav.example.net", Some("/dav/"));
    let found = confirm(search.find("Example.ORG").await);
    assert_eq!(found.host().as_str(), "dav.example.net");
    assert_eq!(found.origin(), Origin::Dns);
    assert!(found.is_elsewhere());
    let service = found.confirmed();
    assert_eq!(service.base(), "https://dav.example.net/dav/");
    assert!(service.only_public());
    assert_eq!(search.paths(), ["/dav/"]);
    // Contacts have a record of their own, and there is none.
    let found = search
        .finder
        .find(Kind::Contacts, "example.org", None)
        .await;
    assert_eq!(confirm(found).origin(), Origin::Website);
}

#[tokio::test(flavor = "multi_thread")]
async fn dns_without_a_path_leads_to_the_usual_place() {
    let search = search().await;
    search.names(443, "dav.example.org", None);
    let found = confirm(search.find("example.org").await);
    assert!(!found.is_elsewhere());
    assert_eq!(found.confirmed().base(), "https://dav.example.org/dav/");
    assert_eq!(search.paths(), ["/.well-known/caldav", "/dav/"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_website_points_to_the_service() {
    let search = search().await;
    let found = confirm(search.find("example.org").await);
    assert_eq!(found.origin(), Origin::Website);
    assert_eq!(found.confirmed().base(), "https://example.org/dav/");
    search.paths();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_confirmed_mail_server_needs_no_second_question() {
    let search = search().await;
    search.fake.host("mail.example.net", HERE);
    let mail = Host::new("mail.example.net").unwrap();
    let find = || {
        search
            .finder
            .find(Kind::Calendars, "example.org", Some((&mail, false)))
    };
    let service = ready(find().await);
    assert_eq!(service.base(), "https://mail.example.net/dav/");
    assert!(!service.only_public());
    // It leads on to another one, and nobody confirmed that.
    let away = Fault::redirect(302, "https://dav.example.org/dav/");
    search.fake.fail("PROPFIND", "/.well-known/", away, 2);
    let found = confirm(find().await);
    assert_eq!(found.host().as_str(), "dav.example.org");
    assert!(found.confirmed().only_public());
    search.paths();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_leads_nobody_into_the_own_network() {
    let search = search().await;
    search.fake.host("nas.example.net", [192, 168, 1, 20]);
    search.names(443, "nas.example.net", Some("/dav/"));
    search
        .fake
        .fail("PROPFIND", "/.well-known/", Fault::status(404), 1);
    let private = NotFound::Private(Host::new("nas.example.net").unwrap());
    assert_eq!(search.find("example.org").await, Err(private.clone()));

    // The same by a redirect, from the domain's website and from a server the user typed.
    let away = Fault::redirect(301, "https://nas.example.net/dav/");
    search.fake.fail("PROPFIND", "", away.clone(), 1);
    assert_eq!(search.find("example.org").await, Err(private.clone()));
    search.fake.fail("PROPFIND", "/x/", away, 1);
    for path in ["/.well-known/", "/"] {
        search.fake.fail("PROPFIND", path, Fault::status(404), 9);
    }
    assert_eq!(
        search.typed("dav.example.org/x/").await,
        Err(private.clone())
    );
    // By number, too.
    search.fake.recover();
    let away = Fault::redirect(301, "https://192.168.1.20/dav/");
    search.fake.fail("PROPFIND", "", away, 1);
    let result = search
        .finder
        .find(Kind::Contacts, "example.org", None)
        .await;
    assert!(matches!(result, Err(NotFound::Private(_))), "{result:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_cannot_prove_itself_is_none() {
    let search = search().await;
    search.fake.host("dav.example.com", HERE);
    let wrong = NotFound::Certificate(Certificate::WrongName);
    assert_eq!(search.typed("dav.example.com").await, Err(wrong.clone()));
    assert_eq!(
        search
            .finder
            .find(Kind::Calendars, "dav.example.com", None)
            .await,
        Err(wrong)
    );
    assert_eq!(search.paths(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_and_nobody_are_told_apart() {
    let search = search().await;
    search.fake.fail("PROPFIND", "", Fault::status(404), 99);
    assert_eq!(search.find("example.org").await, Err(NotFound::Nothing));
    assert_eq!(search.typed("example.org").await, Err(NotFound::Nothing));
    // Every place was tried, and each once.
    let paths = search.paths();
    assert_eq!(paths.len(), 1 + 7, "{paths:?}");

    let mut network = search.fake.network();
    network.dns = std::net::SocketAddr::from((HERE, 9));
    let finder = Finder::for_tests(network).await.unwrap();
    let result = finder.find(Kind::Calendars, "example.org", None).await;
    assert_eq!(result, Err(NotFound::Offline));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typed_server_is_looked_for_where_servers_usually_are() {
    let search = search().await;
    let service = ready(search.typed(" DAV.example.org ").await);
    assert_eq!(service.base(), "https://dav.example.org/dav/");
    assert!(!service.only_public());
    // The address its page shows is tried first, as it is.
    let service = ready(
        search
            .typed("https://dav.example.org/cloud/dav/mine/")
            .await,
    );
    assert_eq!(service.base(), "https://dav.example.org/cloud/dav/mine/");

    for usual in [
        "/remote.php/dav/",
        "/dav.php/",
        "/SOGo/dav/",
        "/caldav/",
        "/",
    ] {
        search.fake.recover();
        for other in [
            "/.well-known/",
            "/remote.php/",
            "/dav.php/",
            "/SOGo/",
            "/dav/",
            "/caldav/",
        ] {
            if !usual.contains(other) {
                search.fake.fail("PROPFIND", other, Fault::status(404), 1);
            }
        }
        let service = ready(search.typed("dav.example.org").await);
        assert_eq!(service.base(), format!("https://dav.example.org{usual}"));
    }
    search.paths();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_typed_has_to_be_a_server_with_encryption() {
    let search = search().await;
    for text in ["http://dav.example.org/", "HTTP://dav.example.org"] {
        assert_eq!(search.typed(text).await, Err(NotFound::NoEncryption));
    }
    for text in [
        "",
        "  ",
        "ftp://dav.example.org",
        "https://",
        "https://ann:secret@dav.example.org/",
        "ann@example.org",
        "two words",
    ] {
        assert_eq!(search.typed(text).await, Err(NotFound::NoAddress), "{text}");
    }
    for domain in ["", "localhost", "nas.local", "192.0.2.1", "a b"] {
        assert_eq!(
            search.find(domain).await,
            Err(NotFound::NoAddress),
            "{domain}"
        );
    }
    assert_eq!(search.paths(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn redirects_are_followed_with_care() {
    let search = search().await;
    let lead = async |to: &str| {
        search.fake.recover();
        for path in [
            "/remote.php/",
            "/dav.php/",
            "/SOGo/",
            "/dav/",
            "/caldav/",
            "/",
        ] {
            if path == "/" {
                search
                    .fake
                    .fail("PROPFIND", "/.well-known/", Fault::redirect(301, to), 1);
            } else if !to.ends_with(path) {
                search.fake.fail("PROPFIND", path, Fault::status(404), 9);
            }
        }
        search.typed("dav.example.org").await
    };
    // A server behind a proxy that believes it is spoken to without encryption.
    let service = ready(lead("http://dav.example.org/in/").await);
    assert_eq!(service.base(), "https://dav.example.org/in/");
    let service = ready(lead("http://dav.example.org:5232/in/").await);
    assert_eq!(service.base(), "https://dav.example.org/in/");
    // Another host has to be confirmed.
    search.fake.host("dav.example.net", HERE);
    let found = confirm(lead("https://dav.example.net/in/").await);
    assert_eq!(found.origin(), Origin::Website);
    assert!(found.is_elsewhere());
    // These lead nowhere, and the search goes on.
    for to in [
        "http://dav.example.net/in/",
        "https://ann@dav.example.net/in/",
        "ftp://dav.example.org/in/",
        "/.well-known/caldav",
    ] {
        let service = ready(lead(to).await);
        assert!(!service.base().contains("/in/"), "{to}");
    }
    search.paths();
}
