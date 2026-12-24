//! Opening messages: what Gmail says of one in parts has to give what the whole message gives.

use my_mail_mime::Mime;
use my_mail_model::MeetingMessage;
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind};

use super::super::reading::body_and_meeting;
use super::*;
use crate::imap::tests::reading::kinds;
use crate::reading::DownloadError;

const FILES: &str = "From: ada@example.com\nTo: bob@example.com\nSubject: Files\nMIME-Version: 1.0
Content-Type: multipart/mixed; boundary=\"out\"

--out
Content-Type: multipart/alternative; boundary=\"alt\"

--alt
Content-Type: text/plain; charset=utf-8

Plain words
--alt
Content-Type: text/html; charset=utf-8

<p>Shown words</p>
--alt
Content-Type: text/calendar; method=REQUEST

BEGIN:VCALENDAR
END:VCALENDAR
--alt--
--out
Content-Type: application/pdf; name=\"plan.pdf\"
Content-Disposition: attachment; filename=\"plan.pdf\"
Content-Transfer-Encoding: base64

JVBERi0xLjcK
--out
Content-Type: text/plain; name=\"empty.txt\"
Content-Disposition: attachment; filename=\"empty.txt\"


--out
Content-Type: message/rfc822

From: eve@example.com
Subject: The other one

Inside
--out--
";

fn as_a_whole(raw: &[u8]) -> crate::reading::Body {
    body_and_meeting(&Mime::read(raw.to_vec()).unwrap())
}

fn raw(text: &str) -> Vec<u8> {
    text.replace('\n', "\r\n").into_bytes()
}

fn names(files: &[AttachmentRecord]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|file| (file.server_id.as_str(), file.file_name.as_str()))
        .collect()
}

#[tokio::test]
async fn the_parts_say_what_the_whole_says() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    for apart_from in [usize::MAX, 1] {
        // Once with the texts in the message, once with every text to be asked for.
        gmail.texts_apart_from(apart_from);
        for (number, raw) in kinds().into_iter().enumerate() {
            let id = server(&gmail.deliver(&raw, &["INBOX"]));
            let body = mailbox.body(&id).await.unwrap().unwrap();
            assert_eq!(body, as_a_whole(&raw), "{number}, texts from {apart_from}");
            let mime = Mime::read(raw).unwrap();
            for file in mailbox.attachments(&id).await.unwrap() {
                let part = mime
                    .part(&file.server_id.as_str().parse().unwrap())
                    .unwrap();
                assert_eq!(file.file_name, part.file_name(), "{number}");
                if file.kind == AttachmentKind::File {
                    assert_eq!(file.size, part.decoded_len(), "{number}");
                }
                let mut content = Vec::new();
                let length = mailbox
                    .download(&id, Some(&file.server_id), &mut content, u64::MAX, |_| {})
                    .await
                    .unwrap();
                assert_eq!(content, part.decode(), "{number}");
                assert_eq!(length, content.len() as u64);
            }
        }
    }
}

#[tokio::test]
async fn only_what_is_shown_is_fetched() {
    let gmail = FakeGmail::start().await;
    let id = server(&gmail.deliver(&raw(FILES), &["INBOX"]));
    let mailbox = mailbox(&gmail);
    let _ = gmail.take_asked();
    let body = mailbox.body(&id).await.unwrap().unwrap();
    assert_eq!(
        (body.kind, body.content.trim_end()),
        (BodyKind::Html, "<p>Shown words</p>")
    );
    assert_eq!(gmail.take_asked().len(), 1);
    // The list cannot say that it is an invitation; the text does, at no further question.
    assert_eq!(body.meeting, Some(MeetingMessage::Request));

    let invitation = body.invitation.as_ref().unwrap();
    assert_eq!(invitation.parts[0].text, "BEGIN:VCALENDAR\r\nEND:VCALENDAR");

    // A long text is asked for and a long invitation, and the plain text beside them is not.
    gmail.texts_apart_from(1);
    let again = mailbox.body(&id).await.unwrap().unwrap();
    assert_eq!(again, body);
    assert_eq!(count(&gmail, "/attachments/"), 2);

    let files = mailbox.attachments(&id).await.unwrap();
    // The invitation is shown as one and is no file.
    assert_eq!(
        names(&files),
        [
            ("2", "plan.pdf"),
            ("3", "empty.txt"),
            ("4", "The other one.eml")
        ]
    );
    assert_eq!(
        (files[0].size, files[1].size, files[2].kind),
        (9, 0, AttachmentKind::Item)
    );
}

#[tokio::test]
async fn files_and_whole_messages_are_written_as_they_are() {
    let gmail = FakeGmail::start().await;
    let whole = raw(FILES);
    let id = server(&gmail.deliver(&whole, &["INBOX"]));
    let mailbox = mailbox(&gmail);
    let file: ServerId = "2".parse().unwrap();
    let mut progress = Vec::new();
    let mut content = Vec::new();
    let length = mailbox
        .download(&id, Some(&file), &mut content, 9, |now| progress.push(now))
        .await
        .unwrap();
    assert_eq!((length, content.as_slice()), (9, &b"%PDF-1.7\n"[..]));
    let last = progress.last().unwrap();
    assert_eq!((last.received, last.total), (9, Some(9)));

    let mut content = Vec::new();
    let length = mailbox
        .download(&id, None, &mut content, u64::MAX, |_| {})
        .await
        .unwrap();
    assert_eq!((length, &content), (whole.len() as u64, &whole));

    // One byte too many ends it, for a file and for a message.
    for (file, limit) in [(Some(&file), 8), (None, whole.len() as u64 - 1)] {
        let mut content = Vec::new();
        let ended = mailbox
            .download(&id, file, &mut content, limit, |_| {})
            .await;
        assert!(
            matches!(ended, Err(DownloadError::TooLarge { limit: at }) if at == limit),
            "{ended:?}"
        );
        assert!(content.len() as u64 <= limit);
    }
}

/// Takes nothing.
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
async fn what_is_gone_and_what_cannot_be_written_is_said() {
    let gmail = FakeGmail::start().await;
    let there = server(&gmail.deliver(&raw(FILES), &["INBOX"]));
    let mailbox = mailbox(&gmail);
    let file: ServerId = "2".parse().unwrap();
    let is_gone = |error: DownloadError| match error {
        DownloadError::Provider(error) => error.kind() == ErrorKind::NotFound,
        _ => false,
    };
    let gone: ServerId = "18c9999999999999".parse().unwrap();
    assert_eq!(mailbox.body(&gone).await.unwrap(), None);
    let error = mailbox.attachments(&gone).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    let no_part: ServerId = "2.7".parse().unwrap();
    let no_number: ServerId = "logo".parse().unwrap();
    for (message, file) in [
        (&gone, Some(&file)),
        (&gone, None),
        (&there, Some(&no_part)),
        (&there, Some(&no_number)),
    ] {
        let error = mailbox
            .download(message, file, &mut Vec::new(), u64::MAX, |_| {})
            .await
            .unwrap_err();
        assert!(is_gone(error));
    }
    for file in [Some(&file), None] {
        let error = mailbox
            .download(&there, file, &mut Full, u64::MAX, |_| {})
            .await
            .unwrap_err();
        assert!(matches!(error, DownloadError::Write(_)), "{error:?}");
    }
    gmail.fail("GET messages", 9, Fault::status(500, "backendError"));
    let error = mailbox.body(&there).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

#[tokio::test]
async fn what_a_calendar_makes_of_a_mail_is_known_once_it_is_read() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    for (kind, meeting) in [
        (
            "text/calendar; method=REQUEST",
            Some(MeetingMessage::Request),
        ),
        (
            "text/calendar; charset=utf-8; method=\"reply\"",
            Some(MeetingMessage::Response),
        ),
        ("text/calendar; method=CANCEL", Some(MeetingMessage::Notice)),
        // A calendar somebody sends along is a file.
        ("text/calendar; method=PUBLISH", None),
        ("text/calendar", None),
        ("application/ics; method=REQUEST", None),
        ("text/html", None),
    ] {
        let id = server(&gmail.deliver(
            &raw(&FILES.replace("text/calendar; method=REQUEST", kind)),
            &["INBOX"],
        ));
        let listed = mailbox.message(&id).await.unwrap().unwrap();
        assert_eq!(listed.message.meeting, None);
        let body = mailbox.body(&id).await.unwrap().unwrap();
        assert_eq!(body.meeting, meeting, "{kind}");
    }
}

#[tokio::test]
async fn only_an_invitation_of_the_mail_itself_is_read() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let invitation = "text/calendar; method=REQUEST";
    let big = format!("BEGIN:VCALENDAR\n{}", "X-A:b\n".repeat(1_000_000));
    for (text, asked) in [
        (FILES.replace(invitation, "text/calendar"), 1),
        // Too large to be one, which is known without asking for it.
        (FILES.replace("BEGIN:VCALENDAR\n", &big), 1),
        (
            FILES.replace("Content-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR", "Content-Type: message/rfc822\n\nContent-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR"),
            1,
        ),
    ] {
        let id = server(&gmail.deliver(&raw(&text), &["INBOX"]));
        gmail.texts_apart_from(1);
        let _ = gmail.take_asked();
        let body = mailbox.body(&id).await.unwrap().unwrap();
        assert_eq!(body.invitation, None);
        assert_eq!(count(&gmail, "/attachments/"), asked);
    }
}

#[tokio::test]
async fn invitations_share_one_limit() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let invitation =
        "--alt\nContent-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR\nEND:VCALENDAR\n";
    let of = |name: &str, lines: usize| {
        let filler = "X-A:b\n".repeat(lines);
        format!(
            "--alt\nContent-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR\nX-NAME:{name}\n{filler}END:VCALENDAR\n"
        )
    };
    // Seven bytes a line: 2.8 MB each of the large ones, of which only one fits in 4 MiB. A small one still does.
    let parts = [of("one", 400_000), of("two", 400_000), of("three", 1)].concat();
    assert!(FILES.contains(invitation));
    let id = server(&gmail.deliver(&raw(&FILES.replace(invitation, &parts)), &["INBOX"]));
    gmail.texts_apart_from(1);
    let _ = gmail.take_asked();
    let body = mailbox.body(&id).await.unwrap().unwrap();
    let found = body.invitation.expect("those that fit");
    let names: Vec<_> = ["one", "two", "three"]
        .into_iter()
        .filter(|name| {
            let line = format!("X-NAME:{name}\r\n");
            found.parts.iter().any(|part| part.text.contains(&line))
        })
        .collect();
    assert_eq!(names, ["one", "three"]);
    assert_eq!(found.parts.len(), 2);
    // Whole or not at all: a text that is cut could lack another day, or who is invited.
    for part in &found.parts {
        assert!(part.text.trim_end().ends_with("END:VCALENDAR"));
    }
    // It could not be had, however often it is asked for, so the message is read to its end.
    assert!(found.is_whole);
    // The one that is too large was not asked for: the shown text and two calendars were.
    assert_eq!(count(&gmail, "/attachments/"), 3);
}
