//! An encrypted draft at the server of its account, whichever that is: nobody there can read it, my-mail opens it again wherever the key
//! is, and whatever goes wrong it is there once.

use my_mail_compose::FailureReason;
use my_mail_graph::LARGEST_WHOLE;
use my_mail_model::MessageId;
use my_mail_store::{DraftCopyState, DraftRow, Protection};

use super::super::*;
use super::drafts_there::{Hand, MORE, is_asked};
use super::google::Google;
use super::hidden;
use super::locks::{self, another, key};
use super::office::Office;
use super::protected::{
    FILE, MOMENT, SAM, WORDS, has_file, has_nothing, inside, keeps, kept_here, nothing_on_disk,
    protect, secret,
};
use super::support::{Act, Fault, Graph, Mail};
use super::world::{Moment, World, Wrong};
use crate::protection::OwnState;

const PAUL: &str = "paul@example.com";
const ME: &str = "me1@example.com";

/// Whether this draft is encrypted and has all these words.
fn has(mail: &Mail, words: &[&str]) -> bool {
    inside(mail).is_some_and(|(_, it)| words.iter().all(|word| it.html.contains(word)))
}

impl<W: World> Hand<W> {
    /// The only draft there, once it is encrypted and has all these words.
    async fn closed(&self, words: &[&str]) -> Mail {
        let is_so = async || {
            let drafts = self.world.drafts();
            drafts.len() == 1 && has(&drafts[0], words)
        };
        self.bench.until("it is there encrypted", is_so).await;
        self.world.drafts().remove(0)
    }

    /// The only draft here is as it is there, and nothing older is.
    async fn as_there(&self) -> DraftRow {
        let is_so = async || {
            let rows = self.rows().await;
            let [row] = rows.as_slice() else {
                return false;
            };
            row.saved_revision == row.revision
                && row.copies.len() == 1
                && row.copies[0].state == DraftCopyState::There
        };
        self.bench.until("it is written down", is_so).await;
        self.rows().await.remove(0)
    }

    /// This computer knows nothing of the draft any more, as another one would not. Its number in the list there.
    async fn on_another_computer(&mut self, mail: &Mail) -> MessageId {
        self.bench.stop().await;
        self.bench
            .execute("PRAGMA foreign_keys = ON; DELETE FROM drafts;");
        assert_eq!(self.rows().await, [] as [my_mail_store::DraftRow; 0]);
        self.bench.start();
        self.world.folders(&self.bench).await;
        let account = self.bench.account();
        self.world.known(&self.bench, account, &mail.id, true).await
    }

    /// Whoever reads the mailbox finds none of these words, in no message that was ever there.
    fn nobody_reads(&self, words: &[&str]) {
        for mail in self.world.mails() {
            for one in words {
                has_nothing(&mail, one);
            }
        }
    }

    /// An encrypted draft with everything that a draft can have.
    async fn begin(&mut self) -> (ComposeId, DraftId, Mail) {
        self.bench.locks.with(&[SAM, PAUL]);
        let (compose, draft) = secret(&mut self.bench).await;
        self.bench.send(WritingCommand::AddRecipients {
            compose,
            field: Field::Bcc,
            text: PAUL.to_owned(),
        });
        self.bench.attach(compose, "plan.txt", FILE);
        has_file(&self.bench, draft).await;
        let has_all = async || {
            let drafts = self.world.drafts();
            let [one] = drafts.as_slice() else {
                return false;
            };
            inside(one).is_some_and(|(_, it)| it.files.len() == 1 && it.bcc.len() == 1)
        };
        self.bench.until("all of it is there", has_all).await;
        self.as_there().await;
        (compose, draft, self.world.drafts().remove(0))
    }
}

async fn nobody_there_can_read_it<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let (compose, _, mail) = hand.begin().await;
    let (_, it) = inside(&mail).unwrap();
    assert!(it.html.contains(WORDS));
    assert_eq!(
        (it.subject.as_str(), &it.bcc[..]),
        ("Lunch", &[PAUL.to_owned()][..])
    );
    assert_eq!(it.files[0].bytes, FILE);
    // Whom it is to is seen, as of every encrypted mail, but not who is in Bcc.
    assert_eq!((&mail.to[..], mail.bcc.len()), (&[SAM.to_owned()][..], 0));
    let file = std::str::from_utf8(FILE).unwrap();
    hand.nobody_reads(&[WORDS, file, "Lunch", PAUL, "plan.txt"]);
    hand.closes(compose).await;
    let row = hand.as_there().await;
    assert_eq!(row.protection, Protection::Encrypted);
    assert!(row.copies.iter().all(|copy| !copy.is_readable));
    nothing_on_disk(&hand.bench);
    hand.bench.stop().await;
}

/// Nobody can read it there, but the question about its Bcc would be lost on another computer.
async fn a_file_that_is_asked_about_is_not_there_either<W: World>() {
    let mut hand = Hand::<W>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    hand.bench.attach(compose, "offer.eml", hidden::MAIL);
    hand.bench.attach(compose, "plan.txt", FILE);
    let has = |hand: &Hand<W>, wanted: &[(&str, &[u8])]| {
        let drafts = hand.world.drafts();
        let there = drafts.first().and_then(inside);
        drafts.len() == 1 && there.is_some_and(|(_, it)| hidden::files_there(&it) == wanted)
    };
    let plan = ("plan.txt", FILE);
    let is_there = async || has(&hand, &[plan]);
    hand.bench.until("the other file is there", is_there).await;
    hand.bench.send(WritingCommand::TakeHiddenOut {
        compose,
        send: false,
    });
    let is_there = async || has(&hand, &[("offer.eml", hidden::GOES), plan]);
    hand.bench.until("it is there without them", is_there).await;
    hand.nobody_reads(&["ben@example.org", "offer.eml"]);
    hand.closes(compose).await;
    hand.as_there().await;
    hand.bench.stop().await;
}

async fn it_opens_on_another_computer_with_the_same_key<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let (compose, _, mail) = hand.begin().await;
    hand.closes(compose).await;
    let message = hand.on_another_computer(&mail).await;
    let (compose, content) = hand.bench.open(Start::Message(message)).await;
    assert!(content.body.contains(WORDS), "{}", content.body);
    assert!(!content.is_copy);
    let state = kept_here(&mut hand.bench, compose).await;
    assert_eq!((state.subject.as_str(), state.files.len()), ("Lunch", 1));
    let bcc = state.bcc.recipients().map(|one| one.address().to_string());
    assert_eq!(bcc.collect::<Vec<_>>(), [PAUL]);
    nothing_on_disk(&hand.bench);
    // Only opened, it is still the one that was there.
    assert_eq!(hand.world.drafts()[0].internet_id, mail.internet_id);

    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let there = hand.closed(&[WORDS, MORE]).await;
    let (_, it) = inside(&there).unwrap();
    assert_eq!((it.bcc.len(), it.files.len()), (1, 1));
    assert_eq!(it.files[0].bytes, FILE);
    hand.nobody_reads(&[WORDS, MORE]);
    nothing_on_disk(&hand.bench);
    let draft = hand.bench.sends(compose).await;
    let sent = |notice: &Notice| *notice == Notice::Sent { draft };
    hand.bench.notice(sent).await;
    hand.is_nowhere().await;
    hand.nobody_reads(&[WORDS, MORE]);
    hand.bench.stop().await;
}

/// Its key is not there, or can't be opened: it stays as it is, and nothing is begun for it.
async fn without_the_key_it_stays_closed<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let (compose, _, mail) = hand.begin().await;
    hand.closes(compose).await;
    let start = Start::Message(hand.on_another_computer(&mail).await);
    hand.bench.locks.change(|state| state.own = OwnState::None);
    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::Open {
        compose,
        start: start.clone(),
    });
    let why = hand.bench.find(|event| match event {
        WritingEvent::NotOpened { problem, .. } => Some(problem.reason),
        _ => None,
    });
    // It is ours, so nobody is told of another program.
    assert_ne!(why.await, crate::ProblemReason::EncryptedElsewhere);
    assert_eq!(hand.rows().await, [] as [my_mail_store::DraftRow; 0]);
    assert_eq!(hand.world.drafts()[0].internet_id, mail.internet_id);
    hand.bench.locks.with(&[SAM, PAUL]);
    let (_, content) = hand.bench.open(start).await;
    assert!(content.body.contains(WORDS));
    hand.bench.stop().await;
}

async fn thrown_away_it_is_gone_there_too<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let (compose, ..) = hand.begin().await;
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    hand.bench.send(WritingCommand::Discard { compose });
    hand.bench.closed(compose).await;
    hand.is_nowhere().await;
    hand.nobody_reads(&[WORDS, MORE]);
    hand.bench.stop().await;
}

/// The answer that it was laid there is lost, or it was not laid there and nobody says so.
async fn after_a_lost_answer_it_is_there_once<W: World>() {
    for how in [Wrong::Lost, Wrong::NotDone, Wrong::Busy] {
        let mut hand = Hand::<W>::new().await;
        hand.bench.locks.with(&[SAM]);
        hand.world.fail(Moment::Make, how);
        let (compose, _) = secret(&mut hand.bench).await;
        hand.closed(&[WORDS]).await;
        hand.closes(compose).await;
        hand.as_there().await;
        tokio::time::sleep(MOMENT).await;
        hand.closed(&[WORDS]).await;
        hand.nobody_reads(&[WORDS]);
        hand.bench.stop().await;
    }
}

async fn after_a_crash_it_is_there_once<W: World>() {
    let mut hand = Hand::<W>::new().await;
    hand.bench.locks.with(&[SAM]);
    let gate = std::sync::Arc::clone(&hand.bench.config.save_gate);
    let compose = hand.bench.open_new().await;
    protect(&hand.bench, compose, MailProtection::Encrypted);
    hand.bench.address(compose, SAM);
    hand.bench.write(compose, WORDS);
    let is_here = |state: &DraftState| state.draft.is_some();
    let draft = hand.bench.state(compose, is_here).await.draft.unwrap();
    keeps(&hand.bench, draft, WORDS).await;
    hand.as_there().await;
    gate.hold();
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    gate.is_reached().await;
    hand.bench.kill().await;
    gate.open();
    hand.bench.start();
    hand.closed(&[WORDS, MORE]).await;
    hand.as_there().await;
    tokio::time::sleep(MOMENT).await;
    hand.closed(&[WORDS, MORE]).await;
    hand.nobody_reads(&[WORDS, MORE]);
    hand.bench.stop().await;
}

/// It is no draft of ours any more: it stays, and ours is beside it.
async fn what_another_device_wrote_into_it_stays<W: World>() {
    let mut hand = Hand::<W>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    let mail = hand.closed(&[WORDS]).await;
    hand.as_there().await;
    hand.world.act(&mail.id, Act::Text, "theirs");
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let are_both = |hand: &Hand<W>| {
        let drafts = hand.world.drafts();
        drafts.len() == 2
            && drafts.iter().any(|mail| mail.html.contains("theirs"))
            && drafts.iter().any(|mail| has(mail, &[WORDS, MORE]))
    };
    let is_so = async || are_both(&hand);
    hand.bench.until("both are there", is_so).await;
    hand.closes(compose).await;
    tokio::time::sleep(MOMENT).await;
    assert!(are_both(&hand), "{:#?}", hand.world.drafts());
    hand.nobody_reads(&[MORE]);
    hand.bench.stop().await;
}

async fn one_that_is_gone_there_is_asked_about<W: World>() {
    let mut hand = Hand::<W>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    let mail = hand.closed(&[WORDS]).await;
    hand.as_there().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let draft = hand.bench.sends(compose).await;
    hand.bench.outbox(is_asked).await;
    assert!(hand.world.record().went.is_empty(), "it may have been sent");
    hand.bench.send(WritingCommand::SendAgain { draft });
    let sent = |notice: &Notice| *notice == Notice::Sent { draft };
    hand.bench.notice(sent).await;
    assert_eq!(hand.world.record().went.len(), 1);
    hand.nobody_reads(&[WORDS]);
    hand.bench.stop().await;
}

/// Switched off and on again: there is always one draft, and the readable one goes for good.
async fn it_follows_the_switch<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let (compose, draft, _) = hand.begin().await;
    protect(&hand.bench, compose, MailProtection::None);
    let is_readable = async || {
        let drafts = hand.world.drafts();
        matches!(drafts.as_slice(), [one] if one.html.contains(WORDS) && one.files.len() == 1)
    };
    hand.bench.until("it is there readable", is_readable).await;
    protect(&hand.bench, compose, MailProtection::Encrypted);
    // Until the text is encrypted, what is here stays as it was.
    let is_encrypted = async || {
        let row = hand.bench.store.draft(draft).await.unwrap().unwrap();
        row.protection == my_mail_store::Protection::Encrypted
    };
    hand.bench.until("it is encrypted here", is_encrypted).await;
    keeps(&hand.bench, draft, WORDS).await;
    hand.closed(&[WORDS]).await;
    let is_alone = async || hand.rows().await.len() == 1;
    hand.bench.until("nothing is left behind", is_alone).await;
    has_file(&hand.bench, draft).await;
    nothing_on_disk(&hand.bench);
    hand.bench.stop().await;
}

/// Its key is shut: it is kept here alone, and goes up by itself once the key is open.
async fn while_its_key_is_shut_it_stays_here<W: World>() {
    let mut hand = Hand::<W>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut hand.bench).await;
    hand.as_there().await;
    hand.bench.locks.state().shut.insert(key());
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    keeps(&hand.bench, draft, MORE).await;
    let is_here = |state: &DraftState| matches!(state.save, SaveState::Local { .. });
    hand.bench.state(compose, is_here).await;
    tokio::time::sleep(MOMENT).await;
    assert!(!has(&hand.world.drafts()[0], &[MORE]));
    hand.nobody_reads(&[WORDS, MORE]);
    hand.bench.locks.change(|state| {
        state.shut.remove(&key());
    });
    hand.closed(&[WORDS, MORE]).await;
    kept_here(&mut hand.bench, compose).await;
    hand.bench.stop().await;
}

async fn it_moves_to_the_other_account<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let second = hand.both().await;
    let (compose, _, mail) = hand.begin().await;
    assert_eq!(mail.owner, 1);
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let is_there = async || {
        let drafts = hand.world.drafts();
        matches!(drafts.as_slice(), [one] if one.owner == 2 && has(one, &[WORDS]))
    };
    hand.bench.until("it is at the other one", is_there).await;
    hand.nobody_reads(&[WORDS]);
    hand.bench.stop().await;
}

macro_rules! at_all {
    ($($name:ident),* $(,)?) => {
        mod at_microsoft {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::$name::<super::Graph>().await;
            })*
        }

        mod at_gmail {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::$name::<super::Google>().await;
            })*
        }

        mod at_a_mail_server {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::$name::<super::Office<false>>().await;
            })*
        }
    };
}

at_all!(
    nobody_there_can_read_it,
    a_file_that_is_asked_about_is_not_there_either,
    it_opens_on_another_computer_with_the_same_key,
    without_the_key_it_stays_closed,
    thrown_away_it_is_gone_there_too,
    after_a_lost_answer_it_is_there_once,
    after_a_crash_it_is_there_once,
    what_another_device_wrote_into_it_stays,
    one_that_is_gone_there_is_asked_about,
    it_follows_the_switch,
    while_its_key_is_shut_it_stays_here,
    it_moves_to_the_other_account,
);

// ----- At Microsoft alone -----

/// Microsoft takes no message of this size: that is said, and nothing is tried in vain.
#[tokio::test]
async fn one_that_is_too_large_for_microsoft_stays_here() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    hand.as_there().await;
    hand.bench
        .attach(compose, "film.bin", &vec![7; LARGEST_WHOLE + 1]);
    let is_here = |state: &DraftState| {
        matches!(state.save, SaveState::Local { .. }) && state.files.len() == 1
    };
    hand.bench.state(compose, is_here).await;
    tokio::time::sleep(MOMENT).await;
    // Only what there is beside the file goes there.
    let mail = hand.closed(&[WORDS]).await;
    let (_, it) = inside(&mail).unwrap();
    assert!(it.files.is_empty() && it.html.contains(WORDS));
    let file = hand.rows().await[0].files[0].id;
    hand.bench
        .send(WritingCommand::RemoveFile { compose, file });
    kept_here(&mut hand.bench, compose).await;
    hand.closed(&[WORDS]).await;
    hand.bench.stop().await;
}

/// Whichever request goes wrong while it is saved, in the end it is there once.
#[tokio::test]
async fn at_every_cut_it_is_saved_once() {
    for fault in [
        Fault::Lost,
        Fault::NotDone,
        Fault::Refused(503, "Busy"),
        Fault::Late,
    ] {
        for at in 0..8 {
            let mut hand = Hand::<Graph>::new().await;
            hand.bench.locks.with(&[SAM]);
            let (compose, _) = secret(&mut hand.bench).await;
            hand.as_there().await;
            let first = hand.bench.graph.asked().len();
            hand.bench.graph.fail_at(Some(first + at), fault);
            hand.bench.write(compose, &format!("{WORDS} {MORE}"));
            hand.closed(&[WORDS, MORE]).await;
            hand.closes(compose).await;
            hand.as_there().await;
            hand.closed(&[WORDS, MORE]).await;
            hand.nobody_reads(&[WORDS, MORE]);
            hand.bench.kill().await;
        }
    }
}

/// Exchange may write down the same draft in other words. What is encrypted in it says that it is ours.
#[tokio::test]
async fn said_in_other_words_it_is_still_ours() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    hand.as_there().await;
    hand.bench.graph.elsewhere(|mails| {
        for mail in mails.values_mut() {
            mail.html = "<html><body> </body></html>".to_owned();
            mail.subject = String::new();
        }
    });
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    hand.closed(&[WORDS, MORE]).await;
    hand.as_there().await;
    hand.bench.stop().await;
}

/// Another device added somebody: it is not the draft that is here.
#[tokio::test]
async fn with_somebody_else_in_it_it_is_another_draft() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    let mail = hand.closed(&[WORDS]).await;
    hand.as_there().await;
    hand.bench.graph.act(&mail.id, Act::Person, "zoe");
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let are_two = async || {
        let drafts = hand.bench.graph.drafts();
        let has_her = |one: &Mail| one.to.contains(&"zoe@example.com".to_owned());
        drafts.len() == 2 && drafts.iter().any(has_her)
    };
    hand.bench.until("both are there", are_two).await;
    hand.bench.stop().await;
}

/// Another key takes the place of the one it is closed for: the version at the server follows.
#[tokio::test]
async fn the_version_there_follows_the_key_too() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    hand.closes(compose).await;
    hand.as_there().await;
    hand.bench.locks.has(ME, &[another(), key()]);
    let is_so = async || {
        let drafts = hand.bench.graph.drafts();
        let readers = |mail: &Mail| inside(mail).map(|(readers, _)| readers);
        matches!(drafts.as_slice(), [one]
            if readers(one).is_some_and(|readers| readers.ends_with("with another key")))
    };
    hand.bench.until("it is for the other key", is_so).await;
    hand.as_there().await;
    hand.bench.stop().await;
}

/// The old draft can't be thrown away yet. Encrypted, nobody can read it, so the user is not told that somebody could.
#[tokio::test]
async fn an_older_encrypted_version_worries_nobody() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, _) = secret(&mut hand.bench).await;
    hand.as_there().await;
    hand.bench
        .graph
        .fail("permanentDelete", Fault::Refused(503, "Busy"));
    let from = hand.bench.heard.len();
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    hand.closed(&[WORDS, MORE]).await;
    kept_here(&mut hand.bench, compose).await;
    let is_warned = |event: &WritingEvent| matches!(event, WritingEvent::State(state) if state.protection.bar == ProtectionBar::ReadableStillThere);
    assert!(!hand.bench.heard[from..].iter().any(is_warned));
    hand.bench.stop().await;
}

// ----- What is not ours -----

/// A mail for our key without our mark, as another program leaves it in Drafts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_for_our_key_that_another_program_wrote_is_not_taken_over() {
    let mut hand = Hand::<Office<false>>::new().await;
    let (compose, _, mail) = hand.begin().await;
    hand.closes(compose).await;
    let text = String::from_utf8(mail.raw.clone().unwrap()).unwrap();
    let others = locks::made_by_others(&text);
    assert_ne!(text, others);
    hand.on_another_computer(&mail).await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let imap = &hand.world.post(1).imap;
    imap.folder("Drafts", |drafts| drafts.add(others.as_bytes()));
    let there = hand.closed(&[WORDS]).await;
    let account = hand.bench.account();
    let known = hand.world.known(&hand.bench, account, &there.id, true);
    let start = Start::Message(known.await);
    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::Open { compose, start });
    let why = hand.bench.find(|event| match event {
        WritingEvent::NotOpened { problem, .. } => Some(problem.reason),
        _ => None,
    });
    assert_eq!(why.await, crate::ProblemReason::EncryptedElsewhere);
    assert_eq!(hand.rows().await, [] as [my_mail_store::DraftRow; 0]);
    assert_eq!(hand.closed(&[WORDS]).await.id, there.id);
    hand.bench.stop().await;
}

/// The mail itself can't be made. Nothing readable goes in its place, and its draft stays closed.
#[tokio::test]
async fn a_mail_that_cannot_be_made_leaves_nothing_readable_there() {
    let mut hand = Hand::<Graph>::new().await;
    hand.bench.locks.with(&[SAM]);
    let (compose, draft) = secret(&mut hand.bench).await;
    hand.as_there().await;
    hand.bench.locks.state().make_fails = Some(|| crate::protection::NotProtected::TooLarge);
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    keeps(&hand.bench, draft, MORE).await;
    hand.bench.sends(compose).await;
    let is_refused = |state: &OutboxState| {
        matches!(
            state,
            OutboxState::Failed {
                reason: FailureReason::TooLarge,
                ..
            }
        )
    };
    hand.bench.outbox(is_refused).await;
    hand.nobody_reads(&[WORDS, MORE]);
    assert!(hand.world.record().went.is_empty());
    hand.bench.stop().await;
}
