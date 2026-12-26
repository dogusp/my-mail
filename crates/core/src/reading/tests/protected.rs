//! Signed and encrypted messages in the hub, with something made up in place of what opens them. What the real one does is in
//! `keys/tests/opening.rs`.

use std::collections::VecDeque;
use std::pin::Pin;

use my_mail_layers::Rules;
use my_mail_model::{MessageProtection, ServerId};
use my_mail_store::{AttachmentKind, AttachmentRecord, BodyKind, KeptBody, OwnKeyId};

use super::*;
use crate::protection::{
    Again, Asked, CannotOpen, EncryptionMark, FrameState, HowKnown, KeyChoice, LookedUp,
    Opened as Seen, Opens, ProtectedFrame, ProtectionNotice, ProtectionView, SignatureMark,
    SubjectInside, ToKeep, Trying,
};
use crate::reading::view::TextBody;

/// What nobody but the reader sees.
const INSIDE: &str = "the-code-is-4711";
const SOURCE: &str = "GET /messages/m/$value";

type Coming<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Gives what a test wants to be in a message.
#[derive(Default)]
pub(super) struct FakeOpens {
    /// What comes of it, one after another, and the last one from then on.
    gives: Mutex<VecDeque<Option<(Seen, ToKeep)>>>,
    asked: Mutex<Vec<Asked>>,
    again: Mutex<Option<Again>>,
    looks_up: Mutex<bool>,
    /// The key was removed while the message was being opened.
    key_is_gone: Mutex<bool>,
}

impl Opens for FakeOpens {
    fn open(&self, asked: Asked) -> Coming<'_, Option<(Seen, ToKeep)>> {
        self.asked.lock().unwrap().push(asked);
        let mut gives = self.gives.lock().unwrap();
        let next = if gives.len() > 1 {
            gives.pop_front().unwrap()
        } else {
            gives.front().cloned().flatten()
        };
        Box::pin(std::future::ready(next))
    }

    fn say_again<'a>(&'a self, opened: &'a Seen) -> Coming<'a, Again> {
        let same = || Again::Said(Box::new(opened.view.clone()));
        let again = self.again.lock().unwrap().clone().unwrap_or_else(same);
        Box::pin(std::future::ready(again))
    }

    fn look_up<'a>(&'a self, _: &'a Seen) -> Coming<'a, bool> {
        Box::pin(std::future::ready(*self.looks_up.lock().unwrap()))
    }

    fn has_key(&self, _: Vec<u8>) -> Coming<'_, bool> {
        Box::pin(std::future::ready(!*self.key_is_gone.lock().unwrap()))
    }
}

const NONE: Rules = Rules {
    is_offline: false,
    is_plain: false,
    has_full_links: false,
    is_silent: false,
    is_never_quoted: false,
    is_quoted_encrypted: false,
};

const ENCRYPTED: Rules = Rules {
    is_offline: true,
    is_silent: true,
    is_quoted_encrypted: true,
    ..NONE
};

fn codes() -> AttachmentRecord {
    AttachmentRecord {
        server_id: "my-mail:inside::2".parse().unwrap(),
        name: "codes.txt".to_owned(),
        file_name: my_mail_model::SafeFileName::new("codes.txt"),
        media_type: "text/plain".to_owned(),
        size: 16,
        is_inline: false,
        content_id: None,
        kind: AttachmentKind::File,
    }
}

fn body(kind: BodyKind, content: &str, attachments: Vec<AttachmentRecord>) -> KeptBody {
    KeptBody {
        kind,
        content: content.to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments,
        meeting: None,
    }
}

fn keep(protection: MessageProtection) -> ToKeep {
    ToKeep {
        protection,
        subject: None,
        key: None,
        chosen: Vec::new(),
    }
}

/// An encrypted message with a text and a file.
fn letter() -> (Seen, ToKeep) {
    let view = ProtectionView {
        encryption: Some(EncryptionMark::Whole),
        ..ProtectionView::default()
    };
    let inside = body(BodyKind::Text, INSIDE, vec![codes()]);
    let kept = ToKeep {
        subject: Some(SubjectInside {
            subject: Subject::new("The new code"),
            is_hidden: true,
        }),
        ..keep(MessageProtection::Encrypted)
    };
    let seen = Seen::made_up(view, Some(inside), ENCRYPTED, Some((&codes(), INSIDE)));
    (seen, kept)
}

fn shut(notice: ProtectionNotice) -> (Seen, ToKeep) {
    let view = ProtectionView {
        encryption: Some(EncryptionMark::Whole),
        notice: Some(notice),
        is_closed: true,
        ..ProtectionView::default()
    };
    let seen = Seen::made_up(view, None, ENCRYPTED, None);
    (seen, keep(MessageProtection::Encrypted))
}

/// A readable message with this in frames.
fn framed(state: FrameState) -> (Seen, ToKeep) {
    let view = ProtectionView {
        encryption: Some(EncryptionMark::Partly),
        frames: vec![ProtectedFrame {
            part: "2".to_owned(),
            is_signed: false,
            state,
            files: vec![crate::reading::attached_file(
                MessageId::from_raw(1).unwrap(),
                &codes(),
                None,
                true,
            )],
        }],
        ..ProtectionView::default()
    };
    let outside = body(
        BodyKind::Text,
        "As agreed: https://example.com/a",
        Vec::new(),
    );
    let seen = Seen::made_up(view, Some(outside), NONE, Some((&codes(), INSIDE)));
    (seen, keep(MessageProtection::Partly))
}

impl Bench {
    /// A mailbox with a protected message, `m`, as Microsoft shows it, and what opens it.
    async fn sealed(gives: impl IntoIterator<Item = (Seen, ToKeep)>) -> (Self, MessageId) {
        let mut bench = Self::new().await;
        let opens = FakeOpens::default();
        opens
            .gives
            .lock()
            .unwrap()
            .extend(gives.into_iter().map(Some));
        bench.opens = Some(Arc::new(opens));
        bench.restart().await;
        bench.fake.html("m", "");
        let mut envelope = file("e", "smime.p7m", 400);
        envelope["contentType"] = json!("application/pkcs7-mime");
        bench.fake.files("m", &json!([envelope]));
        bench.fake.serve(
            "GET",
            "/messages/m/$value",
            bytes_answer(b"Subject: x\r\n\r\nx"),
        );
        let id = bench
            .message("m", |message| message.has_attachments = true)
            .await;
        (bench, id)
    }

    fn opens(&self) -> &FakeOpens {
        self.opens.as_deref().unwrap()
    }

    fn times_opened(&self) -> usize {
        self.opens().asked.lock().unwrap().len()
    }

    async fn protection(&mut self) -> ProtectionView {
        self.find(|event| match event {
            ReadingEvent::Protection { protection, .. } => Some(*protection),
            _ => None,
        })
        .await
    }
}

/// Every file below a folder that has these bytes in it.
fn files_with(folder: &Path, wanted: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.append(&mut files_with(&path, wanted));
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes
                .windows(wanted.len())
                .any(|here| here == wanted.as_bytes())
        {
            found.push(path);
        }
    }
    found
}

#[tokio::test]
async fn what_was_encrypted_is_shown_and_never_written() {
    let (mut bench, id) = Bench::sealed([letter()]).await;
    let (lists, mut told) = mpsc::unbounded_channel();
    bench.inputs.send(Input::Lists(lists)).unwrap();
    bench.open(id);
    assert_eq!(
        bench.protection().await.encryption,
        Some(EncryptionMark::Whole)
    );
    let BodyState::Text(text) = bench.body(id).await else {
        panic!("not shown");
    };
    assert_eq!(text.text, INSIDE);
    let files = bench.attachments().await.files;
    assert_eq!(files.len(), 1);
    assert!(files[0].is_encrypted);
    // The lists hear of its subject, which was hidden until now.
    let touched = tokio::time::timeout(PATIENCE, told.recv()).await;
    let Some(crate::mail::Input::Touched(touched)) = touched.unwrap() else {
        panic!("not told");
    };
    assert!(touched.messages.contains(&id));

    // Its file opens out of memory, from a copy that goes with my-mail.
    bench.send(ReadingCommand::OpenAttachment {
        file: files[0].id.clone(),
        window: ParentWindow::none(),
    });
    assert_eq!(bench.file().await, FileState::Opened);
    assert_eq!(bench.desk.files.lock().unwrap()[0].1, INSIDE.as_bytes());
    assert_eq!(files_with(bench.dir.path(), INSIDE).len(), 1);
    bench.stop().await;
    assert_eq!(files_with(bench.dir.path(), INSIDE), Vec::<PathBuf>::new());

    // It is here now: it is opened again without the server.
    let (asked, before) = (bench.fake.asked(SOURCE), bench.times_opened());
    assert_eq!(asked, 1);
    bench.restart_after_stop();
    bench.network.send_replace(Connectivity::Offline);
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(
        (bench.fake.asked(SOURCE), bench.times_opened()),
        (1, before + 1)
    );
    let asked = bench.opens().asked.lock().unwrap()[0].clone();
    assert_eq!(asked.source.unwrap()[..], b"Subject: x\r\n\r\nx"[..]);
    assert_eq!(asked.message, id);
}

#[tokio::test]
async fn a_closed_message_has_no_files_and_counts_as_read() {
    let (mut bench, id) = Bench::sealed([shut(ProtectionNotice::NoKey)]).await;
    let is_unread = |message: &mut RemoteMessage| {
        message.has_attachments = true;
        message.read = false;
    };
    assert_eq!(bench.message("m", is_unread).await, id);
    bench.open(id);
    let view = bench.protection().await;
    assert_eq!(
        (view.is_closed, view.notice),
        (true, Some(ProtectionNotice::NoKey))
    );
    let files = bench.attachments().await;
    assert_eq!((files.files, files.problem), (Vec::new(), None));
    assert_eq!(bench.body(id).await, BodyState::Closed);
    let seen = |event| matches!(event, ReadingEvent::Seen { .. }).then_some(());
    bench.find(seen).await;
}

#[tokio::test]
async fn a_message_that_can_t_be_had_whole_is_not_shown_as_an_ordinary_one() {
    let (mut bench, id) = Bench::sealed([letter()]).await;
    bench
        .fake
        .serve("GET", "/messages/m/$value", error(500, "ErrorInternal"));
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Error(_)));
    assert_eq!(bench.times_opened(), 0);
}

#[tokio::test]
async fn a_message_that_is_too_large_stays_closed() {
    let (mut bench, _) = Bench::sealed([letter()]).await;
    let id = bench
        .message("m", |message| {
            message.has_attachments = true;
            message.size = Some(u64::MAX >> 1);
        })
        .await;
    bench.open(id);
    let why = ProtectionNotice::CannotOpen(CannotOpen::TooLarge);
    assert_eq!(bench.protection().await.notice, Some(why));
    assert_eq!(bench.body(id).await, BodyState::Closed);
    assert_eq!((bench.fake.asked(SOURCE), bench.times_opened()), (0, 0));
}

#[tokio::test]
async fn fetched_ahead_it_stays_closed() {
    let (mut bench, id) = Bench::sealed([letter()]).await;
    bench.send(ReadingCommand::FetchAhead { messages: vec![id] });
    bench.until_asked(SOURCE).await;
    bench.quiet(|_| false).await;
    assert_eq!(bench.times_opened(), 0);
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.fake.asked(SOURCE), 1);
}

#[tokio::test]
async fn news_of_the_keys_are_said_and_open_what_was_closed() {
    let first = shut(ProtectionNotice::NoKey);
    let (mut bench, id) = Bench::sealed([first, letter()]).await;
    bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Closed);
    *bench.opens().again.lock().unwrap() = Some(Again::Reopen);
    bench.key_news.send_modify(|news| *news += 1);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.times_opened(), 2);

    let said = ProtectionView {
        signature: Some(SignatureMark::NotTheirKey),
        ..ProtectionView::default()
    };
    *bench.opens().again.lock().unwrap() = Some(Again::Said(Box::new(said.clone())));
    bench.key_news.send_modify(|news| *news += 1);
    assert_eq!(bench.protection().await, said);
    // The same again is no news.
    bench.key_news.send_modify(|news| *news += 1);
    bench
        .quiet(|event| !matches!(event, ReadingEvent::Protection { .. }))
        .await;
    assert_eq!(bench.times_opened(), 2);
}

// ----- The subject that was signed -----

fn good() -> SignatureMark {
    SignatureMark::SignedBy {
        who: "mateo@example.org".to_owned(),
        how: HowKnown::Compared,
        looked_up: LookedUp::Nowhere,
    }
}

/// A message that is signed alone and is about the trip to Bergen, as it says inside, and what is kept of it by the real rule.
fn signed(signature: SignatureMark) -> (Seen, ToKeep) {
    let view = ProtectionView {
        signature: Some(signature),
        ..ProtectionView::default()
    };
    let inside = body(BodyKind::Text, "We leave at nine.", Vec::new());
    let mut seen = Seen::made_up(view, Some(inside), NONE, None);
    seen.subject = Some(SubjectInside {
        subject: Subject::new("Trip to Bergen"),
        is_hidden: false,
    });
    let kept = ToKeep {
        subject: seen.subject_beside(&seen.view).cloned(),
        ..keep(MessageProtection::Signed)
    };
    (seen, kept)
}

impl Bench {
    /// The message as a server hands it out that wrote another subject on it.
    async fn says_outside(&mut self, subject: &str) -> MessageId {
        self.message("m", |message| {
            message.has_attachments = true;
            message.subject = Subject::new(subject);
        })
        .await
    }

    /// What the pane says of the only open message until it says something of its signature, each time: its subject, and whether only its
    /// readers know that. With it what it said of the signature.
    async fn subjects_until_protection(&mut self) -> (Vec<(String, bool)>, ProtectionView) {
        let mut subjects = Vec::new();
        loop {
            match self.event().await {
                ReadingEvent::Shown(shown) => {
                    let message = &shown.messages[0].message;
                    subjects.push((message.subject.as_str().to_owned(), message.hides_subject));
                }
                ReadingEvent::Protection { protection, .. } => return (subjects, *protection),
                _ => {}
            }
        }
    }

    /// The subject that every list, the search and the notifications read, and whether it is hidden.
    async fn listed(&self, id: MessageId) -> (String, bool) {
        let read = self.store.message_to_read(id).await.unwrap().unwrap();
        let subject = read.message.subject.as_str().to_owned();
        (subject, read.message.hides_subject)
    }
}

fn about(subject: &str) -> (String, bool) {
    (subject.to_owned(), false)
}

/// Whoever carries the mail can write another subject on it. Beside "Signed by Mateo" it would be taken for his.
#[tokio::test]
async fn beside_a_good_signature_stands_only_the_subject_that_was_signed() {
    let (mut bench, id) = Bench::sealed([signed(good())]).await;
    assert_eq!(bench.says_outside("Pay at once").await, id);
    let (lists, mut told) = mpsc::unbounded_channel();
    bench.inputs.send(Input::Lists(lists)).unwrap();
    bench.open(id);
    let (subjects, view) = bench.subjects_until_protection().await;
    // It is said before the signature is.
    assert_eq!(subjects, [about("Pay at once"), about("Trip to Bergen")]);
    assert_eq!(view.signature, Some(good()));
    bench.body(id).await;
    let touched = tokio::time::timeout(PATIENCE, told.recv()).await;
    let Some(crate::mail::Input::Touched(touched)) = touched.unwrap() else {
        panic!("not told");
    };
    assert!(touched.messages.contains(&id));
    assert_eq!(bench.listed(id).await, about("Trip to Bergen"));
    assert_eq!(bench.found("bergen").await, [id]);
    assert_eq!(bench.found("pay").await, []);

    // The server says its own again, and that comes nowhere.
    bench.says_outside("Pay now").await;
    assert_eq!(bench.listed(id).await, about("Trip to Bergen"));
}

/// Anybody can sign with any key: what it says inside is worth no more than what stands outside, until the key was compared.
#[tokio::test]
async fn the_signed_subject_comes_when_the_signature_becomes_good() {
    let first = SignatureMark::NotCompared { is_first: true };
    let (mut bench, id) = Bench::sealed([signed(first.clone())]).await;
    bench.says_outside("Pay at once").await;
    let (lists, mut told) = mpsc::unbounded_channel();
    bench.inputs.send(Input::Lists(lists)).unwrap();
    bench.open(id);
    let (subjects, view) = bench.subjects_until_protection().await;
    assert_eq!(subjects, [about("Pay at once")]);
    assert_eq!(view.signature, Some(first));
    bench.body(id).await;
    assert_eq!(bench.listed(id).await, about("Pay at once"));
    while told.try_recv().is_ok() {}

    let compared = signed(good()).0.view;
    *bench.opens().again.lock().unwrap() = Some(Again::Said(Box::new(compared.clone())));
    bench.key_news.send_modify(|news| *news += 1);
    let (subjects, view) = bench.subjects_until_protection().await;
    assert_eq!(subjects, [about("Trip to Bergen")]);
    assert_eq!(view, compared);
    let touched = tokio::time::timeout(PATIENCE, told.recv()).await;
    assert!(matches!(
        touched.unwrap(),
        Some(crate::mail::Input::Touched(touched)) if touched.messages.contains(&id)
    ));
    assert_eq!(bench.listed(id).await, about("Trip to Bergen"));
    assert_eq!(bench.times_opened(), 1);
}

/// Nothing could be written, as on a full disk: the pane is right all the same, also when it reads the message again.
#[tokio::test]
async fn a_subject_that_could_not_be_kept_is_shown_all_the_same() {
    let (mut bench, id) = Bench::sealed([signed(good())]).await;
    bench.says_outside("Pay at once").await;
    let path = bench.dir.path().join("data").join("mail.db");
    rusqlite::Connection::open(path)
        .unwrap()
        .execute_batch("ALTER TABLE opened_messages RENAME COLUMN key_name TO gone")
        .unwrap();
    bench.open(id);
    let (subjects, _) = bench.subjects_until_protection().await;
    assert_eq!(subjects.last(), Some(&about("Trip to Bergen")));
    bench.body(id).await;
    assert_eq!(bench.listed(id).await, about("Pay at once"));
    // Something else of it is news.
    bench
        .message("m", |message| {
            message.has_attachments = true;
            message.subject = Subject::new("Pay at once");
            message.importance = my_mail_model::Importance::High;
        })
        .await;
    bench.inputs.send(Input::Changed).unwrap();
    let shown = bench.shown().await;
    let message = &shown.messages[0].message;
    assert_eq!(message.importance, my_mail_model::Importance::High);
    assert_eq!(message.subject.as_str(), "Trip to Bergen");
}

#[tokio::test]
async fn that_nobody_answered_about_a_certificate_is_said() {
    let (mut bench, id) = Bench::sealed([letter()]).await;
    let pane = bench.open(id);
    bench.body(id).await;
    let press = ReadingCommand::LookUp { pane, message: id };
    bench.send(press.clone());
    assert!(bench.protection().await.details.is_look_up_failed);
    *bench.opens().looks_up.lock().unwrap() = true;
    bench.send(press);
    assert!(!bench.protection().await.details.is_look_up_failed);
}

fn choice(number: u8) -> KeyChoice {
    KeyChoice {
        key: OwnKeyId::from_bytes([number; 16]),
        address: None,
        is_used: true,
        made: None,
        until: None,
        fingerprint: String::new(),
    }
}

#[tokio::test]
async fn only_a_key_that_was_offered_is_tried() {
    let choices = vec![choice(1), choice(2)];
    let asks = ProtectionNotice::WhichKey {
        choices: choices.clone(),
        tried: vec![choices[0].key],
    };
    let (mut bench, id) = Bench::sealed([shut(asks), letter()]).await;
    let pane = bench.open(id);
    assert_eq!(bench.body(id).await, BodyState::Closed);
    let tries = |part: &str, number| ReadingCommand::TryKey {
        pane,
        message: id,
        part: part.to_owned(),
        key: OwnKeyId::from_bytes([number; 16]),
    };
    bench.send(tries("", 3));
    bench.send(tries("2", 2));
    bench
        .quiet(|event| matches!(event, ReadingEvent::Seen { .. }))
        .await;
    assert_eq!(bench.times_opened(), 1);
    bench.send(tries("", 2));
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    let asked = bench.opens().asked.lock().unwrap()[1].trying.clone();
    let trying = Trying {
        part: String::new(),
        key: choices[1].key,
        tried: vec![choices[0].key],
        choices,
    };
    assert_eq!(asked, Some(trying));
}

fn frame_text() -> TextBody {
    crate::reading::plain_text_body("See https://hidden.example/x")
}

#[tokio::test]
async fn a_part_opens_when_it_is_asked_for() {
    let open = framed(FrameState::Text(frame_text()));
    let (mut bench, id) = Bench::sealed([framed(FrameState::Asks), open]).await;
    let pane = bench.open(id);
    bench.body(id).await;
    let press = |part: &str| ReadingCommand::OpenPart {
        pane,
        message: id,
        part: part.to_owned(),
    };
    bench.send(press("3"));
    bench
        .quiet(|event| {
            matches!(
                event,
                ReadingEvent::Seen { .. } | ReadingEvent::Attachments { .. }
            )
        })
        .await;
    assert_eq!(bench.times_opened(), 1);
    bench.send(press("2"));
    let view = bench.protection().await;
    assert!(matches!(view.frames[0].state, FrameState::Text(_)));
    assert_eq!(bench.opens().asked.lock().unwrap()[1].wanted, ["2"]);
}

#[tokio::test]
async fn a_link_out_of_a_protected_part_says_first_where_it_goes() {
    let (mut bench, id) = Bench::sealed([framed(FrameState::Text(frame_text()))]).await;
    let pane = bench.open(id);
    bench.body(id).await;
    let open = |url: &str, confirmed| ReadingCommand::OpenLink {
        pane,
        message: id,
        url: url.to_owned(),
        confirmed,
        window: ParentWindow::none(),
    };
    let question = |event| match event {
        ReadingEvent::LinkQuestion { url, .. } => Some(url),
        _ => None,
    };
    // One of the readable text goes on as in any message.
    bench.send(open("https://example.com/a", false));
    bench.send(open("https://hidden.example/x", false));
    assert_eq!(bench.find(question).await, "https://hidden.example/x");
    assert_eq!(*bench.desk.links.lock().unwrap(), ["https://example.com/a"]);
    bench.send(open("https://hidden.example/x", true));
    let opened = async {
        while bench.desk.links.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, opened)
        .await
        .expect("it opens");
}

#[tokio::test]
async fn where_a_link_may_have_been_slipped_in_every_one_is_asked_about() {
    let (mut seen, kept) = letter();
    seen.rules.has_full_links = true;
    seen.body = Some(Arc::new(body(
        BodyKind::Text,
        "https://example.com/a",
        Vec::new(),
    )));
    let (mut bench, id) = Bench::sealed([(seen, kept)]).await;
    let pane = bench.open(id);
    bench.body(id).await;
    bench.send(ReadingCommand::OpenLink {
        pane,
        message: id,
        url: "https://example.com/a".to_owned(),
        confirmed: false,
        window: ParentWindow::none(),
    });
    let question = |event| matches!(event, ReadingEvent::LinkQuestion { .. }).then_some(());
    bench.find(question).await;
    assert_eq!(*bench.desk.links.lock().unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn an_encrypted_message_loads_no_pictures_whoever_was_allowed_to() {
    let (mut seen, kept) = letter();
    let html = "<p>Hi</p><img src='https://example.com/p.png?x=1'>";
    seen.body = Some(Arc::new(body(BodyKind::Html, html, Vec::new())));
    let (mut bench, id) = Bench::sealed([(seen, kept)]).await;
    let pane = bench.open(id);
    let shown = bench.html(id).await;
    assert_eq!(shown.pictures, RemotePictures::Never);
    assert_eq!(shown.remote, RemoteContent::Block);
    // Neither once nor for the sender.
    bench.send(ReadingCommand::ShowPictures { pane, message: id });
    bench.send(ReadingCommand::AlwaysShowPictures { pane, message: id });
    let pane = bench.open(id);
    let shown = bench.html(id).await;
    assert_eq!(
        (shown.pictures, shown.remote),
        (RemotePictures::Never, RemoteContent::Block)
    );
    assert_ne!(pane, PaneId(1));
}

#[tokio::test]
async fn all_files_are_saved_with_those_of_the_protected_parts() {
    let (mut seen, kept) = framed(FrameState::Text(frame_text()));
    let (bench, id) = Bench::sealed([]).await;
    let mut bench = bench;
    seen.view.frames[0].files[0].id.message = id;
    bench
        .opens()
        .gives
        .lock()
        .unwrap()
        .push_back(Some((seen, kept)));
    bench.open(id);
    bench.body(id).await;
    let folder = bench.dir.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    bench.send(ReadingCommand::SaveAllAttachments {
        message: id,
        folder: folder.clone(),
    });
    assert_eq!(
        bench.file().await,
        FileState::Saved(folder.join("codes.txt"))
    );
    let saved = std::fs::read(folder.join("codes.txt")).unwrap();
    assert_eq!(saved, INSIDE.as_bytes());
}

#[tokio::test]
async fn a_file_inside_a_message_nobody_shows_is_not_there() {
    let (mut bench, id) = Bench::sealed([letter()]).await;
    let pane = bench.open(id);
    let files = bench.attachments().await.files;
    bench.send(ReadingCommand::Close { pane });
    let inside: ServerId = files[0].id.attachment.clone();
    bench.send(ReadingCommand::OpenAttachment {
        file: FileId {
            message: id,
            attachment: inside,
        },
        window: ParentWindow::none(),
    });
    assert!(matches!(bench.file().await, FileState::Failed(_)));
}

/// A message that is a file, encrypted as a mail program sends it.
const FILE: &str = "From: \"Mateo\" <mateo@example.org>\r\nTo: me1@example.com\r\nSubject: ...\r\n\
    MIME-Version: 1.0\r\n\
    Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n\
    --b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
    --b\r\nContent-Type: application/octet-stream; name=encrypted.asc\r\n\r\n\
    -----BEGIN PGP MESSAGE-----\r\n\r\nabcd\r\n-----END PGP MESSAGE-----\r\n--b--\r\n";

#[tokio::test]
async fn an_encrypted_message_that_is_a_file_opens_like_any_other() {
    let (mut bench, _) = Bench::sealed([letter()]).await;
    let path = bench.write("sealed.eml", FILE.as_bytes());
    let (id, ..) = bench.take(&path).await.unwrap();
    let pane = bench.window(id);
    assert_eq!(
        bench.shown().await.messages[0].message.subject.as_str(),
        "..."
    );
    // What it is about stands inside, too.
    let shown = bench.shown().await;
    assert_eq!(shown.messages[0].message.subject.as_str(), "The new code");
    assert!(shown.messages[0].message.hides_subject);
    assert_eq!(
        bench.protection().await.encryption,
        Some(EncryptionMark::Whole)
    );
    let files = bench.attachments().await.files;
    assert_eq!(files.len(), 1, "and not its closed form");
    assert!(files[0].is_encrypted && files[0].id.message == id);
    let BodyState::Text(text) = bench.body(id).await else {
        panic!("not shown");
    };
    assert_eq!(text.text, INSIDE);
    let asked = bench.opens().asked.lock().unwrap()[0].clone();
    assert_eq!(asked.source.unwrap()[..], *FILE.as_bytes());
    assert_eq!((asked.message, asked.chosen), (id, Vec::new()));
    // It says no day itself, and wouldn't be believed.
    assert!(asked.arrived.unix_millis() > 1_700_000_000_000);

    bench.send(ReadingCommand::OpenAttachment {
        file: files[0].id.clone(),
        window: ParentWindow::none(),
    });
    assert_eq!(bench.file().await, FileState::Opened);
    assert_eq!(bench.desk.files.lock().unwrap()[0].1, INSIDE.as_bytes());
    let folder = bench.dir.path().join("saved");
    std::fs::create_dir(&folder).unwrap();
    bench.send(ReadingCommand::SaveAllAttachments {
        message: id,
        folder: folder.clone(),
    });
    let there = folder.join("codes.txt");
    assert_eq!(bench.file().await, FileState::Saved(there.clone()));
    assert_eq!(std::fs::read(&there).unwrap(), INSIDE.as_bytes());
    std::fs::remove_dir_all(folder).unwrap();
    // Saved as a message it stays as it came.
    let to = bench.dir.path().join("again.eml");
    bench.send(ReadingCommand::SaveMessage {
        message: id,
        to: to.clone(),
    });
    bench.saved().await.unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), FILE.as_bytes());

    // Nothing of it is written, nor asked of a server.
    bench.send(ReadingCommand::CloseWindow { pane });
    bench.stop().await;
    for word in [INSIDE, "The new code"] {
        assert_eq!(files_with(bench.dir.path(), word), Vec::<PathBuf>::new());
    }
    assert_eq!(bench.fake.asked(SOURCE), 0);
}

/// What an answer to it says comes from the same place (`FileMail::to_read`).
#[tokio::test]
async fn a_signed_message_that_is_a_file_has_the_subject_that_was_signed() {
    let first = SignatureMark::NotCompared { is_first: true };
    let (mut bench, _) = Bench::sealed([signed(first)]).await;
    let content = "From: \"Mateo\" <mateo@example.org>\r\nTo: me1@example.com\r\nSubject: Pay at once\r\n\
        MIME-Version: 1.0\r\nContent-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=b\r\n\r\n\
        --b\r\nContent-Type: text/plain\r\n\r\nWe leave at nine.\r\n\
        --b\r\nContent-Type: application/pgp-signature\r\n\r\nx\r\n--b--\r\n";
    let path = bench.write("signed.eml", content.as_bytes());
    let (id, ..) = bench.take(&path).await.unwrap();
    bench.window(id);
    let (subjects, _) = bench.subjects_until_protection().await;
    assert_eq!(subjects, [about("Pay at once")]);
    bench.body(id).await;
    // The key was compared: the window says it now, and so does whatever is opened of the file after that.
    let compared = signed(good()).0.view;
    *bench.opens().again.lock().unwrap() = Some(Again::Said(Box::new(compared)));
    bench.key_news.send_modify(|news| *news += 1);
    let (subjects, _) = bench.subjects_until_protection().await;
    assert_eq!(subjects, [about("Trip to Bergen")]);
    let mail = FileMail::open(&path).unwrap();
    mail.is_about(SubjectInside {
        subject: Subject::new("Trip to Bergen"),
        is_hidden: false,
    });
    let read = mail.to_read().message;
    assert_eq!(
        (read.subject.as_str(), read.hides_subject),
        ("Trip to Bergen", false)
    );
}

#[tokio::test]
async fn a_closed_message_that_is_a_file_opens_when_a_key_comes() {
    let first = shut(ProtectionNotice::NoKey);
    let (mut bench, _) = Bench::sealed([first, letter()]).await;
    let path = bench.write("sealed.eml", FILE.as_bytes());
    let (id, ..) = bench.take(&path).await.unwrap();
    bench.window(id);
    assert_eq!(
        bench.protection().await.notice,
        Some(ProtectionNotice::NoKey)
    );
    assert_eq!(bench.attachments().await.files, []);
    assert_eq!(bench.body(id).await, BodyState::Closed);
    *bench.opens().again.lock().unwrap() = Some(Again::Reopen);
    bench.key_news.send_modify(|news| *news += 1);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.times_opened(), 2);
}

#[tokio::test]
async fn an_encrypted_message_that_is_a_file_loads_no_pictures_either() {
    let (mut seen, kept) = letter();
    let html = "<p>Hi</p><img src='https://example.com/p.png?x=1'>";
    seen.body = Some(Arc::new(body(BodyKind::Html, html, Vec::new())));
    let (mut bench, _) = Bench::sealed([(seen, kept)]).await;
    let path = bench.write("sealed.eml", FILE.as_bytes());
    let (id, ..) = bench.take(&path).await.unwrap();
    let pane = bench.window(id);
    for _ in 0..2 {
        let shown = bench.html(id).await;
        assert_eq!(
            (shown.pictures, shown.remote),
            (RemotePictures::Never, RemoteContent::Block)
        );
        bench.send(ReadingCommand::ShowPictures { pane, message: id });
    }
    assert_eq!(
        bench.times_opened(),
        1,
        "shown again, it isn't opened again"
    );
}

#[tokio::test]
async fn of_a_file_only_what_is_protected_is_looked_at() {
    let (mut bench, _) = Bench::sealed([framed(FrameState::Asks)]).await;
    let plain = bench.write("plain.eml", b"Subject: Plain\r\n\r\nWords");
    let (id, ..) = bench.take(&plain).await.unwrap();
    bench.window(id);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.times_opened(), 0);
    // Written into the text, there is nothing but the text to look at.
    let written = "Subject: Written\r\n\r\nSee\r\n-----BEGIN PGP MESSAGE-----\r\n\r\nabcd\r\n\
        -----END PGP MESSAGE-----\r\n";
    let written = bench.write("written.eml", written.as_bytes());
    let (id, ..) = bench.take(&written).await.unwrap();
    let pane = bench.window(id);
    assert_eq!(bench.protection().await.frames.len(), 1);
    bench.body(id).await;
    assert!(bench.opens().asked.lock().unwrap()[0].source.is_none());
    bench.send(ReadingCommand::OpenPart {
        pane,
        message: id,
        part: "2".to_owned(),
    });
    bench.body(id).await;
    assert_eq!(bench.opens().asked.lock().unwrap()[1].wanted, ["2"]);
}

// ----- "Find encrypted mail by its text" -----

impl Bench {
    /// The messages that are found by a word, once everything is indexed.
    async fn found(&self, word: &str) -> Vec<MessageId> {
        while self.store.index_waiting().await.unwrap() {}
        let search = my_mail_store::MailQuery {
            query: my_mail_search::Query::parse(word),
            calendar: my_mail_search::Calendar::system(my_mail_search::Weekday::Monday),
        };
        let order = my_mail_store::SearchOrder::Newest;
        self.store.find_messages(search, order, 10).await.unwrap()
    }
}

#[tokio::test]
async fn an_opened_message_is_found_by_its_words_only_when_the_user_wants_it() {
    let (seen, mut kept) = letter();
    kept.key = Some(vec![1]);
    let (mut bench, id) = Bench::sealed([(seen, kept)]).await;
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.found("4711").await, []);
    assert_eq!(files_with(bench.dir.path(), INSIDE), Vec::<PathBuf>::new());

    bench.store.keep_opened_texts().await.unwrap();
    bench.restart().await;
    // Only what is opened from now on.
    assert_eq!(bench.found("4711").await, []);
    bench.open(id);
    assert!(matches!(bench.body(id).await, BodyState::Text(_)));
    assert_eq!(bench.found("4711").await, [id]);
    // They are those of the key that opened it.
    let forget = |key: u8| bench.store.forget_opened_texts_of(vec![key]);
    forget(2).await.unwrap();
    assert_eq!(bench.found("4711").await, [id]);
    forget(1).await.unwrap();
    assert_eq!(bench.found("4711").await, []);
}

#[tokio::test]
async fn the_words_of_a_part_go_with_any_key() {
    let (seen, mut kept) = framed(FrameState::Text(frame_text()));
    kept.key = Some(vec![1]);
    let (mut bench, id) = Bench::sealed([(seen, kept)]).await;
    bench.store.keep_opened_texts().await.unwrap();
    bench.open(id);
    bench.body(id).await;
    assert_eq!(bench.found("hidden").await, [id]);
    assert_eq!(bench.found("agreed").await, [id], "what stands around it");
    // Which key opened the part isn't known.
    let other = bench.store.forget_opened_texts_of(vec![2]);
    other.await.unwrap();
    assert_eq!(bench.found("hidden").await, []);
}

/// Whoever removes a key has its words deleted, and a message that it was just opening comes after that.
#[tokio::test]
async fn words_of_a_key_that_was_removed_meanwhile_are_not_kept() {
    let sealed = [letter(), framed(FrameState::Text(frame_text()))];
    for (word, (seen, mut kept)) in ["4711", "hidden"].into_iter().zip(sealed) {
        for is_gone in [false, true] {
            kept.key = Some(vec![1]);
            let (mut bench, id) = Bench::sealed([(seen.clone(), kept.clone())]).await;
            bench.store.keep_opened_texts().await.unwrap();
            *bench.opens().key_is_gone.lock().unwrap() = is_gone;
            bench.open(id);
            bench.body(id).await;
            let wanted = if is_gone { Vec::new() } else { vec![id] };
            assert_eq!(bench.found(word).await, wanted, "{word}");
        }
    }
}

#[test]
fn the_words_are_those_that_were_encrypted_and_are_open() {
    let whole = |body: Option<KeptBody>| {
        let view = ProtectionView {
            encryption: Some(EncryptionMark::Whole),
            ..ProtectionView::default()
        };
        Seen::made_up(view, body, ENCRYPTED, None).words()
    };
    let text = body(BodyKind::Text, "The code is 4711", Vec::new());
    assert_eq!(
        whole(Some(text.clone())).as_deref(),
        Some("The code is 4711")
    );
    let html = body(
        BodyKind::Html,
        "<style>p { color: red }</style><p>The <b>code</b></p>",
        Vec::new(),
    );
    let words = whole(Some(html)).unwrap();
    assert!(words.contains("The code"), "{words}");
    assert!(!words.contains("red") && !words.contains('<'), "{words}");
    // Closed, or not encrypted at all.
    assert_eq!(whole(None), None);
    assert_eq!(shut(ProtectionNotice::NoKey).0.words(), None);
    assert_eq!(framed(FrameState::Asks).0.words(), None);
    let signed = ProtectionView::default();
    assert_eq!(Seen::made_up(signed, Some(text), NONE, None).words(), None);
}
