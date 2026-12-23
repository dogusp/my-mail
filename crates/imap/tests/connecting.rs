//! From the first byte to a signed-in connection, and everything that has to end before a password is
//! sent.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Fake, PASSWORD, PLAIN, Trick, USER, credential, inbox, next_size};
use my_mail_imap::{ErrorKind, Feature, Greeted, ImapError, ImapServer, Security};
use my_mail_net::{Credential, Fingerprint, Host, NetError, Reach, TlsClient, Trust};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use rustls::ServerConfig;
use rustls::pki_types::PrivateKeyDer;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

#[tokio::test]
async fn it_signs_in_with_and_without_a_first_word() {
    for capabilities in ["IMAP4rev1 SASL-IR AUTH=PLAIN", "IMAP4rev1 AUTH=PLAIN"] {
        let fake = Fake::new(capabilities);
        let mut connection = fake.connect().await;
        connection.keep_alive().await.unwrap();
        assert_eq!(fake.state().sign_ins, 1);
        connection.close().await;
        assert_eq!(fake.count("LOGOUT"), 1);
    }
}

#[tokio::test]
async fn the_login_command_is_the_last_resort() {
    let fake = Fake::new("IMAP4rev1");
    fake.connect().await;
    assert_eq!(fake.count("LOGIN"), 1);

    let fake = Fake::new("IMAP4rev1 LOGINDISABLED");
    let error = fake.try_connect().await.unwrap_err();
    assert!(matches!(error, ImapError::NoMechanism), "{error:?}");
    assert_eq!(fake.count("LOGIN"), 0);

    // A token is never sent as a password.
    let fake = Fake::new("IMAP4rev1 AUTH=PLAIN");
    let token = Credential::bearer(USER, "tok".into()).unwrap();
    let error = fake
        .greet()
        .await
        .unwrap()
        .sign_in(&token)
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::NoMechanism), "{error:?}");
}

#[tokio::test]
async fn a_refused_sign_in_says_nothing_personal() {
    let fake = Fake::new(PLAIN);
    let greeted = fake.greet().await.unwrap();
    let error = greeted.sign_in(&credential("wrong")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    let shown = format!("{error} {error:?}");
    assert!(shown.contains("AUTHENTICATIONFAILED"));
    assert!(!shown.contains(USER) && !shown.contains("wrong"), "{shown}");
    let ImapError::SignInRefused(reply) = error else {
        panic!("{error:?}");
    };
    // The user may read what the server said.
    assert!(reply.text().for_user().contains(USER));
}

#[tokio::test]
async fn a_refused_token_gets_its_closing_answer() {
    let (client, mut server) = tokio::io::duplex(4096);
    let task = tokio::spawn(async move {
        let mut heard = String::new();
        server
            .write_all(b"* OK [CAPABILITY IMAP4rev1 SASL-IR AUTH=XOAUTH2] hi\r\n")
            .await
            .unwrap();
        let mut buffer = [0; 1024];
        let count = server.read(&mut buffer).await.unwrap();
        heard.push_str(std::str::from_utf8(&buffer[..count]).unwrap());
        server
            .write_all(b"+ eyJzdGF0dXMiOiI0MDAifQ==\r\n")
            .await
            .unwrap();
        let count = server.read(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..count], b"\r\n");
        server
            .write_all(b"A1 NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")
            .await
            .unwrap();
        heard
    });
    let greeted = Greeted::over(&Fake::server(143), my_mail_net::SecureStream::pipe(client))
        .await
        .unwrap();
    let token = Credential::bearer(USER, "tok".into()).unwrap();
    let error = greeted.sign_in(&token).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    assert!(task.await.unwrap().starts_with("A1 AUTHENTICATE XOAUTH2 "));
}

#[tokio::test]
async fn what_is_no_imap_server_is_left() {
    for greeting in [
        "* PREAUTH [CAPABILITY IMAP4rev1] welcome back",
        "HTTP/1.1 400 Bad Request",
        "220 smtp.example.org ESMTP",
        "* OK [CAPABILITY POP3] odd",
    ] {
        let fake = Fake::new(PLAIN);
        fake.state().greeting = greeting.to_owned();
        assert!(fake.greet().await.is_err(), "{greeting}");
        assert_eq!(fake.count("AUTHENTICATE"), 0);
    }
    let fake = Fake::new(PLAIN);
    fake.state().greeting = "* BYE Too many connections from your address".to_owned();
    let error = fake.greet().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    let fake = Fake::new(PLAIN);
    fake.state().greeting = "* BYE maintenance".to_owned();
    assert_eq!(fake.greet().await.unwrap_err().kind(), ErrorKind::Offline);
}

#[tokio::test]
async fn a_server_with_enough_connections_is_not_a_wrong_password() {
    let fake = Fake::new(PLAIN);
    fake.state().most_connections = 0;
    let error = fake.try_connect().await.unwrap_err();
    assert!(
        matches!(error, ImapError::TooManyConnections(_)),
        "{error:?}"
    );
    // Dovecot says goodbye instead.
    let fake = Fake::new(PLAIN);
    fake.trick(
        "AUTHENTICATE",
        Trick::Say(
            "* BYE Maximum number of connections from user+IP exceeded\r\n{tag} NO x\r\n"
                .to_owned(),
        ),
    );
    let error = fake.try_connect().await.unwrap_err();
    assert!(
        matches!(error, ImapError::TooManyConnections(_)),
        "{error:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_silent_server_runs_out_of_time() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    fake.trick("NOOP", Trick::Silence);
    let before = tokio::time::Instant::now();
    let error = connection.keep_alive().await.unwrap_err();
    assert!(matches!(error, ImapError::Timeout), "{error:?}");
    let waited = before.elapsed();
    assert!(
        waited >= Duration::from_mins(1) && waited < Duration::from_secs(70),
        "{waited:?}"
    );
    // Of no use from now on.
    assert!(!connection.is_usable());
    assert!(matches!(
        connection.keep_alive().await,
        Err(ImapError::Interrupted)
    ));

    // A slow server is not a dead one.
    let mut connection = fake.connect().await;
    fake.trick("NOOP", Trick::Late(Duration::from_secs(50)));
    connection.keep_alive().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_server_that_drips_forever_is_left_in_the_end() {
    let (client, mut server) = tokio::io::duplex(4096);
    tokio::spawn(async move {
        server.write_all(b"* OK ").await.unwrap();
        while server.write_all(b"x").await.is_ok() {
            tokio::time::sleep(Duration::from_secs(50)).await;
        }
    });
    let stream = my_mail_net::SecureStream::pipe(client);
    let before = tokio::time::Instant::now();
    let error = Greeted::over(&Fake::server(143), stream).await.unwrap_err();
    assert!(matches!(error, ImapError::Timeout), "{error:?}");
    assert!(before.elapsed() <= Duration::from_mins(16));
}

#[tokio::test]
async fn a_cancelled_command_makes_the_connection_unusable() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    fake.trick("NOOP", Trick::Silence);
    let cancelled = tokio::time::timeout(Duration::from_millis(50), connection.keep_alive()).await;
    assert!(cancelled.is_err());
    assert!(!connection.is_usable());
    let error = connection.open(&inbox()).await.unwrap_err();
    assert!(matches!(error, ImapError::Interrupted));
}

#[tokio::test]
async fn a_connection_cut_at_any_byte_is_an_error_and_never_hangs() {
    // How much a whole sign-in and the opening of a folder say.
    let mut size = 0;
    loop {
        let cut = next_size(&mut size);
        let fake = Fake::with_mails(common::EVERYTHING, 2);
        fake.state().cut_output = Some(cut);
        let result = async {
            let mut connection = fake.try_connect().await?;
            connection.open(&inbox()).await.map(drop)
        }
        .await;
        match result {
            Ok(()) => break,
            Err(error) => assert!(
                matches!(error.kind(), ErrorKind::Offline),
                "cut after {cut}: {error:?}"
            ),
        }
    }
    assert!(size > 400, "{size}");
}

/// A plain conversation on a port of its own; everything the client says before TLS is kept.
async fn plain_server(answers: Vec<(&'static str, &'static str)>) -> (u16, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&heard);
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.write_all(b"* OK hello\r\n").await.unwrap();
        let mut buffer = [0; 1024];
        for (_, answer) in answers {
            let Ok(count @ 1..) = stream.read(&mut buffer).await else {
                return;
            };
            kept.lock().unwrap().extend_from_slice(&buffer[..count]);
            let _ = stream.write_all(answer.as_bytes()).await;
        }
        while let Ok(count @ 1..) = stream.read(&mut buffer).await {
            kept.lock().unwrap().extend_from_slice(&buffer[..count]);
        }
    });
    (port, heard)
}

fn starttls(port: u16) -> ImapServer {
    ImapServer::new(Host::new("127.0.0.1").unwrap(), port, Security::StartTls)
}

#[tokio::test]
async fn without_starttls_nothing_is_said() {
    let tls = TlsClient::load().await.unwrap();
    let refused = vec![
        ("CAPABILITY", "* CAPABILITY IMAP4rev1 STARTTLS\r\nA1 OK\r\n"),
        ("STARTTLS", "A2 NO not today\r\n"),
    ];
    let missing = vec![(
        "CAPABILITY",
        "* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\nA1 OK\r\n",
    )];
    for answers in [refused, missing] {
        let (port, heard) = plain_server(answers).await;
        let error = Greeted::connect(&starttls(port), &tls).await.unwrap_err();
        assert!(
            matches!(error, ImapError::Net(NetError::NoStartTls)),
            "{error:?}"
        );
        assert_eq!(error.kind(), ErrorKind::NotSecure);
        let heard = String::from_utf8(heard.lock().unwrap().clone()).unwrap();
        assert!(
            !heard.contains("AUTH") && !heard.contains("LOGIN"),
            "{heard}"
        );
    }
}

#[tokio::test]
async fn answers_injected_before_the_handshake_end_the_connection() {
    let tls = TlsClient::load().await.unwrap();
    for injected in [
        "A2 OK begin\r\n* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\n",
        "A2 OK begin\r\n*",
    ] {
        let (port, _) = plain_server(vec![
            ("CAPABILITY", "* CAPABILITY IMAP4rev1 STARTTLS\r\nA1 OK\r\n"),
            ("STARTTLS", injected),
        ])
        .await;
        let error = Greeted::connect(&starttls(port), &tls).await.unwrap_err();
        assert!(
            matches!(error, ImapError::Net(NetError::Injected)),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn starttls_and_implicit_tls_with_a_pinned_certificate() {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let pin = Fingerprint::of(cert.der());
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.der().clone()],
        PrivateKeyDer::try_from(signing_key.serialize_der()).unwrap(),
    )
    .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let tls = TlsClient::load().await.unwrap();
    for security in [Security::Implicit, Security::StartTls] {
        // What was announced before the encryption must not count: it offers nothing usable.
        let fake = Fake::new(PLAIN);
        if security == Security::StartTls {
            // No greeting comes after STARTTLS.
            fake.state().greeting = String::new();
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (answering, acceptor) = (fake.clone(), acceptor.clone());
        let heard = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&heard);
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                if security == Security::StartTls {
                    stream
                        .write_all(b"* OK [CAPABILITY IMAP4rev1 STARTTLS LOGINDISABLED] hi\r\n")
                        .await
                        .unwrap();
                    let mut buffer = [0; 100];
                    let count = stream.read(&mut buffer).await.unwrap();
                    kept.lock()
                        .unwrap()
                        .push_str(std::str::from_utf8(&buffer[..count]).unwrap());
                    stream.write_all(b"A1 OK begin\r\n").await.unwrap();
                }
                if let Ok(mut stream) = acceptor.accept(stream).await {
                    if security == Security::StartTls {
                        // The fake begins with an empty line here, which a client would take for a
                        // broken answer: swallow it by speaking for the fake.
                        let (inner, mut outer) = tokio::io::duplex(4096);
                        tokio::spawn(answering.clone().serve(inner));
                        let mut empty = [0; 2];
                        outer.read_exact(&mut empty).await.unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut stream, &mut outer).await;
                    } else {
                        answering.clone().serve(stream).await;
                    }
                }
            }
        });
        let mut server = ImapServer::new(Host::new("127.0.0.1").unwrap(), port, security);
        let error = Greeted::connect(&server, &tls).await.unwrap_err();
        assert!(
            matches!(&error, ImapError::Net(NetError::Untrusted(untrusted)) if untrusted.fingerprint == pin),
            "{error:?}"
        );
        assert_eq!(fake.state().sign_ins, 0);
        server.trust = Trust::Pinned(pin);
        let greeted = Greeted::connect(&server, &tls).await.unwrap();
        assert!(!greeted.capabilities().offers_starttls());
        let mut connection = greeted.sign_in(&credential(PASSWORD)).await.unwrap();
        assert!(connection.can(Feature::Move));
        connection.keep_alive().await.unwrap();
        let heard = heard.lock().unwrap();
        assert!(
            !heard.contains("AUTH") && !heard.contains("LOGIN"),
            "{heard}"
        );
    }
}

/// Which addresses a name may lead to is held to on every way in: checked ones are gone to without
/// asking for the name, which leads nowhere here, and a server that has to be on the internet is not
/// looked for on this computer.
#[tokio::test]
async fn a_server_is_reached_only_where_it_may_be() {
    let tls = TlsClient::load().await.unwrap();
    for security in [
        Security::Implicit,
        Security::StartTls,
        Security::NoneForTests,
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = Host::new("imap.example.invalid").unwrap();
        let mut server = ImapServer::new(host, port, security);
        server.reach = Reach::Checked(vec![std::net::Ipv4Addr::LOCALHOST.into()]);
        let (error, came) = tokio::join!(Greeted::connect(&server, &tls), async {
            tokio::time::timeout(Duration::from_mins(1), listener.accept())
                .await
                .map(drop)
        });
        assert!(error.is_err());
        assert!(came.is_ok(), "{security:?}: nobody came");

        server.host = Host::new("localhost").unwrap();
        server.reach = Reach::Internet;
        let error = Greeted::connect(&server, &tls).await.unwrap_err();
        assert!(
            matches!(error, ImapError::Net(NetError::NotPublic)),
            "{security:?}: {error:?}"
        );
        // Not `Offline`: the user can type the server in.
        assert_eq!(error.kind(), ErrorKind::PrivateServer);
    }
}
