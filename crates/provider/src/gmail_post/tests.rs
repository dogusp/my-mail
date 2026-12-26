//! Against the fake Gmail of `crates/gmail`, on this computer.

use std::future::{pending, ready};
use std::sync::Mutex;
use std::time::Duration;

use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{GmailConfig, QuotaBudget, RetryPolicy, SendAttempt};
use my_mail_model::EmailAddress;

use super::*;
use crate::error::ErrorKind;
use crate::post::{Next, Refusal};

const CREATE: &str = "POST upload/drafts";
const UPDATE: &str = "PUT upload/drafts";
/// The bytes of a message on their way.
const PIECE: &str = "/sessions/";
const SEND: &str = "POST drafts/send";

fn mailbox(gmail: &FakeGmail) -> GmailMailbox {
    let config = GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
        .with_budget(QuotaBudget::new(u32::MAX, 0))
        .with_retry(RetryPolicy::new(
            2,
            Duration::from_millis(1),
            Duration::from_millis(5),
        ));
    GmailMailbox::new(GmailClient::new(config, AnyTokens::new(gmail.tokens())).unwrap())
}

fn raw(name: &str, people: &str, subject: &str) -> Vec<u8> {
    format!(
        "From: Ada <ada@example.com>\r\n{people}Subject: {subject}\r\nDate: Thu, 24 Dec 2026 09:00:00 +0100\r\n\
         Message-ID: <{name}@example.com>\r\nContent-Type: text/plain\r\n\r\nAt one?\r\n"
    )
    .into_bytes()
}

const PEOPLE: &str = "To: Bo <bo@example.org>\r\nCc: cy@example.org\r\nBcc: di@example.org\r\n";

fn letter(name: &str) -> GmailLetter {
    read(raw(name, PEOPLE, "Lunch"), &["bo", "cy", "di"]).unwrap()
}

fn read(bytes: Vec<u8>, people: &[&str]) -> Result<GmailLetter, GmailPostError> {
    let people = people.iter().map(|who| format!("{who}@example.org"));
    let people: Vec<EmailAddress> = people.map(|one| one.parse().unwrap()).collect();
    GmailLetter::read(bytes, &people)
}

/// What is on this computer's disk: every state goes through its text.
#[derive(Default)]
struct Disk {
    at: Mutex<Option<String>>,
    is_full: bool,
}

impl Disk {
    fn write(&self, at: &AtGmail) -> Result<(), MarkError> {
        if self.is_full {
            return Err("no room".into());
        }
        *self.at.lock().unwrap() = Some(at.to_text());
        Ok(())
    }

    fn read(&self) -> Option<AtGmail> {
        let text = self.at.lock().unwrap().clone()?;
        Some(AtGmail::from_text(&text).unwrap())
    }
}

struct Bench {
    gmail: FakeGmail,
    post: GmailPost,
    disk: Disk,
}

impl Bench {
    async fn new() -> Self {
        let gmail = FakeGmail::start().await;
        let post = GmailPost::new(&mailbox(&gmail));
        Self {
            gmail,
            post,
            disk: Disk::default(),
        }
    }

    async fn lay(&self, letter: &GmailLetter) -> Result<AtGmail, GmailPostError> {
        let so_far = self.disk.read();
        let note = |at: AtGmail| ready(self.disk.write(&at));
        let at = self.post.lay(letter, None, so_far.as_ref(), note).await?;
        self.disk.write(&at).unwrap();
        Ok(at)
    }

    async fn lay_until_done(&self, letter: &GmailLetter) -> AtGmail {
        for _ in 0..20 {
            if let Ok(at) = self.lay(letter).await {
                return at;
            }
        }
        panic!("it is never laid down");
    }

    async fn send(&self) -> GmailDelivery {
        let at = self.disk.read().unwrap();
        let mark = |at: AtGmail| ready(self.disk.write(&at));
        self.post.send(&at, mark, pending()).await
    }

    async fn settle(&self, letter: &GmailLetter) -> GmailLook {
        let at = self.disk.read().unwrap();
        self.post.settle(letter, &at).await.unwrap()
    }

    fn count(&self, what: &str) -> usize {
        self.gmail
            .asked()
            .iter()
            .filter(|asked| format!("{} {}", asked.method, asked.path).contains(what))
            .count()
    }

    /// What was sent, whole.
    fn sent(&self) -> Vec<Vec<u8>> {
        self.gmail
            .messages()
            .into_iter()
            .filter(|message| message.labels.contains("SENT"))
            .map(|message| message.raw)
            .collect()
    }

    /// Another device puts this text into the only draft.
    async fn change_elsewhere(&self, text: Vec<u8>) {
        let (id, _) = self.gmail.drafts().pop().unwrap();
        let now = self.post.client.draft(&id).await.unwrap().unwrap();
        self.post
            .client
            .update_draft(&now, text, &|_| {})
            .await
            .unwrap();
    }

    async fn send_elsewhere(&self) {
        let (id, message) = self.gmail.drafts().pop().unwrap();
        let attempt = SendAttempt {
            draft: Draft {
                id,
                message_id: message,
                thread_id: None,
            },
            since: self.gmail.history_id(),
            at: Timestamp::now(),
            message_id_header: None,
        };
        self.post.client.send_draft(&attempt).await.unwrap();
    }
}

#[tokio::test]
async fn a_message_is_laid_down_and_sent_once() {
    let bench = Bench::new().await;
    bench.gmail.keep_message_ids(true);
    let letter = letter("one");
    let laid = bench.lay(&letter).await.unwrap();
    assert!(laid.draft_id().is_some() && !laid.was_handed_over());
    // Laid down already: no byte goes there again.
    assert_eq!(bench.lay(&letter).await.unwrap(), laid);
    assert_eq!((bench.count(CREATE), bench.count(UPDATE)), (1, 0));
    let GmailDelivery::Accepted(id) = bench.send().await else {
        panic!("it was not sent");
    };
    assert!(bench.disk.read().unwrap().was_handed_over());
    assert_eq!(bench.sent(), [raw("one", PEOPLE, "Lunch")]);
    assert_eq!(bench.gmail.drafts().len(), 0);
    assert_eq!(bench.settle(&letter).await, GmailLook::Sent(id));
}

/// The draft in which the text was saved gets the sealed message, in its place.
#[tokio::test]
async fn the_draft_that_is_there_is_used() {
    let bench = Bench::new().await;
    bench.gmail.keep_message_ids(true);
    let saved = raw("saved", "To: bo@example.org\r\n", "Lun");
    let draft = bench
        .post
        .client
        .create_draft(saved, None, &|_| {})
        .await
        .unwrap();
    let message: ServerId = draft.message_id.as_str().parse().unwrap();
    let at = AtGmail::draft(draft.id.as_str(), &message).unwrap();
    bench.disk.write(&at).unwrap();
    // Every answer to the first try is lost, and it was done: the next try knows its own.
    bench.gmail.fail(PIECE, 3, Fault::LostAnswer);
    let letter = letter("one");
    let laid = bench.lay_until_done(&letter).await;
    assert_eq!(laid.draft_id(), Some(draft.id.as_str()));
    assert_eq!(bench.gmail.drafts().len(), 1);
    // Sealed again, it takes the place of the first sealing.
    let again = self::letter("two");
    assert_eq!(bench.lay(&again).await.unwrap().draft_id(), laid.draft_id());
    assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
    // And its text is the one that goes.
    assert_eq!(bench.sent(), [raw("two", PEOPLE, "Lunch")]);
}

/// Whatever is lost while a draft is made, there is one, and it is found after a crash as well.
#[tokio::test]
async fn a_draft_whose_answer_was_lost_is_found() {
    for expires in [false, true] {
        let bench = Bench::new().await;
        let letter = letter("one");
        // Laid down by a request whose answer never came; then my-mail ended.
        let at = AtGmail(State::Asked {
            since: bench.gmail.history_id(),
            at: Timestamp::now(),
            named: vec![letter.internet_id().clone()],
        });
        bench.disk.write(&at).unwrap();
        for text in [raw("other", PEOPLE, "Lunch"), raw("one", PEOPLE, "Lunch")] {
            let made = bench.post.client.create_draft(text, None, &|_| {}).await;
            made.unwrap();
        }
        if expires {
            bench.gmail.expire_history();
        }
        bench.lay(&letter).await.unwrap();
        assert_eq!(bench.gmail.drafts().len(), 2, "expired: {expires}");
        assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
        let sent = String::from_utf8(bench.sent().pop().unwrap()).unwrap();
        assert!(sent.contains("At one?"));
        // The other draft was not taken for it.
        let (_, left) = bench.gmail.drafts().pop().unwrap();
        let all = bench.gmail.messages();
        let left = all.iter().find(|message| message.id == left).unwrap();
        let left = String::from_utf8(left.raw.clone()).unwrap();
        assert!(left.contains("<other@example.com>"), "{left}");
        assert_eq!(bench.gmail.drafts().len(), 1);
    }
}

#[tokio::test]
async fn a_lost_answer_makes_no_second_draft() {
    let bench = Bench::new().await;
    bench.gmail.fail(PIECE, 3, Fault::LostAnswer);
    let letter = letter("one");
    bench.lay_until_done(&letter).await;
    assert_eq!(bench.gmail.drafts().len(), 1);
    // Nothing was made when the request itself was lost each time: a later try makes it.
    let bench = Bench::new().await;
    bench.gmail.fail(PIECE, 12, Fault::LostRequest);
    let error = bench.lay(&letter).await.unwrap_err();
    assert_eq!(error.next(), Some(Next::Later), "{error}");
    assert_eq!(bench.gmail.drafts().len(), 0);
    bench.lay_until_done(&letter).await;
    assert_eq!(bench.gmail.drafts().len(), 1);
}

/// A lost answer to the sending is settled by the mailbox, whether or not Gmail keeps our `Message-ID`.
#[tokio::test]
async fn a_lost_answer_is_settled() {
    for keeps in [true, false] {
        let bench = Bench::new().await;
        bench.gmail.keep_message_ids(keeps);
        let letter = letter("one");
        bench.lay(&letter).await.unwrap();
        bench.gmail.fail(SEND, 1, Fault::LostRequest);
        assert!(matches!(bench.send().await, GmailDelivery::Unknown));
        let still = GmailLook::StillDraft { is_changed: false };
        assert_eq!(bench.settle(&letter).await, still);
        // The user sends it again: the same draft, and this time only the answer is lost.
        bench.gmail.fail(SEND, 1, Fault::LostAnswer);
        assert!(matches!(bench.send().await, GmailDelivery::Unknown));
        assert!(matches!(bench.settle(&letter).await, GmailLook::Sent(_)));
        // Once more, which cannot send it twice, and is not said to be "not sent".
        assert!(matches!(bench.send().await, GmailDelivery::Unknown));
        assert_eq!(bench.sent().len(), 1, "keeps: {keeps}");
    }
}

/// Of messages with another number each and the same date and subject, only the one to the same people is ours.
#[tokio::test]
async fn another_parcel_of_the_same_mail_is_not_taken_for_this_one() {
    let bench = Bench::new().await;
    let parcel = |name: &str, who: &str| {
        let people = format!("Bcc: {who}@example.org\r\n");
        read(raw(name, &people, "..."), &[who]).unwrap()
    };
    let (first, second) = (parcel("one", "di"), parcel("two", "ed"));
    bench.lay(&second).await.unwrap();
    // Before the second leaves, the first does, from another place; then the second's draft is deleted.
    let other = Disk::default();
    let note = |at: AtGmail| ready(other.write(&at));
    let at = bench.post.lay(&first, None, None, note).await.unwrap();
    let sent = bench.post.send(&at, |_| ready(Ok(())), pending()).await;
    assert!(matches!(sent, GmailDelivery::Accepted(_)));
    let State::Laid(laid) = bench.disk.read().unwrap().0 else {
        panic!("it is not laid down");
    };
    bench.gmail.delete(&laid.draft.message_id);
    let handed = AtGmail(State::Handed(laid));
    let look = bench.post.settle(&second, &handed).await.unwrap();
    assert_ne!(look, GmailLook::StillDraft { is_changed: true });
    assert!(!matches!(look, GmailLook::Sent(_)), "{look:?}");
}

#[tokio::test]
async fn what_another_device_did_to_the_draft_is_respected() {
    let bench = Bench::new().await;
    let letter = letter("one");
    bench.lay(&letter).await.unwrap();
    bench
        .change_elsewhere(raw("theirs", PEOPLE, "Dinner"))
        .await;
    let error = bench.lay(&letter).await.unwrap_err();
    assert!(matches!(error, GmailPostError::ChangedElsewhere));
    assert_eq!((error.next(), error.kind()), (None, ErrorKind::Changed));
    let GmailDelivery::NotSent(GmailPostError::ChangedElsewhere) = bench.send().await else {
        panic!("theirs was sent");
    };
    assert_eq!(
        bench.settle(&letter).await,
        GmailLook::StillDraft { is_changed: true }
    );
    // An older sealing does not go over it either.
    let again = self::letter("two");
    assert!(matches!(
        bench.lay(&again).await,
        Err(GmailPostError::ChangedElsewhere)
    ));
    assert_eq!(bench.sent().len(), 0);
}

#[tokio::test]
async fn a_draft_that_is_gone_is_told_and_looked_for() {
    for was_sent in [true, false] {
        let bench = Bench::new().await;
        let letter = letter("one");
        bench.lay(&letter).await.unwrap();
        // The other device is busy right between the note and the request.
        let at = bench.disk.read().unwrap();
        let mark = async |at: AtGmail| {
            bench.disk.write(&at)?;
            if was_sent {
                bench.send_elsewhere().await;
            } else {
                let (_, message) = bench.gmail.drafts().pop().unwrap();
                bench.gmail.delete(&message);
            }
            Ok(())
        };
        let delivery = bench.post.send(&at, mark, pending()).await;
        assert!(
            matches!(
                delivery,
                GmailDelivery::NotSent(GmailPostError::Gone | GmailPostError::ChangedElsewhere)
            ),
            "{delivery:?}"
        );
        assert!(bench.lay(&letter).await.is_err());
        let look = bench.settle(&letter).await;
        assert_eq!(matches!(look, GmailLook::Sent(_)), was_sent, "{look:?}");
        assert_eq!(bench.sent().len(), usize::from(was_sent));
    }
}

/// Nothing is asked for that could not be written down before.
#[tokio::test]
async fn a_full_disk_sends_nothing() {
    let mut bench = Bench::new().await;
    let letter = letter("one");
    bench.disk.is_full = true;
    let note = |at: AtGmail| ready(bench.disk.write(&at));
    let error = bench.post.lay(&letter, None, None, note).await.unwrap_err();
    assert!(matches!(error, GmailPostError::NotMarked(_)));
    assert_eq!(error.next(), Some(Next::Later));
    assert_eq!(bench.count(CREATE), 0);
    bench.disk.is_full = false;
    bench.lay(&letter).await.unwrap();
    bench.disk.is_full = true;
    assert!(matches!(
        bench.send().await,
        GmailDelivery::NotSent(GmailPostError::NotMarked(_))
    ));
    assert_eq!(bench.count(SEND), 0);
    assert_eq!(bench.sent().len(), 0);
}

#[tokio::test]
async fn it_stops_with_whichever_is_true() {
    let bench = Bench::new().await;
    let letter = letter("one");
    let at = bench.lay(&letter).await.unwrap();
    let mark = |at: AtGmail| ready(bench.disk.write(&at));
    let stopped = bench.post.send(&at, mark, ready(())).await;
    assert!(matches!(
        stopped,
        GmailDelivery::NotSent(GmailPostError::Stopped)
    ));
    assert_eq!((bench.count(SEND), bench.disk.read().unwrap()), (0, at));
    // After it was handed over nobody knows.
    bench
        .gmail
        .fail(SEND, 1, Fault::Slow(Duration::from_secs(3)));
    let at = bench.disk.read().unwrap();
    let mark = |at: AtGmail| ready(bench.disk.write(&at));
    let stop = async {
        while bench.sent().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    assert!(matches!(
        bench.post.send(&at, mark, stop).await,
        GmailDelivery::Unknown
    ));
    assert!(matches!(bench.settle(&letter).await, GmailLook::Sent(_)));
}

#[tokio::test]
async fn an_answer_goes_into_its_conversation() {
    let bench = Bench::new().await;
    let first = bench.gmail.deliver_text("bo@example.org", "Lunch", "One?");
    let first_thread = bench.gmail.message(&first).unwrap().thread;
    for (thread, joins) in [(first_thread.as_str(), true), ("18c00000000fffff", false)] {
        let id: ServerId = thread.parse().unwrap();
        let note = |_: AtGmail| ready(Ok(()));
        let letter = letter(if joins { "one" } else { "two" });
        if !joins {
            // The conversation is gone.
            bench.gmail.fail(CREATE, 1, Fault::status(404, "notFound"));
        }
        let at = bench
            .post
            .lay(&letter, Some(&id), None, note)
            .await
            .unwrap();
        let GmailDelivery::Accepted(id) = bench.post.send(&at, |_| ready(Ok(())), pending()).await
        else {
            panic!("it was not sent");
        };
        let sent = bench.gmail.message(&MessageId::new(id.as_str()).unwrap());
        assert_eq!(sent.unwrap().thread == first_thread, joins);
    }
}

#[tokio::test]
async fn a_refusal_says_what_to_do() {
    let limit = Fault::Answer {
        status: 429,
        reason: "rateLimitExceeded",
        message: "User-rate limit exceeded (Mail sending)".to_owned(),
        retry_after: None,
    };
    for (fault, next, kind) in [
        (
            limit,
            Next::Never(Refusal::Account),
            ErrorKind::SendingLimit,
        ),
        (Fault::throttled(600), Next::Later, ErrorKind::Throttled),
        (
            Fault::status(403, "domainPolicy"),
            Next::Never(Refusal::Account),
            ErrorKind::BlockedByAdmin,
        ),
        (
            Fault::status(400, "invalidArgument"),
            Next::Never(Refusal::Other),
            ErrorKind::Other,
        ),
        (
            Fault::status(413, "uploadTooLarge"),
            Next::Never(Refusal::TooLarge),
            ErrorKind::TooLarge,
        ),
    ] {
        let bench = Bench::new().await;
        let letter = letter("one");
        bench.lay(&letter).await.unwrap();
        let shown = format!("{fault:?}");
        bench.gmail.fail(SEND, 9, fault);
        let GmailDelivery::NotSent(error) = bench.send().await else {
            panic!("{shown}");
        };
        assert_eq!((error.next(), error.kind()), (Some(next), kind), "{shown}");
        let words = format!("{error} {error:?}");
        assert!(
            !words.contains("ada@") && !words.contains("Lunch"),
            "{words}"
        );
        assert!(!error.is_keyring_locked());
        assert_eq!(
            error.retry_after(),
            shown.contains("600").then(|| Duration::from_mins(10))
        );
    }
    // A failing service may have sent it.
    let bench = Bench::new().await;
    bench.lay(&letter("one")).await.unwrap();
    bench
        .gmail
        .fail(SEND, 9, Fault::status(503, "backendError"));
    assert!(matches!(bench.send().await, GmailDelivery::Unknown));
}

#[tokio::test]
async fn an_ended_sign_in_is_no_damage() {
    let bench = Bench::new().await;
    bench.gmail.end_sign_in();
    let error = bench.lay(&letter("one")).await.unwrap_err();
    assert_eq!(error.next(), Some(Next::SignIn));
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
}

#[test]
fn a_letter_is_whole_or_none() {
    let whole = letter("one");
    assert_eq!(whole.internet_id().as_str(), "one@example.com");
    assert!(!format!("{whole:?}").contains("example"));
    let without = |line: &str| {
        let text = String::from_utf8(raw("one", PEOPLE, "Lunch")).unwrap();
        let kept = text.split_inclusive("\r\n");
        kept.filter(|kept| !kept.starts_with(line))
            .collect::<String>()
            .into_bytes()
    };
    for line in ["Message-ID", "Date"] {
        assert!(matches!(
            read(without(line), &["bo", "cy", "di"]),
            Err(GmailPostError::Damaged)
        ));
    }
    for bytes in [raw("one", "", "Lunch"), b"Subject: a\r\n".to_vec(), vec![]] {
        let error = read(bytes, &[]).unwrap_err();
        assert_eq!(error.next(), Some(Next::Never(Refusal::Damaged)));
        assert_eq!(error.kind(), ErrorKind::Other);
    }
}

/// Gmail delivers to everybody the header names, and what is outside of an encrypted message can be read by all of them.
#[test]
fn a_message_names_those_it_is_for_and_no_bcc_beside_others() {
    const PLAIN: &str = "text/plain";
    const PGP: &str = "multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=a";
    const SMIME: &str = "application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m";
    const TO: &str = "To: Bo <Bo@example.org>\r\n";
    const TO_CC: &str = "To: bo@example.org\r\nCc: cy@example.org\r\n";
    const BCC: &str = "Bcc: di@example.org\r\n";
    const TWO_BCC: &str = "Bcc: di@example.org, ed@example.org\r\n";
    let cases: [(&str, &str, &[&str], bool); 18] = [
        (PLAIN, PEOPLE, &["bo", "cy", "di"], true),
        (PLAIN, TWO_BCC, &["di", "ed"], true),
        // Somebody would get nothing, or something not meant for them.
        (PLAIN, TO_CC, &["bo", "cy", "di"], false),
        (PLAIN, PEOPLE, &["bo", "cy"], false),
        (PLAIN, TO_CC, &["bo", "ed"], false),
        (PGP, TO_CC, &["bo", "cy"], true),
        (SMIME, TO, &["bo"], true),
        (PGP, BCC, &["di"], true),
        (SMIME, BCC, &["di"], true),
        // With Bcc outside, whatever the caller took for right.
        (PGP, PEOPLE, &["bo", "cy", "di"], false),
        (SMIME, PEOPLE, &["bo", "cy", "di"], false),
        (PGP, PEOPLE, &["bo", "cy"], false),
        (PGP, PEOPLE, &["di"], false),
        (SMIME, TWO_BCC, &["di", "ed"], false),
        (
            "Application/X-PKCS7-Mime",
            PEOPLE,
            &["bo", "cy", "di"],
            false,
        ),
        // Only signed: everybody reads it, and Gmail takes Bcc out.
        (
            "application/pkcs7-mime; smime-type=signed-data",
            PEOPLE,
            &["bo", "cy", "di"],
            true,
        ),
        (
            "multipart/signed; micalg=sha-256; boundary=a",
            PEOPLE,
            &["bo", "cy", "di"],
            true,
        ),
        (PLAIN, TO, &[], false),
    ];
    for (kind, header, people, is_right) in cases {
        let bytes = String::from_utf8(raw("one", header, "...")).unwrap();
        let bytes = bytes.replace(PLAIN, kind).into_bytes();
        match read(bytes, people) {
            Ok(_) => assert!(is_right, "{kind}: {header:?} for {people:?}"),
            Err(error) => {
                assert!(!is_right, "{kind}: {header:?} for {people:?}: {error}");
                assert!(matches!(error, GmailPostError::WrongPeople), "{error:?}");
                assert_eq!(error.next(), Some(Next::Never(Refusal::Damaged)));
                assert!(!format!("{error} {error:?}").contains("example.org"));
            }
        }
    }
}

#[test]
fn those_it_is_for_are_known_however_they_are_written_and_nobody_who_only_looks_like_them() {
    let read = |header: &str, person: &str| {
        let person: EmailAddress = person.parse().unwrap();
        GmailLetter::read(raw("one", &format!("To: {header}\r\n"), "..."), &[person])
    };
    assert!(read("Bo@xn--mnchen-3ya.example", "bo@m\u{fc}nchen.example").is_ok());
    for (header, person) in [
        ("bo@munchen.example", "bo@m\u{fc}nchen.example"),
        // A Kelvin sign is a small "k" to whoever only lowers letters.
        ("kim@example.org", "\u{212a}im@example.org"),
        ("\u{212a}im@example.org", "kim@example.org"),
    ] {
        let refused = read(header, person);
        assert!(matches!(refused, Err(GmailPostError::WrongPeople)));
    }
}

#[tokio::test]
async fn what_is_stored_is_read_again_or_refused() {
    let bench = Bench::new().await;
    let letter = letter("one");
    let laid = bench.lay(&letter).await.unwrap();
    let draft = AtGmail::draft("r-1", &"18c0000000000001".parse().unwrap()).unwrap();
    // Neither can be sent, nor settled.
    for at in [&draft, &laid] {
        assert!(matches!(
            bench.post.settle(&letter, at).await,
            Err(GmailPostError::NotLaid)
        ));
    }
    let nothing = bench.post.send(&draft, |_| ready(Ok(())), pending()).await;
    assert!(matches!(
        nothing,
        GmailDelivery::NotSent(GmailPostError::NotLaid)
    ));
    assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
    let handed = bench.disk.read().unwrap();
    let asked = AtGmail(State::Asked {
        since: HistoryId::new(7),
        at: Timestamp::from_unix_millis(8),
        named: vec![
            letter.internet_id().clone(),
            self::letter("two").internet_id().clone(),
        ],
    });
    for at in [asked, draft, laid, handed] {
        let text = at.to_text();
        assert_eq!(AtGmail::from_text(&text), Some(at.clone()));
        assert!(!format!("{at:?}").contains("example"));
        // A piece of it, or one of a newer my-mail, is nothing.
        assert_eq!(AtGmail::from_text(&text[..text.len() - 2]), None);
        assert_eq!(
            AtGmail::from_text(&text.replace("\"v\":1", "\"v\":2")),
            None
        );
    }
    for bad in [
        "",
        "{}",
        r#"{"v":1}"#,
        r#"{"v":1,"draft":"r-1"}"#,
        // Asked for, and nobody knows what.
        r#"{"v":1,"since":[7,8]}"#,
        r#"{"v":1,"since":[7,8],"asked":[""]}"#,
        r#"{"v":1,"draft":"r-1","message":"1","asked":["a@example.com"]}"#,
    ] {
        assert_eq!(AtGmail::from_text(bad), None, "{bad}");
    }
    assert_eq!(AtGmail::draft("a b", &"1".parse().unwrap()), None);
}

/// The answer was lost and the mail is sealed anew: the draft of the first sealing gets the second, and none is left behind.
#[tokio::test]
async fn sealed_anew_after_a_lost_answer_leaves_no_draft_behind() {
    for expires in [false, true] {
        for was_made in [true, false] {
            let bench = Bench::new().await;
            bench.gmail.keep_message_ids(true);
            // So long that my-mail gives up without having seen it.
            let lost = if was_made {
                Fault::LostAnswer
            } else {
                Fault::LostRequest
            };
            bench.gmail.fail(PIECE, 3, lost);
            bench.gmail.fail("messages", 9, Fault::LostRequest);
            bench.gmail.fail("history", 9, Fault::LostRequest);
            assert!(bench.lay(&letter("one")).await.is_err());
            bench.gmail.work_again();
            assert_eq!(bench.gmail.drafts().len(), usize::from(was_made));
            if expires {
                bench.gmail.expire_history();
            }
            let again = letter("two");
            bench.lay_until_done(&again).await;
            assert_eq!(bench.gmail.drafts().len(), 1, "{expires} {was_made}");
            assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
            assert_eq!(bench.sent(), [raw("two", PEOPLE, "Lunch")]);
            assert_eq!(bench.gmail.drafts().len(), 0);
        }
    }
}

/// The first request comes through after the second sealing was asked for: every name that was asked for stays known.
#[tokio::test]
async fn an_earlier_sealing_that_comes_late_is_still_known() {
    let bench = Bench::new().await;
    bench.gmail.keep_message_ids(true);
    let since = bench.gmail.history_id();
    let one = letter("one");
    let at = AtGmail(State::Asked {
        since,
        at: Timestamp::now(),
        named: vec![one.internet_id().clone()],
    });
    bench.disk.write(&at).unwrap();
    bench.gmail.fail(PIECE, 12, Fault::LostRequest);
    let two = letter("two");
    bench.lay(&two).await.unwrap_err();
    bench.gmail.work_again();
    let State::Asked { named, .. } = bench.disk.read().unwrap().0 else {
        panic!("it was not written down");
    };
    let names = [one.internet_id().clone(), two.internet_id().clone()];
    assert_eq!(named, names);
    let late = raw("one", PEOPLE, "Lunch");
    let made = bench.post.client.create_draft(late, None, &|_| {}).await;
    made.unwrap();
    bench.lay(&two).await.unwrap();
    assert_eq!(bench.gmail.drafts().len(), 1);
    assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
    assert_eq!(bench.sent(), [raw("two", PEOPLE, "Lunch")]);
}

/// A wish to stop while the mark is written: the mark is written to the end, and nothing leaves, which is said.
#[tokio::test]
async fn stopped_while_it_is_marked_nothing_leaves() {
    let bench = Bench::new().await;
    let letter = letter("one");
    let at = bench.lay(&letter).await.unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let mark = async |marked: AtGmail| {
        stop.send(()).unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        bench.disk.write(&marked)
    };
    let stopped = async { stopped.await.unwrap() };
    let delivery = bench.post.send(&at, mark, stopped).await;
    assert!(
        matches!(delivery, GmailDelivery::NotSent(GmailPostError::Stopped)),
        "{delivery:?}"
    );
    assert!(bench.disk.read().unwrap().was_handed_over());
    assert_eq!((bench.count(SEND), bench.sent().len()), (0, 0));
    // Put back as it was, it goes later.
    bench.disk.write(&at).unwrap();
    assert!(matches!(bench.send().await, GmailDelivery::Accepted(_)));
}

/// Of messages with the same subject and people, only the one with our date is ours.
#[tokio::test]
async fn a_message_of_another_time_is_not_taken_for_this_one() {
    for (date, is_ours) in [("09:00:00", true), ("09:00:01", false), ("08:59:59", false)] {
        let bench = Bench::new().await;
        // Gmail gives it another name, so that only its date, subject and people are left.
        bench.gmail.keep_message_ids(false);
        let letter = letter("one");
        bench.lay(&letter).await.unwrap();
        let at = bench.disk.read().unwrap();
        let mark = async |at: AtGmail| {
            bench.disk.write(&at)?;
            let (_, ours) = bench.gmail.drafts().pop().unwrap();
            bench.gmail.delete(&ours);
            let text = String::from_utf8(raw("other", PEOPLE, "Lunch")).unwrap();
            let text = text.replace("09:00:00", date).into_bytes();
            let other = bench.post.client.create_draft(text, None, &|_| {}).await?;
            assert_ne!(other.message_id, ours);
            bench.send_elsewhere().await;
            Ok(())
        };
        let delivery = bench.post.send(&at, mark, pending()).await;
        assert!(
            matches!(delivery, GmailDelivery::NotSent(_)),
            "{delivery:?}"
        );
        let look = bench.settle(&letter).await;
        assert_eq!(
            matches!(look, GmailLook::Sent(_)),
            is_ours,
            "{date}: {look:?}"
        );
    }
}

/// A mail that is not to go any more leaves nothing at Gmail, wherever it stood.
#[tokio::test]
async fn what_was_laid_down_is_taken_away_again() {
    let bench = Bench::new().await;
    bench.lay(&letter("one")).await.unwrap();
    let laid = bench.disk.read().unwrap();
    // Whether it was asked to be sent or not: as long as it is there, it was not.
    bench.gmail.fail(SEND, 1, Fault::LostRequest);
    assert!(matches!(bench.send().await, GmailDelivery::Unknown));
    let handed = bench.disk.read().unwrap();
    assert!(handed.was_handed_over());
    for (at, wanted) in [
        (handed, GmailTakenBack::Deleted),
        (laid, GmailTakenBack::Gone),
    ] {
        let taken = bench.post.take_back(&at).await.unwrap();
        assert_eq!(taken, wanted);
        assert_eq!(bench.gmail.messages().len(), 0);
    }
}

#[tokio::test]
async fn a_draft_that_somebody_else_changed_is_not_taken_away() {
    let bench = Bench::new().await;
    bench.lay(&letter("one")).await.unwrap();
    bench
        .change_elsewhere(raw("theirs", PEOPLE, "Dinner"))
        .await;
    let at = bench.disk.read().unwrap();
    let kept = GmailTakenBack::Kept {
        subject: Subject::new("Dinner"),
    };
    assert_eq!(bench.post.take_back(&at).await.unwrap(), kept);
    assert_eq!(bench.gmail.drafts().len(), 1);
    // No answer is no "gone".
    bench.gmail.fail("GET drafts/", 9, Fault::LostRequest);
    assert!(bench.post.take_back(&at).await.is_err());
}

/// The answer never came, and another device sent the draft. The mail is out, whether Gmail kept its `Message-ID` or not.
#[tokio::test]
async fn a_draft_nobody_heard_of_may_have_been_sent_elsewhere() {
    for keeps in [true, false] {
        for name in ["one", "older", "other"] {
            let bench = Bench::new().await;
            bench.gmail.keep_message_ids(keeps);
            let letter = letter("one");
            let named = ["older", "one"]
                .map(|name| InternetId::new(&format!("<{name}@example.com>")).unwrap());
            assert!(named.contains(letter.internet_id()));
            let asked = AtGmail(State::Asked {
                since: bench.gmail.history_id(),
                at: Timestamp::now(),
                named: named.to_vec(),
            });
            bench.disk.write(&asked).unwrap();
            // Another subject, but for ours.
            let subject = if name == "one" { "Lunch" } else { "Dinner" };
            let made = bench
                .post
                .client
                .create_draft(raw(name, PEOPLE, subject), None, &|_| {});
            made.await.unwrap();
            bench.send_elsewhere().await;
            let laid = bench.lay(&letter).await;
            match (name, keeps) {
                ("one", _) => assert!(
                    matches!(laid, Err(GmailPostError::SentElsewhere)),
                    "{laid:?}"
                ),
                // Without its name an earlier text cannot be told from any other mail.
                ("older", true) => assert!(matches!(laid, Err(GmailPostError::Gone)), "{laid:?}"),
                _ => assert!(laid.is_ok(), "{laid:?}"),
            }
            assert_eq!(bench.gmail.drafts().len(), usize::from(laid.is_ok()));
        }
    }
}

/// The same mail with these files, its text first.
fn with_files(name: &str, text: &str, files: &[(&str, &str)]) -> Vec<u8> {
    use std::fmt::Write as _;
    let mut mail = format!(
        "From: Ada <ada@example.com>\r\n{PEOPLE}Subject: Lunch\r\nDate: Thu, 24 Dec 2026 09:00:00 +0100\r\n\
         Message-ID: <{name}@example.com>\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\n{text}\r\n"
    );
    for (kind, content) in files {
        write!(
            mail,
            "--b\r\nContent-Type: {kind}\r\nContent-Disposition: attachment; filename=\"a.b\"\r\n\r\n{content}\r\n"
        )
        .unwrap();
    }
    (mail + "--b--\r\n").into_bytes()
}

/// The user saved a draft, wrote on and pressed Send within the same second, and another device sent the draft as it was before. The two
/// have the same date, subject and people, and the later one didn't go.
#[tokio::test]
async fn an_earlier_version_of_the_same_second_is_not_this_one() {
    let inside = "Subject: Inside\r\nContent-Type: text/plain\r\n\r\nOne\r\n";
    let files = [
        ("text/csv", "a,b"),
        ("application/pdf", "PDF"),
        ("message/rfc822", inside),
    ];
    let now = with_files("now", "At one?", &files);
    for (sent, is_it) in [
        (now.clone(), true),
        (with_files("then", "At  one?\r\n", &files), true),
        (with_files("then", "At two?", &files), false),
        (with_files("then", "", &files), false),
        (with_files("then", "At one?", &files[..2]), false),
        (with_files("then", "At one?", &files[1..]), false),
        (
            with_files(
                "then",
                "At one?",
                &[files[0], ("application/pdf", "PDF 2"), files[2]],
            ),
            false,
        ),
        (
            with_files(
                "then",
                "At one?",
                &[files[0], ("image/png", "PDF"), files[2]],
            ),
            false,
        ),
        (
            with_files("then", "At one?", &[files[0], files[1], files[1], files[2]]),
            false,
        ),
        (raw("then", PEOPLE, "Lunch"), false),
    ] {
        let bench = Bench::new().await;
        // So only what is in it tells.
        bench.gmail.keep_message_ids(false);
        let letter = read(now.clone(), &["bo", "cy", "di"]).unwrap();
        let what = String::from_utf8_lossy(&sent).into_owned();
        let asked = AtGmail(State::Asked {
            since: bench.gmail.history_id(),
            at: Timestamp::now(),
            named: vec![letter.internet_id().clone()],
        });
        bench.disk.write(&asked).unwrap();
        let made = bench.post.client.create_draft(sent, None, &|_| {});
        made.await.unwrap();
        bench.send_elsewhere().await;
        let laid = bench.lay(&letter).await;
        // Of an earlier version the user hears before the later one goes too.
        assert!(
            match laid {
                Err(GmailPostError::SentElsewhere) => is_it,
                Err(GmailPostError::Gone) => !is_it,
                _ => false,
            },
            "{laid:?}: {what}"
        );
        assert_eq!(bench.gmail.drafts().len(), 0);
    }
}

/// Gmail sends what is in the draft at that moment. What another device put there right before is found out afterwards.
#[tokio::test]
async fn what_went_in_place_of_it_is_told_afterwards() {
    for keeps in [true, false] {
        for (elsewhere, is_other) in [
            (None, false),
            // Saved again as it is, as a program does that only opened it.
            (Some(raw("two", PEOPLE, "Lunch")), false),
            (Some(raw("two", PEOPLE, "Dinner")), true),
            (Some(raw("two", "To: bo@example.com\r\n", "Lunch")), true),
            (Some(with_files("two", "At two?", &[])), true),
        ] {
            let bench = Bench::new().await;
            bench.gmail.keep_message_ids(keeps);
            let letter = letter("one");
            let at = bench.lay(&letter).await.unwrap();
            let what = format!(
                "{keeps} {:?}",
                elsewhere.as_deref().map(String::from_utf8_lossy)
            );
            if let Some(elsewhere) = elsewhere {
                bench.change_elsewhere(elsewhere).await;
            }
            bench.send_elsewhere().await;
            let messages = bench.gmail.messages();
            let sent = messages.iter().find(|one| one.labels.contains("SENT"));
            let sent: ServerId = sent.unwrap().id.as_str().parse().unwrap();
            let is_told = bench.post.went_otherwise(&letter, &at, &sent).await;
            assert_eq!(is_told, is_other, "{what}");
            let gone: ServerId = "18cffffffffffff0".parse().unwrap();
            assert!(!bench.post.went_otherwise(&letter, &at, &gone).await);
        }
    }
}

/// Which draft it is is written down before anything else is asked of it.
#[tokio::test]
async fn the_number_of_a_draft_is_written_down_at_once() {
    let bench = Bench::new().await;
    let letter = letter("one");
    bench.gmail.fail("POST batch", 1, Fault::LostRequest);
    bench.lay(&letter).await.unwrap_err();
    let at = bench.disk.read().unwrap();
    let (id, _) = bench.gmail.drafts().pop().unwrap();
    assert_eq!(at.draft_id(), Some(id.as_str()));
    let State::Laid(laid) = at.0 else {
        panic!("it is not laid down");
    };
    assert_eq!(laid.header, None);
    // Its name comes with the next look, and it is the same draft.
    let State::Laid(laid) = bench.lay(&letter).await.unwrap().0 else {
        panic!("it is not laid down");
    };
    assert!(laid.header.is_some());
    assert_eq!(bench.gmail.drafts().len(), 1);
}

/// Of a draft that was only asked for nobody knows whether it comes, for a while.
#[tokio::test]
async fn a_draft_that_may_still_come_is_waited_for() {
    let bench = Bench::new().await;
    let letter = letter("one");
    let asked = |at| {
        AtGmail(State::Asked {
            since: bench.gmail.history_id(),
            at,
            named: vec![letter.internet_id().clone()],
        })
    };
    let now = asked(Timestamp::now());
    let taken = bench.post.take_back(&now).await.unwrap();
    assert_eq!(taken, GmailTakenBack::NotYet);
    let made = bench
        .post
        .client
        .create_draft(letter.bytes(), None, &|_| {});
    made.await.unwrap();
    let other = raw("other", PEOPLE, "Lunch");
    let made = bench.post.client.create_draft(other, None, &|_| {}).await;
    made.unwrap();
    // It came. Another request may have made one more.
    let taken = bench.post.take_back(&now).await.unwrap();
    assert_eq!(taken, GmailTakenBack::NotYet);
    let drafts = bench.gmail.drafts();
    assert_eq!(drafts.len(), 1, "only ours is taken away");
    let left = bench.gmail.message(&drafts[0].1).unwrap();
    assert_eq!(left.raw, raw("other", PEOPLE, "Lunch"));
    // Later than any request takes it is over.
    let long_ago = Timestamp::now().unix_millis() - LATE.end;
    let then = AtGmail(State::Asked {
        since: HistoryId::new(1000),
        at: Timestamp::from_unix_millis(long_ago),
        named: vec![letter.internet_id().clone()],
    });
    let taken = bench.post.take_back(&then).await.unwrap();
    assert_eq!(taken, GmailTakenBack::Gone);
    // The user's own draft holds a text of the mail, and goes like the others.
    let (id, message) = &drafts[0];
    let message: ServerId = message.as_str().parse().unwrap();
    let saved = AtGmail::draft(id.as_str(), &message).unwrap();
    let taken = bench.post.take_back(&saved).await.unwrap();
    assert_eq!(taken, GmailTakenBack::Deleted);
    assert_eq!(bench.gmail.drafts().len(), 0);
}

#[path = "draft_tests.rs"]
mod drafts;
