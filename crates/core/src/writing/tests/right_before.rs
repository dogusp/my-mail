//! What another device does right before `/send`: what the sending needs is there before the last look, so
//! that nothing lies between the two, and what slips through all the same is said.

use std::time::Duration;

use super::super::*;
use super::support::{Attached, Bench, Fault, Mail};

fn theirs(mail: &mut Mail) {
    mail.html.push_str("<p>theirs, unfinished</p>");
}

fn their_file(mail: &mut Mail) {
    mail.files.push(Attached {
        id: "their-file".to_owned(),
        name: "theirs.txt".to_owned(),
        bytes: b"theirs".to_vec(),
        content_id: None,
    });
}

fn nothing(_: &mut Mail) {}

/// The mail is on the server and here, and nothing is under way.
async fn at_rest(bench: &mut Bench) -> ComposeId {
    let compose = bench.written("mine").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench
        .until("it is there", async || {
            let row = bench.store.draft(draft).await.unwrap().unwrap();
            row.saved_revision == row.revision
        })
        .await;
    compose
}

/// Whichever request has to wait for its token, however long: a change that comes meanwhile is seen.
#[tokio::test]
async fn a_token_that_takes_long_leaves_no_gap() {
    for number in 0.. {
        let mut bench = Bench::new().await;
        let compose = at_rest(&mut bench).await;
        let gate = bench.tokens().hold_after(number);
        let draft = bench.sends(compose).await;
        let is_held = tokio::select! {
            () = gate.reached() => true,
            _ = bench.notice(|told| *told == Notice::Sent { draft }) => false,
        };
        if !is_held {
            // One each for the text, its look and the last look at least.
            assert!(number > 2, "{number}");
            return;
        }
        let was_sent = !bench.graph.sent().is_empty();
        bench.graph.elsewhere(|mails| {
            mails
                .values_mut()
                .filter(|mail| mail.is_draft)
                .for_each(theirs);
        });
        gate.open();
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        let went = bench.graph.sent();
        assert_eq!(went.len(), 1);
        assert!(!went[0].html.contains("theirs"), "held at {number}");
        let drafts = bench.graph.drafts();
        assert!(
            was_sent || drafts.iter().any(|mail| mail.html.contains("theirs")),
            "held at {number}"
        );
    }
}

/// Graph takes no condition along with `/send`: what comes in the last moment goes out, and the user is told.
#[tokio::test]
async fn a_change_in_the_last_moment_is_told() {
    for (change, is_other) in [
        (theirs as fn(&mut Mail), true),
        (their_file, true),
        (|mail| mail.to.push("zoe@example.com".to_owned()), true),
        (nothing, false),
        // The words are the same.
        (
            |mail| mail.html = format!("<div>{}</div>", mail.html),
            false,
        ),
    ] {
        let mut bench = Bench::new().await;
        let compose = at_rest(&mut bench).await;
        bench.graph.before("/send", change);
        let draft = bench.sends(compose).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        let subject = "Lunch".to_owned();
        if is_other {
            let told = bench
                .notice(|told| matches!(told, Notice::SentChanged { .. }))
                .await;
            assert_eq!(told, Notice::SentChanged { draft, subject });
        } else {
            // Stopping waits for the comparison.
            bench.stop().await;
            while let Some(event) = bench.events.try_recv() {
                let is_told = matches!(
                    event,
                    crate::Event::Writing(WritingEvent::Notice(Notice::SentChanged { .. }))
                );
                assert!(!is_told, "nothing was changed");
            }
        }
        assert_eq!(bench.graph.sent().len(), 1);
        assert_eq!(bench.store.drafts().await.unwrap(), []);
    }
}

/// What was sent cannot be read, or is not there yet: it was sent, and nothing is made up.
#[tokio::test]
async fn what_cannot_be_read_afterwards_is_not_told() {
    let mut bench = Bench::new().await;
    let compose = at_rest(&mut bench).await;
    bench
        .graph
        .fail_after("/send", "GET", Fault::Refused(403, "ErrorAccessDenied"));
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    bench.stop().await;
    while let Some(event) = bench.events.try_recv() {
        assert!(!format!("{event:?}").contains("SentChanged"), "{event:?}");
    }
}

/// A look that took long is no last look: there is another. On a connection where each takes long it goes
/// all the same.
#[tokio::test]
async fn a_slow_look_is_repeated_once() {
    let mut looks = Vec::new();
    for is_slow in [false, true] {
        let mut bench = Bench::new().await;
        bench.stop().await;
        // The three requests of a look go one after the other.
        bench.config.look_holds = Duration::from_millis(1200);
        bench.start();
        bench.folders().await;
        let compose = at_rest(&mut bench).await;
        if is_slow {
            bench
                .graph
                .slow("GET /messages", Duration::from_millis(450));
        }
        let draft = bench.sends(compose).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        let asked = bench.graph.asked();
        let sent = asked
            .iter()
            .position(|line| line.contains("/send"))
            .unwrap();
        let before = asked[..sent].iter().rev();
        looks.push(before.take_while(|line| line.starts_with("GET")).count());
        assert_eq!(bench.graph.sent().len(), 1);
    }
    assert_eq!(looks[1], looks[0] + 3, "{looks:?}");
}
