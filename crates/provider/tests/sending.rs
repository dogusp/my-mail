//! A message on its way through an outgoing server into the mailbox behind it, while anything goes wrong at any moment: what the
//! adapters say must agree with what the servers did.

#![allow(clippy::unwrap_used, clippy::panic)]

mod post_office;

use std::collections::HashMap;
use std::future::{pending, ready};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_model::{Capabilities, InternetId, ServerId, Timestamp};
use my_mail_net::TlsClient;
use my_mail_provider::Roles;
use my_mail_provider::imap::{
    AnyCredentials, FolderPosition, ImapMailbox, Kept, OwnMessage, SentLook, SentMessage,
};
use my_mail_provider::post::{Delivery, Envelope, MessageFacts, Next, Post, Refusal, Sealed};
use my_mail_store::FolderChange;
use tokio::sync::OnceCell;

use post_office::imap::{BARE, EVERYTHING, PASSWORD, Passwords, Trick};
use post_office::{By, Keeps, Moment, PostOffice, Trouble, field};

/// 24 December 2026, 08:00:00 UTC.
const WRITTEN: i64 = 1_798_099_200_000;
const NAME: &str = "9b1f2c7de04a4d518a6e3f70c2b5d8e1@example.org";

static TLS: OnceCell<TlsClient> = OnceCell::const_new();

fn letter() -> Vec<u8> {
    format!(
        "From: Ann <ann@example.org>\r\nTo: Bo <bo@example.org>\r\nSubject: Lunch\r\n\
         Date: Thu, 24 Dec 2026 08:00:00 +0000\r\nMessage-ID: <{NAME}>\r\n\
         Content-Type: text/plain\r\n\r\nAt one?\r\n.\r\n..two dots\r\n"
    )
    .into_bytes()
}

struct Bench {
    office: PostOffice,
    post: Post,
    mailbox: ImapMailbox,
    sent: ServerId,
    was_marked: AtomicBool,
}

impl Bench {
    async fn new(capabilities: &str, keeps: Keeps) -> Self {
        let office = PostOffice::open(capabilities, keeps).await;
        let credentials = || AnyCredentials::new(Arc::new(Passwords::new(&[PASSWORD])));
        // The computer's certificates are read once for a test.
        let tls = TLS.get_or_init(async || TlsClient::load().await.unwrap());
        let tls = tls.await.clone();
        let post = Post::new(tls, office.server(), credentials());
        let client = office.imap.client_with(credentials()).await;
        let mailbox = ImapMailbox::new(client, Capabilities::IMAP);
        let (_, round) = mailbox.folder_round(None).await.unwrap();
        let mut roles = Roles::stored(&[]);
        let changes = mailbox.folder_changes(&round, &[], &mut roles).unwrap();
        let paths: HashMap<_, _> = changes
            .changes
            .into_iter()
            .filter_map(|change| match change {
                FolderChange::UpsertAt(folder, path) => Some((folder.server_id, path)),
                _ => None,
            })
            .collect();
        let sent = paths.iter().find(|(_, path)| path.contains("Sent"));
        let sent = sent.unwrap().0.clone();
        mailbox.paths().renew(paths);
        Self {
            office,
            post,
            mailbox,
            sent,
            was_marked: AtomicBool::new(false),
        }
    }

    async fn send(&self) -> Delivery {
        self.was_marked.store(false, Ordering::Relaxed);
        let bytes = letter();
        let people = ["bo@example.org", "di@example.org"].map(|one| one.parse().unwrap());
        let envelope = Envelope::new(&"ann@example.org".parse().unwrap(), &people).unwrap();
        let mut connection = match self.post.connect().await {
            Ok(connection) => connection,
            Err(error) => return Delivery::NotSent(error),
        };
        let message = Sealed {
            envelope: &envelope,
            facts: MessageFacts::read(bytes.as_slice()).unwrap(),
            source: bytes.as_slice(),
        };
        let mark = || {
            self.was_marked.store(true, Ordering::Relaxed);
            ready(Ok(()))
        };
        connection.send(message, mark, pending()).await
    }

    async fn look(&self, since: Option<FolderPosition>) -> SentLook {
        let message = SentMessage {
            internet_id: &InternetId::new(NAME).unwrap(),
            written_at: Timestamp::from_unix_millis(WRITTEN),
            size: letter().len() as u64,
            copy_size: letter().len() as u64,
            since,
        };
        self.mailbox.was_sent(&self.sent, &message).await.unwrap()
    }

    async fn file(&self, was_tried: bool) -> Result<Kept, my_mail_provider::ProviderError> {
        let bytes = letter();
        let own = OwnMessage {
            internet_id: &InternetId::new(NAME).unwrap(),
            source: &mut bytes.as_slice(),
            size: bytes.len() as u64,
            date: Some(Timestamp::from_unix_millis(WRITTEN)),
            was_tried,
        };
        self.mailbox.file_sent(&self.sent, own).await
    }

    fn in_sent(&self) -> usize {
        self.office.imap.folder("Sent", |sent| sent.mails.len())
    }

    /// What was said agrees with what was done, and a certain word is only said where it is certain.
    fn check(&self, delivery: &Delivery, at: &str) {
        let taken = self.office.taken();
        assert!(taken.len() <= 1, "{at}: it was taken twice");
        if let Some(taken) = taken.first() {
            assert_eq!(taken.message, letter(), "{at}");
            assert_eq!(taken.to, ["bo@example.org", "di@example.org"], "{at}");
            assert_eq!((taken.by, taken.from.as_str()), (By::Us, "ann@example.org"));
        }
        match delivery {
            Delivery::Accepted => assert_eq!(taken.len(), 1, "{at}: accepted, and not taken"),
            Delivery::NotSent(error) => {
                assert!(taken.is_empty(), "{at}: {error}, and taken");
            }
            Delivery::Unknown => {
                assert!(self.was_marked.load(Ordering::Relaxed), "{at}: not marked");
            }
        }
        // After a crash the mark is all there is.
        assert!(
            taken.is_empty() || self.was_marked.load(Ordering::Relaxed),
            "{at}: taken without a mark"
        );
    }
}

/// The connection ends after every single byte, in both directions.
#[tokio::test]
async fn cut_anywhere_what_is_said_is_true() {
    for heard in [true, false] {
        let (mut accepted, mut unknown, mut not_sent) = (0, 0, 0);
        let bench = Bench::new(EVERYTHING, Keeps::Nothing).await;
        for bytes in 0..5_000 {
            bench.office.forget();
            let limits = if heard {
                (Some(bytes), None)
            } else {
                (None, Some(bytes))
            };
            bench.office.cut_after(limits.0, limits.1);
            let delivery = bench.send().await;
            bench.check(&delivery, &format!("heard {heard}, {bytes} bytes"));
            match delivery {
                Delivery::Accepted => {
                    accepted += 1;
                    break;
                }
                Delivery::Unknown => unknown += 1,
                Delivery::NotSent(error) => {
                    not_sent += 1;
                    assert_eq!(error.next(), Next::Again, "{bytes}: {error}");
                }
            }
        }
        assert_eq!(accepted, 1, "it never got through");
        // The end of the message, or the answer to it, byte by byte.
        assert!((2..60).contains(&unknown), "{unknown}");
        assert!(not_sent > 100, "{not_sent}");
    }
}

#[tokio::test]
async fn whatever_goes_wrong_what_is_said_is_true() {
    let moments = [
        Moment::Greeting,
        Moment::SignIn,
        Moment::Sender,
        Moment::Recipient(0),
        Moment::Recipient(1),
        Moment::Data,
        Moment::Inside(0),
        Moment::Inside(100),
        Moment::Inside(usize::MAX),
        Moment::End,
    ];
    let troubles = [
        Trouble::Later,
        Trouble::Never,
        Trouble::Cut,
        Trouble::DoneAndCut,
        Trouble::Slow(Duration::from_millis(20)),
        Trouble::Twice,
        Trouble::TakesBack,
    ];
    for moment in moments {
        for trouble in troubles {
            let bench = Bench::new(EVERYTHING, Keeps::Nothing).await;
            bench.office.trouble(moment, trouble);
            let delivery = bench.send().await;
            let at = format!("{moment:?} {trouble:?}: {delivery:?}");
            bench.check(&delivery, &at);
            assert_eq!(bench.office.end_troubles(), 0, "{at}");
            match (moment, trouble) {
                (_, Trouble::Slow(_)) => assert!(matches!(delivery, Delivery::Accepted), "{at}"),
                (Moment::End, Trouble::Cut | Trouble::DoneAndCut) => {
                    assert!(matches!(delivery, Delivery::Unknown), "{at}");
                }
                (Moment::End, Trouble::Later | Trouble::Never) => {
                    assert!(matches!(delivery, Delivery::NotSent(_)), "{at}");
                }
                _ => {}
            }
            // Whatever happened, the next attempt is a new one.
            if let Delivery::NotSent(_) = delivery {
                let again = bench.send().await;
                assert!(matches!(again, Delivery::Accepted), "{at}: {again:?}");
                bench.check(&again, &at);
            }
        }
    }
}

/// Silence is broken off by whoever waits, and says as little as a cut.
#[tokio::test]
async fn a_silent_server_says_nothing() {
    for (moment, trouble, was_taken) in [
        (Moment::Data, Trouble::Silence, false),
        (Moment::End, Trouble::Silence, false),
        (Moment::End, Trouble::DoneAndSilence, true),
    ] {
        let bench = Bench::new(EVERYTHING, Keeps::AtOnce).await;
        bench.office.trouble(moment, trouble);
        let waiting = tokio::time::timeout(Duration::from_millis(300), bench.send()).await;
        assert!(waiting.is_err(), "{moment:?}");
        assert_eq!(bench.office.taken().len(), usize::from(was_taken));
        assert_eq!(
            bench.was_marked.load(Ordering::Relaxed),
            moment == Moment::End
        );
        let look = bench.look(None).await;
        assert_eq!(matches!(look, SentLook::Copy(_)), was_taken, "{look:?}");
    }
}

/// A lost answer is settled by the copy, whenever and wherever the server puts it, and there is one copy in the end.
#[tokio::test]
async fn a_lost_answer_is_settled_by_the_copy() {
    let soon = Duration::from_millis(60);
    for capabilities in [EVERYTHING, BARE] {
        for keeps in [Keeps::AtOnce, Keeps::After(soon)] {
            let bench = Bench::new(capabilities, keeps).await;
            // The search is behind for much longer than the test runs.
            bench.office.search_lags(Duration::from_secs(600));
            let since = bench.mailbox.position(&bench.sent).await.unwrap();
            bench.office.trouble(Moment::End, Trouble::DoneAndCut);
            assert!(matches!(bench.send().await, Delivery::Unknown));
            bench.office.settled().await;
            let look = bench.look(Some(since)).await;
            assert!(matches!(look, SentLook::Copy(_)), "{keeps:?}: {look:?}");
            assert_eq!(bench.in_sent(), 1);
        }
        // It keeps none: nothing is known, and after "it was sent" ours is put there, once, though an answer is lost.
        let bench = Bench::new(capabilities, Keeps::Nothing).await;
        bench.office.trouble(Moment::End, Trouble::DoneAndCut);
        assert!(matches!(bench.send().await, Delivery::Unknown));
        assert_eq!(bench.look(None).await, SentLook::Nothing);
        bench.office.imap.trick("APPEND", Trick::DoAndCut);
        let mut filed = bench.file(false).await;
        for _ in 0..3 {
            if matches!(filed, Ok(Kept::There(_))) {
                break;
            }
            filed = bench.file(true).await;
        }
        assert!(matches!(filed, Ok(Kept::There(_))), "{filed:?}");
        assert_eq!(bench.in_sent(), 1);
        assert!(matches!(bench.look(None).await, SentLook::Copy(_)));
    }
}

#[tokio::test]
async fn a_stranger_s_twin_and_other_devices_are_played() {
    let bench = Bench::new(EVERYTHING, Keeps::AtOnce).await;
    let ours = letter();
    bench.office.twin("Sent", &ours, false);
    assert_eq!(bench.look(None).await, SentLook::Unsure);
    assert!(matches!(bench.send().await, Delivery::Accepted));
    assert_eq!(bench.look(None).await, SentLook::Somewhere);
    let bench = Bench::new(EVERYTHING, Keeps::AtOnce).await;
    bench.office.twin("Sent", &ours, true);
    assert_eq!(bench.look(None).await, SentLook::Somewhere);

    let office = &bench.office;
    let draft = office.imap.folder("Drafts", |drafts| drafts.add(&ours));
    let edited = office.edit_elsewhere(draft, b"Subject: b\r\n\r\nc\r\n");
    assert!(edited.is_some_and(|new| new != draft));
    assert_eq!(office.edit_elsewhere(draft, b""), None);
    assert!(office.send_elsewhere(edited.unwrap()));
    assert!(!office.send_elsewhere(edited.unwrap()) && !office.delete_elsewhere(draft));
    let last = office.taken().pop().unwrap();
    assert_eq!(last.by, By::Another);
    assert_eq!(field(&last.message, "subject").as_deref(), Some("b"));
    let other = office.imap.folder("Drafts", |drafts| drafts.add(&ours));
    assert!(office.delete_elsewhere(other));
}

#[tokio::test]
async fn what_the_server_does_not_take_is_said() {
    let bench = Bench::new(EVERYTHING, Keeps::Nothing).await;
    bench.office.takes(20, false, false);
    let Delivery::NotSent(error) = bench.send().await else {
        panic!("it is too large");
    };
    assert_eq!(error.next(), Next::Never(Refusal::TooLarge));
    assert_eq!(error.size_limit(), Some(20));
    bench.office.imap.state().password = "another".to_owned();
    let Delivery::NotSent(error) = bench.send().await else {
        panic!("it is the wrong password");
    };
    assert_eq!(error.next(), Next::SignIn);
    let commands = bench.office.commands();
    assert!(!commands.iter().any(|one| one.starts_with("MAIL")));
    assert!(commands.iter().all(|one| !one.starts_with("AUTH ")));
}
