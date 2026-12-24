//! Every command ends in something the interface can tell apart: it is done, or it is not and all is as before.

use std::time::Duration;

use my_mail_model::SafeFileName;
use my_mail_sync::Connectivity;

use super::super::*;
use super::sending::unsure;
use super::support::{Act, Bench, Fault, PNG};
use crate::reading::ProblemReason;

/// Nothing can be changed (`UPDATE`), taken away (`DELETE`) or added (`INSERT`) in this table.
fn full(bench: &Bench, table: &str, what: &str) {
    bench.execute(&format!(
        "CREATE TRIGGER full_{what} BEFORE {what} ON {table} BEGIN SELECT RAISE(FAIL, 'full'); END;"
    ));
}

fn room(bench: &Bench, what: &str) {
    bench.execute(&format!("DROP TRIGGER full_{what};"));
}

/// What a command about `draft` came to.
async fn answer(
    bench: &mut Bench,
    draft: DraftId,
    wanted: OutboxTask,
) -> Result<(), ProblemReason> {
    bench
        .find(|event| match event {
            WritingEvent::Answered {
                draft: told,
                to,
                result,
            } if (*told, *to) == (draft, wanted) => {
                Some(result.clone().map_err(|problem| problem.reason))
            }
            _ => None,
        })
        .await
}

async fn not_done(bench: &mut Bench, compose: ComposeId, wanted: MailTask) -> ProblemReason {
    bench
        .find(|event| match event {
            WritingEvent::NotDone {
                compose: told,
                task,
                problem,
            } if (*told, *task) == (compose, wanted) => Some(problem.reason),
            _ => None,
        })
        .await
}

const FULL: Result<(), ProblemReason> = Err(ProblemReason::Storage);
const GONE: Result<(), ProblemReason> = Err(ProblemReason::NotFound);
fn nowhere() -> DraftId {
    DraftId::from_raw(999).unwrap()
}

async fn waits(bench: &mut Bench) -> DraftId {
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("away").await;
    bench.sends(compose).await
}

#[tokio::test]
async fn a_message_that_cannot_be_deleted_is_not_said_to_be() {
    let mut bench = Bench::new().await;
    let draft = waits(&mut bench).await;
    full(&bench, "drafts", "UPDATE");
    bench.send(WritingCommand::DeleteUnsent { draft });
    assert_eq!(
        answer(&mut bench, draft, OutboxTask::DeleteUnsent).await,
        FULL
    );
    room(&bench, "UPDATE");
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    assert_eq!(
        answer(&mut bench, draft, OutboxTask::DeleteUnsent).await,
        Ok(())
    );
    bench.outbox_is_empty().await;
    // One that has just gone.
    bench.send(WritingCommand::DeleteUnsent { draft: nowhere() });
    bench
        .notice(|notice| *notice == Notice::TooLate { draft: nowhere() })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn undo_says_whether_it_came_in_time() {
    let mut bench = Bench::new().await;
    bench.config.undo_discard = Duration::from_secs(3600);
    bench.stop().await;
    bench.start();
    let undo = |draft| WritingCommand::UndoDiscard {
        draft,
        compose: None,
    };
    let draft = waits(&mut bench).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    full(&bench, "drafts", "UPDATE");
    bench.send(undo(draft));
    assert_eq!(
        answer(&mut bench, draft, OutboxTask::UndoDiscard).await,
        FULL
    );
    room(&bench, "UPDATE");
    bench.send(undo(draft));
    assert_eq!(
        answer(&mut bench, draft, OutboxTask::UndoDiscard).await,
        Ok(())
    );
    bench.outbox(|state| *state == OutboxState::Offline).await;
    // It is there, and was not thrown away: there is nothing to undo.
    bench.send(undo(draft));
    assert_eq!(
        answer(&mut bench, draft, OutboxTask::UndoDiscard).await,
        GONE
    );
    // The time is over and it is deleted.
    bench.send(undo(nowhere()));
    assert_eq!(
        answer(&mut bench, nowhere(), OutboxTask::UndoDiscard).await,
        GONE
    );
    // An opening that was meant for a draft is over when it is a message of the outbox.
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    let is_answer = |event: &WritingEvent| match event {
        WritingEvent::Closed { compose: id, how } => {
            assert_eq!((*id, *how), (compose, Closed::Nothing));
            true
        }
        WritingEvent::Answered { .. } | WritingEvent::NotOpened { .. } => true,
        _ => false,
    };
    assert_eq!(answers(&mut bench, is_answer).await, 1);
    bench.stop().await;
}

/// How many of the events until nothing is said any more are answers.
async fn answers(bench: &mut Bench, is_answer: impl Fn(&WritingEvent) -> bool) -> usize {
    let mut answers = 0;
    let pause = Duration::from_millis(400);
    while let Ok(event) = tokio::time::timeout(pause, bench.event()).await {
        answers += usize::from(is_answer(&event));
    }
    answers
}

/// It is on its way: that is the only answer, and no window comes.
#[tokio::test]
async fn a_message_that_cannot_be_taken_back_is_answered_once() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.slow("/send", Duration::from_millis(1500));
    let draft = bench.sends(compose).await;
    bench.outbox(|state| *state == OutboxState::Sending).await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack { draft, compose });
    let is_answer = |event: &WritingEvent| match event {
        WritingEvent::Notice(notice) => *notice == Notice::TooLate { draft },
        WritingEvent::NotOpened { .. }
        | WritingEvent::Opened(_)
        | WritingEvent::Answered { .. }
        | WritingEvent::Closed { .. } => panic!("{event:?}"),
        _ => false,
    };
    assert_eq!(answers(&mut bench, is_answer).await, 1);
    bench.stop().await;
}

/// What came back is written down and cannot be read again at once: it is not deleted for that.
#[tokio::test]
async fn what_undo_brought_back_stays() {
    let mut bench = Bench::new().await;
    bench.config.undo_discard = Duration::from_secs(3600);
    bench.stop().await;
    bench.start();
    let draft = waits(&mut bench).await;
    bench.send(WritingCommand::DeleteUnsent { draft });
    bench.outbox_is_empty().await;
    bench.rename("draft_files", "size", "hidden");
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: None,
    });
    let answered = answer(&mut bench, draft, OutboxTask::UndoDiscard).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.rename("draft_files", "hidden", "size");
    assert_eq!(answered, Ok(()));
    bench.outbox(|state| *state == OutboxState::Offline).await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert!(!row.dropped);
    bench.stop().await;
}

#[tokio::test]
async fn what_the_user_decides_about_an_unsure_one_is_answered() {
    let mut bench = Bench::new().await;
    let draft = unsure(&mut bench).await;
    full(&bench, "drafts", "DELETE");
    bench.send(WritingCommand::WasSent { draft });
    assert_eq!(answer(&mut bench, draft, OutboxTask::WasSent).await, FULL);
    room(&bench, "DELETE");
    // The question is still there, and nothing went.
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    full(&bench, "drafts", "UPDATE");
    bench.send(WritingCommand::SendAgain { draft });
    assert_eq!(answer(&mut bench, draft, OutboxTask::SendAgain).await, FULL);
    room(&bench, "UPDATE");
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    // The second thing that is written of it.
    full(&bench, "outbox", "UPDATE");
    full(&bench, "outbox", "INSERT");
    bench.send(WritingCommand::SendAgain { draft });
    assert_eq!(answer(&mut bench, draft, OutboxTask::SendAgain).await, FULL);
    room(&bench, "UPDATE");
    room(&bench, "INSERT");
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    assert_eq!(bench.graph.count("/send"), 1);
    bench.send(WritingCommand::Look { draft });
    assert_eq!(answer(&mut bench, draft, OutboxTask::Look).await, Ok(()));
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    bench.send(WritingCommand::WasSent { draft });
    assert_eq!(answer(&mut bench, draft, OutboxTask::WasSent).await, Ok(()));
    bench.outbox_is_empty().await;
    // It is gone: nothing can be decided any more.
    for (command, task) in [
        (WritingCommand::WasSent { draft }, OutboxTask::WasSent),
        (WritingCommand::SendAgain { draft }, OutboxTask::SendAgain),
        (WritingCommand::Look { draft }, OutboxTask::Look),
        (WritingCommand::QueryOutboxText { draft }, OutboxTask::Text),
    ] {
        bench.send(command);
        assert_eq!(answer(&mut bench, draft, task).await, GONE, "{task:?}");
    }
    bench.stop().await;
}

/// It goes by itself: "Send again" and the like are for one that waits for the user.
#[tokio::test]
async fn one_that_waits_takes_no_decision() {
    let mut bench = Bench::new().await;
    let draft = waits(&mut bench).await;
    for (command, task) in [
        (WritingCommand::WasSent { draft }, OutboxTask::WasSent),
        (WritingCommand::SendAgain { draft }, OutboxTask::SendAgain),
        (WritingCommand::Look { draft }, OutboxTask::Look),
    ] {
        bench.send(command);
        assert_eq!(answer(&mut bench, draft, task).await, GONE, "{task:?}");
    }
    bench.outbox(|state| *state == OutboxState::Offline).await;
    bench.stop().await;
}

#[tokio::test]
async fn one_that_failed_says_when_it_cannot_go_without_its_files() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench
        .graph
        .fail("/attachments", Fault::Refused(400, "ErrorInvalidRequest"));
    bench.attach(compose, "a.txt", b"aaa");
    let draft = bench.sends(compose).await;
    let is_failed = |state: &OutboxState| matches!(state, OutboxState::Failed { .. });
    bench.outbox(is_failed).await;
    full(&bench, "draft_files", "DELETE");
    full(&bench, "draft_files", "UPDATE");
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: vec![SafeFileName::new("a.txt")],
    });
    let task = OutboxTask::SendWithoutFiles;
    assert_eq!(answer(&mut bench, draft, task).await, FULL);
    room(&bench, "DELETE");
    room(&bench, "UPDATE");
    bench.outbox(is_failed).await;
    assert_eq!(bench.graph.count("/send"), 0);
    bench.send(WritingCommand::SendWithoutFiles {
        draft,
        files: vec![SafeFileName::new("a.txt")],
    });
    assert_eq!(answer(&mut bench, draft, task).await, Ok(()));
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

/// The list shows it, and its text cannot be read: no empty text stands for it.
#[tokio::test]
async fn a_text_that_cannot_be_read_is_said_to_be() {
    let mut bench = Bench::new().await;
    let draft = waits(&mut bench).await;
    bench.rename("drafts", "body", "hidden");
    bench.send(WritingCommand::QueryOutboxText { draft });
    let answered = answer(&mut bench, draft, OutboxTask::Text).await;
    bench.rename("drafts", "hidden", "body");
    assert_eq!(answered, FULL);
    bench.stop().await;
}

#[tokio::test]
async fn dropping_the_other_version_is_answered() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    let draft = bench.saved(compose).await.draft.unwrap();
    let id = bench.graph.drafts()[0].id.clone();
    // There is none.
    bench.send(WritingCommand::DropOtherVersion { draft });
    bench
        .notice(|notice| {
            matches!(notice, Notice::OtherNotDeleted { problem, .. }
                if problem.reason == ProblemReason::NotFound)
        })
        .await;
    bench.graph.act(&id, Act::Text, "theirs");
    bench.write(compose, "mine, longer");
    bench
        .notice(|notice| matches!(notice, Notice::ChangedElsewhere { .. }))
        .await;
    bench.send(WritingCommand::DropOtherVersion { draft });
    let task = OutboxTask::DropOtherVersion;
    assert_eq!(answer(&mut bench, draft, task).await, Ok(()));
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_cannot_be_taken_is_said_and_the_old_one_shown() {
    let mut bench = Bench::new().await;
    let (first, second) = (bench.account(), bench.second_account().await);
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.send(WritingCommand::SetAccount {
        compose,
        account: AccountId::random(),
    });
    let why = not_done(&mut bench, compose, MailTask::SetAccount).await;
    assert_eq!(why, Problem::no_account().reason);
    // The picker shows the new one already: it hears the old one.
    bench.state(compose, |state| state.account == first).await;
    full(&bench, "drafts", "UPDATE");
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let why = not_done(&mut bench, compose, MailTask::SetAccount).await;
    assert_eq!(why, ProblemReason::Storage);
    room(&bench, "UPDATE");
    let state = bench.state(compose, |state| state.account == first).await;
    // It is saved as before: not saving is something else.
    assert!(!matches!(state.save, SaveState::Error(_)), "{state:?}");
    bench.stop().await;
}

#[tokio::test]
async fn a_picture_this_computer_has_no_room_for_is_a_picture_all_the_same() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    let paste = || WritingCommand::AttachPicture {
        compose,
        bytes: PNG.to_vec(),
    };
    full(&bench, "draft_files", "INSERT");
    bench.send(paste());
    let why = not_done(&mut bench, compose, MailTask::AttachPicture).await;
    assert_eq!(why, ProblemReason::Storage);
    room(&bench, "INSERT");
    bench.send(paste());
    let content_id = bench
        .find(|event| match event {
            WritingEvent::PictureRefused { .. } => panic!("it can be shown"),
            WritingEvent::Picture { content_id, .. } => Some(content_id.clone()),
            _ => None,
        })
        .await;
    // It becomes no file, and that is said.
    full(&bench, "draft_files", "INSERT");
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id: content_id.clone(),
    });
    let why = not_done(&mut bench, compose, MailTask::PictureAsFile).await;
    assert_eq!(why, ProblemReason::Storage);
    room(&bench, "INSERT");
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id: "nobody@example.com".to_owned(),
    });
    let why = not_done(&mut bench, compose, MailTask::PictureAsFile).await;
    assert_eq!(why, ProblemReason::NotFound);
    // Other bytes in its place are not what the user pasted.
    let row = &bench.store.drafts().await.unwrap()[0];
    let place = bench
        .data()
        .join("drafts")
        .join(row.files[0].stored.as_ref().unwrap());
    let mut other = PNG.to_vec();
    *other.last_mut().unwrap() ^= 1;
    std::fs::write(&place, other).unwrap();
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id: content_id.clone(),
    });
    let why = not_done(&mut bench, compose, MailTask::PictureAsFile).await;
    assert_eq!(why, ProblemReason::Unexpected);
    std::fs::write(&place, PNG).unwrap();
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id,
    });
    bench.state(compose, |state| state.files.len() == 1).await;
    bench.stop().await;
}

/// A file that cannot be taken out is still shown, as the mail still has it.
#[tokio::test]
async fn a_file_that_cannot_be_taken_out_is_said_and_shown() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"aaa");
    bench
        .state(compose, |state| state.files.iter().any(|file| file.id > 0))
        .await;
    let state = bench.saved(compose).await;
    let file = state.files[0].id;
    full(&bench, "draft_files", "UPDATE");
    full(&bench, "draft_files", "DELETE");
    bench.send(WritingCommand::RemoveFile { compose, file });
    let why = not_done(&mut bench, compose, MailTask::RemoveFile).await;
    assert_eq!(why, ProblemReason::Storage);
    let state = bench.state(compose, |state| state.files.len() == 1).await;
    assert!(!matches!(state.save, SaveState::Error(_)), "{state:?}");
    room(&bench, "UPDATE");
    room(&bench, "DELETE");

    // One that could not be read has only its place.
    bench.send(WritingCommand::AttachFiles {
        compose,
        files: vec!["/nowhere/b.txt".into()],
        in_text: false,
    });
    let is_failed = |file: &&FileRow| matches!(file.progress, FileProgress::Failed(_));
    let state = bench
        .state(compose, |state| {
            state.files.iter().any(|file| is_failed(&file))
        })
        .await;
    let place = state.files.iter().find(is_failed).unwrap().id;
    full(&bench, "draft_files", "DELETE");
    bench.send(WritingCommand::TryFileAgain {
        compose,
        file: place,
    });
    let why = not_done(&mut bench, compose, MailTask::TryFileAgain).await;
    assert_eq!(why, ProblemReason::Storage);
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: place,
    });
    let why = not_done(&mut bench, compose, MailTask::RemoveFile).await;
    assert_eq!(why, ProblemReason::Storage);
    bench.state(compose, |state| state.files.len() == 2).await;
    room(&bench, "DELETE");
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: place,
    });
    bench.state(compose, |state| state.files.len() == 1).await;
    // Nothing is left that the mail would wait for.
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn a_file_that_is_no_picture_is_refused_for_a_signature() {
    let mut bench = Bench::new().await;
    let signature = SignatureId(1);
    bench.send(WritingCommand::AttachSignaturePicture {
        signature,
        picture: PictureFrom::Bytes(b"no picture".to_vec()),
    });
    let refused = bench
        .find(|event| match event {
            WritingEvent::SignaturePictureRefused { signature } => Some(*signature),
            _ => None,
        })
        .await;
    assert_eq!(refused, signature);
    bench.stop().await;
}
