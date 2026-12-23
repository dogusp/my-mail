//! Nothing private is logged, at any level. In a program of its own: what is logged is decided once
//! for all threads, and other tests would take part in it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::io;
use std::sync::{Arc, Mutex};

use my_mail_net::{Credential, Host, Reach, TlsClient, Trust};
use my_mail_smtp::{Connection, Envelope, MessageFacts, Security, Server};
use tokio::net::TcpListener;

use common::{Act, MESSAGE, Notes, PASSWORD, Script, Talk, USER};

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

#[tokio::test]
async fn nothing_private_is_logged() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();
    let refusal = "550 5.1.1 no eve@example.org, secret plan\r\n";
    let tls = TlsClient::load().await.unwrap();
    for script in [
        Script::default(),
        Script::default().on("AUTH", Act::Say(refusal)),
        Script::default().on("RCPT", Act::Say(refusal)),
        Script::default().on(MESSAGE, Act::Say(refusal)),
        Script::default().on(MESSAGE, Act::Leave("")),
        Script::default().on("DATA", Act::Leave("eve?\r\n")),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Server {
            host: Host::new("127.0.0.1").unwrap(),
            port: listener.local_addr().unwrap().port(),
            security: Security::PretendTls,
            reach: Reach::Anywhere,
            trust: Trust::System,
        };
        let task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            Talk::new(stream, script, Notes::default()).run(true).await
        });
        let connection = Connection::open(&tls, &server).await.unwrap();
        let credential = Credential::password(USER, PASSWORD.into()).unwrap();
        if let Ok(mut sender) = connection.sign_in(credential).await {
            let envelope = Envelope::new(
                &USER.parse().unwrap(),
                [&"eve@example.org".parse().unwrap()],
            )
            .unwrap();
            let message = &b"Subject: secret plan\r\n\r\nBob knows.\r\n"[..];
            let facts = MessageFacts::read(message).unwrap();
            let mark = || async { Ok(()) };
            let result = sender
                .send(&envelope, facts, message, mark, std::future::pending())
                .await;
            tracing::info!(
                ?result,
                ?sender,
                ?envelope,
                ?server,
                "as a caller would log it"
            );
            if let Err(error) = result {
                tracing::info!(%error, "as a caller would log it");
            }
            sender.quit().await;
        }
        task.await.unwrap();
    }
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for expected in [
        "the server answered",
        "550 5.1.1",
        "PLAIN",
        "the server took the message",
    ] {
        assert!(text.contains(expected), "{expected} not in {text}");
    }
    let password_sent = "AGFubkBleGFtcGxlLm9yZwBjb3JyZWN0IGhvcnNl";
    for private in [
        "ann@",
        "eve",
        "example",
        "secret",
        "Bob",
        "horse",
        "4711",
        "127.0.0.1",
        password_sent,
    ] {
        assert!(!text.contains(private), "{private} in {text}");
    }
}
