//! Ways on which something that was to be encrypted could have become readable: an error, a restart, another account, a copy that was
//! left behind, a subject that stands only inside. Each was found by a review.

use std::sync::Arc;

use my_mail_compose::AnswerKind;
use my_mail_model::{MessageProtection, Subject};
use my_mail_store::{KeyKind, OpenedNote};
use my_mail_sync::Connectivity;

use super::super::*;
use super::google::Google;
use super::locks;
use super::office::Office;
use super::protected::{
    FILE, MOMENT, SAM, WORDS, answers, blocked, encrypted, has_file, has_nothing, inside, keeps,
    kept_here, nothing_on_disk, nothing_there, opened, protect, secret,
};
use super::support::{Bench, Fault, Gate, Graph};
use super::world::World;
use crate::protection::NotProtected;

const PASSING: locks::Fails = || NotProtected::Passing;
const PRIYA: &str = "priya@example.com";
const REAL: &str = "Offer for the takeover";
/// What of it must not be found outside.
const TELLING: &str = "takeover";

fn is_encrypted(state: &DraftState) -> bool {
    state.protection.wanted == MailProtection::Encrypted
}

fn is_for_everybody(state: &DraftState) -> bool {
    matches!(state.protection.bar, ProtectionBar::Everybody { .. })
}

/// Every readable message that was ever at Microsoft for this draft is gone from there for good.
async fn is_erased(bench: &Bench, how_many: usize) {
    let is_so = async || {
        let mails = bench.graph.mails();
        let readable: Vec<_> = mails.iter().filter(|mail| inside(mail).is_none()).collect();
        readable.len() == how_many && readable.iter().all(|mail| mail.is_gone)
    };
    bench
        .until("nothing readable is there any more", is_so)
        .await;
    assert_eq!(bench.graph.count("/move"), 0, "it is not in Deleted Items");
}

// ----- What a draft leaves behind -----

/// "Sign only" already takes the draft from the server, and "Encrypt" comes after that.
#[tokio::test]
async fn signed_first_and_encrypted_then_nothing_readable_stays_there() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    bench.saved(compose).await;
    for _ in 0..3 {
        let busy = Fault::Refused(503, "Busy");
        bench.graph.fail("permanentDelete", busy);
    }
    protect(&bench, compose, MailProtection::Signed);
    let is_tried = async || bench.graph.count("permanentDelete") > 0;
    bench.until("it is tried", is_tried).await;
    protect(&bench, compose, MailProtection::Encrypted);
    // As long as it is there the user is told.
    let is_told = |state: &DraftState| state.protection.bar == ProtectionBar::ReadableStillThere;
    bench.state(compose, is_told).await;
    let is_over = |state: &DraftState| {
        is_for_everybody(state) && matches!(state.save, SaveState::SavedThere { .. })
    };
    bench.state(compose, is_over).await;
    is_erased(&bench, 1).await;
    nothing_on_disk(&bench);
}

/// The copy at the first account is known to nobody after the move but to the draft it was left behind by.
#[tokio::test]
async fn moved_to_another_account_and_encrypted_then_nothing_readable_stays_there() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let second = bench.second_account().await;
    let compose = bench.written(WORDS).await;
    bench.attach(compose, "plan.txt", FILE);
    let is_whole = async || {
        let drafts = bench.graph.drafts();
        matches!(drafts.as_slice(), [one] if one.files.len() == 1)
    };
    bench.until("the server has it", is_whole).await;
    bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    bench.state(compose, |state| state.account == second).await;
    protect(&bench, compose, MailProtection::Encrypted);
    let draft = kept_here(&mut bench, compose).await.draft.unwrap();
    has_file(&bench, draft).await;
    let is_so = async || {
        let mails = bench.graph.mails();
        let mut readable = mails.iter().filter(|mail| inside(mail).is_none());
        readable.all(|mail| mail.is_gone)
    };
    bench
        .until("nothing readable is there any more", is_so)
        .await;
    assert_eq!(bench.graph.count("/move"), 0);
    let is_alone = async || bench.store.drafts().await.unwrap().len() == 1;
    bench
        .until("what was left behind is done with", is_alone)
        .await;
    nothing_on_disk(&bench);
}

/// Another device put it into Deleted Items before. It is as readable there.
#[tokio::test]
async fn what_lies_in_deleted_items_is_erased_too() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    bench.saved(compose).await;
    bench
        .graph
        .elsewhere(|mails| mails.values_mut().for_each(|mail| mail.is_deleted = true));
    protect(&bench, compose, MailProtection::Encrypted);
    kept_here(&mut bench, compose).await;
    is_erased(&bench, 1).await;
}

/// The draft at the server is the only place where its file is: it goes when the file is here.
#[tokio::test]
async fn a_file_that_is_only_there_is_fetched_before_the_draft_goes() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    bench.folders().await;
    bench.graph.put(
        "theirs",
        &format!("<p>{WORDS}</p>"),
        true,
        &[("plan.txt", FILE)],
    );
    let account = bench.account();
    let message = bench.graph.known(&bench, account, "theirs", true).await;
    let (compose, content) = bench.open(Start::Message(message)).await;
    assert!(content.body.contains(WORDS));
    protect(&bench, compose, MailProtection::Encrypted);
    let is_kept = |state: &DraftState| is_encrypted(state) && state.draft.is_some();
    let draft = bench.state(compose, is_kept).await.draft.unwrap();
    has_file(&bench, draft).await;
    is_erased(&bench, 1).await;
    keeps(&bench, draft, WORDS).await;
    nothing_on_disk(&bench);
}

// ----- An error never means readable -----

/// Whoever is always to get encrypted mail gets none while nobody can say whether he is one of them.
#[tokio::test]
async fn while_nobody_knows_who_always_gets_it_encrypted_nothing_goes() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    bench
        .locks
        .change(|state| state.standing_fails = Some((PASSING, true)));
    let compose = bench.written(WORDS).await;
    bench.state(compose, is_encrypted).await;
    blocked(&mut bench, compose).await;
    tokio::time::sleep(MOMENT).await;
    assert!(bench.graph.sent().is_empty());
    nothing_there(&bench);
    // He is marked, as it turns out: it goes encrypted.
    bench.locks.change(|state| {
        state.standing_fails = None;
        state.always.insert(SAM.to_owned());
    });
    let state = bench.state(compose, is_for_everybody).await;
    assert!(is_encrypted(&state));
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    nothing_there(&bench);
    assert!(locks::inside(bench.graph.sent()[0].raw.as_ref().unwrap()).is_some());
}

/// The same when he is not: then what was switched on for that alone is off again, and stays on when the user wanted it.
#[tokio::test]
async fn what_was_switched_on_by_an_error_goes_off_with_it() {
    for is_wanted in [false, true] {
        let mut bench = Bench::new().await;
        bench.locks.with(&[SAM]);
        bench
            .locks
            .change(|state| state.standing_fails = Some((PASSING, true)));
        let compose = bench.written(WORDS).await;
        bench.state(compose, is_encrypted).await;
        if is_wanted {
            protect(&bench, compose, MailProtection::Encrypted);
        }
        bench.locks.change(|state| state.standing_fails = None);
        let is_known = |state: &DraftState| {
            is_for_everybody(state) || matches!(state.protection.bar, ProtectionBar::Offer(_))
        };
        let state = bench.state(compose, is_known).await;
        assert_eq!(is_encrypted(&state), is_wanted);
        bench.stop().await;
    }
}

/// "Don't encrypt" was said while nobody in the mail is marked. For somebody who is, that was never said.
#[tokio::test]
async fn what_was_decided_for_others_does_not_count_for_somebody_who_always_gets_it_encrypted() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    let offers = |state: &DraftState| matches!(state.protection.bar, ProtectionBar::Offer(_));
    bench.state(compose, offers).await;
    protect(&bench, compose, MailProtection::Encrypted);
    bench.state(compose, is_encrypted).await;
    protect(&bench, compose, MailProtection::None);
    bench.state(compose, |state| !is_encrypted(state)).await;
    bench.locks.change(|state| {
        state.always.insert(SAM.to_owned());
    });
    bench.state(compose, is_for_everybody).await;
    // Now he says it of him, and it stays so.
    protect(&bench, compose, MailProtection::None);
    bench.state(compose, |state| !is_encrypted(state)).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert!(locks::inside(bench.graph.sent()[0].raw.as_deref().unwrap_or_default()).is_none());
    bench.stop().await;
}

/// It is certain that he is not marked, and only the rest isn't known: that keeps no mail from going.
#[tokio::test]
async fn an_error_about_somebody_who_is_not_marked_stops_nothing() {
    let mut bench = Bench::new().await;
    bench
        .locks
        .change(|state| state.standing_fails = Some((PASSING, false)));
    let compose = bench.written("Hello").await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(bench.graph.sent().len(), 1);
}

// ----- The end of my-mail -----

/// Send was pressed, and my-mail ends before it is known whether everybody is marked. It is a draft at the next start.
#[tokio::test]
async fn quitting_before_it_is_known_how_it_goes_sends_nothing() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.locks.change(|state| {
        state.is_silent = true;
        state.always.insert(SAM.to_owned());
    });
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    tokio::time::sleep(MOMENT).await;
    bench.stop().await;
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    assert!(row.outbox.is_none(), "it waits for nobody's word");
    assert!(bench.graph.sent().is_empty());
    assert!(row.held_back);
    bench.locks.state().is_silent = false;
    bench.start();
    assert_eq!(held_back(&mut bench).await, (draft, "Lunch".to_owned()));
    tokio::time::sleep(MOMENT).await;
    assert!(bench.graph.sent().is_empty());
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    bench.state(compose, is_encrypted).await;
}

/// What the user hears at the start of a mail that wasn't sent when my-mail ended.
async fn held_back(bench: &mut Bench) -> (DraftId, String) {
    let is_it = |notice: &Notice| matches!(notice, Notice::HeldBack { .. });
    match bench.notice(is_it).await {
        Notice::HeldBack { draft, subject } => (draft, subject),
        other => panic!("another notice: {other:?}"),
    }
}

/// Nothing of the kind is said: the start is over when a command is answered.
async fn nothing_held_back(bench: &mut Bench) {
    bench.send(WritingCommand::QueryOutbox);
    bench
        .find(|event| {
            let is_it = matches!(event, WritingEvent::Notice(Notice::HeldBack { .. }));
            assert!(!is_it, "{event:?}");
            matches!(event, WritingEvent::Outbox(_)).then_some(())
        })
        .await;
}

/// Send was pressed for each of these, and my-mail ends while nobody says whether they are to be encrypted.
async fn ends_unknowing(bench: &mut Bench, subjects: &[&str]) -> Vec<DraftId> {
    let mut mails = Vec::new();
    for subject in subjects {
        let compose = bench.written(WORDS).await;
        bench.subject(compose, subject);
        let draft = bench.saved(compose).await.draft.unwrap();
        mails.push((compose, draft));
    }
    bench.locks.change(|state| state.is_silent = true);
    for (compose, _) in &mails {
        bench.send(WritingCommand::Send {
            compose: *compose,
            anyway: true,
        });
    }
    tokio::time::sleep(MOMENT).await;
    bench.stop().await;
    bench.locks.state().is_silent = false;
    mails.into_iter().map(|(_, draft)| draft).collect()
}

/// It is said once, also of a mail without a subject.
#[tokio::test]
async fn a_mail_that_was_held_back_is_told_once() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let drafts = ends_unknowing(&mut bench, &[""]).await;
    bench.start();
    assert_eq!(held_back(&mut bench).await, (drafts[0], String::new()));
    let is_told = async || {
        !bench
            .store
            .draft(drafts[0])
            .await
            .unwrap()
            .unwrap()
            .held_back
    };
    bench.until("it is written down", is_told).await;
    bench.stop().await;
    bench.start();
    nothing_held_back(&mut bench).await;
    let row = bench.store.draft(drafts[0]).await.unwrap().unwrap();
    assert!(!row.dropped && row.outbox.is_none(), "it is in Drafts");
}

/// What was told so far, without waiting.
fn told_so_far(bench: &mut Bench) -> Vec<Notice> {
    let mut told = Vec::new();
    while let Some(event) = bench.events.try_recv() {
        if let crate::Event::Writing(WritingEvent::Notice(notice)) = event {
            told.push(notice);
        }
    }
    told
}

/// The core runs before there is a window: what is said then is heard by nobody, so nothing is said, and it isn't noted as told.
#[tokio::test]
async fn a_mail_that_was_held_back_is_told_when_the_interface_is_there() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let draft = ends_unknowing(&mut bench, &["Lunch"]).await[0];
    bench.start_unheard();
    tokio::time::sleep(MOMENT).await;
    assert_eq!(told_so_far(&mut bench), []);
    assert!(bench.store.draft(draft).await.unwrap().unwrap().held_back);
    // Asking for something is not listening.
    nothing_held_back(&mut bench).await;
    assert!(bench.store.draft(draft).await.unwrap().unwrap().held_back);
    // my-mail ended before the window came: it is still to be said.
    bench.stop().await;
    assert_eq!(told_so_far(&mut bench), []);
    bench.start_unheard();
    tokio::time::sleep(MOMENT).await;
    bench.send(WritingCommand::Listen);
    assert_eq!(held_back(&mut bench).await, (draft, "Lunch".to_owned()));
    bench.send(WritingCommand::Listen);
    nothing_held_back(&mut bench).await;
    let is_told = !bench.store.draft(draft).await.unwrap().unwrap().held_back;
    assert!(is_told);
}

/// The same of everything else that is found at the start.
#[tokio::test]
async fn whatever_is_found_at_the_start_is_told_when_the_interface_is_there() {
    let mut bench = Bench::new().await;
    let compose = bench.written(WORDS).await;
    let draft = bench.saved(compose).await.draft.unwrap();
    bench.stop().await;
    bench.network.send_replace(Connectivity::Offline);
    bench.store.draft_was_gone(draft).await.unwrap();
    bench.start_unheard();
    tokio::time::sleep(MOMENT).await;
    assert_eq!(told_so_far(&mut bench), []);
    bench.send(WritingCommand::Listen);
    let is_it = |notice: &Notice| matches!(notice, Notice::ChangedElsewhere { draft: its, still_draft: false, .. } if *its == draft);
    bench.notice(is_it).await;
}

/// Whoever asks for the signatures hears that they could not be read at the start, whenever that is.
#[tokio::test]
async fn signatures_that_could_not_be_read_are_told_to_who_asks() {
    let mut bench = Bench::new().await;
    bench.stop().await;
    bench.rename("signatures", "name", "elsewhere");
    bench.start();
    for _ in 0..2 {
        bench.send(WritingCommand::QuerySignatures);
        bench
            .find(|event| match event {
                WritingEvent::SignaturesFailed { change, .. } => {
                    assert_eq!(*change, SignatureChange::Other);
                    Some(())
                }
                _ => None,
            })
            .await;
    }
}

/// A toast takes the place of the one before: of two mails the second is told at the next start, unless it is gone by then.
#[tokio::test]
async fn of_several_that_were_held_back_one_is_told_at_each_start() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let drafts = ends_unknowing(&mut bench, &["One", "Two", "Three"]).await;
    bench.start();
    assert_eq!(held_back(&mut bench).await, (drafts[0], "One".to_owned()));
    nothing_held_back(&mut bench).await;
    bench.stop().await;
    bench.store.drop_draft(drafts[1], true).await.unwrap();
    bench.start();
    assert_eq!(held_back(&mut bench).await, (drafts[2], "Three".to_owned()));
    nothing_held_back(&mut bench).await;
    bench.stop().await;
    bench.start();
    nothing_held_back(&mut bench).await;
}

#[test]
fn a_notice_of_a_mail_that_was_held_back_keeps_its_subject_out_of_the_log() {
    let draft = DraftId::from_raw(7).unwrap();
    let notice = Notice::HeldBack {
        draft,
        subject: REAL.to_owned(),
    };
    assert_eq!(format!("{notice:?}"), format!("HeldBack({draft})"));
}

/// Encrypt was switched on and Send was pressed, and what is stored is still the readable text when my-mail ends.
#[tokio::test]
async fn quitting_while_it_is_being_encrypted_sends_nothing_readable() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written(WORDS).await;
    let draft = bench.saved(compose).await.draft.unwrap();
    let gate = Arc::<Gate>::default();
    bench.locks.state().closing_waits = Some(gate.clone());
    protect(&bench, compose, MailProtection::Encrypted);
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    gate.reached().await;
    bench.stop().await;
    assert!(bench.graph.sent().is_empty());
    let row = bench.store.draft(draft).await.unwrap().unwrap();
    let is_readable = row.protection == my_mail_store::Protection::None;
    assert!(!(is_readable && row.outbox.is_some()));
    bench.start();
    tokio::time::sleep(MOMENT).await;
    for mail in bench.graph.sent() {
        assert!(!mail.html.contains(WORDS), "it went readable");
    }
}

// ----- Nothing readable at a server -----

/// The only draft there is encrypted for its writer, and has these words.
async fn is_closed<W: World>(world: &W, bench: &Bench, words: &str) {
    let is_so = async || {
        let drafts = world.drafts();
        matches!(drafts.as_slice(), [one] if inside(one).is_some_and(|(_, it)| it.html.contains(words)))
    };
    bench.until("it is there encrypted", is_so).await;
}

/// Only the switch is on, and nothing is in the outbox: no readable version goes up, before a restart and after it.
async fn with_the_switch_alone_no_server_can_read_it<W: World>() {
    let (world, mut bench) = W::open().await;
    bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut bench).await;
    bench.attach(compose, "plan.txt", FILE);
    has_file(&bench, draft).await;
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    for _ in 0..2 {
        tokio::time::sleep(MOMENT).await;
        is_closed(&world, &bench, WORDS).await;
        bench.stop().await;
        bench.start();
    }
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    bench.write(compose, "and the guards leave at one");
    keeps(&bench, draft, "the guards leave").await;
    is_closed(&world, &bench, "the guards leave").await;
    for mail in world.mails() {
        has_nothing(&mail, WORDS);
        has_nothing(&mail, "the guards leave");
    }
    bench.stop().await;
}

/// What was saved there readable goes as soon as the switch is on. What is typed while the first of it is still being encrypted goes to
/// no server readable.
async fn what_is_typed_meanwhile_can_no_server_read<W: World>() {
    let (world, mut bench) = W::open().await;
    bench.locks.with(&[SAM]);
    let compose = bench.written("Hello").await;
    let is_there = async || world.drafts().len() == 1;
    bench.until("the first words are there", is_there).await;
    let gate = Arc::<Gate>::default();
    bench.locks.state().closing_waits = Some(gate.clone());
    protect(&bench, compose, MailProtection::Encrypted);
    bench.write(compose, WORDS);
    gate.reached().await;
    tokio::time::sleep(MOMENT).await;
    for mail in world.mails() {
        has_nothing(&mail, WORDS);
    }
    gate.open();
    let draft = kept_here(&mut bench, compose).await.draft.unwrap();
    keeps(&bench, draft, WORDS).await;
    is_closed(&world, &bench, WORDS).await;
    for mail in world.mails() {
        has_nothing(&mail, WORDS);
    }
    bench.stop().await;
}

macro_rules! everywhere {
    ($($test:ident: $what:ident at $world:ty;)*) => {$(
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn $test() {
            $what::<$world>().await;
        }
    )*};
}

everywhere! {
    the_switch_alone_at_microsoft: with_the_switch_alone_no_server_can_read_it at Graph;
    the_switch_alone_at_gmail: with_the_switch_alone_no_server_can_read_it at Google;
    the_switch_alone_at_a_mail_server: with_the_switch_alone_no_server_can_read_it at Office<false>;
    typed_meanwhile_at_microsoft: what_is_typed_meanwhile_can_no_server_read at Graph;
    typed_meanwhile_at_gmail: what_is_typed_meanwhile_can_no_server_read at Google;
    typed_meanwhile_at_a_mail_server: what_is_typed_meanwhile_can_no_server_read at Office<false>;
}

// ----- A subject that stands only inside -----

/// Nothing of the hidden subject is at the server, in no header and in no text.
fn is_told_nowhere(bench: &Bench) {
    for mail in bench.graph.mails() {
        assert!(!mail.subject.contains(TELLING), "{mail:?}");
        assert!(!mail.html.contains(TELLING), "{mail:?}");
    }
}

fn is_about(subject: &str) -> impl Fn(&DraftState) -> bool {
    move |state| state.subject == subject
}

/// An answer to a message that was opened before, so that the list shows its hidden subject.
async fn answer_to_a_hidden_one(bench: &mut Bench, kind: AnswerKind) -> ComposeId {
    let message = encrypted(bench).await;
    let note = OpenedNote {
        protection: MessageProtection::Encrypted,
        subject: Some(Subject::new(REAL)),
        hides_subject: true,
        key: None,
    };
    bench.store.note_opened(message, note).await.unwrap();
    {
        let mut state = bench.locks.state();
        state.inside = Some(Arc::new(|| opened(false, true)));
        state.subject = Some(REAL);
    }
    bench.open(Start::Answer { message, kind }).await.0
}

/// Without a key of our own the answer is readable, and is saved at the server before Send.
#[tokio::test]
async fn a_readable_answer_never_says_the_hidden_subject() {
    for (kind, subject) in [
        (AnswerKind::Reply, "Re: Encrypted message"),
        (AnswerKind::Forward, "Fw: Encrypted message"),
    ] {
        let mut bench = Bench::new().await;
        let compose = answer_to_a_hidden_one(&mut bench, kind).await;
        bench.write(compose, "Yes");
        if kind == AnswerKind::Forward {
            bench.address(compose, SAM);
        }
        let state = bench.saved(compose).await;
        assert_eq!(state.subject, subject);
        assert_eq!(bench.graph.drafts()[0].subject, subject);
        bench.sends(compose).await;
        bench.outbox_is_empty().await;
        assert_eq!(bench.graph.sent()[0].subject, subject);
        is_told_nowhere(&bench);
    }
}

/// It follows the switch: hidden with it, covered without it.
#[tokio::test]
async fn the_subject_goes_with_the_switch() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[PRIYA]);
    let compose = answer_to_a_hidden_one(&mut bench, AnswerKind::Reply).await;
    let real = format!("Re: {REAL}");
    let state = bench.state(compose, is_for_everybody).await;
    assert_eq!(state.subject, real);
    bench.write(compose, "Yes");
    kept_here(&mut bench, compose).await;

    protect(&bench, compose, MailProtection::None);
    bench
        .state(compose, is_about("Re: Encrypted message"))
        .await;
    bench.send(WritingCommand::RemoveQuote { compose });
    let is_there = async || {
        let drafts = bench.graph.drafts();
        // An answer is made with the subject of what it answers, and gets its own after that.
        drafts.len() == 1 && drafts[0].raw.is_none() && drafts[0].subject == "Re: Encrypted message"
    };
    bench.until("it is saved there", is_there).await;

    protect(&bench, compose, MailProtection::Encrypted);
    bench.state(compose, is_about(&real)).await;
    kept_here(&mut bench, compose).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    let sent = bench.graph.sent();
    let (_, inside) = locks::inside(sent[0].raw.as_ref().unwrap()).unwrap();
    assert!(inside.contains(REAL), "{inside}");
    is_told_nowhere(&bench);
}

/// S/MIME hides no subject, so what was hidden is not said although the answer is encrypted.
#[tokio::test]
async fn a_way_that_hides_no_subject_does_not_say_it() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[PRIYA]);
    bench.locks.change(|state| state.way = KeyKind::Smime);
    let compose = answer_to_a_hidden_one(&mut bench, AnswerKind::Reply).await;
    let is_covered =
        |state: &DraftState| is_for_everybody(state) && state.subject == "Re: Encrypted message";
    bench.state(compose, is_covered).await;
    bench.write(compose, "Yes");
    kept_here(&mut bench, compose).await;
    bench.sends(compose).await;
    bench.outbox_is_empty().await;
    assert_eq!(bench.graph.sent()[0].subject, "Re: Encrypted message");
    is_told_nowhere(&bench);
}

/// The keys change after Send, and with them the way: what is made then is covered, too.
#[tokio::test]
async fn a_way_that_changes_in_the_outbox_does_not_say_it() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[PRIYA]);
    let compose = answer_to_a_hidden_one(&mut bench, AnswerKind::Reply).await;
    bench.write(compose, "Yes");
    kept_here(&mut bench, compose).await;
    let gate = Arc::<Gate>::default();
    bench.locks.state().making_waits = Some(gate.clone());
    bench.sends(compose).await;
    gate.reached().await;
    bench.locks.state().way = KeyKind::Smime;
    gate.open();
    bench.outbox_is_empty().await;
    assert_eq!(bench.graph.sent()[0].subject, "Re: Encrypted message");
    is_told_nowhere(&bench);
}

/// Opened for the first time by answering it: nothing noted yet that its subject is hidden.
#[tokio::test]
async fn a_subject_that_opening_it_tells_is_hidden_too() {
    let mut bench = Bench::new().await;
    bench.locks.with(&[PRIYA]);
    bench.locks.state().subject = Some(REAL);
    let (compose, _) = answers(&mut bench, AnswerKind::Reply, || opened(false, true)).await;
    let real = format!("Re: {REAL}");
    bench.state(compose, is_about(&real)).await;
    protect(&bench, compose, MailProtection::None);
    bench
        .state(compose, is_about("Re: Encrypted message"))
        .await;
}

/// The user may say it all the same, when it is seen that others can read it.
#[tokio::test]
async fn what_the_user_writes_as_the_subject_is_his_own() {
    let mut bench = Bench::new().await;
    let compose = answer_to_a_hidden_one(&mut bench, AnswerKind::Reply).await;
    bench.write(compose, "Yes");
    bench.saved(compose).await;
    bench.subject(compose, REAL);
    bench.state(compose, is_about(REAL)).await;
    let is_there = async || bench.graph.drafts().iter().any(|mail| mail.subject == REAL);
    bench.until("it is saved there", is_there).await;
}

// ----- Drafts of another program -----

/// Opened here, the next version would take its place without what is in it. It stays as it is.
#[tokio::test]
async fn an_encrypted_draft_at_microsoft_is_not_taken_over() {
    let mut bench = Bench::new().await;
    bench.folders().await;
    bench
        .graph
        .put("theirs", "", true, &[("smime.p7m", b"closed")]);
    let account = bench.account();
    let message = bench.graph.known(&bench, account, "theirs", true).await;
    let compose = bench.next_compose();
    let start = Start::Message(message);
    bench.send(WritingCommand::Open { compose, start });
    let why = bench.find(|event| match event {
        WritingEvent::NotOpened { problem, .. } => Some(problem.reason),
        _ => None,
    });
    assert_eq!(why.await, crate::ProblemReason::EncryptedElsewhere);
    assert_eq!(
        bench.store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
    let drafts = bench.graph.drafts();
    assert_eq!((drafts.len(), drafts[0].files.len()), (1, 1));
}

/// One with a text beside it is readable, and opened as another draft: the first keeps what it has.
#[tokio::test]
async fn a_draft_at_microsoft_with_something_sealed_in_it_stays() {
    let mut bench = Bench::new().await;
    bench.folders().await;
    bench
        .graph
        .put("theirs", "<p>Hello</p>", true, &[("smime.p7m", b"closed")]);
    let account = bench.account();
    let message = bench.graph.known(&bench, account, "theirs", true).await;
    let (compose, _) = bench.open(Start::Message(message)).await;
    bench.write(compose, "Hello, and more");
    bench.saved(compose).await;
    let drafts = bench.graph.drafts();
    assert_eq!(drafts.len(), 2);
    let theirs = drafts.iter().find(|mail| mail.id == "theirs").unwrap();
    assert!(theirs.html.contains("Hello") && !theirs.html.contains("more"));
    assert_eq!(theirs.files.len(), 1);
}

// ----- Tidying -----

/// Whoever is no address yet is in no version at a server, so such a draft is not tidied away however old it is.
#[tokio::test]
async fn a_draft_with_half_a_name_in_it_is_not_tidied_away() {
    let mut bench = Bench::new().await;
    let whole = bench.written("whole").await;
    bench.saved(whole).await;
    let half = bench.written("half").await;
    bench.address(half, "anna");
    let is_there = |state: &DraftState| state.to.invalid().next().is_some();
    let draft = bench.state(half, is_there).await.draft;
    for compose in [whole, half] {
        let lose = false;
        bench.send(WritingCommand::Close { compose, lose });
        bench.closed(compose).await;
    }
    let is_settled = async || {
        let rows = bench.store.drafts().await.unwrap();
        rows.len() == 2 && rows.iter().all(|row| row.saved_revision == row.revision)
    };
    bench.until("both are saved", is_settled).await;
    bench.stop().await;
    bench.execute("UPDATE drafts SET changed_at = 0");
    bench.start();
    let is_tidy = async || bench.store.drafts().await.unwrap().len() == 1;
    bench.until("the other one is gone", is_tidy).await;
    let rows = bench.store.drafts().await.unwrap();
    assert!(rows[0].fields.contains("anna"));
    assert!(draft.is_none_or(|draft| draft == rows[0].id));
}
