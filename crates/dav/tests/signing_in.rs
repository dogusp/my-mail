//! Who sees the password, and how often it is shown.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{calendars, text};
use my_mail_dav::fake::{FakeDav, Fault, Manner, PASSWORD, Request, USER};
use my_mail_dav::{BadAnswer, Dav, DavError, Kind, Limits, Network, Service};
use my_mail_net::Credential;
use tracing::Level;
use tracing_subscriber::Layer as _;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt as _;

const HERE: [u8; 4] = [127, 0, 0, 1];

fn password(text: &str) -> Credential {
    Credential::password(USER, text.into()).unwrap()
}

/// The requests with a sign-in in them.
fn signed(fake: &FakeDav) -> Vec<Request> {
    let mut requests = fake.requests();
    requests.retain(|request| request.header("authorization").is_some());
    requests
}

fn answer(status: u16, headers: &[(&str, &str)]) -> Fault {
    Fault::Answer {
        status,
        headers: headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        body: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_password_is_shown_once() {
    let fake = FakeDav::start(Manner::default()).await;
    let dav = fake
        .client_with(fake.service(Kind::Calendars), "wrong")
        .await;
    // A program asks for several things at once.
    let all = futures_all(&dav, 8).await;
    assert!(
        all.iter().all(|error| *error == DavError::SignInRefused),
        "{all:?}"
    );
    assert_eq!(fake.requests().len(), 1);
    assert!(!DavError::SignInRefused.is_temporary());

    dav.replace_credential(password(PASSWORD));
    assert!(dav.homes().await.is_ok());

    // It is changed elsewhere while the program runs.
    fake.set_password("new");
    fake.clear_requests();
    assert_eq!(dav.homes().await.unwrap_err(), DavError::SignInRefused);
    assert_eq!(dav.homes().await.unwrap_err(), DavError::SignInRefused);
    assert_eq!(fake.requests().len(), 1);
    dav.replace_credential(password("new"));
    assert!(dav.homes().await.is_ok());
}

async fn futures_all(dav: &Dav, count: usize) -> Vec<DavError> {
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..count {
        let dav = dav.clone();
        tasks.spawn(async move { dav.homes().await.unwrap_err() });
    }
    tasks.join_all().await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_digest_never_shows_the_password_again() {
    let fake = FakeDav::start(Manner {
        digest: true,
        ..Manner::default()
    })
    .await;
    let dav = fake.client(Kind::Calendars).await;
    let homes = dav.homes().await.unwrap();
    let requests = signed(&fake);
    let basic = |request: &&Request| {
        request
            .header("authorization")
            .unwrap()
            .starts_with("Basic")
    };
    assert!(requests.iter().filter(basic).count() <= 1);
    assert!(requests.len() > 2);

    // The nonce grew old: one question more, and no word to the user.
    fake.clear_requests();
    let stale = "Digest realm=\"fake\", qop=\"auth\", nonce=\"abc\", opaque=\"o\", stale=true";
    fake.fail(
        "PROPFIND",
        "",
        answer(401, &[("www-authenticate", stale)]),
        1,
    );
    dav.collections(&homes, &[]).await.unwrap();
    assert_eq!(fake.requests().len(), 2);

    // A server that calls every nonce old is not asked for ever.
    fake.clear_requests();
    fake.fail(
        "PROPFIND",
        "",
        answer(401, &[("www-authenticate", stale)]),
        99,
    );
    let error = dav.collections(&homes, &[]).await.unwrap_err();
    assert_eq!(error, DavError::SignInRefused);
    assert_eq!(fake.requests().len(), 2);
    fake.recover();

    let wrong = fake
        .client_with(fake.service(Kind::Calendars), "wrong")
        .await;
    fake.clear_requests();
    assert_eq!(wrong.homes().await.unwrap_err(), DavError::SignInRefused);
    assert_eq!(fake.requests().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_takes_no_password_is_named() {
    let fake = FakeDav::start(Manner::default()).await;
    let dav = fake.client(Kind::Calendars).await;
    fake.fail(
        "PROPFIND",
        "",
        answer(401, &[("www-authenticate", "Bearer realm=\"x\"")]),
        9,
    );
    assert_eq!(dav.homes().await.unwrap_err(), DavError::NoWayToSignIn);
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_goes_as_a_token() {
    let fake = FakeDav::start(Manner::default()).await;
    let token = Credential::bearer(USER, "made-up-token".into()).unwrap();
    let dav = Dav::for_tests(
        fake.network(),
        fake.service(Kind::Calendars),
        token,
        Limits::default(),
    )
    .await
    .unwrap();
    // The fake knows no tokens: it was shown, once, and has to be renewed.
    assert_eq!(dav.homes().await.unwrap_err(), DavError::SignInRefused);
    let requests = signed(&fake);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer made-up-token")
    );
}

/// The rule the whole crate stands on: the password goes to a confirmed host and to no other.
#[tokio::test(flavor = "multi_thread")]
async fn no_redirect_carries_the_password_away() {
    for status in [301, 302, 307, 308] {
        let fake = FakeDav::start(Manner::default()).await;
        fake.host("dav.example.net", HERE);
        let dav = fake.client(Kind::Calendars).await;
        fake.fail(
            "PROPFIND",
            "",
            Fault::redirect(status, "https://dav.example.net/dav/"),
            1,
        );
        let DavError::OtherHost(other) = dav.homes().await.unwrap_err() else {
            panic!("another host");
        };
        assert_eq!(
            (other.host().as_str(), other.port()),
            ("dav.example.net", 443)
        );
        assert!(
            fake.requests()
                .iter()
                .all(|request| request.host == "dav.example.org")
        );

        // The user agrees, and only then it goes there.
        let service = fake.service(Kind::Calendars).allowing(other);
        let dav = fake.client_with(service, PASSWORD).await;
        fake.fail(
            "PROPFIND",
            "",
            Fault::redirect(status, "https://dav.example.net/dav/"),
            1,
        );
        dav.homes().await.unwrap();
        assert!(
            fake.requests()
                .iter()
                .any(|request| request.host == "dav.example.net")
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_home_elsewhere_is_not_visited_unasked() {
    let fake = FakeDav::start(Manner {
        home_host: Some("store.example.net".into()),
        ..Manner::default()
    })
    .await;
    fake.host("store.example.net", HERE);
    let dav = fake.client(Kind::Calendars).await;
    let error = dav.homes().await.unwrap_err();
    assert!(
        matches!(&error, DavError::OtherHost(other) if other.host().as_str() == "store.example.net")
    );
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.host == "dav.example.org")
    );
    // Nothing of the name is in what could be logged.
    assert!(!error.to_string().contains("example"));
}

/// Not a change either: what is written goes nowhere else.
#[tokio::test(flavor = "multi_thread")]
async fn no_event_goes_to_another_host() {
    let account = calendars(Manner::default()).await;
    account.fake.host("dav.example.net", HERE);
    let away = Fault::redirect(
        307,
        "https://dav.example.net/calendars/ann@example.org/work/a.ics",
    );
    account.fake.fail("PUT", "", away, 1);
    let error = account
        .dav
        .create(
            &account.homes,
            &account.at,
            "a.ics",
            &common::event("a", ""),
            my_mail_dav::Telling::Nobody,
        )
        .await
        .unwrap_err();
    assert!(matches!(error, DavError::OtherHost(_)), "{error:?}");
    assert!(
        account
            .fake
            .requests()
            .iter()
            .all(|request| request.host == "dav.example.org")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn icloud_moves_to_its_numbered_hosts() {
    let fake = FakeDav::start(Manner {
        home_host: Some("p42-caldav.icloud.com:443".into()),
        ..Manner::default()
    })
    .await;
    for host in ["caldav.icloud.com", "p42-caldav.icloud.com"] {
        fake.host(host, HERE);
    }
    let service = Service::of_account(
        Kind::Calendars,
        "https://caldav.icloud.com/",
        true,
        Vec::new(),
    )
    .unwrap();
    let dav = fake.client_with(service, PASSWORD).await;
    let homes = dav.homes().await.unwrap();
    let list = dav.collections(&homes, &[]).await.unwrap().list;
    assert_eq!(list.len(), 1);
    assert!(
        list[0]
            .href
            .as_str()
            .starts_with("https://p42-caldav.icloud.com/")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_moves_into_the_own_network_is_not_followed() {
    let fake = FakeDav::start(Manner::default()).await;
    let dav = fake.client(Kind::Calendars).await;
    fake.host("dav.example.org", [10, 0, 0, 1]);
    assert_eq!(dav.homes().await.unwrap_err(), DavError::NotPublic);
    assert_eq!(fake.requests(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_circle_ends() {
    let fake = FakeDav::start(Manner::default()).await;
    let dav = fake.client(Kind::Calendars).await;
    fake.fail("PROPFIND", "", Fault::redirect(302, "/dav/"), 99);
    // It is asked at the usual place too before it is given up.
    let error = dav.homes().await.unwrap_err();
    assert!(
        matches!(
            error,
            DavError::BadAnswer(BadAnswer::Circle) | DavError::NoHome
        ),
        "{error:?}"
    );
    assert!(fake.requests().len() <= 12);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_server_is_given_time() {
    let account = calendars(Manner::default()).await;
    let list = || account.dav.collections(&account.homes, &[]);
    // A second is waited for.
    account
        .fake
        .fail("PROPFIND", "", answer(503, &[("retry-after", "1")]), 1);
    let start = std::time::Instant::now();
    assert!(list().await.is_ok());
    assert!(start.elapsed() >= Duration::from_secs(1));
    // Ten minutes are not, and nobody knocks before they are over.
    account
        .fake
        .fail("PROPFIND", "", answer(429, &[("retry-after", "600")]), 1);
    let error = list().await.unwrap_err();
    assert_eq!(
        error,
        DavError::Busy {
            retry_after: Some(Duration::from_mins(10))
        }
    );
    assert!(error.is_temporary());
    account.fake.clear_requests();
    assert!(matches!(list().await.unwrap_err(), DavError::Busy { .. }));
    assert_eq!(account.fake.requests(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_broken_connection_is_tried_again_but_not_for_ever() {
    let account = calendars(Manner::default()).await;
    account.fake.fail("PROPFIND", "", Fault::LostAnswer, 99);
    let error = account
        .dav
        .collections(&account.homes, &[])
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Offline(Network::Broken));
    let count = account.fake.requests().len();
    // The web client sends once more by itself what was lost on a connection that had been kept.
    assert!((3..=6).contains(&count), "{count}");
    // A slow one is not asked again: it would only be slower.
    account.fake.recover();
    account.fake.clear_requests();
    account
        .fake
        .fail("PROPFIND", "", Fault::Late(Duration::from_secs(20)), 99);
    let error = account
        .dav
        .collections(&account.homes, &[])
        .await
        .unwrap_err();
    assert_eq!(error, DavError::Offline(Network::Timeout));
    assert_eq!(account.fake.requests().len(), 1);
}

/// Everything the crate says about its work, at the finest level.
#[tokio::test(flavor = "current_thread")]
async fn the_log_names_nobody() {
    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let log = Log::default();
    let to = log.clone();
    // The libraries below are the core's to keep quiet.
    let ours = Targets::new()
        .with_target("my_mail_dav", Level::TRACE)
        .with_target("my_mail_ical", Level::TRACE);
    let layer = tracing_subscriber::fmt::layer().with_writer(move || to.clone());
    let subscriber = tracing_subscriber::registry().with(layer.with_filter(ours));
    let _guard = tracing::subscriber::set_default(subscriber);

    let account = calendars(Manner::default()).await;
    account.fake.put(
        "work",
        "secret-name.ics",
        text("secret-uid", "SUMMARY:Secret plan\r\n"),
    );
    account.fake.put("work", "broken.ics", "secret nonsense");
    let changes = account
        .dav
        .changes(&account.at, None, &my_mail_dav::Known::new())
        .await
        .unwrap();
    let fetched = account
        .dav
        .fetch::<my_mail_ical::Calendar>(&account.at, &changes.changed, &[], jiff::Timestamp::now())
        .await
        .unwrap();
    account.fake.set_password("other");
    let _ = account.dav.homes().await;
    let shown = format!(
        "{:?} {changes:?} {fetched:?} {:?} {:?}",
        account.dav, account.homes, account.at
    );
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(
        log.contains("a calendar server answered"),
        "nothing was logged"
    );
    for text in [&log, &shown] {
        for secret in ["example", "ann", "ecret", "horse", "Work", "work", "Basic"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}
