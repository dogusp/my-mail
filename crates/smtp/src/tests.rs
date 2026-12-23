//! Whole conversations in memory, with a clock that only moves when everybody waits: every cut,
//! every delay, every lie. The same server behind real TLS is in `tests/server.rs`.

#[path = "../tests/common/mod.rs"]
mod common;

use std::error::Error;
use std::future::{Future, pending};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use my_mail_net::{Credential, Host};
use proptest::prelude::*;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, DuplexStream, ReadBuf};
use tokio::time::{Instant, sleep};

use self::common::{Act, GREETING, MESSAGE, Notes, PASSWORD, Script, Seen, Taken, Talk, USER};
use crate::capabilities::Capabilities;
use crate::connection::{Parcel, greeting, hello, send, sign_in};
use crate::error::{BadAnswer, Broken, NotSent, OpenError, SendError, SignInError, Step, Unknown};
use crate::session::Accepted;
use crate::wire::Wire;
use crate::{BadMessage, Envelope, MessageFacts};

const LETTER: &[u8] = b"Subject: secret plan\r\n\r\n.dot\r\n..\r\nthe end\r\n";
/// A slow disk writes the mark.
async fn slowly() -> Marked {
    sleep(MINUTE).await;
    Ok(())
}

const MINUTE: Duration = Duration::from_secs(60);

type Marked = Result<(), Box<dyn Error + Send + Sync>>;

/// A client, signed in or not, and what its server saw.
struct Client {
    wire: Wire<DuplexStream>,
    capabilities: Capabilities,
    notes: Notes,
}

fn start(script: Script) -> Client {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let notes = Notes::default();
    let mut talk = Talk::new(theirs, script, notes.clone());
    tokio::spawn(async move { talk.run(true).await });
    Client {
        wire: Wire::new(ours),
        capabilities: Capabilities::default(),
        notes,
    }
}

fn credential() -> Credential {
    Credential::password(USER, PASSWORD.into()).unwrap()
}

fn envelope() -> Envelope {
    let to = ["bob@example.org", "eve@example.org"].map(|text| text.parse().unwrap());
    Envelope::new(&USER.parse().unwrap(), &to).unwrap()
}

impl Client {
    async fn open(&mut self) -> Result<(), OpenError> {
        greeting(&mut self.wire).await?;
        self.capabilities = hello(&mut self.wire).await?;
        Ok(())
    }

    async fn sign_in(&mut self, credential: Credential) -> Result<(), SignInError> {
        let host = Host::new("mail.example.org").unwrap();
        sign_in(&mut self.wire, &self.capabilities, credential, host, 465).await
    }

    async fn ready(script: Script) -> Self {
        let mut client = start(script);
        client.open().await.unwrap();
        client.sign_in(credential()).await.unwrap();
        client
    }

    async fn send_with<R, F>(
        &mut self,
        facts: MessageFacts,
        message: R,
        mark: impl FnOnce() -> F,
        stop: impl Future<Output = ()>,
    ) -> Result<Accepted, SendError>
    where
        R: AsyncRead + Unpin,
        F: Future<Output = Marked>,
    {
        let envelope = envelope();
        let parcel = Parcel {
            envelope: &envelope,
            facts,
            message,
        };
        send(&mut self.wire, &self.capabilities, parcel, mark, stop).await
    }

    async fn send(&mut self, message: &[u8]) -> Result<Accepted, SendError> {
        let facts = MessageFacts::read(message).unwrap();
        self.send_with(facts, message, || async { Ok(()) }, pending())
            .await
    }

    /// What the server saw, once it had the time to see it.
    async fn seen(&self) -> Seen {
        sleep(Duration::from_millis(1)).await;
        self.notes.get().clone()
    }
}

fn not_sent(result: Result<Accepted, SendError>) -> NotSent {
    match result {
        Err(SendError::NotSent(why)) => why,
        other => panic!("{other:?}"),
    }
}

fn unknown(result: Result<Accepted, SendError>) -> Option<Broken> {
    match result {
        Err(SendError::Unknown(Unknown { cause })) => cause,
        other => panic!("{other:?}"),
    }
}

fn taken(message: &[u8]) -> Taken {
    Taken {
        from: USER.to_owned(),
        to: vec!["bob@example.org".to_owned(), "eve@example.org".to_owned()],
        message: message.to_vec(),
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_arrives_byte_for_byte_and_the_next_one_too() {
    for features in [
        &["PIPELINING", "SIZE 1000", "AUTH PLAIN"][..],
        &["AUTH PLAIN"],
    ] {
        let mut client = Client::ready(Script::default().features(features)).await;
        let accepted = client.send(LETTER).await.unwrap();
        assert_eq!(accepted.reply.to_string(), "250 2.0.0");
        assert_eq!(accepted.reply.text().for_user(), "queued as 4711");
        assert!(client.wire.in_step);
        client.send(b"\r\n").await.unwrap();
        let notes = client.notes.clone();
        client.wire.leave(b"QUIT\r\n").await;
        let seen = notes.get().clone();
        assert_eq!(seen.taken, [taken(LETTER), taken(b"\r\n")]);
        assert_eq!(seen.commands[0], "EHLO [127.0.0.1]");
        assert_eq!(seen.commands.last().unwrap(), "QUIT");
        // One behind each message, which is free on every server that counts.
        let count = |name: &str| seen.commands.iter().filter(|given| *given == name).count();
        assert_eq!((count("RSET"), count("NOOP")), (2, 0));
        let sender = format!(
            "MAIL FROM:<{USER}>{}",
            if features.len() == 3 { " SIZE=43" } else { "" }
        );
        assert_eq!(LETTER.len(), 43);
        assert!(seen.commands.contains(&sender), "{:?}", seen.commands);
    }
}

/// One conversation from the first byte to the last. `None`: it did not come to sending.
async fn attempt(script: &Script) -> (Option<Result<Accepted, SendError>>, bool, Seen) {
    let mut client = start(script.clone());
    let mut marked = false;
    let mut result = None;
    if client.open().await.is_ok() && client.sign_in(credential()).await.is_ok() {
        let facts = MessageFacts::read(LETTER).unwrap();
        let mark = || {
            marked = true;
            async { Ok(()) }
        };
        result = Some(client.send_with(facts, LETTER, mark, pending()).await);
    }
    let notes = client.notes.clone();
    client.wire.leave(b"QUIT\r\n").await;
    sleep(Duration::from_millis(1)).await;
    let seen = notes.get().clone();
    (result, marked, seen)
}

/// The heart of the matter: the connection is cut after every single byte in both directions, and
/// what the client reports is compared with what the server knows.
#[tokio::test(start_paused = true)]
async fn the_result_is_true_wherever_the_connection_is_cut() {
    let ordinary = Script::default();
    let one_by_one = Script::default().features(&["AUTH PLAIN"]);
    let refusing = Script::default().on(MESSAGE, Act::Say("554-5.7.1 spam\r\n554 5.7.1 it is\r\n"));
    for script in [ordinary, one_by_one, refusing] {
        let (whole, _, seen) = attempt(&script).await;
        let takes = whole.unwrap().is_ok();
        let (hears, says) = (seen.heard.len(), seen.said);
        let end = seen
            .heard
            .windows(5)
            .position(|w| w == b"\r\n.\r\n")
            .unwrap();
        let verdict = seen.said_before_verdict.unwrap();
        let answer = if takes {
            "250 2.0.0 queued as 4711\r\n"
        } else {
            "554-5.7.1 spam\r\n554 5.7.1 it is\r\n"
        };
        let verdict_end = verdict + answer.len();
        let mut outcomes = [0; 3];

        let cuts = (0..=hears)
            .map(|n| (n, usize::MAX))
            .chain((0..=says).map(|n| (usize::MAX, n)));
        for (hears, says) in cuts {
            let cut = Script {
                hears,
                says,
                ..script.clone()
            };
            let (result, marked, seen) = attempt(&cut).await;
            let context = format!("heard {hears}, said {says}: {result:?}");
            let has_it = !seen.taken.is_empty();
            assert!(seen.taken.len() <= 1, "{context}");
            match &result {
                None => assert!(!has_it && !marked, "{context}"),
                Some(Ok(_)) => {
                    assert!(has_it && marked, "{context}");
                    outcomes[0] += 1;
                }
                Some(Err(SendError::NotSent(_))) => {
                    assert!(!has_it, "{context}");
                    outcomes[1] += 1;
                }
                Some(Err(SendError::Unknown(_))) => {
                    assert!(marked, "{context}");
                    outcomes[2] += 1;
                }
            }
            // And no more is called unknown than has to be.
            let is_unknown = matches!(result, Some(Err(SendError::Unknown(_))));
            if says == usize::MAX {
                let end_was_cut = hears > end && hears < end + 5;
                // At `end` itself the server leaves while the end is on its way, or just before.
                assert!(is_unknown == end_was_cut || hears == end, "{context}");
            } else {
                assert_eq!(
                    is_unknown,
                    says >= verdict && says < verdict_end,
                    "{context}"
                );
            }

            // Whoever sends again only what was certainly not sent never sends twice.
            let mut deliveries = seen.taken.len();
            if matches!(result, None | Some(Err(SendError::NotSent(_)))) {
                deliveries += attempt(&script).await.2.taken.len();
                assert_eq!(deliveries, usize::from(takes), "{context}");
            }
            assert!(deliveries <= 1, "{context}");
        }
        assert_eq!(outcomes[0] > 0, takes);
        assert!(outcomes[1] > 0 && outcomes[2] > 0, "{outcomes:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_mark_is_made_when_all_but_the_end_has_left() {
    let mut client = Client::ready(Script::default()).await;
    let notes = client.notes.clone();
    let facts = MessageFacts::read(LETTER).unwrap();
    let mark = || async move {
        // A slow disk; the server has the time to hear everything.
        sleep(MINUTE).await;
        let seen = notes.get();
        assert!(seen.heard.ends_with(b"\r\n..dot\r\n...\r\nthe end"));
        assert_eq!(seen.taken, []);
        Ok(())
    };
    client
        .send_with(facts, LETTER, mark, pending())
        .await
        .unwrap();
    assert_eq!(client.seen().await.taken, [taken(LETTER)]);
}

#[tokio::test(start_paused = true)]
async fn without_the_mark_the_end_does_not_leave() {
    let mut client = Client::ready(Script::default()).await;
    let facts = MessageFacts::read(LETTER).unwrap();
    let mark = || async { Err("the disk is full".into()) };
    let why = not_sent(client.send_with(facts, LETTER, mark, pending()).await);
    assert!(matches!(why, NotSent::NotMarked(_)) && !why.is_temporary());
    // The connection is in the middle of a message and good for nothing.
    assert!(!client.wire.in_step);
    let why = not_sent(client.send(LETTER).await);
    assert!(matches!(why, NotSent::Broken(Broken::Closed)));
    let notes = client.notes.clone();
    client.wire.leave(b"QUIT\r\n").await;
    sleep(MINUTE).await;
    let seen = notes.get();
    assert!(seen.taken.is_empty() && seen.heard.ends_with(b"the end"));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_leaves_around_the_mark_did_not_get_it() {
    let bye = "421 4.4.2 too slow\r\n";
    for (act, marks) in [
        // It is gone before the mark: there is nothing to write down.
        (Act::Leave(bye), false),
        // It leaves while the disk is busy.
        (Act::LeaveLate(MINUTE / 2, bye), true),
    ] {
        let script = Script {
            in_message: Some((40, act)),
            ..Script::default()
        };
        let mut client = Client::ready(script).await;
        let facts = MessageFacts::read(LETTER).unwrap();
        let mut marked = false;
        let mark = || {
            marked = true;
            slowly()
        };
        let why = not_sent(client.send_with(facts, LETTER, mark, pending()).await);
        assert_eq!(marked, marks);
        assert!(why.is_temporary());
        assert!(
            matches!(&why, NotSent::Broken(Broken::Goodbye(reply)) if reply.to_string() == "421 4.4.2"),
            "{why:?}"
        );
    }
}

/// Encryption may hold bytes back until it is told that they are urgent.
#[tokio::test(start_paused = true)]
async fn all_but_the_end_is_on_its_way_before_the_mark() {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    let notes = Notes::default();
    let mut talk = Talk::new(theirs, Script::default(), notes.clone());
    tokio::spawn(async move { talk.run(false).await });
    let mut wire = Wire::new(tokio::io::BufStream::new(ours));
    let envelope = envelope();
    let parcel = Parcel {
        envelope: &envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        message: LETTER,
    };
    let mark = || async {
        sleep(MINUTE).await;
        assert!(notes.get().heard.ends_with(b"\r\nthe end"));
        Ok(())
    };
    send(&mut wire, &Capabilities::default(), parcel, mark, pending())
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_goodbye_at_a_command_is_the_last_word() {
    for moment in ["MAIL", "RCPT", "DATA"] {
        // It says goodbye and forgets to hang up.
        let script = Script::default().on(moment, Act::Say("421 4.3.2 closing\r\n"));
        let mut client = Client::ready(script).await;
        assert!(not_sent(client.send(LETTER).await).is_temporary());
        assert!(!client.wire.in_step);
        assert!(!client.seen().await.commands.contains(&"RSET".to_owned()));
    }
}

#[tokio::test(start_paused = true)]
async fn what_a_server_says_before_the_end_is_never_a_yes() {
    let large = b"line\r\n".repeat(100_000);
    for (says, code) in [
        ("552 5.3.4 too large\r\n", Some(552)),
        ("421 4.3.2 shutting down\r\n", Some(421)),
        ("250 2.0.0 queued\r\n", None),
        ("354 go on\r\n", None),
        ("nonsense\r\n", None),
    ] {
        for act in [Act::Say(says), Act::Leave(says)] {
            for message in [LETTER, &large] {
                let script = Script {
                    in_message: Some((20, act.clone())),
                    ..Script::default()
                };
                let mut client = Client::ready(script).await;
                let facts = MessageFacts::read(message).unwrap();
                // Time for the server to speak before the end of the short message.
                let mark = slowly;
                let why = not_sent(client.send_with(facts, message, mark, pending()).await);
                match (&why, code) {
                    (NotSent::Broken(Broken::Goodbye(reply)), Some(code)) => {
                        assert_eq!(reply.code(), code);
                    }
                    (NotSent::Broken(Broken::BadAnswer(_)), None) => {}
                    _ => panic!("{says:?}: {why:?}"),
                }
                assert!(!client.wire.in_step);
                assert_eq!(client.seen().await.taken, []);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_answer_to_the_whole_message_decides() {
    // A no, now or for good. Whether it was the answer is known only at the end of the conversation.
    for (says, temporary) in [
        ("452 4.3.1 disk full\r\n", true),
        ("554 5.7.1 spam\r\n", false),
    ] {
        let mut client = Client::ready(Script::default().on(MESSAGE, Act::Say(says))).await;
        let why = not_sent(client.send(LETTER).await);
        assert_eq!(why.is_temporary(), temporary);
        assert!(matches!(
            why,
            NotSent::Refused {
                step: Step::Message,
                ..
            }
        ));
        assert!(!client.wire.in_step);
        assert!(!client.seen().await.commands.contains(&"NOOP".to_owned()));
    }
    // A server that does not answer a goodbye, or not as it should, has refused all the same.
    for act in [Act::Silent, Act::Say("250 ok\r\n"), Act::Leave("")] {
        let script = Script::default()
            .on(MESSAGE, Act::Say("554 5.7.1 spam\r\n"))
            .on("QUIT", act);
        let mut client = Client::ready(script).await;
        let before = Instant::now();
        assert!(!not_sent(client.send(LETTER).await).is_temporary());
        assert!(before.elapsed() < Duration::from_secs(1));
    }
    // A goodbye is a no as well, and the last word.
    let mut client =
        Client::ready(Script::default().on(MESSAGE, Act::Leave("421 4.3.0 no\r\n"))).await;
    assert!(not_sent(client.send(LETTER).await).is_temporary());
    assert!(!client.wire.in_step);

    // A yes, however short, and with a goodbye behind it.
    for says in [
        "250\r\n",
        "250 ok\n",
        "250-a\r\n250 b\r\n",
        "250 ok\r\n421 bye\r\n",
    ] {
        let mut client = Client::ready(Script::default().on(MESSAGE, Act::Say(says))).await;
        client.send(LETTER).await.unwrap();
        assert_eq!(client.wire.in_step, !says.contains("421"), "{says:?}");
    }

    // Nothing that can be believed: nobody knows.
    for says in [
        "354 go\r\n",
        "250-a\r\n550 b\r\n",
        "what?\r\n",
        "250 ok\r\n554 no\r\n",
        "554 no\r\n250 ok\r\n",
    ] {
        let mut client = Client::ready(Script::default().on(MESSAGE, Act::Say(says))).await;
        let cause = unknown(client.send(LETTER).await);
        assert!(matches!(cause, Some(Broken::BadAnswer(_))), "{says:?}");
        assert!(!client.wire.in_step);
    }
    for act in [
        Act::Leave(""),
        Act::Leave("250 o"),
        Act::Leave("250-queued\r\n"),
    ] {
        let mut client = Client::ready(Script::default().on(MESSAGE, act)).await;
        assert!(matches!(
            unknown(client.send(LETTER).await),
            Some(Broken::Closed)
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn one_refused_recipient_keeps_it_from_everybody() {
    for features in [common::FEATURES, &["AUTH PLAIN"]] {
        let mut script = Script::default().features(features);
        script.on = vec![(
            "RCPT TO:<eve",
            0,
            Act::Say("550-5.1.1 no eve@example.org\r\n550 5.1.1 here\r\n"),
        )];
        let mut client = Client::ready(script).await;
        let why = not_sent(client.send(LETTER).await);
        let text = format!("{why} {why:?}");
        assert!(!text.contains("eve") && !text.contains("example"), "{text}");
        let NotSent::Recipients { refused, accepted } = why else {
            panic!("{why:?}")
        };
        assert_eq!((refused.len(), accepted), (1, 1));
        assert_eq!(refused[0].address.as_str(), "eve@example.org");
        assert_eq!(refused[0].reply.to_string(), "550 5.1.1");
        let seen = client.seen().await;
        assert_eq!(seen.commands.last().unwrap(), "RSET");
        assert!(!seen.commands.contains(&"DATA".to_owned()));
        assert_eq!(seen.taken, []);
        // The connection goes on.
        assert!(client.wire.in_step);
        let only_bob = Envelope::new(
            &USER.parse().unwrap(),
            [&"bob@example.org".parse().unwrap()],
        )
        .unwrap();
        let parcel = Parcel {
            envelope: &only_bob,
            facts: MessageFacts::read(LETTER).unwrap(),
            message: LETTER,
        };
        let mark = || async { Ok(()) };
        send(
            &mut client.wire,
            &client.capabilities,
            parcel,
            mark,
            pending(),
        )
        .await
        .unwrap();
        assert_eq!(client.seen().await.taken.len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn refusals_before_the_message_leave_the_connection_usable() {
    for (moment, step, resets) in [("MAIL", Step::Sender, false), ("DATA", Step::Data, true)] {
        let script = Script::default().on(moment, Act::Say("451 4.3.0 not now\r\n"));
        let mut client = Client::ready(script).await;
        let why = not_sent(client.send(LETTER).await);
        assert!(why.is_temporary());
        assert!(matches!(why, NotSent::Refused { step: s, .. } if s == step));
        assert!(client.wire.in_step);
        let seen = client.seen().await;
        assert_eq!(seen.commands.contains(&"RSET".to_owned()), resets);
    }
    // A server that does not answer `RSET` is not asked for anything else, and the result stands.
    for act in [Act::Silent, Act::Say("500 what?\r\n"), Act::Leave("")] {
        let script = Script::default()
            .on("DATA", Act::Say("554 5.3.4 no\r\n"))
            .on("RSET", act);
        let mut client = Client::ready(script).await;
        let before = Instant::now();
        assert!(matches!(
            not_sent(client.send(LETTER).await),
            NotSent::Refused { reply, .. } if reply.is_too_large()
        ));
        assert!(before.elapsed() <= Duration::from_secs(10));
        assert!(!client.wire.in_step);
    }
}

#[tokio::test(start_paused = true)]
async fn what_cannot_be_sent_is_known_without_a_word() {
    let mut client = Client::ready(Script::default().features(&["SIZE 42", "AUTH PLAIN"])).await;
    assert!(matches!(
        not_sent(client.send(LETTER).await),
        NotSent::TooLarge { limit: 42 }
    ));
    let eight = "Subject: x\r\n\r\n\u{fc}\r\n".as_bytes();
    assert!(matches!(
        not_sent(client.send(eight).await),
        NotSent::Needs8Bit
    ));
    assert!(client.wire.in_step);
    assert_eq!(client.seen().await.commands.len(), 2, "EHLO and AUTH");
}

/// Fails after a while.
struct Torn(usize);

impl AsyncRead for Torn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.0 == 0 {
            return Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()));
        }
        self.0 -= 1;
        buf.put_slice(b"line\r\n");
        Poll::Ready(Ok(()))
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_that_is_not_what_was_sealed_does_not_leave_whole() {
    let facts = MessageFacts::read(LETTER).unwrap();
    let never = || async { panic!("marked") };
    let changed = |from: &str, to: &str| {
        String::from_utf8(LETTER.to_vec())
            .unwrap()
            .replace(from, to)
            .into_bytes()
    };
    for (message, problem) in [
        (changed("end", "en"), BadMessage::OtherLength),
        (changed("end", "ends"), BadMessage::OtherLength),
        (changed("the end\r\n", "the end."), BadMessage::OtherLength),
        (
            changed("the end\r\n", "the end.."),
            BadMessage::NoFinalLineBreak,
        ),
        (changed("the", "\r.\n"), BadMessage::BareLineBreak),
        (changed("the", "\n.\n"), BadMessage::BareLineBreak),
        (changed("the", "\u{20ac}"), BadMessage::Unannounced8Bit),
        (Vec::new(), BadMessage::OtherLength),
    ] {
        let mut client = Client::ready(Script::default()).await;
        let why = not_sent(
            client
                .send_with(facts, &message[..], never, pending())
                .await,
        );
        assert!(!why.is_temporary());
        assert!(
            matches!(why, NotSent::BadMessage(found) if found == problem),
            "{message:?}: {why:?}"
        );
        assert!(client.seen().await.taken.is_empty() && !client.wire.in_step);
    }
    let mut client = Client::ready(Script::default()).await;
    let facts = MessageFacts { len: 600, ..facts };
    let why = not_sent(client.send_with(facts, Torn(50), never, pending()).await);
    assert!(matches!(why, NotSent::Unreadable(_)), "{why:?}");
    assert_eq!(client.seen().await.taken, []);
}

#[tokio::test(start_paused = true)]
async fn every_step_has_the_time_the_rfc_gives_it() {
    // The answer is a second early, or never comes.
    let second = Duration::from_secs(1);
    for (moment, minutes) in [("MAIL", 5), ("RCPT", 5), ("DATA", 2), (MESSAGE, 10)] {
        let limit = minutes * MINUTE;
        let almost = Duration::from_secs(u64::from(minutes) * 60 - 1);
        let script = Script::default().features(&["AUTH PLAIN"]);
        let mut client = Client::ready(script.clone().on(moment, Act::Late(almost))).await;
        client.send(LETTER).await.unwrap();

        let mut client = Client::ready(script.on(moment, Act::Silent)).await;
        let before = Instant::now();
        let result = client.send(LETTER).await;
        let took = before.elapsed();
        assert!(took >= limit && took < limit + second, "{moment}: {took:?}");
        if moment == MESSAGE {
            assert!(matches!(unknown(result), Some(Broken::Timeout)));
        } else {
            let why = not_sent(result);
            assert!(matches!(why, NotSent::Broken(Broken::Timeout)));
            assert!(why.is_temporary());
        }
    }
    for moment in [GREETING, "EHLO"] {
        let before = Instant::now();
        let mut client = start(Script::default().on(moment, Act::Silent));
        let error = client.open().await.unwrap_err();
        assert!(matches!(error, OpenError::Broken(Broken::Timeout)));
        assert!(error.is_temporary());
        assert!(before.elapsed() >= 5 * MINUTE);
    }
    // A server that no longer takes the message in.
    let script = Script {
        in_message: Some((1, Act::Silent)),
        ..Script::default()
    };
    let mut client = Client::ready(script).await;
    let before = Instant::now();
    let why = not_sent(client.send(&b"line\r\n".repeat(100_000)).await);
    assert!(matches!(why, NotSent::Broken(Broken::Timeout)));
    assert!(before.elapsed() >= 3 * MINUTE && before.elapsed() < 4 * MINUTE);
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_drips_does_not_outlast_its_time() {
    let (ours, mut theirs) = tokio::io::duplex(1024);
    let mut wire = Wire::new(ours);
    tokio::spawn(async move {
        loop {
            sleep(MINUTE).await;
            if theirs.write_all(b"250-and\r\n").await.is_err() {
                break;
            }
        }
    });
    let before = Instant::now();
    let error = wire.answer_to(Step::Sender).await.unwrap_err();
    assert!(matches!(error, Broken::Timeout));
    assert_eq!(before.elapsed(), 5 * MINUTE);
}

#[tokio::test(start_paused = true)]
async fn stopping_says_what_is_true() {
    let facts = MessageFacts::read(LETTER).unwrap();
    // Before the end: at a command, in the message, and while the mark is made.
    for script in [
        Script::default().on("RCPT", Act::Silent),
        Script::default().on("DATA", Act::Silent),
        Script::default(),
    ] {
        let mut client = Client::ready(script).await;
        let mark = slowly;
        let stop = sleep(MINUTE / 2);
        let why = not_sent(client.send_with(facts, LETTER, mark, stop).await);
        assert!(matches!(why, NotSent::Stopped) && !why.is_temporary());
        assert!(!client.wire.in_step);
        sleep(5 * MINUTE).await;
        assert_eq!(client.seen().await.taken, []);
    }
    // After it.
    let mut client = Client::ready(Script::default().on(MESSAGE, Act::Late(MINUTE))).await;
    let mark = || async { Ok(()) };
    let result = client
        .send_with(facts, LETTER, mark, sleep(MINUTE / 2))
        .await;
    assert!(unknown(result).is_none());
    assert_eq!(client.seen().await.taken.len(), 1);
    // An answer that is there counts more than the wish to stop.
    let mut client = Client::ready(Script::default()).await;
    let result = client.send_with(facts, LETTER, mark, sleep(MINUTE)).await;
    result.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_dropped_future_sends_nothing_more_and_spoils_the_connection() {
    let facts = MessageFacts::read(LETTER).unwrap();
    for (moment, marks) in [("RCPT", false), ("DATA", false), (MESSAGE, true)] {
        let mut client = Client::ready(Script::default().on(moment, Act::Silent)).await;
        let mut marked = false;
        let mark = || {
            marked = true;
            async { Ok(()) }
        };
        let sending = client.send_with(facts, LETTER, mark, pending());
        assert!(tokio::time::timeout(MINUTE, sending).await.is_err());
        assert_eq!(marked, marks);
        assert!(!client.wire.in_step);
        assert_eq!(client.seen().await.taken.len(), usize::from(marks));
    }
}

#[tokio::test(start_paused = true)]
async fn servers_that_do_not_want_to_talk() {
    for (moment, step) in [(GREETING, Step::Greeting), ("EHLO", Step::Hello)] {
        for (says, temporary) in [("421 4.7.0 busy\r\n", true), ("554 5.7.1 no\r\n", false)] {
            let mut client = start(Script::default().on(moment, Act::Leave(says)));
            let error = client.open().await.unwrap_err();
            assert_eq!(error.is_temporary(), temporary);
            assert!(matches!(error, OpenError::Refused { step: s, .. } if s == step));
        }
        for says in ["250-x\r\n251 y\r\n", "354 go\r\n", "* OK IMAP4rev1\r\n"] {
            let mut client = start(Script::default().on(moment, Act::Say(says)));
            let error = client.open().await.unwrap_err();
            assert!(!error.is_temporary());
            assert!(
                matches!(error, OpenError::Broken(Broken::BadAnswer(_))),
                "{error:?}"
            );
        }
    }
    // Two greetings: the second would be taken for the answer to `EHLO`.
    let two = Act::Say("220 a\r\n250 b\r\n");
    let mut client = start(Script::default().on(GREETING, two));
    assert!(matches!(
        client.open().await.unwrap_err(),
        OpenError::Broken(Broken::BadAnswer(BadAnswer::OutOfTurn))
    ));
    assert_eq!(client.seen().await.commands, [""; 0]);
}

#[tokio::test(start_paused = true)]
async fn a_server_that_left_between_two_messages_is_noticed() {
    let mut client =
        Client::ready(Script::default().on(MESSAGE, Act::Leave("250 2.0.0 ok\r\n"))).await;
    client.send(LETTER).await.unwrap();
    let why = not_sent(client.send(LETTER).await);
    assert!(matches!(why, NotSent::Broken(Broken::Closed)));
    assert!(why.is_temporary());
}

async fn signing_in(
    features: &[&'static str],
    credential: Credential,
) -> (Result<(), SignInError>, Seen) {
    let mut client = start(Script::default().features(features));
    client.open().await.unwrap();
    let result = client.sign_in(credential).await;
    let seen = client.seen().await;
    (result, seen)
}

#[tokio::test(start_paused = true)]
async fn the_strongest_way_to_sign_in_is_used() {
    let bearer = |token: &str| Credential::bearer(USER, token.into()).unwrap();
    // One that does not fit into the command line, as those of real providers.
    let long = format!("good{}", "x".repeat(2_000));
    for (features, credential, used) in [
        (
            &["AUTH LOGIN PLAIN SCRAM-SHA-256"][..],
            credential(),
            "SCRAM-SHA-256",
        ),
        (&["AUTH LOGIN PLAIN"], credential(), "PLAIN"),
        (&["AUTH=LOGIN"], credential(), "LOGIN"),
        (
            &["AUTH PLAIN XOAUTH2 OAUTHBEARER"],
            bearer("good"),
            "OAUTHBEARER",
        ),
        (&["AUTH PLAIN XOAUTH2"], bearer("good"), "XOAUTH2"),
        (&["AUTH PLAIN XOAUTH2"], bearer(&long), "XOAUTH2"),
    ] {
        let (result, seen) = signing_in(features, credential).await;
        result.unwrap();
        assert!(seen.signed_in);
        assert_eq!(seen.commands[1..], [format!("AUTH {used}")]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_sign_in_is_not_tried_again() {
    let wrong = Credential::password(USER, "wrong".into()).unwrap();
    let expired = Credential::bearer(USER, "expired".into()).unwrap();
    for (features, credential) in [
        ("AUTH PLAIN LOGIN", wrong.clone()),
        ("AUTH LOGIN", wrong.clone()),
        ("AUTH SCRAM-SHA-256 PLAIN", wrong),
        ("AUTH OAUTHBEARER XOAUTH2", expired.clone()),
        ("AUTH XOAUTH2", expired),
    ] {
        let (result, seen) = signing_in(&[features], credential).await;
        let error = result.unwrap_err();
        assert!(!error.is_temporary());
        assert!(!format!("{error} {error:?}").contains("ann"));
        assert!(matches!(error, SignInError::Refused(reply) if reply.code() == 535));
        assert_eq!(seen.commands.len(), 2, "{:?}", seen.commands);
    }
}

#[tokio::test(start_paused = true)]
async fn sign_ins_that_cannot_work() {
    let (result, seen) = signing_in(&["AUTH CRAM-MD5 NTLM"], credential()).await;
    assert!(matches!(result, Err(SignInError::NoMechanism)));
    assert_eq!(seen.commands.len(), 1);
    let (result, _) = signing_in(&["AUTH XOAUTH2"], credential()).await;
    assert!(matches!(result, Err(SignInError::NoMechanism)));

    let mut results = Vec::new();
    for (features, says) in [
        // A yes from a server that did not prove that it knows the password.
        ("AUTH SCRAM-SHA-256", "235 2.7.0 welcome\r\n"),
        ("AUTH SCRAM-SHA-256", "334 cj1hLHM9YSxpPTE=\r\n"),
        ("AUTH PLAIN", "334 bW9yZT8=\r\n"),
        ("AUTH PLAIN", "334 %%%\r\n"),
        ("AUTH PLAIN", "454 4.7.0 later\r\n"),
    ] {
        let script = Script::default()
            .features(&[features])
            .on("AUTH", Act::Say(says));
        let mut client = start(script);
        client.open().await.unwrap();
        results.push(client.sign_in(credential()).await.unwrap_err());
    }
    assert!(matches!(results[0], SignInError::Sasl(_)));
    assert!(matches!(results[1], SignInError::Sasl(_)));
    assert!(matches!(results[2], SignInError::Sasl(_)));
    assert!(matches!(
        results[3],
        SignInError::Broken(Broken::BadAnswer(BadAnswer::NotAnAnswer))
    ));
    let temporary: Vec<_> = results.iter().map(SignInError::is_temporary).collect();
    assert_eq!(temporary, [false, false, false, false, true]);
}

/// 150 MB made up on the way.
struct Large {
    left: u64,
}

const LARGE_LINE: &[u8] = b".aGVsbG8gd29ybGQgaGVsbG8gd29ybGQgaGVsbG8gd29ybGQgaGVsbG8gd29ybGQ\r\n";

impl AsyncRead for Large {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        while self.left > 0 && buf.remaining() >= LARGE_LINE.len() {
            buf.put_slice(LARGE_LINE);
            self.left -= 1;
        }
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_message_of_150_megabytes_streams_through() {
    let lines = 150_000_000 / LARGE_LINE.len() as u64;
    let facts = MessageFacts {
        len: lines * LARGE_LINE.len() as u64,
        is_8bit: false,
        is_international: false,
    };
    // Never more than this is under way, so nothing holds the message as a whole.
    let (ours, mut theirs) = tokio::io::duplex(256 * 1024);
    let server = tokio::spawn(async move {
        let mut space = vec![0; 256 * 1024];
        let mut heard = 0_u64;
        let mut last = [0; 5];
        for answer in ["250 a\r\n250 b\r\n250 c\r\n", "354 go\r\n"] {
            let _ = theirs.read(&mut space).await.unwrap();
            theirs.write_all(answer.as_bytes()).await.unwrap();
        }
        while &last != b"\r\n.\r\n" {
            let read = theirs.read(&mut space).await.unwrap();
            assert!(read > 0);
            heard += read as u64;
            for byte in &space[read.saturating_sub(5)..read] {
                last.rotate_left(1);
                last[4] = *byte;
            }
        }
        theirs.write_all(b"250 ok\r\n").await.unwrap();
        heard
    });
    let mut client = Client {
        wire: Wire::new(ours),
        capabilities: Capabilities::read(&crate::reply::answer("250-x\r\n250 PIPELINING")),
        notes: Notes::default(),
    };
    let message = Large { left: lines };
    let mark = || async { Ok(()) };
    client
        .send_with(facts, message, mark, pending())
        .await
        .unwrap();
    // One dot more for every line, and the last one.
    assert_eq!(server.await.unwrap(), facts.len + lines + 3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// A server that says anything at all: see `fuzzing::conversation` for what must hold.
    #[test]
    fn whatever_the_server_says_the_result_is_true(sayings in proptest::collection::vec(
        prop_oneof![
            4 => Just("235 ok\r\n"), 4 => Just("334 \r\n"),
            6 => Just("250 a\r\n250 b\r\n250 c\r\n"), 6 => Just("354 go\r\n"), 6 => Just("250 ok\r\n"),
            1 => Just("250 a\r\n550 b\r\n250 c\r\n"), 1 => Just("421 bye\r\n"), 1 => Just("250-a\r\n"),
            1 => Just("354 go\r\n250 ok\r\n"), 1 => Just(""), 1 => Just("nonsense\r\n"),
        ], 0..9)
    ) {
        crate::fuzzing::conversation(sayings.join("\u{0}").replace('\0', "\u{1}").bytes()
            .map(|b| if b == 1 { 255 } else { b }).collect::<Vec<_>>().as_slice());
    }

    #[test]
    fn a_well_behaved_start_and_then_anything(rest in proptest::collection::vec(any::<u8>(), 0..200)) {
        let mut input = b"334 \r\n\xff334 \r\n\xff235 ok\r\n\xff250 a\r\n250 b\r\n250 c\r\n\xff354 go\r\n\xff".to_vec();
        input.extend(rest);
        crate::fuzzing::conversation(&input);
    }
}

/// A server that says something by itself while the end of the message is on its way.
async fn with_a_stray_answer(first: &'static str, then: &[&'static str]) -> (&'static str, bool) {
    let (ours, mut theirs) = tokio::io::duplex(64 * 1024);
    let then = then.to_vec();
    tokio::spawn(async move {
        let mut heard = Vec::new();
        let mut space = [0; 4096];
        for answer in ["250 a\r\n", "250 b\r\n", "250 c\r\n", "354 d\r\n"] {
            let _ = theirs.read(&mut space).await.unwrap();
            theirs.write_all(answer.as_bytes()).await.unwrap();
        }
        while !heard.ends_with(b"\r\n.\r\n") {
            let read = theirs.read(&mut space).await.unwrap();
            heard.extend_from_slice(&space[..read]);
        }
        theirs.write_all(first.as_bytes()).await.unwrap();
        for answer in &then {
            sleep(Duration::from_millis(20)).await;
            if theirs.write_all(answer.as_bytes()).await.is_err() {
                return;
            }
        }
        if then.is_empty() {
            sleep(60 * MINUTE).await;
        }
    });
    let mut wire = Wire::new(ours);
    let envelope = envelope();
    let parcel = Parcel {
        envelope: &envelope,
        facts: MessageFacts::read(LETTER).unwrap(),
        message: LETTER,
    };
    let mark = || async { Ok(()) };
    let result = send(&mut wire, &Capabilities::default(), parcel, mark, pending()).await;
    let result = match result {
        Ok(_) => "sent",
        Err(SendError::NotSent(_)) => "not sent",
        Err(SendError::Unknown(_)) => "unknown",
    };
    (result, wire.in_step)
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_was_none_is_found_out() {
    let (no, yes) = ("451 4.3.0 no\r\n", "250 queued\r\n");
    let hello = "250-mail.example.org\r\n250 PIPELINING\r\n";
    let gone = "421 4.4.2 idle\r\n";
    for (first, then, expected) in [
        // To send again would deliver it twice.
        (no, &[yes, hello][..], "unknown"),
        (no, &[yes, yes, "221 bye\r\n"], "unknown"),
        (no, &[yes], "unknown"),
        (gone, &[yes], "unknown"),
        (no, &["354 what\r\n"], "unknown"),
        (no, &["what\r\n"], "unknown"),
        // It may still be looking at the message.
        (no, &[], "unknown"),
        (no, &[no, yes], "unknown"),
        // It stays with its no, and what it says to a goodbye does not matter.
        (no, &[hello], "not sent"),
        (no, &[hello, "250 bye\r\n"], "not sent"),
        (no, &["554 5.7.1 no\r\n", hello], "not sent"),
        (no, &["500 what\r\n"], "not sent"),
        (no, &[no, no, no, no, no], "not sent"),
        (gone, &[gone], "not sent"),
        // To believe the yes would lose it.
        (yes, &["554 5.7.1 no\r\n", yes], "unknown"),
        (yes, &["500 5.5.2 line too long\r\n", yes], "unknown"),
        // A single no is one to `RSET`: a server that has enough, and leaves.
        (yes, &["554 Too many nonmail commands\r\n"], "sent"),
        (yes, &["502 5.5.1 what\r\n"], "sent"),
        (yes, &[no, gone], "sent"),
        (yes, &[gone], "sent"),
        (yes, &["what\r\n"], "sent"),
        (yes, &[], "sent"),
    ] {
        let (result, in_step) = with_a_stray_answer(first, then).await;
        assert_eq!(result, expected, "{first:?} {then:?}");
        assert!(!in_step, "{first:?} {then:?}");
    }
    assert_eq!(with_a_stray_answer(yes, &[yes]).await, ("sent", true));
}

/// Exim allows ten commands that belong to no message, on one connection.
#[tokio::test(start_paused = true)]
async fn many_messages_go_through_a_server_that_counts_other_commands() {
    let script = Script {
        most_nonmail: Some(10),
        ..Script::default()
    };
    let mut client = Client::ready(script).await;
    for number in 1..=25 {
        client
            .send(LETTER)
            .await
            .unwrap_or_else(|error| panic!("{number}: {error:?}"));
        assert!(client.wire.in_step, "{number}");
    }
    assert_eq!(client.seen().await.taken.len(), 25);
}

/// Sends a message to a server that takes in 4 KB and then rests, and says how long it took. After
/// `stalls_at` bytes it takes in nothing more.
async fn slowly_taken(
    message: &[u8],
    rest: Duration,
    stalls_at: usize,
) -> (Result<Accepted, SendError>, Duration) {
    let (ours, mut theirs) = tokio::io::duplex(1024);
    tokio::spawn(async move {
        let mut space = [0; 4096];
        let mut last = Vec::new();
        let mut heard = 0;
        for answer in ["250 a\r\n", "250 b\r\n", "250 c\r\n", "354 d\r\n"] {
            let _ = theirs.read(&mut space).await.unwrap();
            theirs.write_all(answer.as_bytes()).await.unwrap();
        }
        while !last.ends_with(b"\r\n.\r\n") {
            let mut read = 0;
            while read < 4096 && !last.ends_with(b"\r\n.\r\n") {
                let more = theirs.read(&mut space).await.unwrap_or(0);
                if more == 0 {
                    return;
                }
                read += more;
                last.extend_from_slice(&space[..more]);
                last.drain(..last.len().saturating_sub(5));
            }
            heard += read;
            sleep(if heard < stalls_at {
                rest
            } else {
                600 * MINUTE
            })
            .await;
        }
        theirs.write_all(b"250 ok\r\n").await.unwrap();
    });
    let mut wire = Wire::new(ours);
    let envelope = envelope();
    let parcel = Parcel {
        envelope: &envelope,
        facts: MessageFacts::read(message).unwrap(),
        message,
    };
    let mark = || async { Ok(()) };
    let began = Instant::now();
    let result = send(&mut wire, &Capabilities::default(), parcel, mark, pending()).await;
    (result, began.elapsed())
}

#[tokio::test(start_paused = true)]
async fn a_slow_line_gets_a_message_through_and_a_crawling_one_is_told_apart() {
    // 2 KB a second, and 3.5 KB a second for a message as large as servers take.
    for (size, rest) in [(1_000_000, 2_000), (25_000_000, 1_170)] {
        let message = b"line\r\n".repeat(size / 6);
        let rest = Duration::from_millis(rest);
        let (result, took) = slowly_taken(&message, rest, usize::MAX).await;
        assert!(result.is_ok(), "{size}: {result:?}");
        assert!(took > 7 * MINUTE);
    }
    // 450 bytes a second: no silence is long, and yet it would take hours. The next time would be
    // no better, so nobody may repeat it without being asked.
    let message = b"line\r\n".repeat(400_000);
    let (result, took) = slowly_taken(&message, Duration::from_millis(9_100), usize::MAX).await;
    let why = not_sent(result);
    assert!(matches!(why, NotSent::TooSlow), "{why:?}");
    assert!(!why.is_temporary());
    assert!(took < 40 * MINUTE, "{took:?}");
    // A line that was slow and then died is an ordinary failure.
    let (result, _) = slowly_taken(&message, Duration::from_millis(5_000), 400_000).await;
    let why = not_sent(result);
    assert!(matches!(why, NotSent::Broken(Broken::Timeout)), "{why:?}");
    assert!(why.is_temporary());
}
