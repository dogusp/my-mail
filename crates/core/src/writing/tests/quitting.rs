//! What is still going on when the user closes a window or my-mail: nothing of it is lost.

use std::time::Duration;

use my_mail_compose::MAX_EDITOR_BYTES;
use my_mail_model::Timestamp;
use my_mail_sync::Connectivity;

use super::super::courier::Way;
use super::super::parcels::Parcel;
use super::super::*;
use super::support::Bench;

/// Send or Close waits for the files; a file that is taken out is not waited for.
#[tokio::test]
async fn taking_out_the_file_that_is_waited_for_goes_on() {
    for close in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.attach(compose, "a.bin", &vec![1_u8; 40 * 1024 * 1024]);
        bench.send(if close {
            WritingCommand::Close {
                compose,
                lose: false,
            }
        } else {
            WritingCommand::Send {
                compose,
                anyway: true,
            }
        });
        // The first number a file of this mail gets.
        bench.send(WritingCommand::RemoveFile { compose, file: -1 });
        match bench.closed(compose).await {
            Closed::Kept { .. } if close => {}
            Closed::Sending(draft) if !close => {
                bench.notice(|told| *told == Notice::Sent { draft }).await;
                assert!(bench.graph.sent()[0].files.is_empty());
            }
            other => panic!("close={close}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_file_cut_off_by_quitting_is_shown_and_holds_the_mail() {
    // Once in a mail that was stored before, once in one that nothing was written in.
    for is_new in [false, true] {
        let mut bench = Bench::new().await;
        bench.stop().await;
        bench.config.quit_patience = Duration::from_millis(1);
        bench.start();
        let compose = if is_new {
            bench.open_new().await
        } else {
            let compose = bench.written("mine").await;
            bench.saved(compose).await;
            compose
        };
        bench.config.copy_gate.hold(1);
        bench.attach(compose, "a.bin", b"some bytes");
        bench.stop().await;
        let rows = bench.store.drafts().await.unwrap();
        assert_eq!((rows.len(), rows[0].files.len()), (1, 1));

        bench.start();
        let (compose, _) = bench.open(Start::Draft(rows[0].id)).await;
        let state = bench
            .state(compose, |state| {
                matches!(
                    state.files[..],
                    [FileRow {
                        progress: FileProgress::Failed(FileFault::CutOff),
                        ..
                    }]
                )
            })
            .await;
        assert_eq!(state.files[0].name.as_str(), "a.bin");
        let file = state.files[0].id;
        bench.address(compose, "sam@example.com");
        bench.send(WritingCommand::Send {
            compose,
            anyway: true,
        });
        let blocker = bench
            .find(|event| match event {
                WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
                WritingEvent::Closed { how, .. } => panic!("{how:?}"),
                _ => None,
            })
            .await;
        assert_eq!(blocker, SendBlocker::File { file });
        // Taken out, it holds nothing up any more.
        bench.send(WritingCommand::RemoveFile { compose, file });
        bench.send(WritingCommand::Send {
            compose,
            anyway: true,
        });
        assert!(matches!(bench.closed(compose).await, Closed::Sending(_)));
    }
}

/// A file that is copied in time goes along as if nothing was.
#[tokio::test]
async fn a_file_copied_while_quitting_is_kept() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.stop().await;
    let rows = bench.store.drafts().await.unwrap();
    assert!(rows[0].files[0].stored.is_some() || rows[0].files[0].server_id.is_some());
}

/// More lines of preformatted text than are read of a message from outside.
const LINES: usize = 210_000;

/// A text that is longer than what is sent, with this many lines.
fn long_text(lines: usize) -> String {
    // Each a block of its own: the lines of one block come back as line breaks, which are not counted.
    let lines = "<pre>line</pre>".repeat(lines);
    let rest = "x".repeat(MAX_EDITOR_BYTES);
    format!("later words</p>{lines}<p>{rest} the end")
}

fn is_cannot_keep(event: &WritingEvent) -> bool {
    matches!(event, WritingEvent::CannotKeep { .. })
}

/// A text that is too long to be sent is still the user's: it is written down at once, and whole when it
/// is opened again.
#[tokio::test]
async fn a_text_too_long_to_send_is_kept_whole() {
    for how in ["quit", "close", "crash"] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        let draft = bench.saved(compose).await.draft.unwrap();
        // Reading so many lines takes its time, and once is enough.
        let lines = if how == "quit" { LINES } else { 10 };
        bench.write(compose, &long_text(lines));
        match how {
            "quit" => bench.stop().await,
            "close" => {
                bench.send(WritingCommand::Close {
                    compose,
                    lose: false,
                });
                assert!(matches!(bench.closed(compose).await, Closed::Kept { .. }));
                bench.stop().await;
            }
            _ => {
                bench
                    .state(compose, |state| state.save == SaveState::TooLong)
                    .await;
                bench
                    .until("it is stored", async || {
                        let stored = bench.store.whole_draft(draft).await.unwrap().unwrap();
                        stored.1.contains("later words")
                    })
                    .await;
                bench.kill().await;
            }
        }
        assert!(!bench.heard.iter().any(is_cannot_keep), "{how}");
        let stored = bench.store.whole_draft(draft).await.unwrap().unwrap().1;

        bench.start();
        let (compose, content) = bench.open(Start::Draft(draft)).await;
        assert_eq!(content.body.matches("line").count(), lines, "{how}");
        assert!(content.body.contains("later words") && content.body.contains("the end"));
        // It is still said to be too long, and it is not sent.
        bench
            .state(compose, |state| state.save == SaveState::TooLong)
            .await;
        bench.send(WritingCommand::Send {
            compose,
            anyway: true,
        });
        let blocker = bench
            .find(|event| match event {
                WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
                WritingEvent::Closed { how, .. } => panic!("{how:?}"),
                _ => None,
            })
            .await;
        assert_eq!(blocker, SendBlocker::TooLong);
        // Shown and left alone, it is as it was.
        bench.stop().await;
        let after = bench.store.whole_draft(draft).await.unwrap().unwrap().1;
        assert!(after == stored, "{how}");
        assert!(
            !bench.graph.drafts()[0].html.contains("later words"),
            "it stays here until it is shorter"
        );
        // Shortened, it goes to Microsoft again.
        bench.start();
        let (compose, _) = bench.open(Start::Draft(draft)).await;
        bench.write(compose, "short again");
        bench.saved(compose).await;
        assert!(
            texts_of(&bench)
                .iter()
                .any(|text| text.contains("short again"))
        );
        bench.stop().await;
    }
}

/// One that cannot be kept is said to be while the user can shorten it, once, and what was kept before stays.
#[tokio::test]
async fn a_text_that_cannot_be_kept_is_said_at_once() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    let text = "x".repeat(25 * 1024 * 1024);
    bench.write(compose, &text);
    bench
        .find(|event| is_cannot_keep(event).then_some(()))
        .await;
    let told = bench.heard.len();
    bench.write(compose, &text);
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    // Closing asks again.
    bench
        .find(|event| is_cannot_keep(event).then_some(()))
        .await;
    let again = bench.heard[told..]
        .iter()
        .filter(|event| is_cannot_keep(event));
    assert_eq!(again.count(), 1);
    let (_, body) = bench.store.whole_draft(draft).await.unwrap().unwrap();
    assert!(body.contains("mine"));
    // Shortened, all is well.
    bench.write(compose, "short");
    bench.saved(compose).await;
    assert!(texts_of(&bench).iter().any(|text| text.contains("short")));
}

fn texts_of(bench: &Bench) -> Vec<String> {
    let drafts = bench.graph.drafts();
    drafts.into_iter().map(|mail| mail.html).collect()
}

/// The place of a file is written down before it is copied: a crash does not lose it unseen either.
#[tokio::test]
async fn a_file_that_is_being_copied_is_missed_after_a_crash() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.config.copy_gate.hold(1);
    bench.attach(compose, "a.bin", b"some bytes");
    let file = async |bench: &Bench| {
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        row.files.into_iter().next()
    };
    bench
        .until("its place is there", async || file(&bench).await.is_some())
        .await;
    bench.kill().await;
    bench.start();
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    let state = bench.state(compose, |_| true).await;
    assert_eq!(
        state.files[0].progress,
        FileProgress::Failed(FileFault::CutOff)
    );
}

/// A disk that refuses the file says so while the user can choose another way, not when my-mail is closed.
#[tokio::test]
async fn a_file_that_cannot_be_written_down_is_said_at_once() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.rename("draft_files", "name", "elsewhere");
    bench.attach(compose, "a.txt", b"notes");
    let full = FileProgress::Failed(FileFault::DiskFull);
    let state = bench
        .state(compose, |state| {
            state
                .files
                .first()
                .is_some_and(|file| file.progress == full)
        })
        .await;
    bench.rename("draft_files", "elsewhere", "name");
    let file = state.files[0].id;
    bench.send(WritingCommand::TryFileAgain { compose, file });
    bench
        .state(compose, |state| {
            state.files.len() == 1
                && matches!(state.save, SaveState::Saved { uploading: 0, .. })
                && state.files[0].progress != full
        })
        .await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert_eq!(row.files.len(), 1, "its place was taken once");
    bench.stop().await;
    assert!(!bench.heard.iter().any(is_cannot_keep));
}

/// The drafts cannot be read when my-mail starts; the user opens one that waits in the outbox.
#[tokio::test]
async fn a_waiting_message_opened_before_the_outbox_was_read_is_taken_back() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    bench.stop().await;

    bench.config.retry_after = Duration::from_secs(3600);
    bench.rename("drafts", "changed_at", "elsewhere");
    bench.start();
    bench.outbox_is_empty().await;
    bench.rename("drafts", "elsewhere", "changed_at");
    let (_, content) = bench.open(Start::Draft(draft)).await;
    assert!(content.body.contains("mine"));
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert_eq!(row.outbox, None, "it is a draft again");
    bench.stop().await;
    bench.network.send_replace(Connectivity::Online);
    bench.start();
    bench
        .until("it is saved", async || !bench.graph.drafts().is_empty())
        .await;
    assert!(bench.graph.sent().is_empty(), "nobody pressed Send since");
}

/// The drafts are read again after a while. A file that is being copied just then has no row yet, and stays.
#[tokio::test]
async fn a_copy_that_is_being_made_outlasts_a_second_reading_of_the_drafts() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("mine").await;
    bench.sends(compose).await;
    bench.stop().await;

    bench.config.retry_after = Duration::from_millis(300);
    bench.rename("drafts", "changed_at", "elsewhere");
    bench.start();
    bench.outbox_is_empty().await;
    let (copy, file) = bench.store.begin_draft_copy().unwrap();
    bench.rename("drafts", "elsewhere", "changed_at");
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.store.seal_draft_file(copy, &file).unwrap();
    bench.stop().await;
}

/// The clock was set back since a pause was written down: it does not last for days.
#[tokio::test]
async fn a_pause_from_before_the_start_ends_soon() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    bench.stop().await;
    let mut row = bench.store.draft(draft).await.unwrap().unwrap();
    let day = 24 * 3600 * 1000;
    for (ahead, longest) in [(400 * day, 300), (20_000, 20), (-day, 0)] {
        let now = Timestamp::now().unix_millis();
        row.outbox.as_mut().unwrap().state = format!("queued:{}", now + ahead);
        let now = tokio::time::Instant::now();
        let parcel = Parcel::<super::support::Tokens>::new(row.clone(), Way::ServerDraft);
        let wake = parcel.wake(now).unwrap_or(now);
        let left = wake.saturating_duration_since(now);
        assert!(left <= Duration::from_secs(longest + 1), "{left:?}");
        assert!(left + Duration::from_secs(2) >= Duration::from_secs(longest));
    }
}
