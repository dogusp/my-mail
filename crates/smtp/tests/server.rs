//! The client against the scripted server behind real TLS on this computer: from the first byte,
//! after `STARTTLS`, and with everything an attacker on the way can do before it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::future::{Future, pending};
use std::sync::Arc;
use std::time::Duration;

use my_mail_net::{Credential, Fingerprint, Host, NetError, Reach, TlsClient, Trust};
use my_mail_smtp::{
    Accepted, Connection, Envelope, MessageFacts, NotSent, OpenError, Security, SendError, Sender,
    Server, SignInError,
};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;

use common::{Act, End, FEATURES, GREETING, MESSAGE, Notes, PASSWORD, Script, Talk, USER};

const LETTER: &[u8] = b"Subject: a\r\n\r\n.dot\r\n..\r\nthe end\r\n";

/// A certificate for 127.0.0.1 and the authority behind it.
struct Identity {
    acceptor: TlsAcceptor,
    root: Vec<u8>,
}

fn identity() -> Identity {
    let mut authority = CertificateParams::new(Vec::new()).unwrap();
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority = CertifiedIssuer::self_signed(authority, KeyPair::generate().unwrap()).unwrap();
    let key = KeyPair::generate().unwrap();
    let params = CertificateParams::new(vec!["127.0.0.1".to_owned()]).unwrap();
    let certificate = params.signed_by(&key, &authority).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
        )
        .unwrap();
    Identity {
        acceptor: TlsAcceptor::from(Arc::new(config)),
        root: authority.der().to_vec(),
    }
}

/// A running server for one connection: what it heard in the clear, and what behind TLS.
struct Running {
    tls: TlsClient,
    server: Server,
    clear: Notes,
    secure: Notes,
}

/// Starts it. With `before` the connection begins in the clear and follows that script until TLS.
async fn start(before: Option<Script>, script: Script) -> Running {
    let identity = identity();
    let security = if before.is_some() {
        Security::StartTls
    } else {
        Security::Tls
    };
    let (clear, secure) = (Notes::default(), Notes::default());
    let (clear_notes, secure_notes) = (clear.clone(), secure.clone());
    let server = listen(security, |stream| async move {
        let mut stream = stream;
        let greets = before.is_none();
        if let Some(before) = before {
            let mut talk = Talk::new(stream, before, clear_notes);
            if talk.run(true).await == End::HungUp {
                return;
            }
            stream = talk.stream;
        }
        if let Ok(stream) = identity.acceptor.accept(stream).await {
            Talk::new(stream, script, secure_notes).run(greets).await;
        }
    })
    .await;
    Running {
        tls: TlsClient::trusting(&identity.root).unwrap(),
        server,
        clear,
        secure,
    }
}

/// Listens on this computer for one connection.
async fn listen<F>(
    security: Security,
    serve: impl FnOnce(TcpStream) -> F + Send + 'static,
) -> Server
where
    F: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        serve(stream).await;
    });
    Server {
        host: Host::new("127.0.0.1").unwrap(),
        port,
        security,
        reach: Reach::Anywhere,
        trust: Trust::System,
    }
}

fn credential() -> Credential {
    Credential::password(USER, PASSWORD.into()).unwrap()
}

fn envelope() -> Envelope {
    let to = ["bob@example.org", "eve@example.org"].map(|text| text.parse().unwrap());
    Envelope::new(&USER.parse().unwrap(), &to).unwrap()
}

async fn send(sender: &mut Sender) -> Result<Accepted, SendError> {
    let facts = MessageFacts::read(LETTER).unwrap();
    let mark = || async { Ok(()) };
    sender
        .send(&envelope(), facts, LETTER, mark, pending())
        .await
}

fn assert_arrived(notes: &Notes) {
    let seen = notes.get();
    assert!(seen.signed_in);
    assert_eq!(seen.taken.len(), 1);
    assert_eq!(seen.taken[0].message, LETTER);
    assert_eq!(seen.commands.last().unwrap(), "QUIT");
}

#[tokio::test]
async fn a_message_goes_through_tls_from_the_first_byte() {
    let running = start(None, Script::default()).await;
    let connection = Connection::open(&running.tls, &running.server)
        .await
        .unwrap();
    assert_eq!(connection.capabilities().max_message_len(), Some(1_000_000));
    let mut sender = connection.sign_in(credential()).await.unwrap();
    assert!(sender.capabilities().takes_8bit() && !sender.capabilities().takes_international());
    let accepted = send(&mut sender).await.unwrap();
    assert_eq!(accepted.reply.text().for_user(), "queued as 4711");
    assert!(sender.is_open());
    sender.quit().await;
    assert_arrived(&running.secure);
}

#[tokio::test]
async fn nothing_said_before_starttls_counts() {
    // Whoever is on the way can write anything here.
    let before = Script::default().features(&["STARTTLS", "SIZE 1", "AUTH LOGIN", "SMTPUTF8"]);
    let running = start(Some(before), Script::default()).await;
    let connection = Connection::open(&running.tls, &running.server)
        .await
        .unwrap();
    let mechanisms: Vec<_> = connection.capabilities().mechanisms().collect();
    assert_eq!(mechanisms, ["PLAIN"]);
    assert!(!connection.capabilities().takes_international());
    let mut sender = connection.sign_in(credential()).await.unwrap();
    send(&mut sender).await.unwrap();
    sender.quit().await;
    assert_arrived(&running.secure);
    assert_eq!(
        running.clear.get().heard,
        b"EHLO [127.0.0.1]\r\nSTARTTLS\r\n"
    );
}

#[tokio::test]
async fn starttls_cannot_be_taken_away_or_fed() {
    let offers = || Script::default().features(&["STARTTLS", "AUTH PLAIN"]);
    let go = |says| offers().on("STARTTLS", Act::Say(says));
    for (before, injected) in [
        // Taken out of the list, with the sign-in offered in the clear.
        (Script::default(), false),
        (go("454 4.7.0 not now\r\n"), false),
        (go("502 5.5.1 what?\r\n"), false),
        (go("250 2.0.0 ok\r\n"), false),
        // Answers put behind the yes, to be taken for the encrypted ones.
        (go("220 go\r\n250-x\r\n250 AUTH LOGIN\r\n"), true),
        (go("220 go\r\n2"), true),
    ] {
        let context = format!("{before:?}");
        let running = start(Some(before), Script::default()).await;
        let error = Connection::open(&running.tls, &running.server)
            .await
            .unwrap_err();
        match &error {
            OpenError::Net(NetError::NoStartTls) => assert!(!injected, "{context}"),
            OpenError::Net(NetError::Injected) => assert!(injected, "{context}"),
            other => panic!("{context}: {other:?}"),
        }
        assert!(!error.is_temporary());
        let clear = running.clear.get().clone();
        assert!(clear.heard.starts_with(b"EHLO [127.0.0.1]\r\n"));
        assert!(clear.commands.len() <= 2, "{context}: {clear:?}");
        assert_eq!(running.secure.get().heard, b"");
    }
    // Answers put before the question are noticed as well.
    let running = start(
        Some(offers().on(GREETING, Act::Say("220 a\r\n250 STARTTLS\r\n"))),
        Script::default(),
    )
    .await;
    let error = Connection::open(&running.tls, &running.server)
        .await
        .unwrap_err();
    assert!(matches!(error, OpenError::Broken(_)), "{error:?}");
}

#[tokio::test]
async fn what_is_fed_after_a_pause_breaks_the_handshake() {
    let server = listen(Security::StartTls, |stream| async move {
        let script = Script::default().features(&["STARTTLS"]);
        let mut talk = Talk::new(stream, script, Notes::default());
        assert_eq!(talk.run(true).await, End::StartTls);
        tokio::time::sleep(Duration::from_millis(50)).await;
        let _ = talk.stream.write_all(b"250 AUTH PLAIN\r\n").await;
        let mut heard = Vec::new();
        let _ = talk.stream.read_to_end(&mut heard).await;
        let in_clear = heard.windows(4).any(|w| w == b"EHLO" || w == b"AUTH");
        assert!(!in_clear);
    })
    .await;
    let tls = TlsClient::load().await.unwrap();
    let error = Connection::open(&tls, &server).await.unwrap_err();
    assert!(
        matches!(error, OpenError::Net(NetError::Handshake(_))),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_unknown_certificate_hears_nothing() {
    for before in [None, Some(Script::default().features(&["STARTTLS"]))] {
        let running = start(before, Script::default()).await;
        let stranger = identity();
        let tls = TlsClient::trusting(&stranger.root).unwrap();
        let error = Connection::open(&tls, &running.server).await.unwrap_err();
        assert!(
            matches!(error, OpenError::Net(NetError::Untrusted(_))),
            "{error:?}"
        );
        assert!(!error.is_temporary());
        assert_eq!(running.secure.get().heard, b"");
    }
    let nobody = Server {
        port: 1,
        ..start(None, Script::default()).await.server
    };
    let tls = TlsClient::load().await.unwrap();
    let error = Connection::open(&tls, &nobody).await.unwrap_err();
    assert!(error.is_temporary(), "{error:?}");
}

#[tokio::test]
async fn a_wrong_password_ends_it() {
    let running = start(None, Script::default()).await;
    let connection = Connection::open(&running.tls, &running.server)
        .await
        .unwrap();
    let wrong = Credential::password(USER, "wrong".into()).unwrap();
    let error = connection.sign_in(wrong).await.unwrap_err();
    assert!(matches!(error, SignInError::Refused(_)));
    assert_eq!(running.secure.get().commands.len(), 2);

    let running = start(None, Script::default()).await;
    let connection = Connection::open(&running.tls, &running.server)
        .await
        .unwrap();
    connection.quit().await;
    assert_eq!(running.secure.get().commands, ["EHLO [127.0.0.1]", "QUIT"]);
}

/// The cuts of `src/tests.rs` again, with the kernel, TLS and several threads between the two. When
/// exactly a cut is noticed is not in our hands here, but the result must be true all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_result_is_true_wherever_a_real_connection_is_cut() {
    async fn attempt(script: Script) -> (Option<Result<Accepted, SendError>>, Notes) {
        let running = start(None, script).await;
        let mut result = None;
        if let Ok(connection) = Connection::open(&running.tls, &running.server).await
            && let Ok(mut sender) = connection.sign_in(credential()).await
        {
            result = Some(send(&mut sender).await);
            sender.quit().await;
        }
        (result, running.secure)
    }
    let (result, notes) = attempt(Script::default()).await;
    assert!(matches!(result, Some(Ok(_))));
    let whole = notes.get().clone();
    let (hears, says) = (whole.heard.len(), whole.said);
    let mut cuts = (0..=hears)
        .map(|n| (n, usize::MAX))
        .chain((0..=says).map(|n| (usize::MAX, n)));
    let mut running = JoinSet::new();
    let mut outcomes = [0; 4];
    loop {
        while running.len() < 16
            && let Some((hears, says)) = cuts.next()
        {
            running.spawn(async move {
                let script = Script {
                    hears,
                    says,
                    ..Script::default()
                };
                let (result, notes) = attempt(script).await;
                // The server may still be reading what was sent before the cut.
                tokio::time::sleep(Duration::from_millis(20)).await;
                let has_it = !notes.get().taken.is_empty();
                (
                    format!("heard {hears}, said {says}: {result:?}"),
                    result,
                    has_it,
                )
            });
        }
        let Some(ended) = running.join_next().await else {
            break;
        };
        let (context, result, has_it) = ended.unwrap();
        let outcome = match result {
            None => 0,
            Some(Ok(_)) => 1,
            Some(Err(SendError::NotSent(_))) => 2,
            Some(Err(SendError::Unknown(_))) => 3,
        };
        match outcome {
            0 | 2 => assert!(!has_it, "{context}"),
            1 => assert!(has_it, "{context}"),
            _ => {}
        }
        outcomes[outcome] += 1;
    }
    assert!(outcomes.iter().all(|count| *count > 0), "{outcomes:?}");
}

#[tokio::test]
async fn a_refusal_and_then_another_message_on_the_same_connection() {
    let mut script = Script::default().features(FEATURES);
    script.on = vec![
        ("RCPT TO:<eve", 1, Act::Say("550 5.1.1 nobody\r\n")),
        (MESSAGE, 1, Act::Say("452 4.3.1 full\r\n")),
    ];
    let running = start(None, script).await;
    let connection = Connection::open(&running.tls, &running.server)
        .await
        .unwrap();
    let mut sender = connection.sign_in(credential()).await.unwrap();
    send(&mut sender).await.unwrap();
    let error = send(&mut sender).await.unwrap_err();
    assert!(matches!(
        error,
        SendError::NotSent(NotSent::Recipients { accepted: 1, .. })
    ));
    assert!(sender.is_open());
    assert_eq!(running.secure.get().taken.len(), 1);
}

/// The future can be moved to another thread, as the core does with it.
#[tokio::test]
async fn sending_can_be_spawned() {
    let running = start(None, Script::default()).await;
    let Running { tls, server, .. } = running;
    let task = tokio::spawn(async move {
        let connection = Connection::open(&tls, &server).await.unwrap();
        let mut sender = connection.sign_in(credential()).await.unwrap();
        send(&mut sender).await.is_ok()
    });
    assert!(task.await.unwrap());
}

/// A real mail server on this computer. It is not started, downloaded or installed by the test.
///
/// With `GreenMail` (any image tag, already present) in one terminal:
///
/// ```text
/// podman run --rm -p 127.0.0.1:3465:3465 -p 127.0.0.1:3993:3993 \
///   -e GREENMAIL_OPTS='-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users=ann:secret@example.org' \
///   docker.io/greenmail/standalone:<tag>
/// ```
///
/// and in another:
///
/// ```text
/// MY_MAIL_SERVERS=1 MY_MAIL_SMTP_PORT=3465 MY_MAIL_SMTP_USER=ann MY_MAIL_SMTP_PASSWORD=secret \
///   MY_MAIL_SMTP_ADDRESS=ann@example.org cargo test -p my-mail-smtp --test server -- --ignored
/// ```
///
/// `MY_MAIL_SMTP_STARTTLS=1` for a port that begins in the clear. The server's own certificate is
/// pinned, as the app does for a server on this computer once the user confirmed it.
#[tokio::test]
#[ignore = "needs a mail server on this computer: see the comment above"]
async fn a_real_server_takes_a_message() {
    let setting = |name: &str| std::env::var(name).ok();
    assert_eq!(setting("MY_MAIL_SERVERS").as_deref(), Some("1"));
    let needed = |name: &str| setting(name).unwrap_or_else(|| panic!("{name} is not set"));
    let mut server = Server {
        host: Host::new("127.0.0.1").unwrap(),
        port: needed("MY_MAIL_SMTP_PORT").parse().unwrap(),
        security: match setting("MY_MAIL_SMTP_STARTTLS") {
            Some(_) => Security::StartTls,
            None => Security::Tls,
        },
        reach: Reach::Anywhere,
        trust: Trust::System,
    };
    let tls = TlsClient::load().await.unwrap();
    if let Err(OpenError::Net(NetError::Untrusted(untrusted))) =
        Connection::open(&tls, &server).await
    {
        let seen: Fingerprint = untrusted.fingerprint;
        server.trust = Trust::Pinned(seen);
    }
    let me = needed("MY_MAIL_SMTP_ADDRESS").parse().unwrap();
    let envelope = Envelope::new(&me, [&me]).unwrap();
    let user = needed("MY_MAIL_SMTP_USER");
    let wrong = Credential::password(&user, "certainly wrong".into()).unwrap();
    let right = Credential::password(&user, needed("MY_MAIL_SMTP_PASSWORD").into()).unwrap();

    let connection = Connection::open(&tls, &server).await.unwrap();
    let error = connection.sign_in(wrong).await.unwrap_err();
    assert!(matches!(error, SignInError::Refused(_)), "{error:?}");

    let connection = Connection::open(&tls, &server).await.unwrap();
    let mut sender = connection.sign_in(right).await.unwrap();
    for body in [
        ".\r\n..\r\n.dots\r\n".to_owned(),
        "a line\r\n".repeat(200_000),
    ] {
        let message = format!(
            "From: <{0}>\r\nTo: <{0}>\r\nSubject: test\r\n\r\n{body}",
            me.as_str()
        );
        let facts = MessageFacts::read(message.as_bytes()).unwrap();
        let mark = || async { Ok(()) };
        sender
            .send(&envelope, facts, message.as_bytes(), mark, pending())
            .await
            .unwrap();
        assert!(sender.is_open());
    }
    sender.quit().await;
}

/// Which addresses a name may lead to is held to on every way in: checked ones are gone to without
/// asking for the name, which leads nowhere here, and a server that has to be on the internet is not
/// looked for on this computer.
#[tokio::test]
async fn a_server_is_reached_only_where_it_may_be() {
    let tls = TlsClient::load().await.unwrap();
    for security in [Security::Tls, Security::StartTls, Security::PretendTls] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut server = Server {
            host: Host::new("smtp.example.invalid").unwrap(),
            port: listener.local_addr().unwrap().port(),
            security,
            reach: Reach::Checked(vec![std::net::Ipv4Addr::LOCALHOST.into()]),
            trust: Trust::System,
        };
        let (error, came) = tokio::join!(Connection::open(&tls, &server), async {
            tokio::time::timeout(Duration::from_mins(1), listener.accept())
                .await
                .map(drop)
        });
        assert!(error.is_err());
        assert!(came.is_ok(), "{security:?}: nobody came");

        server.host = Host::new("localhost").unwrap();
        server.reach = Reach::Internet;
        let error = Connection::open(&tls, &server).await.unwrap_err();
        assert!(
            matches!(error, OpenError::Net(NetError::NotPublic)),
            "{security:?}: {error:?}"
        );
        // The message waits: a hotel's network does this for a while.
        assert!(error.is_temporary() && error.is_private_server());
    }
}
