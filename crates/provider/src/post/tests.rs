//! Against the scripted server of `crates/smtp`, on this computer.

#[path = "../../../smtp/tests/common/mod.rs"]
mod common;

use std::collections::VecDeque;
use std::future::{pending, ready};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use my_mail_imap::{CredentialProblem, CredentialUnavailable, Credentials};
use my_mail_net::{Credential, Host, NetError, Reach, Trust};
use my_mail_smtp::{BadAnswer, Broken, NotSent, OpenError, Security};
use tokio::net::TcpListener;

use super::*;
use crate::error::ErrorKind;
use common::{Act, GREETING, MESSAGE, Notes, PASSWORD, Script, Talk, USER};

const LETTER: &[u8] = b"Subject: a\r\n\r\n.dot\r\nthe end\r\n";

/// Gives these one after the other; the last one stays.
struct Source {
    these: Mutex<VecDeque<Credential>>,
    refusals: AtomicUsize,
}

impl Source {
    fn new(these: impl IntoIterator<Item = Credential>) -> Arc<Self> {
        Arc::new(Self {
            these: Mutex::new(these.into_iter().collect()),
            refusals: AtomicUsize::new(0),
        })
    }
}

impl Credentials for Source {
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send {
        ready(Ok(self.these.lock().unwrap()[0].clone()))
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        self.refusals.fetch_add(1, Ordering::Relaxed);
        let mut these = self.these.lock().unwrap();
        let has_more = these.len() > 1;
        if has_more {
            these.pop_front();
        }
        ready(has_more)
    }
}

struct Nothing(CredentialProblem);

impl Credentials for Nothing {
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send {
        ready(Err(CredentialUnavailable::new(self.0, None)))
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        // Nothing was shown.
        ready(true)
    }
}

fn password(text: &str) -> Credential {
    Credential::password(USER, text.into()).unwrap()
}

/// A server for one connection after the other, each by its script.
async fn serve(scripts: Vec<Script>) -> (Server, Notes) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let notes = Notes::default();
    let all = notes.clone();
    tokio::spawn(async move {
        for script in scripts {
            let (stream, _) = listener.accept().await.unwrap();
            Talk::new(stream, script, all.clone()).run(true).await;
        }
    });
    (at(port), notes)
}

fn at(port: u16) -> Server {
    Server {
        host: Host::new("127.0.0.1").unwrap(),
        port,
        security: Security::PretendTls,
        reach: Reach::Anywhere,
        trust: Trust::System,
    }
}

async fn post(server: Server, credentials: impl Credentials) -> Post {
    let tls = TlsClient::load().await.unwrap();
    Post::new(tls, server, AnyCredentials::new(credentials))
}

fn envelope(to: &[&str]) -> Envelope {
    let to: Vec<_> = to.iter().map(|one| one.parse().unwrap()).collect();
    Envelope::new(&USER.parse().unwrap(), &to).unwrap()
}

fn sealed(envelope: &Envelope) -> Sealed<'_, &'static [u8]> {
    Sealed {
        envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        source: LETTER,
    }
}

/// One attempt from the start, and how often it was marked.
async fn attempt(script: Script, to: &[&str], letter: &[u8]) -> (Delivery, usize, Notes) {
    let (server, notes) = serve(vec![script]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let marks = AtomicUsize::new(0);
    let delivery = match post.connect().await {
        Err(error) => Delivery::NotSent(error),
        Ok(mut connection) => {
            let envelope = envelope(to);
            let message = Sealed {
                envelope: &envelope,
                facts: MessageFacts::read(letter).unwrap(),
                source: letter,
            };
            let mark = || {
                marks.fetch_add(1, Ordering::Relaxed);
                ready(Ok(()))
            };
            connection.send(message, mark, pending()).await
        }
    };
    (delivery, marks.into_inner(), notes)
}

fn not_sent(delivery: Delivery) -> PostError {
    match delivery {
        Delivery::NotSent(error) => error,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_message_goes_as_it_is_and_the_next_one_too() {
    let (server, notes) = serve(vec![Script::default()]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let mut connection = post.connect().await.unwrap();
    assert_eq!(
        connection.limits(),
        PostLimits {
            max_size: Some(1_000_000),
            takes_8bit: true,
            takes_international: false,
        }
    );
    let marks = AtomicUsize::new(0);
    for to in [
        &["bob@example.org", "eve@example.org"][..],
        &["bcc@example.org"],
    ] {
        let envelope = envelope(to);
        let message = Sealed {
            envelope: &envelope,
            facts: MessageFacts::read(LETTER).unwrap(),
            source: LETTER,
        };
        // It was not taken before it was marked.
        let before = notes.get().taken.len();
        let mark = || {
            assert_eq!(notes.get().taken.len(), before);
            marks.fetch_add(1, Ordering::Relaxed);
            ready(Ok(()))
        };
        assert!(matches!(
            connection.send(message, mark, pending()).await,
            Delivery::Accepted
        ));
        assert!(connection.is_open());
    }
    connection.quit().await;
    assert_eq!(marks.into_inner(), 2);
    let seen = notes.get();
    assert!(seen.taken.iter().all(|one| one.message == LETTER));
    assert_eq!(seen.taken[0].to, ["bob@example.org", "eve@example.org"]);
    assert_eq!(seen.taken[1].to, ["bcc@example.org"]);
    assert_eq!(seen.commands.last().unwrap(), "QUIT");
}

/// A moment, what the server says then, what is done, and what the account's status is called.
type No = (&'static str, &'static str, Next, ErrorKind);

const fn no(moment: &'static str, answer: &'static str, refusal: Refusal, kind: ErrorKind) -> No {
    (moment, answer, Next::Never(refusal), kind)
}

const fn not_now(moment: &'static str, answer: &'static str) -> No {
    (moment, answer, Next::Later, ErrorKind::ServiceUnavailable)
}

const NOS: [No; 16] = [
    no(
        GREETING,
        "554 5.7.1 not you\r\n",
        Refusal::Other,
        ErrorKind::Other,
    ),
    not_now(GREETING, "421 4.3.2 busy\r\n"),
    no(
        "MAIL",
        "550 5.7.1 not yours\r\n",
        Refusal::Sender,
        ErrorKind::AccessDenied,
    ),
    no(
        "MAIL",
        "550 5.1.8 no such sender\r\n",
        Refusal::Sender,
        ErrorKind::AccessDenied,
    ),
    no(
        "MAIL",
        "553 not yours\r\n",
        Refusal::Sender,
        ErrorKind::AccessDenied,
    ),
    no(
        "MAIL",
        "530 5.7.0 sign in\r\n",
        Refusal::Account,
        ErrorKind::SendingLimit,
    ),
    no(
        "MAIL",
        "552 too much\r\n",
        Refusal::TooLarge,
        ErrorKind::TooLarge,
    ),
    no(
        "MAIL",
        "552 5.2.3 longer than we allow\r\n",
        Refusal::TooLarge,
        ErrorKind::TooLarge,
    ),
    // The day's limit, which many servers say of the first recipient.
    no(
        "RCPT",
        "550 5.4.5 daily limit\r\n",
        Refusal::Account,
        ErrorKind::SendingLimit,
    ),
    not_now("MAIL", "451 4.3.0 later\r\n"),
    no(
        "DATA",
        "550 5.4.5 daily limit\r\n",
        Refusal::Account,
        ErrorKind::SendingLimit,
    ),
    no("DATA", "554 5.7.1 no\r\n", Refusal::Other, ErrorKind::Other),
    no(
        MESSAGE,
        "552 5.3.4 too much\r\n",
        Refusal::TooLarge,
        ErrorKind::TooLarge,
    ),
    no(
        MESSAGE,
        "554 5.7.60 not as this\r\n",
        Refusal::Sender,
        ErrorKind::AccessDenied,
    ),
    no(
        MESSAGE,
        "550 5.7.1 spam\r\n",
        Refusal::Other,
        ErrorKind::Other,
    ),
    not_now(MESSAGE, "452 4.2.2 later\r\n"),
];

#[tokio::test]
async fn each_no_says_what_is_done_next() {
    for (moment, answer, next, kind) in NOS {
        let script = Script::default().on(moment, Act::Say(answer));
        let (delivery, marks, notes) = attempt(script, &["bob@example.org"], LETTER).await;
        let error = not_sent(delivery);
        assert_eq!(
            (error.next(), error.kind()),
            (next, kind),
            "{moment}: {answer}"
        );
        // Only the last answer comes after the mark, which the caller then takes back.
        assert_eq!(marks, usize::from(moment == MESSAGE), "{answer}");
        assert_eq!(notes.get().taken, []);
        // The words are there to be shown, and are not in what is logged.
        let words = answer.split_once(' ').unwrap().1.trim();
        let shown = error.server_text().unwrap().for_user();
        assert!(!shown.is_empty() && words.ends_with(shown), "{shown}");
        assert!(!format!("{error}").contains(shown));
        assert_eq!(error.refused_recipients().len(), 0);
    }
}

#[tokio::test]
async fn one_refused_recipient_stops_it_for_all_and_is_named() {
    let to = ["bob@example.org", "eve@example.org", "kim@example.org"];
    for (eve, kim, next, named) in [
        (
            "550 5.1.1 no such\r\n",
            "250 ok\r\n",
            Next::Never(Refusal::Recipients),
            &to[1..2],
        ),
        (
            "550 5.1.1 no such\r\n",
            "451 later\r\n",
            Next::Never(Refusal::Recipients),
            &to[1..2],
        ),
        ("450 later\r\n", "451 later\r\n", Next::Later, &to[1..]),
        // One that is wrong, and the day's limit behind it: only the first is the user's to correct.
        (
            "550 5.1.1 no such\r\n",
            "550 5.4.5 daily limit\r\n",
            Next::Never(Refusal::Recipients),
            &to[1..2],
        ),
    ] {
        let script = Script::default()
            .on("RCPT TO:<eve", Act::Say(eve))
            .on("RCPT TO:<kim", Act::Say(kim));
        let (delivery, marks, notes) = attempt(script, &to, LETTER).await;
        let error = not_sent(delivery);
        assert_eq!(error.next(), next);
        let refused: Vec<_> = error
            .refused_recipients()
            .into_iter()
            .map(|one| one.address.as_str())
            .collect();
        assert_eq!(refused, named);
        assert_eq!(marks, 0);
        assert_eq!(notes.get().taken, []);
    }
}

#[tokio::test]
async fn what_the_server_cannot_take_is_known_before_it_is_asked() {
    let to = ["bob@example.org"];
    let (delivery, ..) = attempt(
        Script::default().features(&["SIZE 10", "AUTH PLAIN"]),
        &to,
        LETTER,
    )
    .await;
    let error = not_sent(delivery);
    assert_eq!(error.next(), Next::Never(Refusal::TooLarge));
    assert_eq!(error.size_limit(), Some(10));

    let (delivery, ..) = attempt(Script::default(), &["jörg@example.org"], LETTER).await;
    let error = not_sent(delivery);
    assert_eq!(error.next(), Next::Never(Refusal::International));
    assert_eq!(
        error.international_address().unwrap().as_str(),
        "jörg@example.org"
    );

    let eight = "Subject: a\r\n\r\nä\r\n".as_bytes();
    let (delivery, _, notes) =
        attempt(Script::default().features(&["AUTH PLAIN"]), &to, eight).await;
    let error = not_sent(delivery);
    assert_eq!(error.next(), Next::Never(Refusal::EightBit));
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(
        !notes
            .get()
            .commands
            .iter()
            .any(|one| one.starts_with("MAIL"))
    );
}

/// Broken before the end: not sent. After it: nobody knows, whether the server took it or not.
#[tokio::test]
async fn a_lost_answer_is_never_taken_for_a_no() {
    let to = ["bob@example.org"];
    for moment in ["EHLO", "MAIL", "RCPT", "DATA"] {
        let script = Script::default().on(moment, Act::Leave(""));
        let (delivery, marks, _) = attempt(script, &to, LETTER).await;
        let error = not_sent(delivery);
        // The server was there: this is not "offline", and it is told with its reason.
        assert_eq!((error.next(), marks), (Next::Again, 0), "{moment}");
        assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    }
    for answer in ["", "what?\r\n", "354 more\r\n"] {
        let script = Script::default().on(MESSAGE, Act::Leave(answer));
        let (delivery, marks, notes) = attempt(script, &to, LETTER).await;
        assert!(
            matches!(delivery, Delivery::Unknown),
            "{answer}: {delivery:?}"
        );
        assert_eq!(marks, 1);
        assert_eq!(notes.get().taken.len(), 1);
    }
}

#[tokio::test]
async fn a_message_that_cannot_be_marked_does_not_go() {
    let (server, notes) = serve(vec![Script::default()]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let mut connection = post.connect().await.unwrap();
    let envelope = envelope(&["bob@example.org"]);
    let message = Sealed {
        envelope: &envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        source: LETTER,
    };
    let full = || ready(Err("the disk is full".into()));
    let error = not_sent(connection.send(message, full, pending()).await);
    assert_eq!(error.next(), Next::Later);
    assert_eq!(notes.get().taken, []);
    // The end of a message is missing, so nothing can follow it.
    assert!(!connection.is_open());
    let message = Sealed {
        envelope: &envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        source: LETTER,
    };
    let error = not_sent(connection.send(message, || ready(Ok(())), pending()).await);
    assert_eq!(error.next(), Next::Again);
}

#[tokio::test]
async fn stopping_tells_the_truth() {
    let to = ["bob@example.org"];
    for (moment, is_known) in [("DATA", true), (MESSAGE, false)] {
        let (server, _) = serve(vec![Script::default().on(moment, Act::Silent)]).await;
        let post = post(server, Source::new([password(PASSWORD)])).await;
        let mut connection = post.connect().await.unwrap();
        let envelope = envelope(&to);
        let message = Sealed {
            envelope: &envelope,
            facts: MessageFacts::read(LETTER).unwrap(),
            source: LETTER,
        };
        let stop = tokio::time::sleep(std::time::Duration::from_millis(300));
        let delivery = connection.send(message, || ready(Ok(())), stop).await;
        if is_known {
            let error = not_sent(delivery);
            assert_eq!(
                (error.next(), error.kind()),
                (Next::Later, ErrorKind::Cancelled)
            );
        } else {
            assert!(matches!(delivery, Delivery::Unknown));
        }
    }
}

/// my-mail ends while the disk still writes the mark: the end does not leave, and nobody waits for the disk.
#[tokio::test]
async fn stopping_while_the_mark_is_written_sends_nothing() {
    let (server, notes) = serve(vec![Script::default(), Script::default()]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let envelope = envelope(&["bob@example.org"]);
    let mut connection = post.connect().await.unwrap();
    let (begins, began) = tokio::sync::oneshot::channel();
    let mark = || {
        begins.send(()).unwrap();
        pending()
    };
    // Not before the mark began, so it is this moment and no other.
    let stop = async { began.await.unwrap() };
    let sending = connection.send(sealed(&envelope), mark, stop);
    let error = not_sent(sending.await);
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(!connection.is_open());
    drop(connection);
    // The same bytes go the next time, once.
    let mut connection = post.connect().await.unwrap();
    let delivery = connection
        .send(sealed(&envelope), || ready(Ok(())), pending())
        .await;
    assert!(matches!(delivery, Delivery::Accepted));
    assert_eq!(notes.get().taken.len(), 1);
}

/// Whoever made it: a message that names those in Bcc to everybody does not go, and nothing of it is said to the server.
#[tokio::test]
async fn a_message_that_names_bcc_does_not_go() {
    let letters: [(&str, bool); 10] = [
        ("Bcc: eve@example.org\r\nSubject: a\r\n\r\nb\r\n", false),
        ("Subject: a\r\nbcc:eve@example.org\r\n\r\nb\r\n", false),
        (
            "Subject: a\r\nBCC \t:\r\n eve@example.org\r\n\r\nb\r\n",
            false,
        ),
        (
            "Subject: a\r\nResent-Bcc: eve@example.org\r\n\r\nb\r\n",
            false,
        ),
        // Without a text, and with nobody in it, which says that there was one.
        ("Subject: a\r\nBcc: eve@example.org\r\n", false),
        ("Subject: a\r\nBcc:\r\n\r\nb\r\n", false),
        // None of these is such a field.
        ("Subject: a\r\n Bcc: eve\r\n\r\nb\r\n", true),
        ("Subject: Bcc: eve\r\nX-Bcc-Not: a\r\n\r\nb\r\n", true),
        ("Subject: a\r\n\r\nBcc: eve@example.org\r\n", true),
        ("\r\nBcc: eve@example.org\r\n", true),
    ];
    for (letter, goes) in letters {
        let (delivery, marks, notes) =
            attempt(Script::default(), &["bob@example.org"], letter.as_bytes()).await;
        let seen = notes.get();
        if goes {
            assert!(matches!(delivery, Delivery::Accepted), "{letter:?}");
            assert_eq!(seen.taken[0].message, letter.as_bytes());
            continue;
        }
        let Delivery::NotSent(error) = delivery else {
            panic!("{letter:?}: {delivery:?}");
        };
        assert_eq!(error.next(), Next::Never(Refusal::Damaged), "{letter:?}");
        assert_eq!((error.kind(), marks), (ErrorKind::Other, 0));
        assert!(!format!("{error} {error:?}").contains("eve"));
        assert!(!seen.commands.iter().any(|one| one.starts_with("MAIL")));
        assert_eq!(seen.taken.len(), 0);
    }
}

/// A file that gives a byte at a time hides nothing, and one that never gives any is not waited for once my-mail ends.
#[tokio::test]
async fn a_slow_file_hides_no_bcc_and_can_be_stopped() {
    let letter = b"Subject: a\r\nBcc: eve@example.org\r\n\r\nb\r\n";
    let (server, notes) = serve(vec![Script::default()]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let mut connection = post.connect().await.unwrap();
    let envelope = envelope(&["bob@example.org"]);
    let facts = || MessageFacts::read(letter.as_slice()).unwrap();
    let (mut file, source) = tokio::io::duplex(1);
    let writing = tokio::spawn(async move {
        let _ = tokio::io::AsyncWriteExt::write_all(&mut file, letter).await;
    });
    let message = Sealed {
        envelope: &envelope,
        facts: facts(),
        source,
    };
    let error = not_sent(connection.send(message, || ready(Ok(())), pending()).await);
    assert_eq!(error.next(), Next::Never(Refusal::Damaged));
    writing.await.unwrap();
    let (_file, source) = tokio::io::duplex(1);
    let message = Sealed {
        envelope: &envelope,
        facts: facts(),
        source,
    };
    let stop = tokio::time::sleep(std::time::Duration::from_millis(50));
    let error = not_sent(connection.send(message, || ready(Ok(())), stop).await);
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(notes.get().taken.is_empty() && connection.is_open());
}

/// Other bytes than those that were looked at: the file was changed.
#[tokio::test]
async fn other_bytes_do_not_go() {
    let (server, notes) = serve(vec![Script::default()]).await;
    let post = post(server, Source::new([password(PASSWORD)])).await;
    let mut connection = post.connect().await.unwrap();
    let envelope = envelope(&["bob@example.org"]);
    let message = Sealed {
        envelope: &envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        source: &LETTER[..LETTER.len() - 4],
    };
    let mark = || async { panic!("it must not come to this") };
    let error = not_sent(connection.send(message, mark, pending()).await);
    assert_eq!(error.next(), Next::Never(Refusal::Damaged));
    assert_eq!(notes.get().taken, []);
}

#[tokio::test]
async fn a_password_is_shown_once_and_a_token_is_renewed_once() {
    let (server, notes) = serve(vec![Script::default(), Script::default()]).await;
    let source = Source::new([password("wrong")]);
    let mailer = post(server, Arc::clone(&source)).await;
    let error = mailer.connect().await.unwrap_err();
    assert_eq!(
        (error.next(), error.kind()),
        (Next::SignIn, ErrorKind::SignInAgain)
    );
    assert!(!format!("{error} {error:?}").contains("wrong"));
    assert_eq!(source.refusals.load(Ordering::Relaxed), 1);
    let signed_in = |notes: &Notes| {
        let seen = notes.get();
        seen.commands
            .iter()
            .filter(|one| one.starts_with("AUTH"))
            .count()
    };
    assert_eq!(signed_in(&notes), 1);

    let tokens = || Script::default().features(&["AUTH XOAUTH2"]);
    let bearer = |token: &str| Credential::bearer(USER, token.into()).unwrap();
    let (server, notes) = serve(vec![tokens(), tokens()]).await;
    let mailer = post(server, Source::new([bearer("old"), bearer("good")])).await;
    mailer.connect().await.unwrap().quit().await;
    assert_eq!(signed_in(&notes), 2);

    // The new one is refused too, and there would be a third.
    let (server, notes) = serve(vec![tokens(), tokens(), tokens()]).await;
    let source = Source::new([bearer("old"), bearer("older"), bearer("good")]);
    let mailer = post(server, source).await;
    assert_eq!(mailer.connect().await.unwrap_err().next(), Next::SignIn);
    assert_eq!(signed_in(&notes), 2);

    // A server that is busy says nothing about the password.
    let busy = Script::default().on("AUTH", Act::Leave("454 4.7.0 later\r\n"));
    let (server, _) = serve(vec![busy]).await;
    let source = Source::new([password(PASSWORD)]);
    let mailer = post(server, Arc::clone(&source)).await;
    assert_eq!(mailer.connect().await.unwrap_err().next(), Next::Later);
    assert_eq!(source.refusals.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn without_anything_to_sign_in_with_nobody_is_called() {
    for (problem, next, kind) in [
        (
            CredentialProblem::SignInAgain,
            Next::SignIn,
            ErrorKind::SignInAgain,
        ),
        (
            CredentialProblem::Offline,
            Next::WhenOnline,
            ErrorKind::Offline,
        ),
        (
            CredentialProblem::KeyringLocked,
            Next::Later,
            ErrorKind::Other,
        ),
        (CredentialProblem::Other, Next::Later, ErrorKind::Other),
    ] {
        // Nobody listens there; it would be another error.
        let error = post(at(9), Nothing(problem))
            .await
            .connect()
            .await
            .unwrap_err();
        assert_eq!((error.next(), error.kind()), (next, kind));
        assert_eq!(
            error.is_keyring_locked(),
            problem == CredentialProblem::KeyringLocked
        );
        assert!(error.server_text().is_none() && error.refused_recipients().is_empty());
    }
}

#[test]
fn a_way_that_is_not_secure_is_waited_for_and_named() {
    let open = |error: NetError| PostError::from(OpenError::from(error));
    for (error, kind) in [
        (open(NetError::NotPublic), ErrorKind::PrivateServer),
        (open(NetError::NoStartTls), ErrorKind::NotSecure),
        (open(NetError::CertificateDate), ErrorKind::NotSecure),
        (open(NetError::Timeout), ErrorKind::Offline),
        (
            SignInError::from(my_mail_net::sasl::SaslError::ServerNotProven).into(),
            ErrorKind::NotSecure,
        ),
    ] {
        assert_eq!(
            (error.next(), error.kind()),
            (Next::WhenOnline, kind),
            "{error}"
        );
    }
    let nonsense = OpenError::from(Broken::from(BadAnswer::NotAnAnswer));
    assert_eq!(
        PostError::from(nonsense).next(),
        Next::Never(Refusal::Other)
    );
    let unknown_way = PostError::from(SignInError::NoMechanism);
    assert_eq!(unknown_way.next(), Next::Never(Refusal::Other));
    assert_eq!(unknown_way.kind(), ErrorKind::Unsupported);
    let slow = PostError::from(NotSent::TooSlow);
    assert_eq!(
        (slow.next(), slow.kind()),
        (Next::Never(Refusal::TooSlow), ErrorKind::TooSlow)
    );
}
