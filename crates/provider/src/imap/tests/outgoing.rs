//! A message from the sending to its copy in Sent, against a real server on this computer that keeps everything for itself. Not
//! run by default; `tests/servers.sh` starts it.

use std::future::{pending, ready};

use my_mail_model::{InternetId, Timestamp};
use my_mail_net::{Host, Reach, Trust};
use my_mail_smtp::{Security, Server};

use super::real::{self, Fixed};
use super::*;
use crate::post::{Delivery, Envelope, MessageFacts, Post, Sealed};

const WRITTEN: i64 = 1_798_099_200_000;
const DATE: &str = "Thu, 24 Dec 2026 08:00:00 +0000";

fn letter(name: &str, bcc: &str) -> Vec<u8> {
    format!(
        "From: Ann <ann@example.org>\r\nTo: Ann <ann@example.org>\r\n{bcc}Subject: Lunch\r\nDate: {DATE}\r\n\
         Message-ID: <{name}>\r\nContent-Type: text/plain\r\n\r\n.At one?\r\n..\r\n"
    )
    .into_bytes()
}

#[tokio::test]
#[ignore = "needs a server on this computer: tests/servers.sh"]
async fn a_message_is_sent_found_and_filed_once() {
    let (server, tls) = real::server().await;
    let credentials = || AnyCredentials::new(Fixed::of(&real::var("MY_MAIL_IMAP_USER")));
    let post = Post::new(
        tls.clone(),
        Server {
            host: Host::new("127.0.0.1").unwrap(),
            port: real::var("MY_MAIL_SMTP_PORT").parse().unwrap(),
            security: Security::Tls,
            reach: Reach::Anywhere,
            // The same certificate as for reading.
            trust: server.trust,
        },
        credentials(),
    );
    assert_ne!(server.trust, Trust::System);
    let client = ImapClient::new(server, tls, credentials(), None);
    let mailbox = ImapMailbox::new(client, Capabilities::IMAP);
    let mut other = mailbox.connection().await.unwrap();
    let sent_name = MailboxName::new("Sent").unwrap();
    other.create_folder(&sent_name, None).await.unwrap();
    drop(other);
    let mut holder = Holder::default();
    holder.folders(&mailbox).await.unwrap();
    let (inbox, sent_folder) = (holder.token("Inbox"), holder.token("Sent"));

    let name = "5d0c4b7e91aa4f0f8f1f6f0d3f6f2a77@example.org";
    let (wire, copy) = (letter(name, ""), letter(name, "Bcc: bob@example.org\r\n"));
    let internet_id = InternetId::new(&format!("<{name}>")).unwrap();
    let message = SentMessage {
        internet_id: &internet_id,
        written_at: Timestamp::from_unix_millis(WRITTEN),
        size: wire.len() as u64,
        copy_size: copy.len() as u64,
        since: Some(mailbox.position(&inbox).await.unwrap()),
    };
    assert_eq!(
        mailbox.was_sent(&inbox, &message).await.unwrap(),
        SentLook::Nothing
    );

    let everybody = ["ann@example.org", "bob@example.org"].map(|one| one.parse().unwrap());
    let envelope = Envelope::new(&everybody[0], &everybody).unwrap();
    let mut connection = post.connect().await.unwrap();
    let delivery = connection
        .send(
            Sealed {
                envelope: &envelope,
                facts: MessageFacts::read(wire.as_slice()).unwrap(),
                source: wire.as_slice(),
            },
            || ready(Ok(())),
            pending(),
        )
        .await;
    assert!(matches!(delivery, Delivery::Accepted), "{delivery:?}");
    connection.quit().await;

    // To oneself, so it is in the Inbox; this server keeps no copy in Sent.
    let mut looks = 0;
    let found = loop {
        match mailbox.was_sent(&inbox, &message).await.unwrap() {
            SentLook::Copy(id) => break id,
            SentLook::Nothing if looks < 50 => looks += 1,
            other => panic!("{other:?}"),
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    let placed = mailbox.message(&found).await.unwrap().unwrap();
    assert_eq!(placed.internet_id.as_ref(), Some(&internet_id));
    let in_sent = SentMessage {
        since: None,
        ..message
    };
    assert_eq!(
        mailbox.was_sent(&sent_folder, &in_sent).await.unwrap(),
        SentLook::Nothing
    );
    let mut filed = Vec::new();
    for was_tried in [false, true] {
        let own = OwnMessage {
            internet_id: &internet_id,
            source: &mut copy.as_slice(),
            size: copy.len() as u64,
            date: Some(message.written_at),
            was_tried,
        };
        filed.push(mailbox.file_sent(&sent_folder, own).await.unwrap());
    }
    assert_eq!(filed[0], filed[1]);
    let Kept::There(copy) = &filed[0] else {
        panic!("{filed:?}");
    };
    assert_eq!(
        mailbox.was_sent(&sent_folder, &in_sent).await.unwrap(),
        SentLook::Copy(copy.server_id.clone())
    );
}
