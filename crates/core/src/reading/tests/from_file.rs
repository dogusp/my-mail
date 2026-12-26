//! Messages that are files.

use super::*;

/// A dot of one by one.
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn mail() -> String {
    format!(
        "From: \"Ada\" <ada@example.com>\r\nTo: bob@example.com\r\nSubject: Offer\r\n\
         Date: Mon, 3 Mar 2014 10:12:00 +0000\r\nMessage-ID: <offer@example.com>\r\n\
         Disposition-Notification-To: ada@example.com\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=b\r\n\r\n\
         --b\r\nContent-Type: text/html\r\n\r\n\
         <p>Hello</p><img src=\"cid:dot\"><img src=\"https://example.com/pixel.png\"><script>alert(1)</script>\r\n\
         --b\r\nContent-Type: image/png; name=dot.png\r\nContent-ID: <dot>\r\nContent-Disposition: inline\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{DOT}\r\n\
         --b\r\nContent-Type: application/pdf; name=offer.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n\
         --b\r\nContent-Type: application/octet-stream; name=setup.sh\r\n\r\n#!/bin/sh\r\n\
         --b--\r\n"
    )
}

impl Bench {
    pub(super) fn write(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    pub(super) async fn take(
        &mut self,
        path: &Path,
    ) -> Result<(MessageId, String, Option<String>), PathBuf> {
        self.send(ReadingCommand::TakeFile {
            path: path.to_owned(),
            activation: Some("token".to_owned()),
        });
        self.find(|event| match event {
            ReadingEvent::FromFile {
                message,
                name,
                activation,
                ..
            } => Some(Ok((message, name.as_str().to_owned(), activation))),
            ReadingEvent::NoMessage { path, .. } => Some(Err(path)),
            _ => None,
        })
        .await
    }

    pub(super) fn window(&mut self, id: MessageId) -> PaneId {
        self.panes += 1;
        let pane = PaneId(1000 + self.panes);
        let target = ReadingTarget::Message(id);
        self.send(ReadingCommand::OpenWindow { pane, target });
        pane
    }
}

#[tokio::test]
async fn messages_that_are_dragged_out_are_files_all_or_none() {
    let mut bench = Bench::new().await;
    let subject = |message: &mut RemoteMessage| message.subject = Subject::new("Plans: a/b");
    let mut ids = Vec::new();
    for id in ["m1", "m2"] {
        ids.push(bench.message(id, subject).await);
        let mail = format!("Subject: {id}\r\n\r\nHello\r\n");
        let path = format!("/messages/{id}/$value");
        bench
            .fake
            .serve("GET", &path, bytes_answer(mail.as_bytes()));
    }
    let gone = bench.message("m3", subject).await;
    let missing = error(404, "ErrorItemNotFound");
    bench.fake.serve("GET", "/messages/m3/$value", missing);
    let drag = async |bench: &mut Bench, request, messages: Vec<MessageId>| {
        bench.send(ReadingCommand::DragOut { request, messages });
        bench
            .find(|event| match event {
                ReadingEvent::DragOut { request, result } => Some((request, result)),
                _ => None,
            })
            .await
    };
    let (request, files) = drag(&mut bench, 1, ids.clone()).await;
    let files = files.unwrap();
    assert_eq!((request, files.len()), (1, 2));
    for (file, id) in files.iter().zip(["m1", "m2"]) {
        let read = std::fs::read_to_string(file).unwrap();
        assert!(read.starts_with(&format!("Subject: {id}")));
        let name = file.file_name().unwrap().to_str().unwrap();
        assert!(
            file.extension().is_some_and(|end| end == "eml")
                && name.contains("Plans")
                && !name.contains(['/', ':'])
        );
    }
    assert_ne!(files[0], files[1], "two of one name");
    let folder = files[0].parent().unwrap().to_owned();
    let all = folder.parent().unwrap().to_owned();
    // Another program has them: they stay. Those of the next drag, given up, go.
    bench.send(ReadingCommand::EndDragOut { taken: true });
    let (_, next) = drag(&mut bench, 2, ids.clone()).await;
    let next = next.unwrap();
    bench.send(ReadingCommand::EndDragOut { taken: false });
    let (_, failed) = drag(&mut bench, 3, vec![ids[0], gone]).await;
    assert!(
        matches!(failed, Err(FileProblem::Fetch(problem)) if problem.reason == ProblemReason::NotFound)
    );
    assert!(files[0].exists() && !next[0].exists());
    assert_eq!(
        std::fs::read_dir(&all).unwrap().count(),
        1,
        "no half drag is left"
    );
    let unknown = MessageId::from_raw(9_999).unwrap();
    assert!(drag(&mut bench, 4, vec![unknown]).await.1.is_err());
}

/// Its file is as encrypted as it came, and its name is for everybody.
#[tokio::test]
async fn a_message_that_hides_its_subject_is_dragged_out_without_it() {
    let mut bench = Bench::new().await;
    let id = bench.message("m1", |_| {}).await;
    let note = my_mail_store::OpenedNote {
        protection: my_mail_model::MessageProtection::Encrypted,
        subject: Some(Subject::new("Board minutes")),
        hides_subject: true,
        key: None,
    };
    bench.store.note_opened(id, note).await.unwrap();
    let answer = bytes_answer(b"Subject: ...\r\n\r\nclosed");
    bench.fake.serve("GET", "/messages/m1/$value", answer);
    let messages = vec![id];
    bench.send(ReadingCommand::DragOut {
        request: 1,
        messages,
    });
    let files = bench
        .find(|event| match event {
            ReadingEvent::DragOut { result, .. } => Some(result),
            _ => None,
        })
        .await;
    let files = files.unwrap();
    let name = files[0].file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("Encrypted message.eml"), "{name}");
    assert!(!name.contains("Board"));
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one event after the other")]
async fn a_message_in_a_file_is_read_like_any_other_and_trusted_less() {
    let mut bench = Bench::new().await;
    let path = bench.write("offer-2014.eml", mail().as_bytes());
    let (id, name, token) = bench.take(&path).await.unwrap();
    assert_eq!(
        (name.as_str(), token.as_deref()),
        ("offer-2014.eml", Some("token"))
    );
    assert!(is_from_file(id));
    // What becomes of the file changes nothing.
    std::fs::remove_file(&path).unwrap();
    let pane = bench.window(id);
    let shown = bench.shown().await;
    assert_eq!((shown.pane, shown.total, shown.unread), (pane, 1, 0));
    let read = &shown.messages[0];
    assert_eq!(read.message.subject.as_str(), "Offer");
    assert_eq!(
        read.message.received_at,
        Timestamp::from_unix_millis(1_393_841_520_000)
    );
    assert!(read.open && !read.pictures_allowed && !read.can_always_show_pictures);
    let files = bench
        .find(|event| match event {
            ReadingEvent::Attachments { attachments, .. } => Some(attachments.files),
            _ => None,
        })
        .await;
    let kinds: Vec<_> = files
        .iter()
        .map(|file| (file.name.as_str(), file.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("offer.pdf", FileKind::File),
            ("setup.sh", FileKind::Program)
        ]
    );
    let html = bench.html(id).await;
    assert_eq!(html.pictures, RemotePictures::Blocked);
    assert!(html.parts.contains_key("dot") && !html.message.body().contains("script"));
    // Pictures load when the user asks for them, this once; the sender is never kept.
    bench.send(ReadingCommand::AlwaysShowPictures { pane, message: id });
    assert_eq!(bench.html(id).await.pictures, RemotePictures::Allowed);
    assert_eq!(bench.store.picture_senders().await.unwrap(), []);

    let file = |at: usize| files[at].id.clone();
    let to = bench.dir.path().join("saved.pdf");
    bench.send(ReadingCommand::SaveAttachment {
        file: file(0),
        to: to.clone(),
    });
    assert_eq!(bench.file().await, FileState::Saved(to.clone()));
    assert_eq!(std::fs::read(&to).unwrap(), b"ABC");
    bench.send(ReadingCommand::OpenAttachment {
        file: file(1),
        window: ParentWindow::default(),
    });
    assert_eq!(bench.file().await, FileState::Failed(FileProblem::Program));
    bench.send(ReadingCommand::OpenAttachment {
        file: file(0),
        window: ParentWindow::default(),
    });
    assert_eq!(bench.file().await, FileState::Opened);
    let folder = bench.dir.path().join("all");
    std::fs::create_dir(&folder).unwrap();
    bench.send(ReadingCommand::SaveAllAttachments {
        message: id,
        folder: folder.clone(),
    });
    for _ in 0..2 {
        assert!(matches!(bench.file().await, FileState::Saved(_)));
    }
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["offer.pdf", "setup.sh"],
        "not the picture in the text"
    );

    let to = bench.dir.path().join("again.eml");
    bench.send(ReadingCommand::SaveMessage {
        message: id,
        to: to.clone(),
    });
    assert_eq!(bench.saved().await.unwrap(), to);
    assert_eq!(
        std::fs::read(&to).unwrap(),
        mail().as_bytes(),
        "byte for byte"
    );
    bench.send(ReadingCommand::QuerySource {
        request: 7,
        message: id,
    });
    let (request, source) = bench.source().await;
    let source = source.unwrap();
    assert!(request == 7 && source.whole && source.text.starts_with("From: \"Ada\""));

    // Nothing of it went anywhere, and nobody is told that it was read.
    assert_eq!(bench.fake.0.lock().unwrap().asked, []);
    bench.quiet(|_| false).await;
    bench.send(ReadingCommand::CloseWindow { pane });
    bench.window(id);
    let gone = |event| matches!(event, ReadingEvent::Gone { .. }).then_some(());
    bench.find(gone).await;
}

#[tokio::test]
async fn a_file_that_is_open_is_not_opened_twice() {
    let mut bench = Bench::new().await;
    let path = bench.write("a.eml", mail().as_bytes());
    let other = bench.write("b.eml", mail().as_bytes());
    let (id, ..) = bench.take(&path).await.unwrap();
    assert_eq!(bench.take(&path).await.unwrap().0, id);
    assert_ne!(bench.take(&other).await.unwrap().0, id);
}

#[tokio::test]
async fn what_is_no_message_is_said_to_be_none() {
    let mut bench = Bench::new().await;
    let folder = bench.dir.path().join("folder.eml");
    std::fs::create_dir(&folder).unwrap();
    let picture = bench.write("picture.eml", PNG);
    let empty = bench.write("empty.eml", b"");
    let missing = bench.dir.path().join("missing.eml");
    for path in [folder, picture, empty, missing] {
        assert_eq!(bench.take(&path).await.unwrap_err(), path);
    }
    // One without a date has that of its file, and one without anything else is shown, too.
    let bare = bench.write("bare.eml", b"Subject: Bare\r\n\r\nWords");
    let (id, ..) = bench.take(&bare).await.unwrap();
    bench.window(id);
    let shown = bench.shown().await;
    assert!(shown.messages[0].message.received_at.unix_millis() > 1_700_000_000_000);
    let BodyState::Text(text) = bench.body(id).await else {
        panic!("a text");
    };
    assert_eq!(text.text.trim(), "Words");
}

#[test]
fn the_numbers_are_those_of_nothing_else() {
    let numbers: Vec<i64> = (0..5_000)
        .map(|_| crate::reading::from_file::next_number())
        .collect();
    assert!(numbers.is_sorted_by(|a, b| a < b), "each is another one");
    let id = |raw| MessageId::from_raw(raw).unwrap();
    assert!(numbers.iter().all(|raw| is_from_file(id(*raw))));
    assert!(!is_from_file(id(1)) && !is_from_file(id(i64::MAX)));
}
