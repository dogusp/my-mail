//! Writing: opening, saving, answers, files, accounts, closing.

use std::time::Duration;

use my_mail_graph::TokenProblem;
use my_mail_sync::Connectivity;

use super::super::*;
use super::support::{Bench, Fault, PNG, Tokens};
use crate::ProblemReason;

#[tokio::test]
async fn a_new_mail_is_saved_here_and_on_the_server() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    let state = bench.state(compose, |_| true).await;
    assert_eq!((state.save, state.draft), (SaveState::Nothing, None));
    bench.address(compose, "Sam Lee <sam@example.com>, nobody@");
    bench.subject(compose, "Lunch");
    bench.send(WritingCommand::Edited { compose });
    bench
        .find(|event| matches!(event, WritingEvent::ContentWanted { .. }).then_some(()))
        .await;
    bench.write(compose, "At <b>noon</b>?");
    bench
        .until("the server has it", async || {
            bench
                .graph
                .drafts()
                .iter()
                .any(|mail| mail.html.contains("noon"))
        })
        .await;
    let state = bench.saved(compose).await;
    assert_eq!(state.to.entries().len(), 2, "what is no address stays");
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 1);
    assert_eq!(
        (drafts[0].subject.as_str(), &drafts[0].to),
        ("Lunch", &vec!["sam@example.com".into()])
    );
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let how = bench.closed(compose).await;
    assert_eq!(
        how,
        Closed::Kept {
            draft: state.draft,
            online: true
        }
    );

    // It opens again as it was.
    let (again, content) = bench.open(Start::Draft(state.draft.unwrap())).await;
    assert!(content.body.contains("noon"));
    let state = bench.state(again, |_| true).await;
    assert_eq!(state.to.entries().len(), 2);
    let twice = bench.next_compose();
    bench.send(WritingCommand::Open {
        compose: twice,
        start: Start::Draft(state.draft.unwrap()),
    });
    let raised = bench
        .find(|event| match event {
            WritingEvent::Raise { compose, open } => Some((*compose, *open)),
            _ => None,
        })
        .await;
    assert_eq!(raised, (twice, again));
    bench.stop().await;
}

#[tokio::test]
async fn nothing_written_leaves_nothing() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    assert_eq!(bench.closed(compose).await, Closed::Nothing);
    // Written, saved and taken back again.
    let compose = bench.open_new().await;
    bench.write(compose, "x");
    bench.saved(compose).await;
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Content {
        compose,
        body: String::new(),
        signature: None,
        quote: None,
    });
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    assert_eq!(bench.closed(compose).await, Closed::Nothing);
    bench
        .until("nothing is left", async || {
            bench.graph.drafts().is_empty() && bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_is_made_from_its_message() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", "<p>Shall we?</p>", &[], |_| {}).await;
    let start = Start::Answer {
        message,
        kind: AnswerKind::ReplyAll,
    };
    let (compose, content) = bench.open(start).await;
    assert_eq!(
        (content.kind, content.quote_from.as_str()),
        (DraftKind::ReplyAll, "Priya Raman")
    );
    assert!(content.quote.contains("Shall we?"));
    assert_eq!(content.missing, Missing::default());
    let state = bench.state(compose, |_| true).await;
    let labels = |list: &RecipientList| -> Vec<String> {
        list.entries()
            .iter()
            .map(|entry| entry.label().to_owned())
            .collect()
    };
    assert_eq!(labels(&state.to), ["Priya Raman", "Tom Becker"]);
    assert_eq!(labels(&state.cc), ["Ana Ruiz"]);
    assert_eq!(state.save, SaveState::Nothing);
    assert!(
        bench.graph.drafts().is_empty(),
        "nothing is made before it is written"
    );
    bench.write(compose, "Gladly");
    bench.saved(compose).await;
    let draft = bench.graph.drafts().remove(0);
    assert_eq!(
        draft.answers.as_deref(),
        Some("r"),
        "it stays in its conversation"
    );
    assert!(draft.html.contains("Gladly") && draft.html.contains("Shall we?"));
    assert!(!draft.html.contains("Exchange's own quote"));
    bench.send(WritingCommand::ReplyToSenderOnly { compose });
    let state = bench
        .state(compose, |state| state.kind == DraftKind::Reply)
        .await;
    assert_eq!(
        (labels(&state.to), state.cc.is_empty()),
        (vec!["Priya Raman".into()], true)
    );
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent();
    assert_eq!(
        (sent[0].to.clone(), sent[0].cc.len()),
        (vec!["priya@example.com".into()], 0)
    );
    bench.stop().await;
}

/// More lines than an editor can hold, with a word before and after them.
fn too_many_lines() -> String {
    format!("<pre>First{}Last</pre>", "\n".repeat(200_050))
}

#[tokio::test]
async fn a_quote_too_long_for_the_editor_goes_out_whole_until_it_is_changed() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", &too_many_lines(), &[], |_| {}).await;
    let start = Start::Answer {
        message,
        kind: AnswerKind::Reply,
    };
    let (compose, content) = bench.open(start).await;
    // The HTML goes out whole, but not the plain text beside it.
    let missing = Missing {
        quote: true,
        sent_quote: true,
        ..Missing::default()
    };
    assert_eq!(content.missing, missing);
    assert!(content.quote.contains("First") && !content.quote.contains("Last"));
    bench.write(compose, "Gladly");
    bench.saved(compose).await;
    let html = bench.graph.drafts().remove(0).html;
    assert!(html.contains("First") && html.contains("Last"));
    // Changed, it is what the editor had, and that a part is missing is known for good.
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Content {
        compose,
        body: "<p>Gladly</p>".to_owned(),
        signature: None,
        quote: Some("<p>First, shorter</p>".to_owned()),
    });
    bench
        .until("the shorter quote is saved", async || {
            let html = bench.graph.drafts().remove(0).html;
            html.contains("First, shorter") && !html.contains("Last")
        })
        .await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let Closed::Kept {
        draft: Some(draft), ..
    } = bench.closed(compose).await
    else {
        panic!("it was written");
    };
    let (compose, content) = bench.open(Start::Draft(draft)).await;
    assert!(content.quote.contains("First, shorter"));
    assert_eq!(content.missing, missing);
    // Without the quote nothing of it is missing.
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Content {
        compose,
        body: "<p>Gladly</p>".to_owned(),
        signature: None,
        quote: Some(String::new()),
    });
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    let (_, content) = bench.open(Start::Draft(draft)).await;
    assert_eq!(
        (content.quote.as_str(), content.missing),
        ("", Missing::default())
    );
    bench.stop().await;
}

/// An original over the sanitiser's limits: nobody has the rest, the quote goes out without it.
#[tokio::test]
async fn an_original_that_cannot_be_read_whole_is_known_to_go_out_shortened() {
    let mut bench = Bench::new().await;
    let html = format!("<p>First</p>{}<p>Last</p>", "<p>o</p>".repeat(100_001));
    let message = bench.received("r", &html, &[], |_| {}).await;
    let start = Start::Answer {
        message,
        kind: AnswerKind::Reply,
    };
    let (_, content) = bench.open(start).await;
    assert!(content.missing.quote && content.missing.sent_quote);
    bench.stop().await;
}

#[tokio::test]
async fn a_copy_of_a_draft_that_is_too_long_says_so_for_good() {
    let mut bench = Bench::new().await;
    bench.graph.put("d", &too_many_lines(), true, &[]);
    let message = bench.known("d", true, |message| message.draft = true).await;
    let (compose, content) = bench.open(Start::Message(message)).await;
    let missing = Missing {
        text: true,
        ..Missing::default()
    };
    assert_eq!((content.is_copy, content.missing), (true, missing));
    bench.write(compose, "First, shorter");
    bench.saved(compose).await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let Closed::Kept {
        draft: Some(draft), ..
    } = bench.closed(compose).await
    else {
        panic!("it was written");
    };
    // The one on the server is as it was, beside the copy.
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 2);
    assert!(drafts.iter().any(|mail| mail.html == too_many_lines()));
    let (_, content) = bench.open(Start::Draft(draft)).await;
    assert_eq!((content.is_copy, content.missing), (false, missing));
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_to_a_message_that_is_gone_goes_as_a_new_mail() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", "<p>Shall we?</p>", &[], |_| {}).await;
    let (compose, _) = bench
        .open(Start::Answer {
            message,
            kind: AnswerKind::Reply,
        })
        .await;
    bench.graph.elsewhere(std::collections::BTreeMap::clear);
    bench.write(compose, "Gladly");
    bench.saved(compose).await;
    let draft = bench.graph.drafts().remove(0);
    assert!(draft.answers.is_none() && draft.html.contains("Shall we?"));
    bench.stop().await;
}

#[tokio::test]
async fn a_forward_takes_the_files_along_but_not_those_taken_out() {
    let mut bench = Bench::new().await;
    let files: &[(&str, &[u8])] = &[("plan.pdf", b"the plan"), ("old.pdf", b"old one")];
    let message = bench.received("r", "<p>See both</p>", files, |_| {}).await;
    let (compose, _) = bench
        .open(Start::Answer {
            message,
            kind: AnswerKind::Forward,
        })
        .await;
    let state = bench.state(compose, |_| true).await;
    let old = state
        .files
        .iter()
        .find(|file| file.name.as_str() == "old.pdf")
        .unwrap()
        .id;
    bench.send(WritingCommand::RemoveFile { compose, file: old });
    bench.address(compose, "sam@example.com");
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent().remove(0);
    assert_eq!(sent.files.len(), 1);
    assert_eq!(
        (sent.files[0].name.as_str(), &*sent.files[0].bytes),
        ("plan.pdf", &b"the plan"[..])
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_draft_of_the_server_is_opened_changed_and_kept_whole() {
    let mut bench = Bench::new().await;
    bench
        .graph
        .put("d", "<p>Begun on the phone</p>", true, &[("a.txt", b"aaa")]);
    let message = bench.known("d", true, |message| message.draft = true).await;
    let (compose, content) = bench.open(Start::Message(message)).await;
    assert!(content.body.contains("Begun on the phone") && !content.is_copy);
    let state = bench.state(compose, |_| true).await;
    assert_eq!((state.subject.as_str(), state.files.len()), ("Plans", 1));
    bench.write(compose, "Ended here");
    bench
        .until("it is saved", async || {
            bench
                .graph
                .drafts()
                .iter()
                .any(|mail| mail.html.contains("Ended here"))
        })
        .await;
    let drafts = bench.graph.drafts();
    assert_eq!(
        (drafts.len(), drafts[0].id.as_str(), drafts[0].files.len()),
        (1, "d", 1)
    );
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    bench
        .until("the server's state is known", async || {
            let rows = bench.store.drafts().await.unwrap();
            rows[0].saved_revision == rows[0].revision
        })
        .await;
    // Changed on another device meanwhile, and nothing here is newer: that is what opens.
    bench.graph.elsewhere(|mails| {
        mails.get_mut("d").unwrap().html = "<p>And changed again</p>".into();
    });
    let (_, content) = bench.open(Start::Message(message)).await;
    assert!(
        content.body.contains("And changed again"),
        "{}",
        content.body
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_change_on_another_device_is_kept_beside_ours() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.elsewhere(|mails| {
        mails.values_mut().next().unwrap().html = "<p>theirs</p>".into();
    });
    bench.write(compose, "mine, longer");
    let notice = bench
        .notice(|notice| matches!(notice, Notice::ChangedElsewhere { .. }))
        .await;
    assert!(matches!(
        notice,
        Notice::ChangedElsewhere {
            still_draft: true,
            ..
        }
    ));
    // Ours is a draft of its own on this computer when it is told, and goes to the server after that.
    let row = bench.store.drafts().await.unwrap().remove(0);
    assert!(!row.dropped);
    ours_is_there(&bench).await;
    let mut texts: Vec<_> = bench
        .graph
        .drafts()
        .into_iter()
        .map(|mail| mail.html)
        .collect();
    texts.sort_by_key(|html| html.contains("mine"));
    assert_eq!(texts.len(), 2);
    assert!(texts[0].contains("theirs") && texts[1].contains("mine, longer"));
    // A new date alone is no change.
    bench.saved(compose).await;
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.html.push(' ');
        }
    });
    bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.html.pop();
        }
    });
    bench.write(compose, "mine, longer still");
    bench
        .until("it is saved", async || {
            bench
                .graph
                .drafts()
                .iter()
                .any(|mail| mail.html.contains("still"))
        })
        .await;
    assert_eq!(bench.graph.drafts().len(), 2);
    bench.stop().await;
}

/// Both versions are on the server.
async fn ours_is_there(bench: &Bench) {
    bench
        .until("ours is there, too", async || {
            bench.graph.drafts().len() == 2
        })
        .await;
}

/// A draft that another device changed too, as the notice says.
pub(super) async fn parted(bench: &mut Bench) -> (ComposeId, DraftId) {
    let compose = bench.written("mine").await;
    bench.saved(compose).await;
    bench.graph.elsewhere(|mails| {
        mails.values_mut().next().unwrap().html = "<p>theirs</p>".into();
    });
    bench.write(compose, "mine, longer");
    let notice = bench
        .notice(|notice| matches!(notice, Notice::ChangedElsewhere { .. }))
        .await;
    let Notice::ChangedElsewhere { draft, .. } = notice else {
        unreachable!()
    };
    ours_is_there(bench).await;
    (compose, draft)
}

#[tokio::test]
async fn the_version_of_another_device_opens_beside_ours() {
    let mut bench = Bench::new().await;
    let (_, draft) = parted(&mut bench).await;
    let (_, content) = bench.open(Start::OtherVersion(draft)).await;
    assert!(content.body.contains("theirs"), "{}", content.body);
    assert_eq!(bench.graph.drafts().len(), 2);
    bench.stop().await;
}

#[tokio::test]
async fn keeping_ours_deletes_the_version_of_another_device() {
    let mut bench = Bench::new().await;
    let (_, draft) = parted(&mut bench).await;
    bench.send(WritingCommand::DropOtherVersion { draft });
    bench
        .until("theirs is gone", async || {
            let drafts = bench.graph.drafts();
            drafts.len() == 1 && drafts[0].html.contains("mine")
        })
        .await;
    // It was chosen: there is nothing to open or to delete any more.
    let compose = bench.next_compose();
    let start = Start::OtherVersion(draft);
    bench.send(WritingCommand::Open { compose, start });
    let reason = bench
        .find(|event| match event {
            WritingEvent::NotOpened {
                compose: refused,
                problem,
            } if *refused == compose => Some(problem.reason),
            _ => None,
        })
        .await;
    assert_eq!(reason, ProblemReason::NotFound);
    bench.send(WritingCommand::DropOtherVersion { draft });
    bench.stop().await;
    assert_eq!(bench.graph.drafts().len(), 1);
}

#[tokio::test]
async fn a_draft_deleted_or_sent_elsewhere_is_saved_anew() {
    for deleted in [true, false] {
        let mut bench = Bench::new().await;
        let compose = bench.written("mine").await;
        bench.saved(compose).await;
        bench.graph.elsewhere(|mails| {
            if deleted {
                mails.clear();
            } else {
                mails.values_mut().next().unwrap().is_draft = false;
            }
        });
        bench.write(compose, "mine, longer");
        bench
            .until("it is saved", async || {
                bench
                    .graph
                    .drafts()
                    .iter()
                    .any(|mail| mail.html.contains("longer"))
            })
            .await;
        assert_eq!(bench.graph.drafts().len(), 1);
        bench.stop().await;
    }
}

#[tokio::test]
async fn offline_it_is_kept_here_and_saved_when_the_connection_is_back() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("on the train").await;
    bench
        .state(compose, |state| {
            matches!(state.save, SaveState::Local { .. })
        })
        .await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let how = bench.closed(compose).await;
    assert!(matches!(
        how,
        Closed::Kept {
            draft: Some(_),
            online: false
        }
    ));
    assert_eq!(bench.graph.asked(), Vec::<String>::new());
    bench.stop().await;
    bench.start();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(bench.graph.asked(), Vec::<String>::new());
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("the server has it", async || {
            bench.graph.drafts().len() == 1
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn a_sign_in_that_is_needed_is_reported_and_waited_for() {
    let mut bench = Bench::new().await;
    bench.tokens().problem(Some(TokenProblem::SignInAgain));
    let compose = bench.written("later").await;
    bench
        .state(compose, |state| matches!(state.save, SaveState::Warning(_)))
        .await;
    assert_eq!(*bench.tokens().refused.lock().unwrap(), 1);
    let draft = bench.sends(compose).await;
    let message = bench.outbox(|state| *state == OutboxState::SignIn).await;
    assert!(message.needs_you() && message.draft == draft);
    let account = bench.account();
    bench
        .mailboxes
        .send_replace(vec![(account, Tokens::default())]);
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn another_account_takes_the_mail_with_its_files_and_leaves_nothing() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    let compose = bench.written("from whom?").await;
    bench.attach(compose, "a.txt", b"aaa");
    bench.saved(compose).await;
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let state = bench.state(compose, |state| state.account == second).await;
    bench
        .until("only the new one is left", async || {
            let mails = bench.graph.mails();
            mails.len() == 2 && mails[0].is_gone && mails[1].files.len() == 1
        })
        .await;
    assert_eq!(bench.graph.mails()[1].files[0].bytes, b"aaa");
    // The account goes: its mail goes on with the one that is left.
    let first = bench.account();
    bench.mailboxes.send_modify(|all| all.truncate(1));
    bench.state(compose, |state| state.account == first).await;
    // And with none it is closed, and kept.
    bench.mailboxes.send_replace(Vec::new());
    assert_eq!(bench.closed(compose).await, Closed::NoAccount);
    let (_, body) = bench
        .store
        .whole_draft(state.draft.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(body.contains("from whom?"));
    let compose = bench.next_compose();
    bench.send(WritingCommand::Open {
        compose,
        start: Start::New { account: None },
    });
    bench
        .find(|event| matches!(event, WritingEvent::NotOpened { .. }).then_some(()))
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn what_is_thrown_away_comes_back_until_the_time_is_over() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.config.undo_discard = Duration::from_secs(3600);
    bench.start();
    let compose = bench.written("no").await;
    bench.saved(compose).await;
    bench.send(WritingCommand::Discard { compose });
    let Closed::Discarded(draft) = bench.closed(compose).await else {
        panic!("not discarded");
    };
    assert_eq!(bench.graph.drafts().len(), 1, "the server is not told yet");
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    assert!(bench.content(compose).await.body.contains("no"));
    // It is a draft like any other again: ending my-mail does not throw it away.
    bench.stop().await;
    assert_eq!(bench.graph.drafts().len(), 1);
    bench.config.undo_discard = Duration::from_millis(50);
    bench.start();
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    bench.send(WritingCommand::Discard { compose });
    bench.closed(compose).await;
    bench
        .until("it is gone on both sides", async || {
            bench.graph.drafts().is_empty() && bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    let compose = bench.next_compose();
    bench.send(WritingCommand::UndoDiscard {
        draft,
        compose: Some(compose),
    });
    bench
        .find(|event| matches!(event, WritingEvent::NotOpened { .. }).then_some(()))
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn a_disk_that_refuses_the_text_never_closes_its_window() {
    let mut bench = Bench::new().await;
    let compose = bench.written("only here").await;
    // Nothing can be written from now on.
    bench.store.clone().close().await.unwrap();
    bench.write(compose, "only here, and more");
    bench
        .state(compose, |state| matches!(state.save, SaveState::Error(_)))
        .await;
    // It is not sent either: nothing goes out that is not written down.
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let blocker = bench
        .find(|event| match event {
            WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
            _ => None,
        })
        .await;
    assert!(matches!(blocker, SendBlocker::NotKept(_)));
    bench.network.send_replace(Connectivity::Offline);
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench
        .find(|event| matches!(event, WritingEvent::CannotKeep { .. }).then_some(()))
        .await;
    // Microsoft keeps it when it can be reached.
    bench.network.send_replace(Connectivity::Online);
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let how = bench.closed(compose).await;
    assert_eq!(
        how,
        Closed::Kept {
            draft: None,
            online: true
        }
    );
    assert!(
        bench
            .graph
            .drafts()
            .iter()
            .any(|mail| mail.html.contains("only here, and more"))
    );
    assert!(bench.graph.sent().is_empty());

    let compose = bench.open_new().await;
    bench.write(compose, "lost");
    bench.send(WritingCommand::Close {
        compose,
        lose: true,
    });
    assert_eq!(bench.closed(compose).await, Closed::Lost);
    bench.stop().await;
}

#[tokio::test]
async fn files_are_copied_uploaded_and_taken_out() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.attach(compose, "a.txt", b"aaa");
    bench.attach(compose, "empty.txt", b"");
    bench.send(WritingCommand::AttachFiles {
        compose,
        files: vec![
            bench.dir.path().join("missing"),
            bench.dir.path().to_owned(),
        ],
        in_text: false,
    });
    let state = bench
        .state(compose, |state| {
            let progress = |wanted: &FileProgress| {
                state
                    .files
                    .iter()
                    .filter(|file| file.progress == *wanted)
                    .count()
            };
            progress(&FileProgress::Ready) == 2
                && progress(&FileProgress::Failed(FileFault::Unreadable)) == 2
        })
        .await;
    // One that is attached later comes last, whatever became of those before it.
    bench.attach(compose, "later.txt", b"later");
    let later = bench
        .state(compose, |state| {
            state.files.len() == 5
                && state.files.iter().any(|file| {
                    file.name.as_str() == "later.txt" && file.progress == FileProgress::Ready
                })
        })
        .await;
    let names = |state: &DraftState| -> Vec<String> {
        let names = state.files.iter().map(|file| file.name.as_str().to_owned());
        names.collect()
    };
    let mut expected = names(&state);
    assert_eq!(expected[..2], ["a.txt", "empty.txt"]);
    expected.push("later.txt".to_owned());
    assert_eq!(names(&later), expected);
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: later.files[4].id,
    });
    // The file here may change or go: what was attached is what is sent.
    std::fs::remove_file(bench.dir.path().join("a.txt")).unwrap();
    bench.address(compose, "sam@example.com");
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let blocker = bench
        .find(|event| match event {
            WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
            _ => None,
        })
        .await;
    let failed: Vec<i64> = state
        .files
        .iter()
        .filter(|file| matches!(file.progress, FileProgress::Failed(_)))
        .map(|file| file.id)
        .collect();
    assert_eq!(blocker, SendBlocker::File { file: failed[0] });
    for file in failed {
        bench.send(WritingCommand::RemoveFile { compose, file });
    }
    let empty = state.files.iter().find(|file| file.size == 0).unwrap().id;
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: empty,
    });
    bench.state(compose, |state| state.files.len() == 1).await;
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    let Closed::Sending(draft) = bench.closed(compose).await else {
        panic!("not sent");
    };
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent().remove(0);
    assert_eq!((sent.files.len(), &*sent.files[0].bytes), (1, &b"aaa"[..]));
    // "Sent" is told first, then all of it is taken out.
    bench
        .until("the copies go with the message", async || {
            let copies = std::fs::read_dir(bench.dir.path().join("data/drafts")).unwrap();
            copies.count() == 0
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn a_large_file_can_be_stopped_and_one_that_is_refused_tried_again() {
    let mut bench = Bench::new().await;
    let large = vec![7_u8; 7 * 1024 * 1024];
    bench.graph.fail("PUT", Fault::Silent);
    let compose = bench.open_new().await;
    bench.attach(compose, "large.bin", &large);
    bench.graph.struck("PUT").await;
    let state = bench
        .state(compose, |state| {
            matches!(state.files.first(), Some(file) if matches!(file.progress, FileProgress::Uploading { .. }))
        })
        .await;
    assert!(matches!(
        state.save,
        SaveState::Saved { uploading: 1, .. } | SaveState::Saving
    ));
    bench.send(WritingCommand::RemoveFile {
        compose,
        file: state.files[0].id,
    });
    bench.state(compose, |state| state.files.is_empty()).await;
    bench
        .until("the server has none either", async || {
            let rows = bench.store.drafts().await.unwrap();
            rows[0].files.is_empty() && bench.graph.drafts()[0].files.is_empty()
        })
        .await;

    bench.graph.fail(
        "createUploadSession",
        Fault::Refused(413, "ErrorMessageSizeExceeded"),
    );
    bench.attach(compose, "large.bin", &large);
    let state = bench
        .state(compose, |state| {
            matches!(state.files.first(), Some(file) if matches!(file.progress, FileProgress::Failed(_)))
        })
        .await;
    assert_eq!(
        state.files[0].progress,
        FileProgress::Failed(FileFault::TooLarge)
    );
    bench.send(WritingCommand::TryFileAgain {
        compose,
        file: state.files[0].id,
    });
    bench
        .state(compose, |state| {
            state.files[0].progress == FileProgress::Ready
        })
        .await;
    assert_eq!(bench.graph.drafts()[0].files[0].bytes, large);
    bench.stop().await;
}

#[tokio::test]
async fn pictures_go_into_the_text_and_only_those_that_stay_are_sent() {
    let mut bench = Bench::new().await;
    let compose = bench.open_new().await;
    bench.send(WritingCommand::AttachPicture {
        compose,
        bytes: b"no picture".to_vec(),
    });
    bench
        .find(|event| matches!(event, WritingEvent::PictureRefused { .. }).then_some(()))
        .await;
    let mut names = Vec::new();
    for _ in 0..2 {
        bench.send(WritingCommand::AttachPicture {
            compose,
            bytes: PNG.to_vec(),
        });
        names.push(
            bench
                .find(|event| match event {
                    WritingEvent::Picture {
                        content_id,
                        place: true,
                        ..
                    } => Some(content_id.clone()),
                    _ => None,
                })
                .await,
        );
    }
    let shown = picture_name(&my_mail_compose::PictureSource::Inline(names[0].clone()));
    bench.send(WritingCommand::Edited { compose });
    bench.send(WritingCommand::Content {
        compose,
        body: format!("<p>Look: <img src=\"{shown}\"></p>"),
        signature: None,
        quote: None,
    });
    let state = bench.saved(compose).await;
    assert!(state.files.is_empty(), "pictures of the text are no files");
    bench.address(compose, "sam@example.com");
    bench.subject(compose, "Look");
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent().remove(0);
    let ids: Vec<_> = sent
        .files
        .iter()
        .map(|file| file.content_id.clone().unwrap())
        .collect();
    assert_eq!(ids, [names[0].clone()]);
    assert!(
        sent.html.contains(&format!("cid:{}", names[0])),
        "{}",
        sent.html
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_picture_can_go_as_a_file() {
    let mut bench = Bench::new().await;
    let compose = bench.written("see the file").await;
    bench.send(WritingCommand::AttachPicture {
        compose,
        bytes: PNG.to_vec(),
    });
    let content_id = bench
        .find(|event| match event {
            WritingEvent::Picture { content_id, .. } => Some(content_id.clone()),
            _ => None,
        })
        .await;
    bench.send(WritingCommand::PictureAsFile {
        compose,
        content_id,
    });
    bench.state(compose, |state| state.files.len() == 1).await;
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent().remove(0);
    assert_eq!(
        (sent.files.len(), sent.files[0].content_id.as_ref()),
        (1, None)
    );
    assert_eq!(sent.files[0].bytes, PNG);
    bench.stop().await;
}

#[tokio::test]
async fn signatures_follow_the_account_until_the_user_chooses() {
    let mut bench = Bench::new().await;
    let second = bench.second_account().await;
    let first = bench.account();
    bench.send(WritingCommand::QuerySignatures);
    for name in ["Work", "Home"] {
        bench.send(WritingCommand::AddSignature { name: name.into() });
    }
    let all = async |bench: &mut Bench, wanted: &dyn Fn(&Signatures) -> bool| {
        bench
            .find(|event| match event {
                WritingEvent::Signatures(all) if wanted(all) => Some(all.clone()),
                _ => None,
            })
            .await
    };
    let two = all(&mut bench, &|all| all.all.len() == 2).await;
    let (work, home) = (two.all[0].id, two.all[1].id);
    for (signature, text) in [(work, "Mara, Example Ltd"), (home, "Mara")] {
        let html = format!("<p>{text}</p>");
        bench.send(WritingCommand::ChangeSignature { signature, html });
    }
    for (account, signature) in [(first, work), (second, home)] {
        let signature = Some(signature);
        bench.send(WritingCommand::ChooseSignature {
            account,
            replies: false,
            signature,
        });
    }
    all(&mut bench, &|all| {
        all.choices.iter().all(|one| one.for_new.is_some())
    })
    .await;

    let (compose, content) = bench
        .open(Start::New {
            account: Some(first),
        })
        .await;
    assert!(content.signature.contains("Example Ltd"));
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let state = bench.state(compose, |state| state.account == second).await;
    assert_eq!(
        (state.signature, state.draft),
        (ShownSignature::Kept(home), None)
    );
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    assert_eq!(
        bench.closed(compose).await,
        Closed::Nothing,
        "a signature is nothing written"
    );

    let (compose, _) = bench
        .open(Start::New {
            account: Some(first),
        })
        .await;
    bench.send(WritingCommand::SetSignature {
        compose,
        signature: None,
    });
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let state = bench.state(compose, |state| state.account == second).await;
    assert_eq!(state.signature, ShownSignature::None, "taken out stays out");

    // What an account starts replies with goes under a forward too.
    let message = bench.received("f", "<p>See this</p>", &[], |_| {}).await;
    bench.send(WritingCommand::ChooseSignature {
        account: first,
        replies: true,
        signature: Some(home),
    });
    let (compose, _) = bench
        .open(Start::Answer {
            message,
            kind: AnswerKind::Forward,
        })
        .await;
    let state = bench.state(compose, |_| true).await;
    assert_eq!(state.signature, ShownSignature::Kept(home));

    bench.send(WritingCommand::RemoveSignature { signature: work });
    let left = all(&mut bench, &|all| all.all.len() == 1).await;
    assert_eq!(left.choices[0].for_new, None);
    bench.send(WritingCommand::UndoRemoveSignature);
    let back = all(&mut bench, &|all| all.all.len() == 2).await;
    assert_eq!(
        (back.all[0].id, back.choices[0].for_new),
        (work, Some(work))
    );
    bench.stop().await;
}

#[tokio::test]
async fn words_about_a_file_are_marked_until_there_is_one() {
    let mut bench = Bench::new().await;
    let compose = bench.written("The plan is attached.").await;
    let mention = async |bench: &mut Bench| {
        bench
            .find(|event| match event {
                WritingEvent::Mention { words, .. } => Some(words.clone()),
                _ => None,
            })
            .await
    };
    assert_eq!(mention(&mut bench).await.as_deref(), Some("attached"));
    bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    let question = bench
        .find(|event| match event {
            WritingEvent::Asked { question, .. } => Some(*question),
            _ => None,
        })
        .await;
    assert_eq!(question, Question::Files);
    bench.attach(compose, "plan.txt", b"plan");
    assert_eq!(mention(&mut bench).await, None);
    // Pressed while the file is still copied: it waits for that.
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn people_of_the_users_mail_are_suggested() {
    let mut bench = Bench::new().await;
    bench.received("r", "<p>x</p>", &[], |_| {}).await;
    let compose = bench.open_new().await;
    let suggested = async |bench: &mut Bench, text: &str| {
        let text = text.to_owned();
        bench.send(WritingCommand::Suggest {
            compose,
            field: Field::To,
            text,
        });
        bench
            .find(|event| match event {
                WritingEvent::Suggestions { whom, .. } => {
                    Some(whom.people().cloned().collect::<Vec<_>>())
                }
                _ => None,
            })
            .await
    };
    let found = suggested(&mut bench, "pri").await;
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].person.label(), &found[0].name_marks),
        ("Priya Raman", &vec![(0, 3)])
    );
    bench.address(compose, "priya@example.com");
    assert!(
        suggested(&mut bench, "pri").await.is_empty(),
        "she is there already"
    );
    bench.stop().await;
}

/// An event has no draft of a mail behind it.
#[tokio::test]
async fn people_are_found_without_a_mail() {
    let mut bench = Bench::new().await;
    bench.received("r", "<p>x</p>", &[], |_| {}).await;
    let mut numbers = 0;
    let mut found = async |bench: &mut Bench, text: &str, there: &[&str]| {
        numbers += 1;
        let asked = numbers;
        bench.send(WritingCommand::FindPeople {
            request: asked,
            text: text.to_owned(),
            there: there.iter().map(|one| one.parse().unwrap()).collect(),
        });
        bench
            .find(|event| match event {
                WritingEvent::PeopleFound { request, whom } if *request == asked => {
                    Some(whom.people().cloned().collect::<Vec<_>>())
                }
                _ => None,
            })
            .await
    };
    let people = found(&mut bench, "pri", &[]).await;
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].person.label(), "Priya Raman");
    assert_eq!(people[0].name_marks, [(0, 3)]);
    let there = found(&mut bench, "pri", &["PRIYA@example.com"]).await;
    assert!(there.is_empty(), "she is there already");
    assert_eq!(
        found(&mut bench, "nobody", &[]).await,
        [] as [crate::writing::view::Suggestion; 0]
    );
    bench.stop().await;
}

#[test]
fn what_is_typed_is_split_at_the_last_whole_entry() {
    for (text, taken, left) in [
        ("sam", "", "sam"),
        ("sam@example.com,", "sam@example.com,", ""),
        ("a@example.com; b@exa", "a@example.com;", "b@exa"),
        ("\"Weber, Ma", "", "\"Weber, Ma"),
        (
            "Weber, Mara <m@example.com>",
            "Weber, Mara <m@example.com>",
            "",
        ),
        ("Mara <m@example.com", "", "Mara <m@example.com"),
        (",", "", ","),
        (
            "a@example.com, \"Weber, Ma",
            "a@example.com,",
            "\"Weber, Ma",
        ),
        (
            "a@example.com\nb@example.com\n",
            "a@example.com\nb@example.com\n",
            "",
        ),
        ("", "", ""),
    ] {
        assert_eq!(
            split_recipients(text),
            (taken.to_owned(), left.to_owned()),
            "{text}"
        );
    }
}
