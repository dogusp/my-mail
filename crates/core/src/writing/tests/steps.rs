//! The two promises, at every step: my-mail is killed, or a request fails, at each request in turn,
//! whether the server did it or not; and whatever it was, **no text is lost** and **no message is sent
//! twice by itself**.

use super::super::*;
use super::support::{Bench, Fault};

const TEXT: &str = "The words that must not be lost";

/// Large enough for an upload session with several ranges.
fn large() -> Vec<u8> {
    (0..7 * 1024 * 1024_u32).map(|n| (n % 251) as u8).collect()
}

/// Writes a mail with a small and, if `is_large`, a large file, and presses Send.
async fn compose_and_send(bench: &mut Bench, is_large: bool) -> DraftId {
    let compose = bench.written(TEXT).await;
    bench.attach(compose, "notes.txt", b"some notes");
    if is_large {
        bench.attach(compose, "large.bin", &large());
    }
    sends_whatever_was_refused(bench, compose).await
}

/// Presses Send. On a slow computer a file was refused before that: it is still in the mail then, which does not go
/// without it, and goes when the user has that file tried again.
async fn sends_whatever_was_refused(bench: &mut Bench, compose: ComposeId) -> DraftId {
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    let answer = bench
        .find(|event| match event {
            WritingEvent::Closed { compose: one, how } if *one == compose => Some(Ok(*how)),
            WritingEvent::Blocked {
                compose: one,
                blocker,
            } if *one == compose => Some(Err(blocker.clone())),
            WritingEvent::Asked { question, .. } => panic!("{question:?}"),
            _ => None,
        })
        .await;
    let file = match answer {
        Ok(Closed::Sending(draft)) => return draft,
        Err(SendBlocker::File { file }) => file,
        other => panic!("{other:?}"),
    };
    assert!(bench.graph.sent().is_empty(), "nothing goes without it");
    // A file that this computer cannot read (another program holds it, on Windows) is a fault of another kind.
    let fault = |state: &DraftState| {
        let mut files = state.files.iter().filter(|one| one.id == file);
        files.find_map(|one| match one.progress {
            FileProgress::Failed(fault) => Some(fault),
            _ => None,
        })
    };
    let told = bench.heard.iter().rev().find_map(|event| match event {
        WritingEvent::State(state) if state.compose == compose => fault(state),
        _ => None,
    });
    let fault = match told {
        Some(told) => told,
        None => fault(&bench.state(compose, |state| fault(state).is_some()).await).unwrap(),
    };
    assert_eq!(
        fault,
        FileFault::Refused,
        "not the server's refusal: file {file}"
    );
    let rows = bench.store.drafts().await.unwrap();
    let kept = rows[0].files.iter().find(|one| one.id == file).unwrap();
    let mut bytes = Vec::new();
    let mut copy = bench
        .store
        .open_draft_file(kept.stored.as_deref().unwrap())
        .unwrap();
    std::io::Read::read_to_end(&mut copy, &mut bytes).unwrap();
    let is_whole = match kept.name.as_str() {
        "notes.txt" => bytes == b"some notes",
        _ => bytes == large(),
    };
    assert!(is_whole, "the file is here as it was");
    bench.send(WritingCommand::TryFileAgain { compose, file });
    bench.sends(compose).await
}

/// Where the message ended: sent, or with the user. Everything of it is in either.
async fn settle(bench: &mut Bench, files: usize) -> bool {
    bench
        .until("it is sent or needs the user", async || {
            let rows = bench.store.drafts().await.unwrap();
            rows.iter().all(|row| {
                row.outbox.as_ref().is_some_and(|outbox| {
                    outbox.state.starts_with("unknown") || outbox.state.starts_with("failed")
                })
            })
        })
        .await;
    let rows = bench.store.drafts().await.unwrap();
    let sent = bench.graph.sent();
    assert!(sent.len() <= 1, "sent {} times", sent.len());
    for mail in &sent {
        assert!(mail.html.contains(TEXT) && mail.subject == "Lunch");
        assert_eq!(mail.to, ["sam@example.com"]);
        let mut names: Vec<_> = mail.files.iter().map(|file| file.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            &["large.bin", "notes.txt"][2 - files..],
            "each file once"
        );
        assert!(
            mail.files
                .iter()
                .all(|file| file.name != "large.bin" || file.bytes == large())
        );
    }
    if rows.is_empty() {
        assert_eq!(sent.len(), 1, "it is neither here nor sent");
        return true;
    }
    let (row, body) = bench.store.whole_draft(rows[0].id).await.unwrap().unwrap();
    assert!(body.contains(TEXT) && row.files.len() == files);
    false
}

/// How many requests it takes when nothing goes wrong.
async fn requests(is_large: bool) -> usize {
    let mut bench = Bench::new().await;
    compose_and_send(&mut bench, is_large).await;
    assert!(settle(&mut bench, 1 + usize::from(is_large)).await);
    bench.outbox_is_empty().await;
    bench.stop().await;
    bench.graph.asked().len()
}

/// Kills my-mail while the request number `step`, or without one the sending itself, has no answer.
async fn killed_at(step: Option<usize>, fault: Fault, is_large: bool) {
    let files = 1 + usize::from(is_large);
    let mut bench = Bench::new().await;
    match step {
        Some(_) => bench.graph.fail_at(step, fault),
        None => bench.graph.fail("/send", fault),
    }
    compose_and_send(&mut bench, is_large).await;
    let struck = tokio::select! {
        () = bench.graph.struck("") => true,
        () = bench.until("it is sent", async || {
            bench.store.drafts().await.unwrap().is_empty()
        }) => false,
    };
    if !struck {
        assert!(step.is_some(), "it was sent without being sent");
        return;
    }
    let asked = bench.graph.asked();
    let line = step.map_or_else(|| asked.last().cloned(), |step| asked.get(step).cloned());
    let line = line.unwrap();
    bench.kill().await;
    bench.graph.fail_at(None, fault);
    bench.start();
    let is_sent = settle(&mut bench, files).await;
    // Only a sending that did not arrive has to be asked about; one that did can be seen.
    let must_ask = line.ends_with("/send") && fault == Fault::Silent;
    assert_eq!(is_sent, !must_ask, "{line} {fault:?}");
    if !is_sent {
        bench.outbox(|state| *state == OutboxState::Unsure).await;
        assert!(bench.graph.sent().is_empty());
    }
    // Nothing happens to it later either.
    bench.stop().await;
    bench.start();
    assert_eq!(settle(&mut bench, files).await, is_sent, "{line} {fault:?}");
    bench.stop().await;
}

async fn killed_everywhere(is_large: bool) {
    let steps = requests(is_large).await;
    assert!(steps >= 6, "{steps}");
    // A few more than it took: how the text and the files interleave differs from run to run, which is
    // also why the sending is struck by its name.
    for step in (0..steps + 3).map(Some).chain([None]) {
        for fault in [Fault::Silent, Fault::DoneAndSilent] {
            killed_at(step, fault, is_large).await;
        }
    }
}

#[tokio::test]
async fn killed_at_any_request_it_is_sent_once_or_asked_about() {
    killed_everywhere(false).await;
}

#[tokio::test]
async fn killed_at_any_request_of_a_large_upload_it_is_sent_once_or_asked_about() {
    killed_everywhere(true).await;
}

#[tokio::test]
async fn a_request_that_fails_anywhere_loses_nothing_and_sends_nothing_twice() {
    let steps = requests(true).await;
    for step in 0..steps + 3 {
        for fault in [
            Fault::NotDone,
            Fault::Lost,
            Fault::Refused(429, "TooManyRequests"),
            Fault::Refused(400, "ErrorInvalidRequest"),
            Fault::Refused(404, "ErrorItemNotFound"),
        ] {
            let mut bench = Bench::new().await;
            bench.graph.fail_at(Some(step), fault);
            compose_and_send(&mut bench, true).await;
            // One without an answer is looked for first; what is told then is what counts.
            let told = bench
                .notice(|notice| {
                    matches!(
                        notice,
                        Notice::Sent { .. } | Notice::Unsure { .. } | Notice::Failed { .. }
                    )
                })
                .await;
            if matches!(told, Notice::Sent { .. }) {
                bench
                    .until("what was sent is gone", async || {
                        bench.store.drafts().await.unwrap().is_empty()
                    })
                    .await;
            }
            let is_sent = settle(&mut bench, 2).await;
            let asked = bench.graph.asked();
            let line = asked.get(step).cloned().unwrap_or_default();
            if matches!(fault, Fault::NotDone | Fault::Lost) && !line.ends_with("/send") {
                assert!(is_sent, "{line} {fault:?} passes by itself");
            }
            if !is_sent {
                // The user can always have it sent from there.
                let message = bench
                    .outbox(|state| {
                        matches!(state, OutboxState::Unsure | OutboxState::Failed { .. })
                    })
                    .await;
                bench.send(WritingCommand::SendAgain {
                    draft: message.draft,
                });
                bench
                    .until("it is sent when the user says so", async || {
                        bench.store.drafts().await.unwrap().is_empty()
                    })
                    .await;
                assert_eq!(bench.graph.sent().len(), 1, "{line} {fault:?}");
            }
            bench.stop().await;
        }
    }
}

/// The server refuses a file for good before Send is pressed: that holds the mail back, and the file is not lost.
#[tokio::test]
async fn a_file_that_is_refused_before_send_is_kept_and_goes_when_it_is_tried_again() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .fail("/attachments", Fault::Refused(400, "ErrorInvalidRequest"));
    let compose = bench.written(TEXT).await;
    bench.attach(compose, "notes.txt", b"some notes");
    let failed = FileProgress::Failed(FileFault::Refused);
    bench
        .state(compose, |state| {
            state.files.iter().any(|file| file.progress == failed)
        })
        .await;
    sends_whatever_was_refused(&mut bench, compose).await;
    assert!(settle(&mut bench, 1).await);
    bench.stop().await;
}

#[tokio::test]
async fn killed_while_writing_the_text_is_there_again() {
    for wait in [0, 5, 20, 40, 80] {
        let mut bench = Bench::new().await;
        let compose = bench.written(TEXT).await;
        // The first thing that is told after the text is that it is being saved; it is written then.
        let draft = bench
            .state(compose, |state| {
                state.draft.is_some() && state.save != SaveState::Nothing
            })
            .await
            .draft
            .unwrap();
        bench
            .until("it is written down", async || {
                let (_, body) = bench.store.whole_draft(draft).await.unwrap().unwrap();
                body.contains(TEXT)
            })
            .await;
        tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
        bench.kill().await;
        bench.start();
        let (_, content) = bench.open(Start::Draft(draft)).await;
        assert!(content.body.contains(TEXT));
        bench
            .until("the server has it once", async || {
                let drafts = bench.graph.drafts();
                drafts.len() == 1 && drafts[0].html.contains(TEXT)
            })
            .await;
        bench.stop().await;
    }
}
