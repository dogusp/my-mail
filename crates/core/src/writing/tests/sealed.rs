//! Sealing a mail, and handing it over to an outgoing server that does something wrong at every step. The hub has no part in
//! either: what it makes of the ends is tested with it.

use std::collections::BTreeSet;
use std::future::{Future, pending, ready};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use my_mail_compose::{AnswerKind, FailureReason, Outcome, Recipient, Sender, ThreadHeaders, Wait};
use my_mail_mime::{Disposition, Mime};
use my_mail_model::{AccountId, DraftId, EmailAddress, Timestamp};
use my_mail_store::{Agreed, NewDraft, NewDraftFile, OutboxRow, Store};
use proptest::prelude::*;

use super::super::WritingConfig;
use super::super::carrier::{Handed, Load, NotHanded, Pauses, hand_over};
use super::super::record::{Answered, Fields, Thread};
use super::super::seal::{Bytes, NotSealed, Sealed, Then, look, seal};
use super::office::Office;
use super::post_office::imap::EVERYTHING;
use super::post_office::{Keeps, Moment as Step, PostOffice, Trouble};
use super::support::add_account;
use super::world::World as _;

const NOW: Timestamp = Timestamp::from_unix_millis(1_766_000_000_000);
const PAUSES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(15)];

fn ann(account: AccountId) -> Sender {
    from(account, "ann@example.org")
}

fn from(account: AccountId, address: &str) -> Sender {
    Sender {
        account,
        address: Recipient::new("Ann", address.parse().unwrap()),
    }
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|&one| one.to_owned()).collect()
}

/// A mail to one person.
fn to_bo() -> Fields {
    Fields {
        subject: "Lunch".to_owned(),
        to: texts(&["Bo <bo@example.org>"]),
        ..Fields::default()
    }
}

/// A store with an account, and nobody who works with it.
struct Desk {
    store: Store,
    account: AccountId,
    folder: PathBuf,
    _dir: tempfile::TempDir,
}

impl Desk {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let store = Store::open(data.clone()).await.unwrap();
        Self {
            account: add_account(&store, 1).await,
            store,
            folder: data.join("drafts"),
            _dir: dir,
        }
    }

    async fn draft(&self, fields: &Fields, body: &str) -> DraftId {
        draft(&self.store, self.account, fields, body).await
    }

    async fn seal(&self, draft: DraftId) -> Result<Sealed, NotSealed> {
        seal(&self.store, draft, ann(self.account)).await
    }

    /// The names of the copies that are on the disk.
    fn copies(&self) -> BTreeSet<String> {
        let Ok(all) = std::fs::read_dir(&self.folder) else {
            return BTreeSet::new();
        };
        all.map(|one| one.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn read(&self, bytes: &Bytes) -> Vec<u8> {
        use std::io::Read as _;
        let mut all = Vec::new();
        let mut file = self.store.open_draft_copy(&bytes.file).unwrap();
        file.read_to_end(&mut all).unwrap();
        all
    }
}

async fn draft(store: &Store, account: AccountId, fields: &Fields, body: &str) -> DraftId {
    let new = NewDraft {
        account,
        key: uuid::Uuid::new_v4().to_string(),
        fields: fields.write(),
        body: body.to_owned(),
        server: None,
    };
    store.add_draft(new).await.unwrap()
}

/// Attaches a file, or a picture of the text.
async fn attach(store: &Store, draft: DraftId, name: &str, id: Option<&str>, bytes: &[u8]) -> i64 {
    let copy = store.copy_for_draft(&mut &*bytes, u64::MAX, &|| true);
    let file = NewDraftFile {
        name: my_mail_model::SafeFileName::new(name),
        media_type: String::new(),
        size: bytes.len() as u64,
        content_id: id.map(str::to_owned),
        sealed_for: None,
        copy: Some(copy.unwrap()),
        server_id: None,
        origin: None,
        hidden: None,
    };
    store.add_draft_file(draft, file).await.unwrap().unwrap()
}

/// The user presses Send, and agrees to what is there.
async fn send(store: &Store, draft: DraftId) {
    let row = store.draft(draft).await.unwrap().unwrap();
    let agreed = row.as_it_is();
    order(store, draft, agreed).await;
}

async fn order(store: &Store, draft: DraftId, agreed: Agreed) {
    let row = OutboxRow {
        state: "queued".to_owned(),
        attempts: 0,
        counted: 0,
        unanswered: false,
        uploads_pending: false,
        queued_at: NOW,
        agreed,
    };
    assert!(store.write_outbox(draft, row).await.unwrap());
}

fn names(list: &my_mail_mime::Addresses) -> Vec<&str> {
    let all = list.mailboxes.iter();
    all.map(|one| one.address.as_str()).collect()
}

fn has(bytes: &[u8], word: &str) -> bool {
    let bytes = bytes.to_ascii_lowercase();
    let word = word.to_ascii_lowercase();
    bytes
        .windows(word.len())
        .any(|part| part == word.as_bytes())
}

// ----- Sealing -----

#[tokio::test]
async fn a_mail_is_sealed_with_everything_the_user_agreed_to() {
    let desk = Desk::new().await;
    let thread = ThreadHeaders::answering(
        Some(&"<second@example.org>".parse().unwrap()),
        &["<first@example.org>".parse().unwrap()],
    );
    let fields = Fields {
        cc: texts(&["Cy <cy@example.org>"]),
        bcc: texts(&["Di <di@example.org>", "bo@example.org"]),
        importance: 1,
        answers: Some(Answered {
            kind: AnswerKind::Reply.into(),
            account: desk.account.to_string(),
            message: 1,
            server_id: "m1".to_owned(),
            thread: Thread::from(&thread),
        }),
        ..to_bo()
    };
    let body = "<p>At noon?</p><p><img src=\"cid:sun@example.org\"></p>";
    let id = desk.draft(&fields, body).await;
    let plan = attach(&desk.store, id, "plan.pdf", None, b"The plan").await;
    let sun = attach(
        &desk.store,
        id,
        "sun.png",
        Some("sun@example.org"),
        b"A sun",
    )
    .await;
    send(&desk.store, id).await;
    let before = desk.copies();
    let sealed = desk.seal(id).await.unwrap();

    assert_eq!(sealed.agreed.files, [plan, sun]);
    assert_eq!(sealed.agreed.account, desk.account);
    assert_eq!(sealed.written_at, NOW);
    assert_eq!(
        sealed.offset_minutes,
        super::super::open::offset_minutes(NOW)
    );
    assert_eq!(sealed.sender.as_str(), "ann@example.org");
    let to: Vec<_> = sealed.recipients.iter().map(EmailAddress::as_str).collect();
    assert_eq!(
        to,
        ["bo@example.org", "cy@example.org", "di@example.org"],
        "everybody once"
    );

    let travels = desk.read(&sealed.bytes);
    assert!(!has(&travels, "di@example.org") && !has(&travels, "bcc:"));
    assert_eq!(look(travels.as_slice()).unwrap(), sealed.bytes.look);
    assert_eq!(sealed.bytes.look.facts.len, travels.len() as u64);
    assert_eq!(sealed.bytes.file.size(), travels.len() as u64);
    let copy = desk.read(sealed.for_sent.as_ref().unwrap());
    for (bytes, bcc) in [(&travels, vec![]), (&copy, vec!["di@example.org"])] {
        let mime = Mime::read(bytes.clone()).unwrap();
        let message = mime.message();
        assert_eq!(message.message_id().as_ref(), Some(&sealed.internet_id));
        assert_eq!(message.date(), Some(NOW));
        assert_eq!(message.subject().as_str(), "Lunch");
        assert_eq!(names(&message.to()), ["bo@example.org"]);
        assert_eq!(names(&message.cc()), ["cy@example.org"]);
        assert_eq!(names(&message.bcc()), bcc);
        assert_eq!(message.importance(), my_mail_model::Importance::High);
        assert_eq!(
            message.in_reply_to(),
            thread.in_reply_to.clone().map_or(vec![], |id| vec![id])
        );
        assert_eq!(message.references(), thread.references);
        let part = |wanted: &str| {
            mime.parts()
                .find(|part| !part.is_multipart() && part.media_type().as_str() == wanted)
                .unwrap()
        };
        assert!(part("text/html").text().unwrap().text.contains("At noon?"));
        assert!(part("text/plain").text().unwrap().text.contains("At noon?"));
        assert_eq!(part("application/pdf").decode(), b"The plan");
        assert_eq!(
            part("application/pdf").disposition(),
            Some(Disposition::Attachment)
        );
        assert_eq!(part("image/png").decode(), b"A sun");
        assert_eq!(
            part("image/png").content_id().as_deref(),
            Some("sun@example.org")
        );
    }

    // Made again it is another message: nobody has seen the first one's name.
    let again = desk.seal(id).await.unwrap();
    assert_ne!(again.internet_id, sealed.internet_id);
    // What nothing names is gone, and what the draft has is not touched.
    assert_eq!(desk.copies().len(), before.len() + 4);
    drop((sealed, again));
    assert_eq!(desk.copies(), before);
}

#[tokio::test]
async fn without_bcc_the_copy_for_sent_is_the_same_file() {
    let desk = Desk::new().await;
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    send(&desk.store, id).await;
    let sealed = desk.seal(id).await.unwrap();
    assert!(sealed.for_sent.is_none());
    assert_eq!(desk.copies().len(), 1);
    assert!(!sealed.bytes.look.facts.is_8bit);

    // With only those in Bcc nobody is told who they are, nor that there are any others.
    let hidden = Fields {
        to: Vec::new(),
        bcc: texts(&["di@example.org", "eve@example.org"]),
        ..to_bo()
    };
    let id = desk.draft(&hidden, "<p>Hi</p>").await;
    send(&desk.store, id).await;
    let sealed = desk.seal(id).await.unwrap();
    let travels = desk.read(&sealed.bytes);
    assert!(has(&travels, "undisclosed-recipients:;"));
    assert!(!has(&travels, "di@") && !has(&travels, "eve@"));
    assert_eq!(sealed.recipients.len(), 2);
}

#[tokio::test]
async fn only_what_was_agreed_to_is_sealed() {
    let desk = Desk::new().await;
    let nothing = |result: Result<Sealed, NotSealed>, why: &str| {
        let error = result.expect_err(why);
        assert!(matches!(error, NotSealed::NotAgreed), "{why}: {error:?}");
        assert_eq!(error.then(), Then::LookAgain, "{why}");
        assert_eq!(desk.copies().len(), 0, "{why}");
    };
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    nothing(desk.seal(id).await, "it is not in the outbox");
    send(&desk.store, id).await;
    assert!(desk.seal(id).await.is_ok());
    let stranger = AccountId::from_bytes([9; 16]).unwrap();
    nothing(
        seal(&desk.store, id, ann(stranger)).await,
        "it is from another account",
    );
    let agreed = desk.store.draft(id).await.unwrap().unwrap().as_it_is();
    for (other, why) in [
        (
            Agreed {
                account: stranger,
                ..agreed.clone()
            },
            "another account was agreed to",
        ),
        (
            Agreed {
                files: vec![7],
                ..agreed.clone()
            },
            "another file was agreed to",
        ),
    ] {
        order(&desk.store, id, other).await;
        nothing(desk.seal(id).await, why);
    }
    order(&desk.store, id, agreed).await;
    desk.store
        .write_draft(id, to_bo().write(), Some("<p>Later</p>".to_owned()))
        .await
        .unwrap();
    nothing(desk.seal(id).await, "it was edited");
    send(&desk.store, id).await;
    desk.store.drop_draft(id, true).await.unwrap();
    nothing(desk.seal(id).await, "it was thrown away");
    desk.store.delete_draft(id).await.unwrap();
    nothing(desk.seal(id).await, "it is gone");
}

#[tokio::test]
async fn what_cannot_be_sealed_says_why_and_leaves_nothing() {
    let desk = Desk::new().await;
    let failed = |reason| Then::Failed(reason);

    // Whom it goes to.
    for people in [
        &[][..],
        &["bo@example.org", "nobody"][..],
        &["bo@xn--a.example"][..],
    ] {
        let fields = Fields {
            to: texts(people),
            ..to_bo()
        };
        let id = desk.draft(&fields, "<p>Hi</p>").await;
        send(&desk.store, id).await;
        let error = desk.seal(id).await.unwrap_err();
        assert_eq!(
            error.then(),
            failed(FailureReason::RecipientRefused),
            "{people:?}: {error:?}"
        );
    }
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    send(&desk.store, id).await;
    let error = seal(&desk.store, id, from(desk.account, "ann@xn--a.example")).await;
    assert_eq!(
        error.unwrap_err().then(),
        failed(FailureReason::FromRefused)
    );

    // A picture the text shows, and nobody has.
    let id = desk
        .draft(&to_bo(), "<p><img src=\"cid:sun@example.org\"></p>")
        .await;
    send(&desk.store, id).await;
    let error = desk.seal(id).await.unwrap_err();
    assert_eq!(error.then(), failed(FailureReason::AttachmentFailed));
    assert_eq!(desk.copies().len(), 0);

    // A picture another program put into the text, which has to become a file first.
    let picture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let body = format!("<p>Hi<img src=\"data:image/png;base64,{picture}\"></p>");
    let id = desk.draft(&to_bo(), &body).await;
    send(&desk.store, id).await;
    let error = desk.seal(id).await.unwrap_err();
    assert!(matches!(error, NotSealed::Unreadable), "{error:?}");
    assert_eq!(error.then(), failed(FailureReason::NotAsAgreed));
    assert_eq!(desk.copies().len(), 0);

    // A picture the text does not show any more.
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    let sun = attach(&desk.store, id, "sun.png", Some("sun@example.org"), b"x").await;
    send(&desk.store, id).await;
    assert_eq!(
        desk.seal(id).await.unwrap_err().then(),
        Then::LeaveOut(vec![sun])
    );
}

#[tokio::test]
async fn a_file_that_is_not_what_was_attached_does_not_go() {
    let desk = Desk::new().await;
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    let plan = attach(&desk.store, id, "plan.pdf", None, b"The plan").await;
    attach(&desk.store, id, "notes.txt", None, b"Notes").await;
    send(&desk.store, id).await;
    let place = {
        let row = desk.store.draft(id).await.unwrap().unwrap();
        desk.folder.join(row.files[0].stored.as_ref().unwrap())
    };
    let copies = desk.copies();
    let fails = async |why: &str| {
        let error = desk.seal(id).await.unwrap_err();
        assert_eq!(error.then(), Then::Damaged(vec![plan]), "{why}: {error:?}");
    };
    std::fs::write(&place, b"The plans").unwrap();
    fails("it is longer").await;
    std::fs::write(&place, b"The").unwrap();
    fails("it is shorter").await;
    std::fs::write(&place, b"The flan").unwrap();
    fails("it is as long, and another").await;
    assert_eq!(desk.copies(), copies, "nothing of a mail is left");
    std::fs::remove_file(&place).unwrap();
    fails("it is gone").await;

    // One that was never here.
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    let far = NewDraftFile {
        name: my_mail_model::SafeFileName::new("plan.pdf"),
        media_type: String::new(),
        size: 8,
        content_id: None,
        sealed_for: None,
        copy: None,
        server_id: Some("a1".parse().unwrap()),
        origin: None,
        hidden: None,
    };
    desk.store.add_draft_file(id, far).await.unwrap();
    send(&desk.store, id).await;
    assert!(matches!(desk.seal(id).await, Err(NotSealed::File)));
    assert_eq!(desk.copies().len(), 1, "only that of notes.txt");
}

/// Whoever seals can go at any time: the work ends, and what it wrote goes.
#[tokio::test]
async fn a_sealing_nobody_waits_for_ends_and_leaves_nothing() {
    let desk = Desk::new().await;
    let id = desk.draft(&to_bo(), "<p>Hi</p>").await;
    let large = vec![b'x'; 40_000_000];
    attach(&desk.store, id, "large.bin", None, &large).await;
    send(&desk.store, id).await;
    let before = desk.copies();
    let end = tokio::time::Instant::now() + super::support::PATIENCE;
    let mut sealing = Box::pin(desk.seal(id));
    while desk.copies() == before {
        let step = tokio::time::timeout(Duration::from_millis(1), &mut sealing).await;
        assert!(step.is_err(), "it was done before anybody could leave");
        assert!(tokio::time::Instant::now() < end, "it never begins");
    }
    drop(sealing);
    while desk.copies() != before {
        assert!(tokio::time::Instant::now() < end, "something is left");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Whatever is written and whoever gets it: the bytes are a message a server takes, everybody is in the envelope, and
    /// nobody learns of those in Bcc.
    #[test]
    fn nobody_in_bcc_is_in_what_travels(
        subject in "\\PC{0,80}",
        text in "[^<>&]{0,300}",
        fields in proptest::collection::vec(0_usize..3, 1..8),
    ) {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let desk = Desk::new().await;
            let person = |n: usize| format!("person{n}x@example.org");
            let of = |field: usize| -> Vec<String> {
                let all = fields.iter().enumerate().filter(|(_, in_field)| **in_field == field);
                all.map(|(n, _)| person(n)).collect()
            };
            let mail = Fields { subject, to: of(0), cc: of(1), bcc: of(2), ..Fields::default() };
            let body = format!("<p>{text}</p>");
            let id = desk.draft(&mail, &body).await;
            send(&desk.store, id).await;
            let sealed = desk.seal(id).await.unwrap();
            let travels = desk.read(&sealed.bytes);
            prop_assert_eq!(look(travels.as_slice()).unwrap(), sealed.bytes.look);
            let mut to: Vec<_> = sealed.recipients.iter().map(|one| one.as_str().to_owned()).collect();
            to.sort();
            prop_assert_eq!(to, (0..fields.len()).map(person).collect::<Vec<_>>());
            for (n, field) in fields.iter().enumerate() {
                prop_assert_eq!(has(&travels, &person(n)), *field != 2);
                if let Some(copy) = &sealed.for_sent {
                    prop_assert!(has(&desk.read(copy), &person(n)));
                }
            }
            prop_assert_eq!(sealed.for_sent.is_some(), fields.contains(&2));
            Ok(())
        })?;
    }
}

// ----- What an answer says of its conversation -----

/// An answer made here has to name what it answers itself. The header of the original says all of it; of a text that was kept only
/// its own name is known, and an answer without any is still an answer.
#[tokio::test]
async fn an_answer_names_what_it_answers() {
    let (office, mut bench) = Office::<false>::with(EVERYTHING, Keeps::Nothing).await;
    bench.kill().await;
    let account = bench.account();
    office.folders(&bench).await;
    let id = office.put("<p>At noon?</p>", &[]);
    let known = office.known(&bench, account, &id, false).await;
    let client = bench.client_of(account, &office.mailbox(1));
    let says = |line: &str| {
        office.post(1).imap.folder("INBOX", |inbox| {
            let mail = inbox.mails.last_mut().unwrap();
            let raw = String::from_utf8(mail.raw.clone()).unwrap();
            let id = "Message-ID: <received@example.com>\r\n";
            let start = raw.find(id).unwrap();
            let end = raw.find("MIME-Version").unwrap();
            mail.raw = format!("{}{id}{line}{}", &raw[..start], &raw[end..]).into_bytes();
            mail.parts = None;
        });
    };
    let thread = async |client: Option<my_mail_provider::Client<super::support::Tokens>>| {
        let message = bench.store.message_to_read(known).await.unwrap().unwrap();
        let opening = super::super::open::answer(
            super::super::open::Around {
                store: bench.store.clone(),
                client,
                opens: None,
                protects: None,
            },
            message,
            AnswerKind::Reply,
            ann(account),
            Vec::new(),
            my_mail_compose::DraftSignature::None,
        );
        let opening = opening.await.map_err(|trouble| trouble.to_string());
        let answers = opening.unwrap().extra.answers.unwrap();
        // As it is stored and read again.
        let text = serde_json::to_string(&answers).unwrap();
        let answers: Answered = serde_json::from_str(&text).unwrap();
        assert!(
            !format!("{answers:?}").contains("example.com"),
            "{answers:?}"
        );
        let headers = ThreadHeaders::from(&answers.thread);
        let own = headers.in_reply_to.map(|id| id.as_str().to_owned());
        let all: Vec<_> = headers
            .references
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect();
        (own, all.join(" "))
    };
    let name = "<received@example.com>".to_owned();
    let own = Some(name.clone());
    for (line, expected) in [
        ("", ""),
        (
            "References: <a@example.com> <b@example.com>\r\nIn-Reply-To: <b@example.com>\r\n",
            "<a@example.com> <b@example.com> ",
        ),
        ("In-Reply-To: <b@example.com>\r\n", "<b@example.com> "),
        // Which of them it follows nobody can say.
        ("In-Reply-To: <b@example.com> <c@example.com>\r\n", ""),
    ] {
        says(line);
        let expected = format!("{expected}<received@example.com>");
        assert_eq!(
            thread(Some(client.clone())).await,
            (own.clone(), expected),
            "{line}"
        );
    }

    let message = bench.store.message_to_read(known).await.unwrap().unwrap();
    let body = my_mail_store::KeptBody {
        kind: my_mail_store::BodyKind::Html,
        content: "<p>At noon?</p>".to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    };
    let body = std::sync::Arc::new(body);
    bench
        .store
        .keep_body(known, message.revision, body)
        .await
        .unwrap();
    assert_eq!(thread(None).await, (None, String::new()));
    bench.execute("UPDATE messages SET internet_id = 'received@example.com'");
    assert_eq!(thread(None).await, (own, name));
}

// ----- Handing over -----

/// A sealed mail in front of an outgoing server.
struct Counter {
    office: Office<false>,
    bench: super::support::Bench,
    load: Load,
    bytes: Vec<u8>,
    marks: AtomicUsize,
}

impl Counter {
    async fn new() -> Self {
        Self::with(&to_bo(), "ann@example.org", b"The plan").await
    }

    async fn with(fields: &Fields, sender: &str, plan: &[u8]) -> Self {
        let (office, mut bench) = Office::<false>::with(EVERYTHING, Keeps::Nothing).await;
        bench.kill().await;
        let store = bench.store.clone();
        let account = bench.account();
        let id = draft(&store, account, fields, "<p>Hi</p>").await;
        attach(&store, id, "plan.pdf", None, plan).await;
        send(&store, id).await;
        let sealed = seal(&store, id, from(account, sender)).await.unwrap();
        let (look, agreed) = (sealed.bytes.look, sealed.agreed.clone());
        let new = sealed.parcel().unwrap();
        let (sender, recipients) = (new.sender.clone(), new.recipients.clone());
        assert!(store.seal(id, agreed, vec![new]).await.unwrap());
        let row = store.draft(id).await.unwrap().unwrap();
        let file = row.parcels[0].bytes.file.clone();
        let mut counter = Self {
            load: Load {
                account,
                file,
                look,
                sender,
                recipients,
            },
            office,
            bench,
            bytes: Vec::new(),
            marks: AtomicUsize::new(0),
        };
        counter.bytes = std::fs::read(counter.place()).unwrap();
        counter
    }

    fn place(&self) -> PathBuf {
        self.bench
            .dir
            .path()
            .join("data/drafts")
            .join(&self.load.file)
    }

    fn post(&self) -> &PostOffice {
        self.office.post(1)
    }

    async fn hand_until(&self, stop: impl Future<Output = ()>) -> Handed {
        let mark = || {
            self.marks.fetch_add(1, Ordering::SeqCst);
            assert_eq!(self.post().taken().len(), 0, "the mark comes first");
            ready(Ok(()))
        };
        self.marks.store(0, Ordering::SeqCst);
        let post = self.office.outlet(1);
        hand_over(&self.bench.store, &post, &self.load, mark, stop).await
    }

    async fn hand(&self) -> Handed {
        self.hand_until(pending()).await
    }

    fn marks(&self) -> usize {
        self.marks.load(Ordering::SeqCst)
    }
}

fn outcome(handed: &Handed, tries: usize) -> Outcome {
    let pauses = Pauses {
        passing: &PAUSES,
        reached: &WritingConfig::default().reached_pauses,
    };
    handed.outcome(tries, NOW, pauses)
}

fn after(seconds: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW.unix_millis() + seconds * 1000)
}

#[tokio::test]
async fn the_server_gets_the_sealed_bytes_and_everybody() {
    let fields = Fields {
        cc: texts(&["cy@example.org"]),
        bcc: texts(&["di@example.org"]),
        ..to_bo()
    };
    let counter = Counter::with(&fields, "ann@example.org", b"The plan").await;
    let handed = counter.hand().await;
    assert!(matches!(handed, Handed::Accepted), "{handed:?}");
    assert_eq!(outcome(&handed, 0), Outcome::Accepted);
    assert_eq!(counter.marks(), 1);
    let taken = counter.post().taken();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].message, counter.bytes);
    assert_eq!(taken[0].from, "ann@example.org");
    assert_eq!(
        taken[0].to,
        ["bo@example.org", "cy@example.org", "di@example.org"]
    );
}

/// At every step of the conversation: what is told is what happened, and what waits, waits for the right thing.
#[tokio::test]
async fn every_trouble_ends_as_what_it_is() {
    let later = Outcome::NotAccepted(Wait::Until(after(5)));
    let again = Outcome::NotAccepted(Wait::Reached(after(5)));
    let unknown = Outcome::NoAnswer;
    let refused = |reason| Outcome::Refused(reason);
    let steps = [
        (Step::Greeting, refused(FailureReason::Refused)),
        (Step::SignIn, Outcome::NotAccepted(Wait::SignIn)),
        (Step::Sender, refused(FailureReason::Refused)),
        (Step::Recipient(0), refused(FailureReason::RecipientRefused)),
        (Step::Data, refused(FailureReason::Refused)),
        (Step::End, refused(FailureReason::Refused)),
    ];
    let counter = Counter::new().await;
    for (step, never) in steps {
        for (trouble, expected) in [
            (Trouble::Later, later),
            (Trouble::Never, never),
            (Trouble::Cut, again),
        ] {
            counter.post().trouble(step, trouble);
            let handed = counter.hand().await;
            let at = format!("{step:?} {trouble:?}: {handed:?}");
            let is_in_doubt = step == Step::End && trouble == Trouble::Cut;
            let expected = if is_in_doubt { unknown } else { expected };
            assert_eq!(outcome(&handed, 0), expected, "{at}");
            assert_eq!(counter.post().taken().len(), 0, "{at}");
            assert_eq!(counter.marks(), usize::from(step == Step::End), "{at}");
            assert_eq!(counter.post().end_troubles(), 0, "{at}");
        }
    }
    counter.post().trouble(Step::End, Trouble::DoneAndCut);
    let handed = counter.hand().await;
    assert_eq!(outcome(&handed, 0), unknown, "{handed:?}");
    assert_eq!(counter.post().taken().len(), 1, "it was taken all the same");
}

#[tokio::test]
async fn what_the_server_cannot_take_is_said_by_its_reason() {
    let counter = Counter::new().await;
    counter.post().takes(100, true, true);
    let handed = counter.hand().await;
    let reason = |reason| Outcome::Refused(reason);
    assert_eq!(outcome(&handed, 0), reason(FailureReason::TooLarge));

    let jörg = Fields {
        to: texts(&["jörg@example.org"]),
        ..to_bo()
    };
    let counter = Counter::with(&jörg, "ann@example.org", b"x").await;
    assert!(counter.load.look.facts.is_international);
    counter.post().takes(1_000_000, true, false);
    let handed = counter.hand().await;
    let expected = reason(FailureReason::InternationalAddress);
    assert_eq!(outcome(&handed, 0), expected);
    assert_eq!(counter.marks(), 0);
    // From now on it is known while a mail is written.
    let known = counter.bench.store.post_takes(counter.load.account).await;
    let said = known.unwrap().expect("it said so");
    assert_eq!(
        (said.max_size, said.eight_bit, said.international),
        (Some(1_000_000), true, false)
    );
    counter.post().takes(1_000_000, true, true);
    assert!(matches!(counter.hand().await, Handed::Accepted));
    assert_eq!(counter.post().taken()[0].to, ["jörg@example.org"]);

    // A server without 8-bit text: only a message inside this one can need it, which then goes as a file.
    let counter = Counter::new().await;
    counter.post().takes(1_000_000, false, false);
    let bytes = [&counter.bytes[..], "é\r\n".as_bytes()].concat();
    std::fs::write(counter.place(), &bytes).unwrap();
    let load = Load {
        look: look(bytes.as_slice()).unwrap(),
        ..counter.load.clone()
    };
    let counter = Counter { load, ..counter };
    let handed = counter.hand().await;
    assert_eq!(
        outcome(&handed, 0),
        Outcome::Refused(FailureReason::Refused),
        "{handed:?}"
    );
    assert_eq!(counter.post().taken().len(), 0);
}

#[tokio::test]
async fn bytes_that_are_not_the_sealed_ones_stay_here() {
    let counter = Counter::new().await;
    let changed = {
        let mut bytes = counter.bytes.clone();
        let at = bytes.windows(5).position(|part| part == b"Lunch");
        bytes[at.unwrap()] = b'P';
        bytes
    };
    let cut = counter.bytes[..counter.bytes.len() / 2].to_vec();
    let whole_lines = {
        let half = &counter.bytes[..counter.bytes.len() / 2];
        let end = half.iter().rposition(|byte| *byte == b'\n').unwrap();
        half[..=end].to_vec()
    };
    let asked = || counter.post().commands().len();
    let before = asked();
    for bytes in [Some(changed), Some(cut), Some(whole_lines), None] {
        match &bytes {
            Some(bytes) => std::fs::write(counter.place(), bytes).unwrap(),
            None => std::fs::remove_file(counter.place()).unwrap(),
        }
        let handed = counter.hand().await;
        assert!(
            matches!(handed, Handed::Not(NotHanded::Damaged)),
            "{handed:?}"
        );
        let expected = Outcome::Refused(FailureReason::NotAsAgreed);
        assert_eq!(outcome(&handed, 0), expected);
    }
    assert_eq!(asked(), before, "the server heard nothing");
    assert_eq!((counter.marks(), counter.post().taken().len()), (0, 0));
}

/// Reasons on this side are no tries, and what they stop did not leave.
#[tokio::test]
async fn stopping_and_a_disk_that_refuses_the_mark_send_nothing() {
    let counter = Counter::new().await;
    let stopped = Outcome::NotMade(Wait::Nothing);
    // Before anything, and while the server is silent.
    let handed = counter.hand_until(ready(())).await;
    assert_eq!(outcome(&handed, 0), stopped, "{handed:?}");
    assert_eq!(counter.post().commands().len(), 0);
    for step in [Step::Greeting, Step::Sender, Step::Data] {
        counter.post().trouble(step, Trouble::Silence);
        let stop = tokio::time::sleep(Duration::from_millis(300));
        let handed = counter.hand_until(stop).await;
        assert_eq!(outcome(&handed, 0), stopped, "{step:?}: {handed:?}");
        assert_eq!(counter.post().end_troubles(), 0, "{step:?}: it came there");
    }
    // While the mark is being written, which never ends here.
    let post = counter.office.outlet(1);
    let (store, load) = (&counter.bench.store, &counter.load);
    let (reached, is_reached) = tokio::sync::oneshot::channel();
    let mark = || async {
        reached.send(()).unwrap();
        pending().await
    };
    let stop = async {
        is_reached.await.unwrap();
    };
    let handed = hand_over(store, &post, load, mark, stop).await;
    assert_eq!(outcome(&handed, 0), stopped, "{handed:?}");
    // The disk refuses it.
    let mark = || ready(Err("the disk is full".into()));
    let handed = hand_over(store, &post, load, mark, pending()).await;
    let expected = Outcome::NotMade(Wait::Until(after(15)));
    assert_eq!(outcome(&handed, 1), expected, "{handed:?}");
    assert_eq!(counter.post().taken().len(), 0);

    // After the mark nobody knows, also when my-mail stops waiting.
    counter.post().trouble(Step::End, Trouble::DoneAndSilence);
    let stop = tokio::time::sleep(Duration::from_millis(500));
    let handed = counter.hand_until(stop).await;
    assert!(matches!(handed, Handed::Unknown), "{handed:?}");
    assert_eq!(counter.post().taken().len(), 1);
}

#[tokio::test]
async fn the_pauses_grow_and_stay_at_the_last() {
    let counter = Counter::new().await;
    let at = |handed: &Handed, tries| match outcome(handed, tries) {
        Outcome::NotAccepted(Wait::Until(at) | Wait::Reached(at)) => {
            (at.unix_millis() - NOW.unix_millis()) / 1000
        }
        other => panic!("{other:?}"),
    };
    counter.post().trouble(Step::Sender, Trouble::Later);
    let busy = counter.hand().await;
    assert_eq!([0, 1, 2, 99].map(|tries| at(&busy, tries)), [5, 15, 15, 15]);
    counter.post().trouble(Step::Sender, Trouble::Cut);
    let broken = counter.hand().await;
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 6, 99].map(|tries| at(&broken, tries)),
        [5, 15, 60, 300, 900, 3600, 3600, 3600]
    );
    // Nobody is there.
    let server = my_mail_smtp::Server {
        port: 1,
        ..counter.post().server()
    };
    let post = my_mail_provider::post::Post::new(
        my_mail_net::TlsClient::load().await.unwrap(),
        server,
        my_mail_provider::imap::AnyCredentials::new(super::post_office::imap::Passwords::new(&[
            super::post_office::imap::PASSWORD,
        ])),
    );
    let mark = || async { unreachable!("nothing left") };
    let handed = hand_over(&counter.bench.store, &post, &counter.load, mark, pending()).await;
    let expected = Outcome::NotAccepted(Wait::Connection);
    assert_eq!(outcome(&handed, 0), expected, "{handed:?}");
}
