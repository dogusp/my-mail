//! Which answer of the server proves what (ARCHITECTURE §9.12): every row of that table, with the requests
//! that get no answer, those that are turned away, and somebody else's changes right between them.

use std::sync::Arc;
use std::time::Duration;

use my_mail_store::{BodyKind, KeptBody};

use super::super::hub::is_as_read;
use super::super::*;
use super::elsewhere::{
    change, is_changed_elsewhere, late, names, ours_went_and_theirs_stays, server_has_it,
    shown_is_sent, unused,
};
use super::support::{Bench, Fault, Mail};

const BUSY: Fault = Fault::Refused(429, "TooManyRequests");

/// The same change, and the message goes out.
fn change_and_send(mail: &mut Mail) {
    change(mail);
    mail.is_draft = false;
}

fn send(mail: &mut Mail) {
    mail.is_draft = false;
}

/// A mail that the server has, open.
async fn saved(bench: &mut Bench, text: &str) -> ComposeId {
    let compose = bench.written(text).await;
    bench.saved(compose).await;
    compose
}

async fn outcome(bench: &mut Bench) -> Notice {
    bench
        .notice(|told| {
            matches!(
                told,
                Notice::Sent { .. } | Notice::AlreadySent { .. } | Notice::Failed { .. }
            )
        })
        .await
}

fn texts(bench: &Bench) -> Vec<String> {
    let drafts = bench.graph.drafts();
    drafts.into_iter().map(|mail| mail.html).collect()
}

// ----- PATCH -----

/// The answer says how our write left the draft; a look that comes later may show somebody else's.
#[tokio::test]
async fn a_change_between_our_write_and_our_look_does_not_go_out() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "first").await;
    bench.graph.after("PATCH", change);
    bench.write(compose, "mine");
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

/// Written, and stopped before the answer was here: what the server has is ours.
#[tokio::test]
async fn stopped_while_the_text_is_written_there_is_one_draft() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "mine").await;
    bench.graph.fail("PATCH", Fault::DoneAndSilent);
    bench.write(compose, "mine, longer");
    bench.graph.struck("PATCH").await;
    bench.kill().await;
    bench.start();
    let draft = bench.store.drafts().await.unwrap()[0].id;
    server_has_it(&bench, draft).await;
    let texts = texts(&bench);
    assert_eq!(texts.len(), 1, "nobody else wrote anything");
    assert!(texts[0].contains("mine, longer"));
}

/// The same, and another device wrote on it before the next start.
#[tokio::test]
async fn a_change_after_a_write_without_an_answer_is_still_theirs() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "first").await;
    bench.graph.fail("PATCH", Fault::DoneAndSilent);
    bench.write(compose, "mine");
    bench.graph.struck("PATCH").await;
    bench.kill().await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    bench.start();
    bench.notice(is_changed_elsewhere).await;
    let draft = bench.store.drafts().await.unwrap()[0].id;
    server_has_it(&bench, draft).await;
    let texts = texts(&bench);
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts.iter().any(|text| text.contains("mine")));
    assert!(texts.iter().any(|text| text.contains("theirs")));
}

/// A write that seemed lost arrives after a newer one was confirmed: these are words of ours too.
#[tokio::test]
async fn a_write_that_arrives_late_is_not_somebody_elses() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    // Long enough for the second words to be there before the first are tried again.
    bench.config.pauses = [Duration::from_millis(1500); 4];
    bench.start();
    let compose = saved(&mut bench, "zero").await;
    bench.graph.fail("PATCH", Fault::NotDone);
    bench.write(compose, "the first words");
    bench
        .until("it was tried", async || bench.graph.count("PATCH") == 1)
        .await;
    bench.write(compose, "the second words");
    let has = |text: &'static str| {
        let graph = bench.graph.clone();
        move || graph.drafts().iter().any(|mail| mail.html.contains(text))
    };
    let second = has("the second words");
    bench.until("it is there", async || second()).await;
    let draft = bench.store.drafts().await.unwrap()[0].id;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        mail.html = "<p>the first words</p>".into();
    });
    bench.write(compose, "the third words");
    let third = has("the third words");
    bench.until("it is there", async || third()).await;
    server_has_it(&bench, draft).await;
    assert_eq!(texts(&bench).len(), 1);
}

/// The look after our write fails, and then another device changes the draft: that is not overwritten.
#[tokio::test]
async fn a_look_that_failed_does_not_make_the_next_change_ours() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "first").await;
    let draft = bench.store.drafts().await.unwrap()[0].id;
    let id = bench.graph.mails()[0].id.clone();
    let look = format!("GET /messages/{id}");
    bench.graph.fail_after("PATCH", &look, Fault::NotDone);
    bench.write(compose, "mine");
    server_has_it(&bench, draft).await;
    bench
        .until("the look failed", async || {
            let asked = bench.graph.asked();
            let patch = asked.iter().position(|line| line.contains("PATCH"));
            let after = patch.map_or(&[][..], |at| &asked[at..]);
            after.iter().filter(|line| **line == look).count() >= 2
        })
        .await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(change));
    bench.write(compose, "mine, longer");
    bench.notice(is_changed_elsewhere).await;
    server_has_it(&bench, draft).await;
    let texts = texts(&bench);
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts.iter().any(|text| text.contains("theirs")));
}

/// Turned away or failed, the text is not written again before the draft was compared once more.
#[tokio::test]
async fn a_change_while_the_text_waits_to_be_written_is_not_written_over() {
    for fault in [BUSY, Fault::NotDone] {
        let mut bench = Bench::new().await;
        let compose = saved(&mut bench, "first").await;
        bench.graph.fail("PATCH", fault);
        bench.graph.after("PATCH", change);
        bench.write(compose, "mine");
        let draft = bench.sends(compose).await;
        bench.notice(|told| *told == Notice::Sent { draft }).await;
        ours_went_and_theirs_stays(&bench);
    }
}

// ----- POST -----

/// The draft was made, nobody said so, and it was changed before it was found again.
#[tokio::test]
async fn a_new_draft_without_an_answer_that_was_changed_is_theirs() {
    let mut bench = Bench::new().await;
    bench.graph.fail("POST /messages", Fault::Lost);
    bench.graph.after("POST /messages", change);
    let compose = bench.written("mine").await;
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

// ----- /send -----

/// Turned away, a message is not out, and what is there is looked at again before the next attempt.
#[tokio::test]
async fn a_change_while_the_server_makes_us_wait_does_not_go_out() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "mine").await;
    bench.graph.fail("/send", BUSY);
    bench.graph.after("/send", change);
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    ours_went_and_theirs_stays(&bench);
}

/// The message is out with other words than ours, by whichever attempt: ours are kept.
#[tokio::test]
async fn other_words_that_went_out_are_not_ours() {
    for fault in [BUSY, Fault::NotDone] {
        let mut bench = Bench::new().await;
        let compose = saved(&mut bench, "mine").await;
        bench.graph.fail("/send", fault);
        bench.graph.after("/send", change_and_send);
        let draft = bench.sends(compose).await;
        let told = outcome(&mut bench).await;
        assert!(matches!(told, Notice::AlreadySent { .. }), "{told:?}");
        let (_, body) = bench.store.whole_draft(draft).await.unwrap().unwrap();
        assert!(body.contains("mine"));
        assert!(bench.graph.sent().is_empty(), "nothing went from here");
    }
}

/// With our words it is the attempt without an answer that arrived. One that was turned away sent nothing:
/// then another device did, and the user hears of it.
#[tokio::test]
async fn our_words_that_went_out_are_ours_only_after_an_attempt_without_an_answer() {
    for (fault, is_ours) in [(Fault::NotDone, true), (BUSY, false)] {
        let mut bench = Bench::new().await;
        let compose = saved(&mut bench, "mine").await;
        bench.graph.fail("/send", fault);
        bench.graph.after("/send", send);
        let draft = bench.sends(compose).await;
        let told = outcome(&mut bench).await;
        assert_eq!(told == Notice::Sent { draft }, is_ours, "{told:?}");
        assert_eq!(matches!(told, Notice::AlreadySent { .. }), !is_ours);
        let row = bench.store.draft(draft).await.unwrap();
        assert_eq!(row.is_none(), is_ours);
    }
}

// ----- Move -----

/// A draft that was thrown away is looked at again before the second attempt: it is a sent message now.
#[tokio::test]
async fn a_message_sent_while_it_is_thrown_away_is_left_alone() {
    let mut bench = Bench::new().await;
    let compose = saved(&mut bench, "mine").await;
    bench.graph.fail("/move", BUSY);
    bench.graph.after("/move", send);
    bench.send(WritingCommand::Discard { compose });
    bench
        .until("it was tried", async || bench.graph.count("/move") == 1)
        .await;
    bench
        .until("it is done with", async || {
            bench.store.drafts().await.unwrap().is_empty()
        })
        .await;
    let mails = bench.graph.mails();
    assert!(!mails[0].is_draft && !mails[0].is_deleted);
}

// ----- Files -----

/// A file of the same name and size with other content is not ours, wherever it comes from.
#[tokio::test]
async fn a_file_that_only_looks_like_ours_is_kept() {
    let mut bench = Bench::new().await;
    bench
        .settings
        .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    let draft = bench.sends(compose).await;
    server_has_it(&bench, draft).await;
    bench.graph.elsewhere(|mails| {
        let mail = mails.values_mut().next().unwrap();
        mail.files.push(late(b"other"));
    });
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    let sent = bench.graph.sent();
    assert_eq!(sent[0].files.len(), 1);
    assert_eq!(sent[0].files[0].bytes, b"notes");
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 1, "theirs is still a draft");
    assert!(drafts[0].files.iter().any(|file| file.bytes == b"other"));
}

/// The upload's answer names the attachment by an id the list does not have.
#[tokio::test]
async fn a_large_file_whose_id_comes_in_another_form_goes_once() {
    let mut bench = Bench::new().await;
    bench.graph.strange_ids();
    let compose = bench.written("mine").await;
    bench.attach(compose, "large.bin", &vec![1_u8; 5 * 1024 * 1024]);
    let draft = bench.sends(compose).await;
    let told = outcome(&mut bench).await;
    assert_eq!(told, Notice::Sent { draft });
    assert_eq!(bench.graph.sent()[0].files.len(), 1);
    assert_eq!(texts(&bench), Vec::<String>::new(), "no draft is left");
}

/// The message was read before my-mail listed the files Microsoft does not count.
#[tokio::test]
async fn a_forward_of_a_message_that_was_read_loses_no_file() {
    let mut bench = Bench::new().await;
    let message = bench.received("r", "<p>See</p>", &[], |_| {}).await;
    bench
        .graph
        .elsewhere(|mails| mails.get_mut("r").unwrap().files.push(unused()));
    let known = bench.store.message_to_read(message).await.unwrap().unwrap();
    let body = KeptBody {
        kind: BodyKind::Html,
        content: "<p>See</p>".into(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    };
    bench
        .store
        .keep_body(message, known.revision, Arc::new(body))
        .await
        .unwrap();
    let kind = AnswerKind::Forward;
    let (compose, _) = bench.open(Start::Answer { message, kind }).await;
    let shown = names(&bench.state(compose, |_| true).await);
    assert_eq!(shown, ["contract.pdf"]);
    bench.address(compose, "sam@example.com");
    shown_is_sent(&mut bench, compose, &shown).await;
}

// ----- An opening that began before -----

/// What happens to the draft while another opening of it waits for the server.
#[derive(Debug, Clone, Copy)]
enum Meanwhile {
    Written,
    Held,
    FileTakenOut,
    FileAdded,
}

#[tokio::test]
async fn an_opening_shows_what_was_done_since_it_began() {
    use Meanwhile::{FileAdded, FileTakenOut, Held, Written};
    for what in [Written, Held, FileTakenOut, FileAdded] {
        let mut bench = Bench::new().await;
        let compose = bench.written("first words").await;
        bench.attach(compose, "a.txt", b"notes");
        let state = bench.saved(compose).await;
        let draft = state.draft.unwrap();
        server_has_it(&bench, draft).await;
        // Nothing else is asked for when the opening is held.
        bench
            .until("the file is there", async || {
                let row = bench.store.draft(draft).await.unwrap().unwrap();
                row.files.iter().any(|file| file.server_id.is_some())
            })
            .await;
        close(&mut bench, compose).await;
        let id = bench.graph.mails()[0].id.clone();
        let message = bench.known(&id, true, |known| known.draft = true).await;

        let gate = bench.tokens().hold_next();
        let first = bench.next_compose();
        bench.send(WritingCommand::Open {
            compose: first,
            start: Start::Message(message),
        });
        gate.reached().await;
        let (second, _) = bench.open(Start::Draft(draft)).await;
        match what {
            Written => {
                bench.write(second, "second words");
                close(&mut bench, second).await;
            }
            Held => {
                bench
                    .settings
                    .send_modify(|settings| settings.undo_send = UndoWindow::Seconds5);
                bench.write(second, "second words");
                bench.sends(second).await;
            }
            FileTakenOut => {
                let file = bench.state(second, |_| true).await.files[0].id;
                bench.send(WritingCommand::RemoveFile {
                    compose: second,
                    file,
                });
                bench.state(second, |state| state.files.is_empty()).await;
                close(&mut bench, second).await;
            }
            FileAdded => {
                bench.attach(second, "b.txt", b"more");
                bench
                    .state(second, |state| {
                        state.files.len() == 2 && state.files.iter().all(|file| file.id > 0)
                    })
                    .await;
                close(&mut bench, second).await;
            }
        }
        gate.open();
        let content = bench.content(first).await;
        let has_second = matches!(what, Written | Held);
        assert_eq!(
            content.body.contains("second words"),
            has_second,
            "{what:?}"
        );
        let shown = names(&bench.state(first, |_| true).await);
        let row = bench.store.draft(draft).await.unwrap().unwrap();
        let there = row.files.iter().filter(|file| !file.dropped);
        let there: Vec<_> = there.map(|file| file.name.as_str().to_owned()).collect();
        assert_eq!(shown, there, "{what:?}");
        let expected = match what {
            FileTakenOut => 0,
            FileAdded => 2,
            Written | Held => 1,
        };
        assert_eq!(shown.len(), expected, "{what:?}");
        assert!(bench.graph.sent().is_empty(), "{what:?}");
    }
}

/// The moment between the reading and its arrival cannot be held from outside, so what decides then is asked
/// itself.
#[tokio::test]
async fn an_opening_is_read_again_when_the_text_or_a_file_changed() {
    let mut bench = Bench::new().await;
    let compose = bench.written("first words").await;
    bench.attach(compose, "a.txt", b"notes");
    let state = bench.saved(compose).await;
    let draft = state.draft.unwrap();
    let read = bench.store.draft(draft).await.unwrap().unwrap();
    assert_eq!(read.files.len(), 1);
    assert!(is_as_read(&read, &read.clone()));

    let mut written = read.clone();
    written.revision += 1;
    let mut taken_out = read.clone();
    taken_out.files[0].dropped = true;
    let mut gone = read.clone();
    gone.files.clear();
    let mut added = read.clone();
    added.files.extend(read.files.clone());
    added.files[1].id += 1;
    for now in [written, taken_out, gone, added] {
        assert!(!is_as_read(&read, &now), "{now:?}");
    }
    // That it reached the server changes nothing of what is shown.
    let mut uploaded = read.clone();
    uploaded.files[0].server_id = Some("elsewhere".parse().unwrap());
    assert!(is_as_read(&read, &uploaded));
}

async fn close(bench: &mut Bench, compose: ComposeId) {
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
}

/// Two files of one name and one content are two files when both were here.
#[tokio::test]
async fn the_same_file_attached_twice_goes_twice() {
    let mut bench = Bench::new().await;
    let compose = bench.written("mine").await;
    bench.attach(compose, "a.txt", b"notes");
    bench.saved(compose).await;
    bench.attach(compose, "a.txt", b"notes");
    bench
        .state(compose, |state| {
            state.files.len() == 2 && matches!(state.save, SaveState::Saved { uploading: 0, .. })
        })
        .await;
    let draft = bench.sends(compose).await;
    bench.notice(|told| *told == Notice::Sent { draft }).await;
    assert_eq!(bench.graph.sent()[0].files.len(), 2);
}
