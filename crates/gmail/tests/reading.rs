//! Lists, messages, their parts and files, labels and conversations, against the fake Gmail.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{count, mailbox, with_files};
use my_mail_gmail::fake::Fault;
use my_mail_gmail::{
    ErrorKind, GmailError, LabelColor, LabelEdit, LabelVisibility, ListQuery, MessageId, PartBody,
    SystemLabel, ThreadId,
};
use my_mail_model::Timestamp;

fn nobody() -> MessageId {
    MessageId::new("ffffffffffffffff").unwrap()
}

#[tokio::test]
async fn a_list_gives_ids_and_then_what_a_row_shows() {
    let (gmail, client) = mailbox().await;
    let first = gmail.deliver_text("Bob <bob@example.com>", "Lunch", "At noon & not later");
    let second = gmail.deliver_text("eve@example.com", "Plan", "Here");
    let page = client
        .message_page(&ListQuery::labelled(SystemLabel::Inbox), None)
        .await
        .unwrap();
    let ids: Vec<MessageId> = page.items.into_iter().map(|listed| listed.id).collect();
    assert_eq!(ids, [second.clone(), first.clone()]);
    assert_eq!(page.next, None);

    let rows = client
        .message_summaries(&[first.clone(), nobody(), second.clone()])
        .await
        .unwrap();
    let row = rows[0].as_ref().unwrap();
    assert_eq!(row.id, first);
    assert_eq!(row.headers.get("Subject"), Some("Lunch"));
    assert_eq!(row.snippet, "At noon & not later");
    assert!(row.has(SystemLabel::Unread));
    assert!(row.received_at.is_some() && row.size.is_some());
    // Only what was asked for came.
    assert_eq!(row.headers.get("MIME-Version"), None);
    assert_eq!(rows[1], None);
    assert_eq!(rows[2].as_ref().unwrap().id, second);
    assert_eq!(count(&gmail, "POST batch"), 1);
    // 5 for the list, 20 for each message asked for.
    assert_eq!(gmail.units(), 65);

    let labels = client.message_labels(&[first]).await.unwrap();
    let labels = labels[0].as_ref().unwrap();
    assert_eq!(labels.headers.iter().count(), 0);
    assert_eq!(labels.labels.len(), 2);
}

#[tokio::test]
async fn a_long_list_is_read_page_by_page() {
    let (gmail, client) = mailbox().await;
    gmail.page_size(3);
    for number in 0..8 {
        gmail.deliver_text("bob@example.com", &number.to_string(), "x");
    }
    let hidden = gmail.deliver(b"Subject: spam\r\n\r\nx", &["SPAM"]);
    assert_eq!(
        client.all_messages(&ListQuery::all()).await.unwrap().len(),
        8
    );
    assert_eq!(count(&gmail, "GET messages"), 3);
    let everything = ListQuery::all().with_spam_and_trash();
    assert_eq!(client.all_messages(&everything).await.unwrap().len(), 9);
    let spam = client
        .all_messages(&ListQuery::labelled(SystemLabel::Spam))
        .await
        .unwrap();
    assert_eq!(spam[0].id, hidden);
}

#[tokio::test]
async fn a_list_that_goes_round_is_ended() {
    let (gmail, client) = mailbox().await;
    let body = r#"{"messages":[{"id":"1"}],"nextPageToken":"again"}"#.to_owned();
    gmail.fail("GET messages", 5, Fault::Body(body));
    let error = client.all_messages(&ListQuery::all()).await.unwrap_err();
    assert!(matches!(error, GmailError::EndlessList));
    assert_eq!(count(&gmail, "GET messages"), 0);
}

#[tokio::test]
async fn a_search_and_a_time_narrow_a_list() {
    let (gmail, client) = mailbox().await;
    let plain = gmail.deliver_text("bob@example.com", "Lunch", "x");
    let file = gmail.deliver(&with_files("Plan"), &["INBOX"]);
    let with_file = client
        .all_messages(&ListQuery::all().matching("has:attachment"))
        .await
        .unwrap();
    assert_eq!(with_file.len(), 1);
    assert_eq!(with_file[0].id, file);
    let from = client
        .all_messages(&ListQuery::all().matching("from:bob@example.com"))
        .await
        .unwrap();
    assert_eq!(from[0].id, plain);
    let now = Timestamp::now().unix_millis();
    let around = |millis: i64| Timestamp::from_unix_millis(now + millis);
    let recent = ListQuery::all()
        .received_after(around(-60_000))
        .received_before(around(60_000));
    assert_eq!(client.all_messages(&recent).await.unwrap().len(), 2);
    let later = ListQuery::all().received_after(around(60_000));
    assert_eq!(client.all_messages(&later).await.unwrap().len(), 0);
}

#[tokio::test]
async fn a_message_is_read_with_its_parts_and_files() {
    let (gmail, client) = mailbox().await;
    let id = gmail.deliver(&with_files("Plan"), &["INBOX"]);
    let full = client.full_message(&id).await.unwrap().unwrap();
    assert_eq!(full.message.headers.get("subject"), Some("Plan"));
    let content = full.content.unwrap();
    let kinds: Vec<(&str, &str)> = content
        .all()
        .map(|part| (part.id.as_str(), part.media_type.as_str()))
        .collect();
    assert_eq!(kinds[0].1, "multipart/mixed");
    assert_eq!(kinds.len(), 6);
    let text = &content.parts[0].parts[0];
    let PartBody::Here(text) = &text.body else {
        panic!("{text:?}")
    };
    assert!(text.starts_with(b"Tom & Ada's plan"));
    let file = &content.parts[1];
    assert_eq!(file.file_name.as_deref(), Some("plan.pdf"));
    let PartBody::Apart(attachment) = &file.body else {
        panic!("{file:?}")
    };
    let mut out = Vec::new();
    let size = client
        .download_attachment(&id, attachment, &mut out)
        .await
        .unwrap();
    assert_eq!((size, out.as_slice()), (file.size, &b"%PDF-1.7\n"[..]));
    let PartBody::Apart(empty) = &content.parts[2].body else {
        panic!("{:?}", content.parts[2])
    };
    let mut out = Vec::new();
    assert_eq!(
        client
            .download_attachment(&id, empty, &mut out)
            .await
            .unwrap(),
        0
    );
    // An id of another message is none.
    let other = gmail.deliver_text("bob@example.com", "x", "x");
    let error = client
        .download_attachment(&other, attachment, &mut out)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(client.full_message(&nobody()).await.unwrap(), None);
}

#[tokio::test]
async fn the_whole_message_comes_byte_for_byte() {
    let (gmail, client) = mailbox().await;
    let mut raw = with_files("Plan \u{e9}");
    raw.extend((0..300_000_u32).map(|n| n.to_le_bytes()[0]));
    let id = gmail.deliver(&raw, &["INBOX"]);
    let message = client.raw_message(&id).await.unwrap().unwrap();
    assert!(message.bytes == raw);
    assert_eq!(message.message.id, id);
    assert!(!format!("{message:?}").contains("Plan"));
    assert_eq!(client.raw_message(&nobody()).await.unwrap(), None);
}

/// Fails when it is written to.
struct Full;

impl tokio::io::AsyncWrite for Full {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Ready(Err(std::io::ErrorKind::StorageFull.into()))
    }

    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_written_or_read_says_so() {
    let (gmail, client) = mailbox().await;
    let id = gmail.deliver(&with_files("Plan"), &["INBOX"]);
    let content = client
        .full_message(&id)
        .await
        .unwrap()
        .unwrap()
        .content
        .unwrap();
    let PartBody::Apart(attachment) = &content.parts[1].body else {
        panic!("{content:?}")
    };
    let error = client
        .download_attachment(&id, attachment, &mut Full)
        .await
        .unwrap_err();
    assert!(matches!(error, GmailError::Write(_)));
    for body in [
        "{}",
        r#"{"size":5}"#,
        r#"{"data":"%%"}"#,
        "<html>",
        r#"{"data":"AAAA"#,
    ] {
        gmail.fail("attachments", 1, Fault::Body(body.to_owned()));
        let error = client
            .download_attachment(&id, attachment, &mut Vec::new())
            .await
            .unwrap_err();
        assert!(
            matches!(error, GmailError::UnexpectedResponse { status: 200, .. }),
            "{body}: {error}"
        );
    }
}

#[tokio::test]
async fn labels_are_made_changed_counted_and_deleted() {
    let (gmail, client) = mailbox().await;
    let blue = LabelColor::new(0xff_ffff, 0x4a_86e8).unwrap();
    let made = client
        .create_label(&LabelEdit::new().name("Work/Plans").color(blue))
        .await
        .unwrap();
    assert_eq!((made.name.as_str(), made.color), ("Work/Plans", Some(blue)));
    assert!(!made.is_system);
    let again = client
        .create_label(&LabelEdit::new().name("Work/Plans"))
        .await
        .unwrap_err();
    assert_eq!(again.kind(), ErrorKind::AlreadyExists);
    let reserved = client.create_label(&LabelEdit::new().name("SPAM")).await;
    assert_eq!(reserved.unwrap_err().kind(), ErrorKind::Other);
    assert!(client.create_label(&LabelEdit::new()).await.is_err());

    let edit = LabelEdit::new()
        .name("Work/Ideas")
        .visibility(LabelVisibility::ShownIfUnread);
    let changed = client.edit_label(&made.id, &edit).await.unwrap();
    assert_eq!(changed.name, "Work/Ideas");
    assert_eq!(changed.color, Some(blue));
    assert_eq!(changed.visibility, LabelVisibility::ShownIfUnread);
    assert!(client.labels().await.unwrap().contains(&changed));

    let id = gmail.deliver_text("bob@example.com", "x", "x");
    gmail.relabel(&id, &[made.id.as_str()], &[]);
    let counted = client
        .label_counts(&[made.id.clone(), SystemLabel::Inbox.id()])
        .await
        .unwrap();
    let counts = counted[0].as_ref().unwrap().counts.unwrap();
    assert_eq!((counts.messages, counts.unread, counts.threads), (1, 1, 1));
    assert_eq!(
        counted[1].as_ref().unwrap().system(),
        Some(SystemLabel::Inbox)
    );

    client.delete_label(&made.id).await.unwrap();
    client.delete_label(&made.id).await.unwrap();
    assert!(
        !gmail
            .message(&id)
            .unwrap()
            .labels
            .contains(made.id.as_str())
    );
    assert_eq!(
        client
            .label_counts(std::slice::from_ref(&made.id))
            .await
            .unwrap(),
        [None]
    );
    let gone = client.edit_label(&made.id, &edit).await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    assert!(client.delete_label(&SystemLabel::Inbox.id()).await.is_err());
}

#[tokio::test]
async fn a_conversation_has_all_its_messages() {
    let (gmail, client) = mailbox().await;
    let id = gmail.deliver_text("bob@example.com", "Lunch", "x");
    let thread = ThreadId::new(&gmail.message(&id).unwrap().thread).unwrap();
    let thread = client.thread(&thread).await.unwrap().unwrap();
    assert_eq!(thread.messages.len(), 1);
    assert_eq!(thread.messages[0].headers.get("Subject"), Some("Lunch"));
    assert_eq!(gmail.units(), 40);
    let nothing = ThreadId::new("0").unwrap();
    assert_eq!(client.thread(&nothing).await.unwrap(), None);
}

#[tokio::test]
async fn the_profile_says_whose_mailbox_it_is() {
    let (gmail, client) = mailbox().await;
    gmail.deliver_text("bob@example.com", "Lunch", "x");
    let profile = client.profile().await.unwrap();
    assert_eq!(profile.address.as_str(), "ada@example.com");
    assert_eq!(profile.messages, Some(1));
    assert_eq!(profile.history_id, gmail.history_id());
}
