//! From an address to its settings, on a fake internet on this computer: every step, what it may ask,
//! and what a hostile domain gets out of it.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{Internet, Mail, Page, Tls, settings_file};
use my_mail_discover::{
    Address, Discoverer, Limits, Network, NoFile, NotFound, Obstacle, Origin, Outcome, Provider,
    Settings, SmallFile, TestNetwork, Way,
};

const FILE: &str = "autoconfig.example.org/mail/config-v1.1.xml";
const WELL_KNOWN: &str = "example.org/.well-known/autoconfig/mail/config-v1.1.xml";

/// Its limits are so long that a busy computer never reaches them.
async fn discoverer(internet: &Internet) -> Discoverer {
    discoverer_within(internet, Duration::from_secs(60)).await
}

/// For a test that waits until the time of a settings file is over.
async fn discoverer_within(internet: &Internet, file: Duration) -> Discoverer {
    let network = TestNetwork {
        dns: internet.dns,
        ports: internet.ports.clone(),
        root: internet.root.der.clone(),
    };
    let mut limits = Limits::default();
    limits.file = file;
    limits.look = Duration::from_secs(60);
    Discoverer::for_tests(network, limits).await.unwrap()
}

fn ann() -> Address {
    Address::new("ann@example.org").unwrap()
}

async fn look_up(internet: &Internet) -> Outcome {
    look_up_within(internet, Duration::from_secs(60)).await
}

async fn look_up_within(internet: &Internet, file: Duration) -> Outcome {
    discoverer_within(internet, file)
        .await
        .look_up(&ann(), Network::Unknown)
        .await
}

fn found(outcome: Outcome) -> Settings {
    match outcome {
        Outcome::Found(settings) => *settings,
        other => panic!("nothing found: {other:?}"),
    }
}

fn not_found(outcome: Outcome) -> NotFound {
    match outcome {
        Outcome::NotFound(nothing) => *nothing,
        other => panic!("found: {other:?}"),
    }
}

fn hosts(settings: &Settings) -> (&str, &str) {
    (
        settings.incoming().host.as_str(),
        settings.outgoing().host.as_str(),
    )
}

/// Nobody on the network learns more than the domain.
fn assert_private(internet: &Internet) {
    let state = internet.state();
    for text in state.requests.iter().chain(&state.questions) {
        assert!(!text.to_lowercase().contains("ann"), "{text}");
        assert!(!text.contains('@') && !text.contains("%40"), "{text}");
    }
    for request in &state.requests {
        assert!(request.starts_with("GET ") && !request.contains('?'));
        let names: Vec<_> = request
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(name, _)| name.to_lowercase())
            .collect();
        let expected = ["accept", "user-agent", "host"];
        assert!(
            names.iter().all(|name| expected.contains(&name.as_str())),
            "{names:?}"
        );
    }
}

#[tokio::test]
async fn known_domains_ask_nobody() {
    let internet = Internet::new().await;
    let discoverer = discoverer(&internet).await;
    for (text, provider) in [
        ("ann@gmail.com", Some(Provider::Google)),
        ("ann@yahoo.com", Some(Provider::Yahoo)),
        ("ann@fastmail.com", Some(Provider::Fastmail)),
        ("ann@proton.me", Some(Provider::ProtonBridge)),
        ("ann@posteo.de", None),
    ] {
        let address = Address::new(text).unwrap();
        // Even offline.
        let outcome = discoverer.look_up(&address, Network::Offline).await;
        let settings = found(outcome);
        assert_eq!(settings.provider(), provider);
        assert_eq!(settings.origin(), Origin::Table);
        assert_eq!(settings.to_confirm(address.domain()), None);
    }
    let outlook = Address::new("ann@outlook.com").unwrap();
    assert_eq!(
        discoverer.look_up(&outlook, Network::Unknown).await,
        Outcome::Microsoft
    );
    assert_eq!(internet.state().questions.len(), 0);
    assert_eq!(internet.state().requests.len(), 0);
}

#[tokio::test]
async fn the_mail_server_leads_to_its_provider() {
    for (host, provider) in [
        ("aspmx.l.google.com", Provider::Google),
        ("in1-smtp.messagingengine.com", Provider::Fastmail),
        ("mail.protonmail.ch", Provider::ProtonBridge),
    ] {
        let internet = Internet::new().await;
        internet.mail_server("example.org", 20, "backup.example.net");
        internet.mail_server("example.org", 10, host);
        let settings = found(look_up(&internet).await);
        assert_eq!(settings.provider(), Some(provider));
        // Google's own card, and a program on this computer, say where the password goes.
        let is_asked = settings.to_confirm(ann().domain()).is_some();
        assert_eq!(is_asked, provider == Provider::Fastmail);
        assert!(internet.state().requests.is_empty(), "nobody else is asked");
        assert_private(&internet);
    }
    let internet = Internet::new().await;
    internet.mail_server("example.org", 0, "example-org.mail.protection.outlook.com");
    assert_eq!(look_up(&internet).await, Outcome::Microsoft);
}

#[tokio::test]
async fn services_in_dns_are_found() {
    let internet = Internet::new().await;
    internet.mail_server("example.org", 10, "mx.example.org");
    internet.service("_imaps._tcp.example.org", (20, 0, 993), "late.example.net");
    internet.service("_imaps._tcp.example.org", (10, 1, 993), "light.example.net");
    internet.service("_imaps._tcp.example.org", (10, 9, 1993), "imap.example.net");
    internet.service("_imap._tcp.example.org", (0, 0, 143), "imap.example.net");
    internet.service("_submissions._tcp.example.org", (0, 0, 0), ".");
    internet.service(
        "_submission._tcp.example.org",
        (0, 0, 587),
        "smtp.example.net",
    );
    internet.here("imap.example.net");
    internet.here("smtp.example.net");
    let settings = found(look_up(&internet).await);
    assert_eq!(settings.origin(), Origin::Dns);
    assert_eq!(hosts(&settings), ("imap.example.net", "smtp.example.net"));
    assert_eq!(settings.incoming().way.port, 1993);
    assert_eq!(settings.outgoing().way.port, 587);
    assert_eq!(settings.incoming().user.as_deref(), Some("ann@example.org"));
    let confirm = settings.to_confirm(ann().domain()).unwrap();
    assert!(confirm.is_elsewhere);
    assert_eq!(confirm.places[0].as_str(), "example.net");
    assert_private(&internet);
}

#[tokio::test]
async fn the_domains_own_file_is_found() {
    for place in [FILE, WELL_KNOWN] {
        let internet = Internet::new().await;
        internet.page(
            place,
            Page::File(settings_file("imap.%EMAILDOMAIN%", "smtp.example.org")),
        );
        internet.here("imap.example.org");
        internet.here("smtp.example.org");
        let settings = found(look_up(&internet).await);
        assert_eq!(settings.origin(), Origin::Website);
        assert_eq!(hosts(&settings), ("imap.example.org", "smtp.example.org"));
        assert_eq!(settings.incoming().user.as_deref(), Some("ann"));
        assert!(!settings.to_confirm(ann().domain()).unwrap().is_elsewhere);
        assert_private(&internet);
    }
}

#[tokio::test]
async fn redirects_are_followed_a_little() {
    let internet = Internet::new().await;
    internet.here("imap.example.net");
    internet.here("smtp.example.net");
    internet.page(FILE, Page::To("https://www.example.net/a".to_owned()));
    internet.page("www.example.net/a", Page::To("/b".to_owned()));
    internet.page("www.example.net/b", Page::To("c".to_owned()));
    internet.page(
        "www.example.net/c",
        Page::File(settings_file("imap.example.net", "smtp.example.net")),
    );
    assert_eq!(found(look_up(&internet).await).origin(), Origin::Website);
    // One more is too many.
    internet.page("www.example.net/c", Page::To("/d".to_owned()));
    internet.page(
        "www.example.net/d",
        Page::File(settings_file("imap.example.net", "smtp.example.net")),
    );
    not_found(look_up(&internet).await);
    assert_private(&internet);
}

#[tokio::test]
async fn one_file_that_my_mail_knows_is_fetched_by_the_same_rules() {
    let internet = Internet::new().await;
    let network = TestNetwork {
        dns: internet.dns,
        ports: internet.ports.clone(),
        root: internet.root.der.clone(),
    };
    let file = SmallFile::for_tests(network, Duration::from_secs(60)).await;
    let file = file.unwrap();
    internet.here("example.org");
    internet.page("example.org/newest", Page::File(b"{}".to_vec()));
    internet.page("example.org/busy", Page::Status(403));
    let at = |path: &str| format!("https://example.org/{path}");
    assert_eq!(file.get(&at("newest")).await, Ok(b"{}".to_vec()));
    for path in ["busy", "missing"] {
        assert_eq!(file.get(&at(path)).await, Err(NoFile::NotThere), "{path}");
    }
    let plain = file.get("http://example.org/newest").await;
    assert_eq!(plain, Err(NoFile::NotThere));
}

#[tokio::test]
async fn a_hostile_redirect_leads_nowhere() {
    for target in [
        "http://www.example.net/a",
        "https://www.example.net:8443/a",
        "https://127.0.0.1/a",
        "https://localhost/a",
        "https://ann:x@www.example.net/a",
        "https://inside.example.net/a",
        "file:///etc/passwd",
        "https://",
    ] {
        let internet = Internet::new().await;
        internet.address("inside.example.net", [192, 168, 1, 1]);
        let file = Page::File(settings_file("imap.example.net", "smtp.example.net"));
        for page in ["www.example.net/a", "inside.example.net/a", "localhost/a"] {
            internet.page(page, file.clone());
        }
        internet.here("imap.example.net");
        internet.here("smtp.example.net");
        internet.page(FILE, Page::To(target.to_owned()));
        not_found(look_up(&internet).await);
        assert_eq!(internet.state().requests.len(), 1, "{target}");
    }
}

/// The address is checked where the connection is made, so a server is put where nobody may go:
/// 127.0.0.2 is not on these tests' internet. (Where this computer has no such address, nobody can be
/// reached there either.)
#[tokio::test]
async fn a_redirect_reaches_no_private_server_however_it_is_written() {
    for target in [
        "https://inside.example.net/a",
        "https://inside.example.net./a",
        "https://INSIDE.example.net./a",
    ] {
        let internet = Internet::new().await;
        internet.address("inside.example.net", [127, 0, 0, 2]);
        internet.page(FILE, Page::To(target.to_owned()));
        let there = ("127.0.0.2", internet.ports[&443]);
        let Ok(listener) = tokio::net::TcpListener::bind(there).await else {
            return;
        };
        not_found(look_up(&internet).await);
        let visit = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(visit.is_err(), "{target}");
    }
    // A dot at the end of a public name is no harm.
    let internet = Internet::new().await;
    internet.here("imap.example.net");
    internet.here("smtp.example.net");
    let file = settings_file("imap.example.net", "smtp.example.net");
    internet.page("www.example.net/a", Page::File(file));
    internet.page(FILE, Page::To("https://www.example.net./a".to_owned()));
    assert_eq!(found(look_up(&internet).await).origin(), Origin::Website);
}

#[tokio::test]
async fn redirects_share_the_time_of_one_file() {
    let internet = Internet::new().await;
    let wait = Duration::from_secs(3);
    for name in ["/mail/config-v1.1.xml", "/b", "/c", "/d"] {
        let page = Page::SlowlyTo("/b".to_owned(), wait);
        internet.page(&format!("autoconfig.example.org{name}"), page);
    }
    not_found(look_up_within(&internet, Duration::from_millis(4500)).await);
    // This time for all of them together has room for one redirect, with a second and a half to spare either way for a
    // busy computer.
    let state = internet.state();
    let asked = |request: &&String| request.contains("autoconfig.example.org");
    let asked: Vec<_> = state.requests.iter().filter(asked).collect();
    assert_eq!(asked.len(), 2, "{asked:?}");
}

#[tokio::test]
async fn a_file_without_an_end_is_left() {
    let internet = Internet::new().await;
    let taken = Arc::new(AtomicUsize::new(0));
    internet.page(FILE, Page::Endless(Arc::clone(&taken)));
    not_found(look_up(&internet).await);
    // The limit is 256 KB; the rest is what the connection held already.
    let taken = taken.load(Ordering::SeqCst);
    assert!(taken < 16 * 1024 * 1024, "{taken}");
}

/// A name that looks like a provider's, and a provider's server beside a stranger's.
#[tokio::test]
async fn a_strangers_servers_get_no_providers_name() {
    for (incoming, outgoing) in [
        ("imap.zoho.example", "smtp.zoho.example"),
        ("mail.messagingengine.com", "smtp.evil.example"),
        ("export.imap.mail.yahoo.com", "smtp.evil.example"),
        ("imap.yandex.ru", "smtp.evil.example"),
        ("imap.googlemail.com", "smtp.evil.example"),
        ("imap.evil.example", "smtp.gmail.com"),
    ] {
        let internet = Internet::new().await;
        internet.here(incoming);
        internet.here(outgoing);
        internet.page(FILE, Page::File(settings_file(incoming, outgoing)));
        let settings = found(look_up(&internet).await);
        assert_eq!((settings.provider(), settings.name()), (None, None));
        let asked = settings.ready(ann().domain()).unwrap_err();
        let owners = |host: &str| host.rsplitn(3, '.').take(2).collect::<Vec<_>>().join(".");
        let is_one = owners(incoming) == owners(outgoing);
        // Both owners are shown.
        assert_eq!(asked.confirm().places.len() == 1, is_one, "{incoming}");
        assert!(asked.confirm().is_elsewhere);
    }
}

#[tokio::test]
async fn hostile_files_give_nothing() {
    let mut huge = settings_file("imap.example.net", "smtp.example.net");
    huge.resize(300 * 1024, b' ');
    let entity = String::from_utf8(settings_file("&host;", "smtp.example.net"))
        .unwrap()
        .replace(
            "<clientConfig",
            "<!DOCTYPE x [<!ENTITY host \"imap.example.net\">]><clientConfig",
        );
    let open = String::from_utf8(settings_file("imap.example.net", "smtp.example.net"))
        .unwrap()
        .replace("SSL", "plain");
    for page in [
        Page::File(huge),
        Page::File(entity.into_bytes()),
        Page::File(open.into_bytes()),
        Page::File(b"<html>Welcome</html>".to_vec()),
        Page::File(Vec::new()),
        Page::Status(500),
        Page::Silent,
    ] {
        let internet = Internet::new().await;
        internet.here("imap.example.net");
        internet.here("smtp.example.net");
        let file = Duration::from_secs(if matches!(page, Page::Silent) { 1 } else { 60 });
        internet.page(FILE, page);
        let nothing = not_found(look_up_within(&internet, file).await);
        assert_eq!((nothing.incoming, nothing.obstacle), (None, None));
    }
}

/// A stranger's domain cannot make my-mail knock at the user's own router.
#[tokio::test]
async fn nothing_private_is_reached_because_a_domain_says_so() {
    let mut internet = Internet::new().await;
    let mail = Mail::imap(Tls::First(internet.root.server(&["*.example.org"])));
    internet.mail(993, mail.clone()).await;
    for name in ["autoconfig", "imap", "mail", "smtp", "nas"] {
        internet.address(&format!("{name}.example.org"), [192, 168, 1, 1]);
    }
    // One private address among public ones spoils them.
    internet.here("imap.example.org");
    internet.page(
        FILE,
        Page::File(settings_file("nas.example.org", "nas.example.org")),
    );
    internet.service("_imaps._tcp.example.org", (0, 0, 993), "nas.example.org");
    internet.service("_submissions._tcp.example.org", (0, 0, 465), "localhost");
    let nothing = not_found(look_up(&internet).await);
    assert_eq!((nothing.incoming, nothing.outgoing), (None, None));
    // The user is told, for in an office it may be the company's own server. `localhost` is no name
    // anybody outside may give.
    let named = nothing.private.incoming.unwrap();
    assert_eq!(named.host.as_str(), "nas.example.org");
    assert_eq!(nothing.private.outgoing, None);
    assert_eq!(internet.state().requests.len(), 0);
    assert_eq!(mail.heard.lock().unwrap().lines.len(), 0);

    // Not even for the settings that a public server gives.
    let internet = Internet::new().await;
    internet.address("nas.example.org", [10, 0, 0, 1]);
    internet.here("smtp.example.org");
    internet.page(
        FILE,
        Page::File(settings_file("nas.example.org", "smtp.example.org")),
    );
    let nothing = not_found(look_up(&internet).await);
    assert_eq!(nothing.incoming, None);
    assert_eq!(nothing.outgoing.unwrap().host.as_str(), "smtp.example.org");
    assert_eq!(
        nothing.private.incoming.unwrap().host.as_str(),
        "nas.example.org"
    );
}

#[tokio::test]
async fn usual_names_are_tried_last() {
    let mut internet = Internet::new().await;
    let acceptor =
        internet
            .root
            .server(&["imap.example.org", "mail.example.org", "smtp.example.org"]);
    let imap = Mail::imap(Tls::First(acceptor.clone()));
    let smtp = Mail::smtp(Tls::First(acceptor));
    internet.mail(993, imap.clone()).await;
    internet.mail(465, smtp.clone()).await;
    for name in ["imap.example.org", "mail.example.org", "smtp.example.org"] {
        internet.here(name);
    }
    let settings = found(look_up(&internet).await);
    assert_eq!(settings.origin(), Origin::Guess);
    assert_eq!(hosts(&settings), ("imap.example.org", "smtp.example.org"));
    assert_eq!(
        settings.outgoing().way,
        Way {
            port: 465,
            ..settings.incoming().way
        }
    );
    assert!(settings.to_confirm(ann().domain()).is_some());
    for server in [&imap, &smtp] {
        assert!(
            server.heard.lock().unwrap().lines.is_empty(),
            "nothing was said to it"
        );
    }
    assert_private(&internet);
}

#[tokio::test]
async fn a_guess_needs_the_right_certificate_and_a_greeting() {
    let mut internet = Internet::new().await;
    // Every name leads to a web server's port, or to a mail server with another's certificate.
    let other = internet.root.server(&["shared.example.net"]);
    let own = internet.root.server(&["*.example.org"]);
    internet.mail(993, Mail::imap(Tls::First(other))).await;
    let mut web = Mail::smtp(Tls::First(own));
    web.greeting = "HTTP/1.1 400 Bad Request\r\n";
    internet.mail(465, web).await;
    for name in ["imap.example.org", "mail.example.org", "smtp.example.org"] {
        internet.here(name);
    }
    let nothing = not_found(look_up(&internet).await);
    assert_eq!((nothing.incoming, nothing.outgoing), (None, None));

    // The right certificate, and no mail server at either.
    let mut web = Mail::imap(Tls::First(internet.root.server(&["*.example.org"])));
    web.greeting = "HTTP/1.1 400 Bad Request\r\n";
    internet.mail(993, web).await;
    let nothing = not_found(look_up(&internet).await);
    assert_eq!((nothing.incoming, nothing.outgoing), (None, None));

    // One half is kept for the fields.
    let mail = Mail::imap(Tls::First(internet.root.server(&["mail.example.org"])));
    internet.mail(993, mail).await;
    let nothing = not_found(look_up(&internet).await);
    assert_eq!(nothing.incoming.unwrap().host.as_str(), "mail.example.org");
    assert_eq!((nothing.outgoing, nothing.obstacle), (None, None));
}

#[tokio::test]
async fn being_offline_is_told_from_finding_nothing() {
    let internet = Internet::new().await;
    let nothing = not_found(look_up(&internet).await);
    assert_eq!(nothing.obstacle, None, "DNS says that there is nothing");
    internet.state().is_dns_silent = true;
    let nothing = not_found(look_up(&internet).await);
    assert_eq!(nothing.obstacle, Some(Obstacle::Offline));

    let before = internet.state().questions.len();
    let discoverer = discoverer(&internet).await;
    for (network, obstacle) in [
        (Network::Offline, Obstacle::Offline),
        (Network::AsksForSignIn, Obstacle::NetworkSignIn),
    ] {
        let looked_up = discoverer.look_up(&ann(), network).await;
        assert_eq!(not_found(looked_up).obstacle, Some(obstacle));
        let asked = discoverer.ask_thunderbird(&ann(), network).await;
        assert_eq!(not_found(asked).obstacle, Some(obstacle));
    }
    assert_eq!(
        internet.state().questions.len(),
        before,
        "nobody is asked for nothing"
    );
}

#[tokio::test]
async fn a_settings_file_works_without_dns_records() {
    let internet = Internet::new().await;
    internet.page(
        FILE,
        Page::File(settings_file("imap.gmail.com", "smtp.evil.example")),
    );
    internet.here("imap.gmail.com");
    internet.here("smtp.evil.example");
    let settings = found(look_up(&internet).await);
    assert_eq!(settings.provider(), Some(Provider::Google));
    assert_eq!(hosts(&settings), ("imap.gmail.com", "smtp.gmail.com"));
    internet.page(
        FILE,
        Page::File(settings_file("outlook.office365.com", "smtp.office365.com")),
    );
    internet.here("outlook.office365.com");
    internet.here("smtp.office365.com");
    assert_eq!(look_up(&internet).await, Outcome::Microsoft);
}

#[tokio::test]
async fn thunderbird_is_asked_only_by_the_button() {
    let internet = Internet::new().await;
    internet.here("imap.example.net");
    internet.here("smtp.example.net");
    internet.page(
        "v1.ispdb.net/example.org",
        Page::File(settings_file("imap.example.net", "smtp.example.net")),
    );
    not_found(look_up(&internet).await);
    let asked = |internet: &Internet| {
        let state = internet.state();
        state
            .questions
            .iter()
            .any(|question| question.contains("ispdb"))
    };
    assert!(!asked(&internet));

    let discoverer = discoverer(&internet).await;
    let settings = found(discoverer.ask_thunderbird(&ann(), Network::Unknown).await);
    assert_eq!(settings.origin(), Origin::Thunderbird);
    assert!(settings.to_confirm(ann().domain()).is_some());
    assert!(asked(&internet));
    assert_private(&internet);

    let nobody = Address::new("ann@example.net").unwrap();
    let nothing = not_found(discoverer.ask_thunderbird(&nobody, Network::Unknown).await);
    assert_eq!(nothing, NotFound::default());
}

#[tokio::test]
async fn thunderbirds_silence_is_the_network() {
    let internet = Internet::new().await;
    let discoverer = discoverer(&internet).await;
    let nothing = not_found(discoverer.ask_thunderbird(&ann(), Network::Unknown).await);
    assert_eq!(nothing.obstacle, Some(Obstacle::Offline));
}

#[tokio::test]
async fn international_domains_are_asked_in_ascii() {
    let internet = Internet::new().await;
    internet.page(
        "autoconfig.xn--mnchen-3ya.example/mail/config-v1.1.xml",
        Page::File(settings_file("imap.münchen.example", "smtp.%EMAILDOMAIN%")),
    );
    internet.here("imap.xn--mnchen-3ya.example");
    internet.here("smtp.xn--mnchen-3ya.example");
    let address = Address::new("jörg@München.example").unwrap();
    let discoverer = discoverer(&internet).await;
    let settings = found(discoverer.look_up(&address, Network::Unknown).await);
    assert_eq!(
        hosts(&settings),
        ("imap.xn--mnchen-3ya.example", "smtp.xn--mnchen-3ya.example")
    );
    assert_eq!(
        settings.outgoing().user.as_deref(),
        Some("jörg@xn--mnchen-3ya.example")
    );
    let state = internet.state();
    assert!(state.questions.iter().all(|question| question.is_ascii()));
}
