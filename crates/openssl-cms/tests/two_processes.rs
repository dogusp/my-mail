//! A message opened as my-mail will do it: the private key in one process without rights, the content in another.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

mod common;
#[path = "helpers/words.rs"]
mod words;

use std::time::Duration;

use common::{PASSPHRASE, Person, encrypt, text};
use my_mail_cms_envelope::{Cipher, Envelope};
use my_mail_confine::{Error, Event, Helper, Limits, Program, Secret};
use my_mail_openssl_cms::{Recipient, Ticket};
use words::{Do, Say};

async fn helper() -> Helper {
    let program = Program::at(env!("CARGO_BIN_EXE_openssl-cms-test-helper"));
    Helper::start(program, Limits::default()).await.unwrap()
}

/// The answer to one request, and the content that came with it.
async fn ask(helper: &mut Helper, what: &Do, content: &[u8]) -> Result<(Say, Vec<u8>), Error> {
    let mut job = helper.job::<Say, _, _>(what, content)?;
    let (mut said, mut got) = (None, Vec::new());
    while let Some(event) = job.next().await? {
        match event {
            Event::Answer(answer) => said = Some(answer),
            Event::Content(piece) => got.extend_from_slice(&piece),
        }
    }
    Ok((said.unwrap(), got))
}

fn unlock(person: &Person, passphrase: &[u8], message: &[u8]) -> Do {
    Do::Unlock {
        key: person.encrypted().into(),
        passphrase: passphrase.into(),
        header: person.header(message),
    }
}

/// Runs a test that may not take longer than this, whatever hangs.
fn within(seconds: u64, test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(seconds), test).await })
        .unwrap();
}

#[test]
fn a_message_is_opened_by_two_processes_without_rights() {
    within(60, async {
        let text = text(3_000_000);
        for (person, oaep) in [
            (Person::rsa("Mara"), false),
            (Person::rsa("Oskar"), true),
            (Person::curve("Pia", "P-256"), false),
        ] {
            let certificate = person.certificate();
            let all = [Recipient { certificate, oaep }];
            for cipher in [Cipher::Aes256Gcm, Cipher::Aes256Cbc] {
                let message = encrypt(&text, &all, cipher).unwrap();
                let envelope = Envelope::read(&message).unwrap();
                let mut content = envelope.content().collect::<Vec<_>>().concat();

                let mut keys = helper().await;
                let request = unlock(&person, PASSPHRASE, &message);
                let (said, nothing) = ask(&mut keys, &request, b"").await.unwrap();
                let Say::Ticket { ticket, locked } = said else {
                    unreachable!()
                };
                assert_eq!((ticket.len(), nothing.len()), (Ticket::LENGTH, 0));
                // Where a page may be locked at all, OpenSSL's memory is.
                assert_eq!(locked.0, locked.1);
                // It does nothing twice.
                assert!(ask(&mut keys, &request, b"").await.is_err());
                assert!(!keys.is_running());

                let header = envelope.content_header().clone();
                let request = Do::Open { ticket, header };
                let (said, got) = ask(&mut helper().await, &request, &content).await.unwrap();
                assert!(matches!(said, Say::Opened) && got == text);

                if cipher.is_authenticated() {
                    content[1_000_000] ^= 1;
                    let (said, got) = ask(&mut helper().await, &request, &content).await.unwrap();
                    assert!(matches!(said, Say::Failed) && got.is_empty());
                }
            }
        }
    });
}

#[test]
fn a_wrong_passphrase_or_ticket_opens_nothing() {
    within(30, async {
        let mara = Person::rsa("Mara");
        let certificate = mara.certificate();
        let all = [Recipient {
            certificate,
            oaep: false,
        }];
        let message = encrypt(b"text", &all, Cipher::Aes256Gcm).unwrap();
        let request = unlock(&mara, b"wrong", &message);
        let (said, _) = ask(&mut helper().await, &request, b"").await.unwrap();
        assert!(matches!(said, Say::Failed));

        let envelope = Envelope::read(&message).unwrap();
        let request = Do::Open {
            ticket: Secret::zeros(Ticket::LENGTH),
            header: envelope.content_header().clone(),
        };
        let content = envelope.content().collect::<Vec<_>>().concat();
        let (said, got) = ask(&mut helper().await, &request, &content).await.unwrap();
        assert!(matches!(said, Say::Failed) && got.is_empty());
    });
}
