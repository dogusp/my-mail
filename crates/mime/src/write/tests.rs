use my_mail_compose::{
    AnswerKind, Answering, AttachmentId, DraftSignature, Fragment, RecipientList, Sender,
};
use my_mail_model::{AccountId, MessageId};
use proptest::prelude::*;

use super::*;
use crate::{Block, BodyText, Content, FileRole, Mime, Protection, Scheme};

/// The text of a message in which nothing is protected.
trait OneText {
    fn body(&self) -> BodyText;
    fn html(&self) -> Option<String> {
        self.body().html
    }
    fn text(&self) -> Option<String> {
        self.body().text
    }
}

impl OneText for Content<'_> {
    fn body(&self) -> BodyText {
        match self.blocks.as_slice() {
            [] => BodyText::default(),
            [Block::Text(body)] => body.clone(),
            blocks => panic!("{} blocks", blocks.len()),
        }
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

fn person(name: &str, address: &str) -> Recipient {
    Recipient::new(name, address.parse().unwrap())
}

fn outgoing() -> Outgoing {
    let time = SentTime::new(Timestamp::from_unix_millis(1_797_231_480_000), 180);
    let mut message = Outgoing::new(
        person("Mara Weber", "mara@example.com"),
        time,
        Seed::from_bytes([0xab; 32]),
    );
    message.to = vec![person("Jonas", "jonas@example.com")];
    message.subject = Subject::new("Plans");
    message.text = PlainText("Hello\n".to_owned());
    message
}

fn file(name: &str, content: &[u8]) -> OutgoingFile {
    OutgoingFile {
        name: SafeFileName::new(name),
        media_type: MediaType::of_file_name(name),
        content_id: None,
        content: Attached::File(FileContent::Bytes(content.to_vec())),
    }
}

fn picture(id: &str) -> OutgoingFile {
    OutgoingFile {
        content_id: Some(id.to_owned()),
        ..file("a.png", PNG)
    }
}

fn write_with(message: &Outgoing, options: &WriteOptions) -> String {
    let mut out = Vec::new();
    message.write(options, &mut out).unwrap();
    assert_eq!(message.written_len(options).unwrap(), out.len() as u64);
    let text = String::from_utf8(out).unwrap();
    check(&text);
    text
}

fn write(message: &Outgoing) -> String {
    write_with(message, &WriteOptions::default())
}

/// What holds for every message that is written: short lines, CRLF only.
fn check(text: &str) {
    assert!(text.ends_with("\r\n"));
    let lines = text.split("\r\n").collect::<Vec<_>>();
    assert!(
        lines
            .iter()
            .all(|line| line.len() <= 998 && !line.contains(['\r', '\n', '\0']))
    );
}

fn read(text: &str) -> Mime {
    let mime = Mime::read(text.as_bytes().to_vec()).unwrap();
    assert!(
        mime.parts()
            .all(|part| !part.is_damaged() && !part.is_cut())
    );
    mime
}

#[test]
fn a_plain_message_is_written() {
    assert_eq!(
        write(&outgoing()),
        "Date: Mon, 14 Dec 2026 09:58:00 +0300\r\n\
         From: Mara Weber <mara@example.com>\r\n\
         To: Jonas <jonas@example.com>\r\n\
         Subject: Plans\r\n\
         Message-ID: <abababababababababababababababab@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: 7bit\r\n\
         \r\n\
         Hello\r\n"
    );
}

#[test]
fn a_whole_message_is_built_as_others_build_it() {
    let mut message = outgoing();
    message.html = Some(Html("<p>Grüße <img src=\"cid:p@x\"></p>".to_owned()));
    message.text = PlainText("Grüße".to_owned());
    message.calendar = Some(CalendarPart {
        method: "reply\r\nX".to_owned(),
        text: "BEGIN:VCALENDAR\nEND:VCALENDAR\n".to_owned(),
    });
    message.files = vec![file("a.pdf", b"pdf"), picture("p@x")];
    let mime = read(&write(&message));
    let structure = mime
        .parts()
        .map(|part| part.media_type().to_string())
        .collect::<Vec<_>>();
    assert_eq!(
        structure,
        [
            "multipart/mixed",
            "multipart/alternative",
            "text/plain",
            "multipart/related",
            "text/html",
            "image/png",
            "text/calendar",
            "application/pdf"
        ]
    );
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("Grüße"));
    assert_eq!(content.html(), message.html.map(|html| html.0));
    let roles = content
        .files
        .iter()
        .map(|file| file.role)
        .collect::<Vec<_>>();
    assert_eq!(
        roles,
        [FileRole::Inline, FileRole::Calendar, FileRole::Attachment]
    );
    let calendar = mime.part(&content.calendar().unwrap().path).unwrap();
    assert_eq!(calendar.parameter("method"), Some("REPLYX"));
    assert_eq!(calendar.decode(), b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n");
}

#[test]
fn every_header_is_written() {
    let mut message = outgoing();
    message.reply_to = vec![person("", "team@example.com")];
    message.cc = vec![person("Çağrı", "c@example.com")];
    message.bcc = vec![person("", "secret@example.com")];
    message.importance = Importance::High;
    message.thread =
        ThreadHeaders::answering(Some(&"<2@x>".parse().unwrap()), &["<1@x>".parse().unwrap()]);
    let text = write(&message);
    assert!(!text.contains("secret") && !text.contains("Bcc"));
    let mime = read(&text);
    let read_back = mime.message();
    assert_eq!(
        read_back.reply_to().mailboxes[0].address.as_str(),
        "team@example.com"
    );
    assert_eq!(read_back.cc().mailboxes[0].name.as_str(), "Çağrı");
    assert_eq!(
        read_back.in_reply_to(),
        message
            .thread
            .in_reply_to
            .clone()
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(read_back.references(), message.thread.references);
    assert_eq!(read_back.importance(), Importance::High);
    assert_eq!(read_back.date().unwrap().unix_millis(), 1_797_231_480_000);
    assert_eq!(
        read_back.message_id().unwrap(),
        message.message_id().unwrap()
    );

    // The sender's own copy.
    let options = WriteOptions {
        with_bcc: true,
        draft_mark: Some([1; 16]),
        ..WriteOptions::default()
    };
    message.importance = Importance::Low;
    let mime_text = write_with(&message, &options);
    let mime = read(&mime_text);
    assert_eq!(
        mime.message().bcc().mailboxes[0].address.as_str(),
        "secret@example.com"
    );
    assert_eq!(
        mime.message().header("x-my-mail-draft").as_deref(),
        Some(&*"01".repeat(16))
    );
    assert_eq!(mime.message().importance(), Importance::Low);

    // Nobody but in Bcc.
    message.to.clear();
    message.cc.clear();
    assert!(write(&message).contains("\r\nTo: undisclosed-recipients:;\r\n"));
    assert!(!write_with(&message, &options).contains("undisclosed"));
}

#[test]
fn nothing_about_the_computer_is_in_it() {
    let text = write(&outgoing()).to_lowercase();
    for word in ["my-mail", "x-mailer", "user-agent", "linux", "localhost"] {
        assert!(!text.contains(word), "{word}");
    }
}

#[test]
fn the_same_message_has_the_same_bytes() {
    let mut message = outgoing();
    message.html = Some(Html("<p>x".to_owned()));
    let first = write(&message);
    assert_eq!(write(&message.clone()), first);
    message.seed = Seed::random().unwrap();
    assert_ne!(write(&message), first);
    assert_ne!(message.seed, Seed::random().unwrap());
    assert_eq!(Seed::from_bytes(*message.seed.as_bytes()), message.seed);
}

#[test]
fn international_addresses_need_a_server_for_them() {
    let mut message = outgoing();
    message.to = vec![person("", "jörg@bücher.example")];
    assert!(message.needs_international_server());
    let result = message.write(&WriteOptions::default(), &mut Vec::new());
    assert!(matches!(result, Err(WriteError::NeedsInternationalServer)));
    let options = WriteOptions {
        is_international: true,
        ..WriteOptions::default()
    };
    assert!(write_with(&message, &options).contains("\r\nTo: jörg@bücher.example\r\n"));
    // A domain alone has a form everybody takes, in the Message-ID too.
    message.to = Vec::new();
    message.from = person("", "a@bücher.example");
    assert!(!message.needs_international_server());
    assert!(write(&message).contains("@xn--bcher-kva.example>"));
    message.from = person("", "a@xn--a.example");
    assert!(matches!(
        message.message_id(),
        Err(WriteError::ImpossibleDomain)
    ));
}

#[test]
fn an_attached_message_goes_as_it_is_or_as_a_file() {
    let mut message = outgoing();
    let mail = b"Subject: x\r\n\r\nbody\r\n".to_vec();
    message.files = vec![file("x.eml", &mail)];
    let mime = read(&write(&message));
    let part = mime.part(&"2".parse().unwrap()).unwrap();
    assert_eq!(part.raw_body(), mail);
    assert_eq!(part.message().unwrap().subject().as_str(), "x");
    for mail in [
        &b"Subject: x\n\nUnix"[..],
        "Subject: ü\r\n\r\n".as_bytes(),
        b"Subject: x\r\n\r\na\rb\r\n",
        b"Subject: x\r\n\r\nends\r",
        &[b"X: y\r\n\r\n", &[b'a'; 1000][..]].concat(),
    ] {
        message.files = vec![file("x.eml", mail)];
        let mime = read(&write(&message));
        let part = mime.part(&"2".parse().unwrap()).unwrap();
        assert_eq!(part.media_type(), MediaType::octet_stream());
        assert_eq!(part.decode(), mail);
        assert_eq!(part.file_name().as_str(), "x.eml");
    }
    // A type that is no leaf.
    message.files[0].media_type = "multipart/mixed".parse().unwrap();
    assert!(write(&message).contains("application/octet-stream"));
}

#[test]
fn a_picked_message_stays_and_an_own_one_loses_its_bcc() {
    let clean = b"To: a\r\nBcc: hidden@example.com,\r\n more@example.com\r\n\r\nBcc: text".to_vec();
    let odd = "To: a\nBcc: hidden@example.com\nX-My-Mail-Draft: 1\n\nBcc: text é"
        .as_bytes()
        .to_vec();
    for (mail, encoding) in [(clean, "7bit"), (odd, "base64")] {
        let mut message = outgoing();
        message.files = vec![file("x.eml", &mail), file("own", b"")];
        // Whatever type it is said to have.
        message.files[1].content = Attached::Message(FileContent::Bytes(mail.clone()));
        let mime = read(&write(&message));
        let part = |path: &str| mime.part(&path.parse().unwrap()).unwrap();
        assert_eq!(part("2").decode(), mail);
        assert!(FileContent::Bytes(mail).has_bcc().unwrap());
        for path in ["2", "3"] {
            let header = String::from_utf8(part(path).raw_header().to_vec()).unwrap();
            assert!(header.contains(encoding), "{header}");
        }
        let sent = part("3").decode();
        assert!(!FileContent::Bytes(sent.clone()).has_bcc().unwrap());
        let sent = String::from_utf8(sent).unwrap();
        assert!(sent.starts_with("To: a") && sent.contains("Bcc: text"));
        assert!(!sent.contains("hidden") && !sent.contains("more@") && !sent.contains("Draft"));
    }
    let gone = FileContent::File {
        path: "/nowhere/at/all".into(),
        size: 1,
    };
    assert!(matches!(gone.has_bcc(), Err(WriteError::File(_))));
}

#[test]
fn files_are_read_while_writing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.bin");
    let bytes = (0..200_000_u32)
        .map(|n| n.to_le_bytes()[0])
        .collect::<Vec<_>>();
    std::fs::write(&path, &bytes).unwrap();
    let mut message = outgoing();
    let mut attached = file("a.bin", b"");
    attached.content = Attached::File(FileContent::File {
        path: path.clone(),
        size: 200_000,
    });
    message.files = vec![attached];
    let mime = read(&write(&message));
    assert_eq!(mime.part(&"2".parse().unwrap()).unwrap().decode(), bytes);
    assert!(!format!("{message:?}").contains("a.bin"));

    std::fs::write(&path, b"changed").unwrap();
    let write = |message: &Outgoing| message.write(&WriteOptions::default(), &mut Vec::new());
    assert!(matches!(write(&message), Err(WriteError::FileChanged)));
    message.files[0].content = Attached::File(FileContent::File {
        path: folder.path().to_owned(),
        size: 1,
    });
    assert!(matches!(write(&message), Err(WriteError::File(_))));
    message.files[0].content = Attached::File(FileContent::File {
        path: folder.path().join("none"),
        size: 1,
    });
    assert!(matches!(write(&message), Err(WriteError::File(_))));
}

#[test]
fn a_failure_to_write_is_told() {
    struct Full(usize);
    impl Write for Full {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0 < bytes.len() {
                return Err(io::Error::from(io::ErrorKind::StorageFull));
            }
            self.0 -= bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut message = outgoing();
    message.files = vec![file("a.pdf", b"x")];
    let length = write(&message).len();
    for room in 0..length {
        let result = message.write(&WriteOptions::default(), &mut Full(room));
        assert!(matches!(result, Err(WriteError::Output(_))), "{room}");
    }
    message
        .write(&WriteOptions::default(), &mut Full(length))
        .unwrap();
}

#[test]
fn impossible_content_ids_are_replaced_in_both_places() {
    let mut message = outgoing();
    let odd = "a b/é@example.com";
    let url = PictureSource::Inline(odd.to_owned()).url();
    let longer = PictureSource::Inline(format!("{odd}x")).url();
    message.html = Some(Html(format!(
        "<img src=\"{url}\"><img src=\"cid:ok@x\"><a href=\"{longer}\">"
    )));
    message.files = vec![picture(odd), picture("ok@x"), picture(&"é".repeat(1000))];
    let mime = read(&write(&message));
    let content = mime.message().content();
    let roles = content
        .files
        .iter()
        .map(|file| file.role)
        .collect::<Vec<_>>();
    // The last is not shown.
    assert_eq!(
        roles,
        [FileRole::Inline, FileRole::Inline, FileRole::Attachment]
    );
    assert!(content.html().unwrap().contains(&longer));
    assert_ne!(possible_id("é"), possible_id("è"));
}

#[test]
fn protected_bodies_hold_the_bytes_that_were_signed() {
    let mut message = outgoing();
    message.html = Some(Html("<p>x".to_owned()));
    let mut entity = Vec::new();
    message.write_entity(&mut entity).unwrap();
    assert!(write(&message).as_bytes().ends_with(&entity));
    let armour = "-----BEGIN PGP SIGNATURE-----\n\nabc\n-----END PGP SIGNATURE-----\n";
    let protect = |body: &Protected| {
        let mut out = Vec::new();
        message
            .write_protected(&WriteOptions::default(), body, &mut out)
            .unwrap();
        let text = String::from_utf8(out).unwrap();
        check(&text);
        read(&text)
    };
    let held = FileContent::Bytes(entity.clone());
    for hash in [Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let smime = protect(&Protected::SmimeSigned {
            entity: held.clone(),
            signature: vec![1, 2, 3],
            hash,
        });
        let pgp = protect(&Protected::PgpSigned {
            entity: held.clone(),
            signature: armour.to_owned(),
            hash,
        });
        for (mime, own) in [(smime, Scheme::Smime), (pgp, Scheme::OpenPgp)] {
            let Some(Protection::Signed {
                scheme,
                signed,
                signature,
                hash: name,
            }) = mime.message().protection()
            else {
                panic!("not signed");
            };
            assert_eq!(scheme, own);
            assert_eq!(signed.raw(), entity);
            assert!(name.unwrap().ends_with(hash.size()));
            if own == Scheme::Smime {
                assert_eq!(signature.decode(), [1, 2, 3]);
            } else {
                assert_eq!(signature.decode(), armour.replace('\n', "\r\n").as_bytes());
            }
            let inside = signed.read().unwrap();
            assert_eq!(inside.message().content().html().as_deref(), Some("<p>x"));
            assert_eq!(mime.message().subject().as_str(), "Plans");
        }
    }
    let mime = protect(&Protected::PgpEncrypted {
        data: FileContent::Bytes(armour.into()),
    });
    assert!(matches!(
        mime.message().protection(),
        Some(Protection::PgpEncrypted { .. })
    ));
    for is_authenticated in [true, false] {
        let mime = protect(&Protected::SmimeEncrypted {
            data: held.clone(),
            is_authenticated,
        });
        let Some(Protection::Smime { kind, data }) = mime.message().protection() else {
            panic!("not encrypted");
        };
        assert_eq!(kind == crate::SmimeKind::AuthEnveloped, is_authenticated);
        assert_eq!(data.decode(), entity);
    }
    for data in [&b"\x01"[..], "é".as_bytes(), &[b'a'; 999]] {
        let body = Protected::PgpEncrypted {
            data: FileContent::Bytes(data.to_vec()),
        };
        let result = message.write_protected(&WriteOptions::default(), &body, &mut Vec::new());
        assert!(matches!(result, Err(WriteError::NotArmoured)));
        assert_eq!(format!("{body:?}"), "PgpEncrypted");
    }
}

#[test]
fn a_draft_becomes_a_message() {
    let account = AccountId::random();
    let from = Sender {
        account,
        address: person("Mara", "mara@example.com"),
    };
    let mut draft = Draft::new(from, DraftSignature::None);
    draft.to = [person("", "a@example.com").into()]
        .into_iter()
        .collect::<RecipientList>();
    draft.cc = [person("", "A@example.com").into()]
        .into_iter()
        .collect::<RecipientList>();
    draft.bcc = [person("", "b@example.com").into()]
        .into_iter()
        .collect::<RecipientList>();
    draft.subject = Subject::new("Re: Plans");
    draft.written = Fragment::from_mail("<p>See <img src=\"cid:p@x\"></p>").fragment;
    draft.answering = Some(Answering {
        kind: AnswerKind::Reply,
        message: MessageId::from_raw(1).unwrap(),
        headers: ThreadHeaders::answering(Some(&"<1@x>".parse().unwrap()), &[]),
    });
    let time = SentTime::new(Timestamp::from_unix_millis(0), 0);
    let make = |draft: &Draft| {
        Outgoing::from_draft(draft, draft.body(), time, Seed::from_bytes([1; 32]), |_| {
            Attached::File(FileContent::Bytes(PNG.to_vec()))
        })
    };
    assert!(matches!(make(&draft), Err(WriteError::MissingPictures(1))));
    for (id, name, content_id) in [
        (1, "p.png", Some("p@x")),
        (2, "a.pdf", None),
        (3, "gone.png", Some("gone@x")),
    ] {
        draft.attachments.push(Attachment {
            id: AttachmentId(id),
            name: SafeFileName::new(name),
            size: PNG.len() as u64,
            content_id: content_id.map(str::to_owned),
        });
    }
    let message = make(&draft).unwrap();
    assert_eq!(
        (message.to.len(), message.cc.len(), message.bcc.len()),
        (1, 0, 1)
    );
    let mime = read(&write(&message));
    assert_eq!(mime.message().in_reply_to()[0].as_str(), "<1@x>");
    let content = mime.message().content();
    let roles = content
        .files
        .iter()
        .map(|file| (file.role, file.name.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        roles,
        [(FileRole::Inline, "p.png"), (FileRole::Attachment, "a.pdf")]
    );
    assert_eq!(content.html(), message.html.map(|html| html.0));
}

#[test]
fn a_date_is_one_a_clock_shows() {
    let written = |millis: i64, offset: i32| {
        let words = SentTime::new(Timestamp::from_unix_millis(millis), offset).words();
        let mut out = String::new();
        write_field(&mut out, "Date", &words);
        out.trim().to_owned()
    };
    assert_eq!(written(0, 0), "Date: Thu, 1 Jan 1970 00:00:00 +0000");
    assert_eq!(
        written(1_797_231_480_999, -570),
        "Date: Sun, 13 Dec 2026 21:28:00 -0930"
    );
    assert_eq!(
        written(i64::MIN, -100_000),
        "Date: Thu, 1 Jan 1970 00:00:00 -2359"
    );
    assert_eq!(
        written(i64::MAX, 100_000),
        "Date: Fri, 31 Dec 9999 23:59:59 +2359"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn what_is_written_is_read(
        subject in "\\PC{0,80}",
        name in "\\PC{0,40}",
        text in "(\\PC|[ .\t]|\r\n|\n|From |-- \n|--=_){0,80}",
        html in "(\\PC|<p>|\n){0,80}",
        file_name in "\\PC{0,40}",
        bytes in prop::collection::vec(any::<u8>(), 0..300),
    ) {
        let mut message = outgoing();
        message.subject = Subject::new(&subject);
        message.to = vec![person(&name, "a@example.com"), person("", "b@example.com")];
        message.text = PlainText(text.clone());
        message.html = Some(Html(html.clone()));
        message.files = vec![file(&file_name, &bytes)];
        let mime = read(&write(&message));
        let read_back = mime.message();
        prop_assert_eq!(read_back.subject(), message.subject.clone());
        let to = read_back.to().mailboxes;
        prop_assert_eq!(to.len(), 2);
        prop_assert_eq!(&to[0].name, message.to[0].name());
        let content = read_back.content();
        prop_assert_eq!(content.text().unwrap(), with_crlf(&text));
        prop_assert_eq!(content.html().unwrap(), with_crlf(&html));
        prop_assert_eq!(&content.files[0].name, &message.files[0].name);
        prop_assert_eq!(mime.part(&content.files[0].path).unwrap().decode(), bytes);
    }
}
