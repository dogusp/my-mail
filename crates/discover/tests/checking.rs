//! Whether both servers let the user in, on fake servers behind real TLS: each problem a card is
//! drawn for is reached once. The few that no server on this computer can cause are in `src/tests.rs`.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Internet, Mail, PASSWORD, Tls};
use my_mail_discover::{
    Discoverer, Encryption, Failure, Limits, Network, Origin, Problem, Progress, Provider, Ready,
    Secret, Server, Settings, Side, SignedIn, TestNetwork, Way,
};
use my_mail_net::{Fingerprint, Host, Trust};

const ANN: &str = "ann@example.org";
const IMAPS: Way = Way {
    port: 993,
    encryption: Encryption::Tls,
};
const IMAP: Way = Way {
    port: 143,
    encryption: Encryption::StartTls,
};
const SMTPS: Way = Way {
    port: 465,
    encryption: Encryption::Tls,
};
const SUBMISSION: Way = Way {
    port: 587,
    encryption: Encryption::StartTls,
};

/// Its limits are so long that a busy computer never reaches them.
async fn discoverer(internet: &Internet) -> Discoverer {
    discoverer_with(internet, |_| {}).await
}

/// For a test that waits for a limit: it shortens that one alone.
async fn discoverer_with(internet: &Internet, shorten: impl FnOnce(&mut Limits)) -> Discoverer {
    let network = TestNetwork {
        dns: internet.dns,
        ports: internet.ports.clone(),
        root: internet.root.der.clone(),
    };
    let mut limits = Limits::default();
    limits.look = Duration::from_secs(60);
    limits.open = Duration::from_secs(60);
    limits.sign_in = Duration::from_secs(60);
    shorten(&mut limits);
    Discoverer::for_tests(network, limits).await.unwrap()
}

fn server(host: &str, way: Way) -> Server {
    Server::new(Host::new(host).unwrap(), way, Some(ANN.to_owned()))
}

fn typed() -> Settings {
    Settings::typed(server("localhost", IMAPS), server("localhost", SMTPS))
}

/// As the user makes them ready: where something has to be confirmed, it is.
fn ready(settings: &Settings) -> Ready {
    let ann = my_mail_discover::Address::new(ANN).unwrap();
    let ready = settings.clone().ready(ann.domain());
    ready.unwrap_or_else(|asked| asked.confirmed())
}

fn secret(password: &str) -> Secret {
    Secret::Password(password.to_owned().into())
}

/// Two ordinary servers.
struct Pair {
    internet: Internet,
    imap: Mail,
    smtp: Mail,
}

impl Pair {
    async fn new(change: impl FnOnce(&mut Mail, &mut Mail)) -> Self {
        let mut internet = Internet::new().await;
        let acceptor = internet.root.server(&["localhost", "127.0.0.1"]);
        let mut imap = Mail::imap(Tls::First(acceptor.clone()));
        let mut smtp = Mail::smtp(Tls::First(acceptor));
        change(&mut imap, &mut smtp);
        internet.mail(993, imap.clone()).await;
        internet.mail(465, smtp.clone()).await;
        Self {
            internet,
            imap,
            smtp,
        }
    }

    async fn sign_in(&self, settings: &Settings, password: &str) -> Result<SignedIn, Box<Failure>> {
        self.sign_in_with(&discoverer(&self.internet).await, settings, password)
            .await
    }

    async fn sign_in_with(
        &self,
        discoverer: &Discoverer,
        settings: &Settings,
        password: &str,
    ) -> Result<SignedIn, Box<Failure>> {
        discoverer
            .sign_in(
                &ready(settings),
                &secret(password),
                None,
                Network::Unknown,
                |_| {},
            )
            .await
    }
}

fn incoming(result: Result<SignedIn, Box<Failure>>) -> Problem {
    let failure = result.unwrap_err();
    let (side, trouble) = failure.first().unwrap();
    assert_eq!(side, Side::Incoming);
    assert!(!failure.can_read);
    trouble.problem.clone()
}

fn outgoing(result: Result<SignedIn, Box<Failure>>) -> Problem {
    let failure = result.unwrap_err();
    assert_eq!(failure.incoming, None);
    failure.outgoing.unwrap().problem
}

#[tokio::test]
async fn both_servers_let_the_user_in() {
    let pair = Pair::new(|_, smtp| smtp.mechanisms = "AUTH PLAIN\r\n250-SIZE 1000").await;
    let steps = Arc::new(Mutex::new(Vec::new()));
    let told = Arc::clone(&steps);
    let signed_in = discoverer(&pair.internet)
        .await
        .sign_in(
            &ready(&typed()),
            &secret(PASSWORD),
            None,
            Network::Online,
            |step| {
                told.lock().unwrap().push(step);
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (
            signed_in.incoming_user.as_str(),
            signed_in.outgoing_user.as_str()
        ),
        (ANN, ANN)
    );
    assert_eq!(signed_in.max_message_len, Some(1000));
    assert_eq!(
        *steps.lock().unwrap(),
        [
            Progress::Encrypted(Side::Incoming),
            Progress::Encrypted(Side::Outgoing),
            Progress::SignedIn(Side::Incoming),
            Progress::SignedIn(Side::Outgoing),
        ]
    );
    assert_eq!(pair.imap.sign_ins().len(), 1);
    assert_eq!(pair.smtp.sign_ins().len(), 1);
}

#[tokio::test]
async fn starttls_works_and_the_password_waits_for_it() {
    let mut internet = Internet::new().await;
    let acceptor = internet.root.server(&["localhost"]);
    let imap = Mail::imap(Tls::Later(acceptor.clone()));
    let smtp = Mail::smtp(Tls::Later(acceptor));
    internet.mail(143, imap.clone()).await;
    internet.mail(587, smtp.clone()).await;
    let settings = Settings::typed(server("localhost", IMAP), server("localhost", SUBMISSION));
    discoverer(&internet)
        .await
        .sign_in(
            &ready(&settings),
            &secret(PASSWORD),
            None,
            Network::Unknown,
            |_| {},
        )
        .await
        .unwrap();
    for mail in [imap, smtp] {
        let heard = mail.heard.lock().unwrap();
        let open: Vec<_> = heard
            .lines
            .iter()
            .filter(|(_, encrypted)| !encrypted)
            .collect();
        assert!(
            open.iter().all(|(line, _)| !line.contains("AUTH")),
            "{open:?}"
        );
        assert_eq!(heard.sign_ins.len(), 1);
    }
}

#[tokio::test]
async fn a_second_password_goes_to_the_outgoing_server_only() {
    let pair = Pair::new(|_, _| {}).await;
    let discoverer = discoverer(&pair.internet).await;
    let result = discoverer
        .sign_in(
            &ready(&typed()),
            &secret(PASSWORD),
            Some(&secret("another")),
            Network::Unknown,
            |_| {},
        )
        .await;
    let failure = result.unwrap_err();
    assert!(failure.can_read, "\"lets you read but not send\"");
    let trouble = failure.outgoing.unwrap();
    assert_eq!(trouble.problem, Problem::WrongPassword);
    assert_eq!(trouble.said.unwrap().for_user(), "Authentication failed");
    assert_eq!(
        pair.imap.sign_ins(),
        [(ANN.to_owned(), PASSWORD.to_owned())]
    );
    assert_eq!(
        pair.smtp.sign_ins(),
        [(ANN.to_owned(), "another".to_owned())]
    );
}

#[tokio::test]
async fn a_wrong_password_is_shown_once_to_one_server() {
    let pair = Pair::new(|_, _| {}).await;
    let result = pair.sign_in(&typed(), "wrong").await;
    assert_eq!(incoming(result), Problem::WrongPassword);
    assert_eq!(pair.imap.sign_ins().len(), 1);
    assert_eq!(pair.smtp.sign_ins().len(), 0);
}

#[tokio::test]
async fn what_a_refusal_means_depends_on_the_provider() {
    let off = |is_certain| Problem::MailAppsOff { is_certain };
    let app = "abcd efgh ijkl mnop";
    for (provider, password, refusal, expected) in [
        (
            Provider::Yahoo,
            "my own one",
            "NO [AUTHENTICATIONFAILED] no",
            Problem::AppPasswordNeeded,
        ),
        (
            Provider::Yahoo,
            app,
            "NO [AUTHENTICATIONFAILED] no",
            Problem::WrongPassword,
        ),
        (
            Provider::Google,
            app,
            "NO [ALERT] Application-specific password required",
            Problem::AppPasswordNeeded,
        ),
        (
            Provider::Gmx,
            "x",
            "NO [AUTHENTICATIONFAILED] no",
            off(false),
        ),
        (
            Provider::Zoho,
            "x",
            "NO You are yet to enable IMAP for your account",
            off(true),
        ),
        (
            Provider::Fastmail,
            "x",
            "NO [AUTHORIZATIONFAILED] no",
            Problem::PlanWithoutMailApps,
        ),
        (
            Provider::Yandex,
            "x",
            "NO Too many tries, come back in 20 minutes",
            Problem::TooManyTries {
                wait: Duration::from_mins(20),
            },
        ),
        (
            Provider::Yahoo,
            app,
            "NO [LIMIT] Too many connections",
            Problem::Busy,
        ),
        (
            Provider::Yahoo,
            app,
            "NO [UNAVAILABLE] later",
            Problem::Busy,
        ),
        (Provider::Yahoo, app, "BAD what?", Problem::Refused),
    ] {
        let pair = Pair::new(|imap, _| *imap = imap.clone().refusing(refusal)).await;
        let settings = typed().pretend(Origin::Typed, Some(provider));
        let result = pair.sign_in(&settings, password).await;
        assert_eq!(incoming(result), expected, "{provider:?} {refusal}");
        // An app password loses the spaces it is shown with; the user's own password keeps them.
        let sent = &pair.imap.sign_ins()[0].1;
        let expected = if password == app {
            "abcdefghijklmnop"
        } else {
            password
        };
        assert_eq!(sent, expected);
    }
}

#[tokio::test]
async fn the_outgoing_server_says_the_same_in_its_own_way() {
    for (refusal, expected) in [
        ("535 5.7.8 no", Problem::WrongPassword),
        (
            "534 5.7.9 Application-specific password required",
            Problem::AppPasswordNeeded,
        ),
        ("454 4.7.0 Temporary failure", Problem::Busy),
        (
            "421 4.7.0 Too many login attempts, try again later",
            Problem::TooManyTries {
                wait: Duration::from_mins(15),
            },
        ),
        (
            "535 5.7.139 SmtpClientAuthentication is disabled",
            Problem::MailAppsOff { is_certain: true },
        ),
        ("504 5.5.4 what?", Problem::Refused),
    ] {
        let pair = Pair::new(|_, smtp| {
            smtp.user = "somebody else";
            *smtp = smtp.clone().refusing(refusal);
        })
        .await;
        assert_eq!(
            outgoing(pair.sign_in(&typed(), PASSWORD).await),
            expected,
            "{refusal}"
        );
    }
}

#[tokio::test]
async fn icloud_is_asked_with_both_names() {
    let icloud = |user: Option<&str>| {
        let mut incoming = server("localhost", IMAPS);
        incoming.user = Some("ann".to_owned());
        incoming.other_user = user.map(str::to_owned);
        Settings::typed(incoming, server("localhost", SMTPS))
            .pretend(Origin::Typed, Some(Provider::ICloud))
    };
    let pair = Pair::new(|_, _| {}).await;
    // The fakes know no app password of Apple's form, so both names are refused with one.
    let result = pair
        .sign_in(&icloud(Some(ANN)), "abcd-efgh-ijkl-mnop")
        .await;
    assert_eq!(incoming(result), Problem::WrongPassword);
    let users: Vec<_> = pair
        .imap
        .sign_ins()
        .into_iter()
        .map(|(user, _)| user)
        .collect();
    assert_eq!(users, ["ann", ANN]);

    // The usual password is wrong for both, and is shown once.
    let pair = Pair::new(|_, _| {}).await;
    let result = pair.sign_in(&icloud(Some(ANN)), "my own one").await;
    assert_eq!(incoming(result), Problem::AppPasswordNeeded);
    assert_eq!(pair.imap.sign_ins().len(), 1);

    let settings = icloud(Some(ANN)).pretend(Origin::Typed, None);
    let signed_in = pair.sign_in(&settings, PASSWORD).await.unwrap();
    assert_eq!(signed_in.incoming_user, ANN);
}

#[tokio::test]
async fn a_missing_or_unusable_name_is_said_before_anything_is_asked() {
    let pair = Pair::new(|_, _| {}).await;
    let mut nameless = server("localhost", SMTPS);
    nameless.user = None;
    let settings = Settings::typed(server("localhost", IMAPS), nameless);
    let failure = pair.sign_in(&settings, PASSWORD).await.unwrap_err();
    assert_eq!(failure.incoming, None);
    assert_eq!(failure.outgoing.unwrap().problem, Problem::UnusableSignIn);
    assert_eq!(
        incoming(pair.sign_in(&typed(), "a\nb").await),
        Problem::UnusableSignIn
    );
    assert_eq!(
        incoming(pair.sign_in(&typed(), "").await),
        Problem::UnusableSignIn
    );
    assert_eq!(pair.imap.heard.lock().unwrap().lines.len(), 0);
}

#[tokio::test]
async fn another_port_that_answers_is_named() {
    let mut pair = Pair::new(|_, _| {}).await;
    let acceptor = pair.internet.root.server(&["localhost"]);
    pair.internet
        .mail(587, Mail::smtp(Tls::Later(acceptor)))
        .await;
    let nobody = pair.internet.ports[&1025];
    pair.internet.ports.insert(465, nobody);
    let failure = pair.sign_in(&typed(), PASSWORD).await.unwrap_err();
    assert_eq!(failure.incoming, None);
    assert_eq!(
        failure.outgoing.unwrap().problem,
        Problem::NoAnswer {
            other: Some(SUBMISSION)
        },
        "Nothing answers there. Port 587 does."
    );
    assert!(
        pair.imap.sign_ins().is_empty(),
        "no password before both can be used"
    );
}

#[tokio::test]
async fn nothing_answers_anywhere() {
    let internet = Internet::new().await;
    let failure = discoverer(&internet)
        .await
        .sign_in(
            &ready(&typed()),
            &secret(PASSWORD),
            None,
            Network::Unknown,
            |_| {},
        )
        .await
        .unwrap_err();
    for trouble in [failure.incoming.unwrap(), failure.outgoing.unwrap()] {
        assert_eq!(trouble.problem, Problem::NoAnswer { other: None });
    }
}

#[tokio::test]
async fn no_encryption_means_no_password() {
    let mut internet = Internet::new().await;
    let imap = Mail::imap(Tls::Never);
    let smtp = Mail::smtp(Tls::Injects);
    internet.mail(143, imap.clone()).await;
    internet.mail(587, smtp.clone()).await;
    let settings = Settings::typed(server("localhost", IMAP), server("localhost", SUBMISSION));
    let try_it = async |internet: &Internet| {
        discoverer(internet)
            .await
            .sign_in(
                &ready(&settings),
                &secret(PASSWORD),
                None,
                Network::Unknown,
                |_| {},
            )
            .await
            .unwrap_err()
    };
    let failure = try_it(&internet).await;
    assert_eq!(
        failure.incoming.unwrap().problem,
        Problem::NoEncryption { other: None }
    );
    assert_eq!(failure.outgoing.unwrap().problem, Problem::Tampered);
    assert!(imap.sign_ins().is_empty() && smtp.sign_ins().is_empty());

    // The encrypted port is there after all.
    let acceptor = internet.root.server(&["localhost"]);
    internet.mail(993, Mail::imap(Tls::First(acceptor))).await;
    let failure = try_it(&internet).await;
    assert_eq!(
        failure.incoming.unwrap().problem,
        Problem::NoEncryption { other: Some(IMAPS) }
    );
}

#[tokio::test]
async fn the_wrong_kind_of_encryption_is_told_from_no_mail_server() {
    let mut internet = Internet::new().await;
    let acceptor = internet.root.server(&["localhost"]);
    // Both speak the other kind at the port that was typed.
    internet
        .mail(993, Mail::imap(Tls::Later(acceptor.clone())))
        .await;
    internet
        .mail(587, Mail::smtp(Tls::First(acceptor.clone())))
        .await;
    let settings = Settings::typed(server("localhost", IMAPS), server("localhost", SUBMISSION));
    let discoverer = discoverer(&internet).await;
    let trouble = discoverer
        .reach(&settings, Side::Incoming, Network::Unknown)
        .await
        .unwrap_err();
    let turned = Way {
        encryption: Encryption::StartTls,
        ..IMAPS
    };
    assert_eq!(
        trouble.problem,
        Problem::NotAMailServer {
            other: Some(turned)
        }
    );
    // This one waits for a handshake while my-mail waits for a greeting.
    let hurried = discoverer_with(&internet, |limits| limits.open = Duration::from_secs(1)).await;
    let trouble = hurried
        .reach(&settings, Side::Outgoing, Network::Unknown)
        .await
        .unwrap_err();
    let turned = Way {
        encryption: Encryption::Tls,
        ..SUBMISSION
    };
    assert_eq!(
        trouble.problem,
        Problem::NoAnswer {
            other: Some(turned)
        }
    );

    let mut web = Mail::imap(Tls::First(acceptor));
    web.greeting = "HTTP/1.1 400 Bad Request\r\n\r\n";
    internet.mail(993, web).await;
    // The other ways are looked at too, and at the same port nobody ever says anything without TLS.
    let trouble = discoverer_with(&internet, |limits| limits.look = Duration::from_secs(1))
        .await
        .reach(&settings, Side::Incoming, Network::Unknown)
        .await
        .unwrap_err();
    assert_eq!(trouble.problem, Problem::NotAMailServer { other: None });
}

#[tokio::test]
async fn a_server_that_is_busy_or_unwilling() {
    for (greeting, expected) in [
        ("* BYE Too many connections\r\n", Problem::Busy),
        ("* BYE go away\r\n", Problem::Refused),
    ] {
        let pair = Pair::new(|imap, _| imap.greeting = greeting).await;
        assert_eq!(
            incoming(pair.sign_in(&typed(), PASSWORD).await),
            expected,
            "{greeting}"
        );
    }
    for (greeting, expected) in [
        ("421 4.3.2 later\r\n", Problem::Busy),
        ("554 5.7.1 not from there\r\n", Problem::Refused),
    ] {
        let pair = Pair::new(|_, smtp| smtp.greeting = greeting).await;
        assert_eq!(
            outgoing(pair.sign_in(&typed(), PASSWORD).await),
            expected,
            "{greeting}"
        );
    }
}

#[tokio::test]
async fn a_server_that_falls_silent_after_the_password() {
    let hurried = async |pair: &Pair| {
        discoverer_with(&pair.internet, |limits| {
            limits.sign_in = Duration::from_secs(3);
        })
        .await
    };
    let pair = Pair::new(|imap, _| imap.refusal = None).await;
    let result = pair
        .sign_in_with(&hurried(&pair).await, &typed(), "wrong")
        .await;
    assert_eq!(incoming(result), Problem::ConnectionLost);
    let pair = Pair::new(|_, smtp| {
        smtp.user = "somebody else";
        smtp.refusal = None;
    })
    .await;
    let result = pair
        .sign_in_with(&hurried(&pair).await, &typed(), PASSWORD)
        .await;
    assert_eq!(outgoing(result), Problem::ConnectionLost);
}

#[tokio::test]
async fn no_known_way_to_sign_in() {
    let pair = Pair::new(|imap, _| imap.mechanisms = "AUTH=GSSAPI LOGINDISABLED").await;
    let result = pair.sign_in(&typed(), PASSWORD).await;
    assert_eq!(incoming(result), Problem::NoSignInMethod);
    let pair = Pair::new(|_, smtp| smtp.mechanisms = "").await;
    let result = pair.sign_in(&typed(), PASSWORD).await;
    assert_eq!(outgoing(result), Problem::NoSignInMethod);
}

/// Proton Mail Bridge and its like: the certificate is shown, confirmed, and then the only one taken.
#[tokio::test]
async fn a_program_on_this_computer_is_trusted_by_hand() {
    let mut internet = Internet::new().await;
    let own = common::Authority::new("Bridge");
    let acceptor = own.server(&["127.0.0.1"]);
    internet
        .mail(1143, Mail::imap(Tls::Later(acceptor.clone())))
        .await;
    internet.mail(1025, Mail::smtp(Tls::Later(acceptor))).await;
    let ann = my_mail_discover::Address::new(ANN).unwrap();
    let settings = Provider::ProtonBridge.settings(&ann).unwrap();
    let discoverer = discoverer(&internet).await;
    let try_it = async |settings: &Settings| {
        discoverer
            .sign_in(
                &ready(settings),
                &secret(PASSWORD),
                None,
                Network::Unknown,
                |_| {},
            )
            .await
    };
    let Problem::LocalProgram { fingerprint } = incoming(try_it(&settings).await) else {
        panic!("not told as a program on this computer");
    };
    let settings = settings
        .with_trust(Side::Incoming, Trust::Pinned(fingerprint))
        .with_trust(Side::Outgoing, Trust::Pinned(fingerprint));
    try_it(&settings).await.unwrap();

    let another = Trust::Pinned(Fingerprint::of(b"another"));
    let settings = settings.with_trust(Side::Incoming, another);
    assert_eq!(
        incoming(try_it(&settings).await),
        Problem::CertificateChanged { fingerprint }
    );
}

#[tokio::test]
async fn a_name_that_is_none_is_told_from_being_offline() {
    let internet = Internet::new().await;
    let settings = Settings::typed(
        server("nobody.invalid", IMAPS),
        server("nobody.invalid", SMTPS),
    );
    let try_it = async |network| {
        let failure = discoverer(&internet)
            .await
            .sign_in(&ready(&settings), &secret(PASSWORD), None, network, |_| {})
            .await
            .unwrap_err();
        failure.incoming.unwrap().problem
    };
    assert_eq!(try_it(Network::Unknown).await, Problem::NoSuchServer);
    assert_eq!(try_it(Network::Offline).await, Problem::Offline);
    assert_eq!(try_it(Network::AsksForSignIn).await, Problem::NetworkSignIn);
}

#[tokio::test]
async fn settings_from_outside_are_held_to_the_internet_once_more() {
    let pair = Pair::new(|_, _| {}).await;
    let settings = typed().pretend(Origin::Website, None);
    let failure = pair.sign_in(&settings, PASSWORD).await.unwrap_err();
    for trouble in [failure.incoming.unwrap(), failure.outgoing.unwrap()] {
        assert_eq!(trouble.problem, Problem::PrivateServer);
    }
    assert_eq!(pair.imap.heard.lock().unwrap().lines.len(), 0);
}

/// The names are known to the tests' name server alone, which answers for the check: the connections
/// go to what it said and ask nobody else. The certificates are those names' own.
#[tokio::test]
async fn servers_from_outside_are_reached_at_the_addresses_that_were_checked() {
    let mut internet = Internet::new().await;
    let acceptor = internet.root.server(&["*.example.net"]);
    internet
        .mail(993, Mail::imap(Tls::First(acceptor.clone())))
        .await;
    internet.mail(465, Mail::smtp(Tls::First(acceptor))).await;
    for name in ["imap.example.net", "smtp.example.net", "imap.example.org"] {
        internet.here(name);
    }
    let discoverer = discoverer(&internet).await;
    let sign_in = async |incoming: &str| {
        let settings = Settings::typed(server(incoming, IMAPS), server("smtp.example.net", SMTPS))
            .pretend(Origin::Website, None);
        discoverer
            .sign_in(
                &ready(&settings),
                &secret(PASSWORD),
                None,
                Network::Unknown,
                |_| {},
            )
            .await
    };
    sign_in("imap.example.net").await.unwrap();
    // The same address under a name the certificate is not for.
    let problem = incoming(sign_in("imap.example.org").await);
    assert!(
        matches!(&problem, Problem::OtherName { names, .. } if names == &["*.example.net"]),
        "{problem:?}"
    );
}

/// A token is good for reading and sending all mail, so only the provider that gave it gets it.
#[tokio::test]
async fn a_token_goes_only_to_a_provider_that_gives_them() {
    let pair = Pair::new(|_, _| {}).await;
    let discoverer = discoverer(&pair.internet).await;
    let token = Secret::Token("made-up".to_owned().into());
    for (provider, is_tried) in [
        (None, false),
        (Some(Provider::Yahoo), false),
        (Some(Provider::Fastmail), true),
    ] {
        let settings = ready(&typed().pretend(Origin::Typed, provider));
        let failure = discoverer
            .sign_in(&settings, &token, None, Network::Unknown, |_| {})
            .await
            .unwrap_err();
        let problem = failure.incoming.unwrap().problem;
        assert_eq!(problem != Problem::UnusableSignIn, is_tried, "{provider:?}");
        assert_eq!(!pair.imap.heard.lock().unwrap().lines.is_empty(), is_tried);
    }
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Everything at the lowest level, of this crate and of those below it that are ours or ask DNS.
#[tokio::test]
async fn nothing_personal_is_logged_or_in_an_error() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::level_filters::LevelFilter::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("the log works");

    let pair = Pair::new(|imap, _| {
        *imap = imap
            .clone()
            .refusing("NO [AUTHENTICATIONFAILED] ann@example.org is wrong");
    })
    .await;
    let discoverer = discoverer(&pair.internet).await;
    let ann = my_mail_discover::Address::new(ANN).unwrap();
    pair.internet
        .mail_server("example.org", 1, "mx.example.org");
    let outcome = discoverer.look_up(&ann, Network::Unknown).await;
    let failure = pair.sign_in(&typed(), "wrong-secret").await.unwrap_err();
    pair.sign_in(&typed(), PASSWORD).await.unwrap();

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("the log works"));
    // What reqwest, hyper and rustls write is kept out of the app's log by its filter.
    let ours = log
        .lines()
        .filter(|line| line.contains("my_mail") || line.contains("hickory"));
    let texts = ours.map(str::to_owned).chain([format!(
        "{outcome:?} {ann:?} {failure:?} {failure} {:?}",
        typed()
    )]);
    for text in texts {
        for word in ["ann@", "example", "localhost", "wrong-secret", PASSWORD] {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
}

/// Also names my-mail knows, and typed ones, are answered by the test's name server, or not at all.
#[tokio::test]
async fn a_test_never_reaches_a_real_server() {
    let pair = Pair::new(|_, _| {}).await;
    for host in ["imap.example.com", "192.0.2.1", "8.8.8.8"] {
        let settings = Settings::typed(server(host, IMAPS), server(host, SMTPS));
        let result = pair.sign_in(&settings, PASSWORD).await;
        assert_eq!(incoming(result), Problem::NoSuchServer, "{host}");
    }
}
