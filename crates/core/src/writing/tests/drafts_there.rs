//! Drafts of accounts whose mail leaves from here, at their own server: at a mail server every version is another message, at Gmail the draft
//! stays and its message changes. At both none is lost, none is there twice, and what another device made is never overwritten.

use std::time::Duration;

use my_mail_compose::{Recipient, Sender};
use my_mail_gmail::fake::Fault;
use my_mail_model::MessageId;
use my_mail_store::{Agreed, DraftCopyState, DraftRow, OutboxRow, Protection};

use super::super::courier::Way;
use super::super::*;
use super::google::Google;
use super::handing::{LONG, MOMENT, WORDS};
use super::hidden;
use super::office::{Office, written};
use super::support::{Act, Bench, Mail};
use super::wire::Spot;
use super::world::{Moment, World, Wrong};

pub(super) const MORE: &str = "and what came later";

pub(super) struct Hand<W> {
    pub(super) world: W,
    pub(super) bench: Bench,
}

impl<W: World> Hand<W> {
    pub(super) async fn new() -> Self {
        Self::with(|_| ()).await
    }

    /// With other times.
    async fn with(change: impl FnOnce(&mut WritingConfig)) -> Self {
        let (world, mut bench) = W::open().await;
        bench.stop().await;
        change(&mut bench.config);
        bench.start();
        Self { world, bench }
    }

    /// The only draft there, once it is alone and has all these words.
    async fn alone(&self, words: &[&str]) -> Mail {
        let is_so = async || {
            let drafts = self.world.drafts();
            let has_all = |mail: &Mail| words.iter().all(|word| mail.html.contains(word));
            drafts.len() == 1 && has_all(&drafts[0])
        };
        self.bench.until("one draft is there", is_so).await;
        self.world.drafts().remove(0)
    }

    pub(super) async fn rows(&self) -> Vec<DraftRow> {
        self.bench.store.drafts().await.unwrap()
    }

    /// Everything of the only draft is there, and that is written down.
    async fn is_settled(&self) -> DraftRow {
        let is_so = async || {
            let rows = self.rows().await;
            rows.len() == 1
                && rows[0].saved_revision == rows[0].revision
                && self.world.is_tidy(&rows)
        };
        self.bench.until("it is written down", is_so).await;
        self.rows().await.remove(0)
    }

    /// The other account is there, too.
    pub(super) async fn both(&mut self) -> AccountId {
        let first = self.bench.account();
        let second = self.world.second_account(&self.bench).await;
        self.bench.stop().await;
        let mailboxes = vec![
            (first, self.world.mailbox(1)),
            (second, self.world.mailbox(2)),
        ];
        self.bench.mailboxes.send_replace(mailboxes);
        self.bench.start();
        self.world.folders(&self.bench).await;
        second
    }

    pub(super) async fn is_nowhere(&self) {
        let is_so = async || self.world.drafts().is_empty() && self.rows().await.is_empty();
        self.bench.until("it is gone here and there", is_so).await;
    }

    /// "Send anyway", or "Open as a draft" and Send: either way nobody is asked once more, it goes once, and nothing of it is left.
    async fn goes_after_the_answer(&mut self, draft: DraftId, is_opened: bool) {
        if is_opened {
            let compose = self.bench.next_compose();
            self.bench.send(WritingCommand::TakeBack { draft, compose });
            self.bench.content(compose).await;
            assert_eq!(self.bench.sends(compose).await, draft);
        } else {
            self.bench.send(WritingCommand::SendAgain { draft });
        }
        let sent = self
            .bench
            .notice(|notice| *notice == Notice::Sent { draft });
        sent.await;
        self.is_nowhere().await;
        assert_eq!(self.world.record().went.len(), 1);
    }

    pub(super) async fn closes(&mut self, compose: ComposeId) {
        self.bench.send(WritingCommand::Close {
            compose,
            lose: false,
        });
        self.bench.closed(compose).await;
    }
}

pub(super) fn is_asked(state: &OutboxState) -> bool {
    *state == OutboxState::GoneFromServer
}

fn is_said_to_be_gone(notice: &Notice) -> bool {
    matches!(
        notice,
        Notice::ChangedElsewhere {
            still_draft: false,
            ..
        }
    )
}

async fn all_of_it_is_there<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: "di@example.com".to_owned(),
    });
    hand.bench.attach(compose, "plan.txt", b"the plan");
    let is_there = |state: &DraftState| {
        matches!(state.save, SaveState::SavedThere { .. }) && state.files.len() == 1
    };
    hand.bench.state(compose, is_there).await;
    let has_file = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && drafts[0].files.len() == 1
    };
    hand.bench.until("its file is there", has_file).await;
    let mail = hand.alone(&[WORDS]).await;
    assert_eq!(
        mail.bcc,
        ["di@example.com"],
        "or nobody knows of them there"
    );
    assert_eq!(mail.files[0].bytes, b"the plan");
    hand.closes(compose).await;
    hand.is_settled().await;
    hand.alone(&[WORDS]).await;
    hand.bench.stop().await;
}

/// Every version is the whole mail: a file that names people in Bcc is in none before the user has said what becomes of them.
async fn a_file_that_is_asked_about_comes_later<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.bench.attach(compose, "offer.eml", hidden::MAIL);
    hand.bench.attach(compose, "plan.txt", b"the plan");
    let has = |hand: &Hand<W>, wanted: &[(&str, &[u8])]| {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && hidden::files_there(&drafts[0]) == wanted
    };
    let plan = ("plan.txt", &b"the plan"[..]);
    let is_there = async || has(&hand, &[plan]);
    hand.bench.until("the other file is there", is_there).await;
    let is_held = |state: &DraftState| {
        matches!(state.save, SaveState::SavedThere { held: 1, .. })
            && state.files.len() == 2
            && state.files[0].progress == FileProgress::Held
    };
    hand.bench.state(compose, is_held).await;
    hand.closes(compose).await;
    tokio::time::sleep(MOMENT).await;
    assert!(has(&hand, &[plan]));

    let draft = hand.rows().await[0].id;
    let (compose, _) = hand.bench.open(Start::Draft(draft)).await;
    hand.bench.state(compose, is_held).await;
    hand.bench.send(WritingCommand::LeaveHiddenIn {
        compose,
        send: false,
    });
    let is_there = async || has(&hand, &[("offer.eml", hidden::MAIL), plan]);
    hand.bench.until("it is there too", is_there).await;
    hand.closes(compose).await;
    hand.is_settled().await;
    hand.bench.stop().await;
}

async fn a_later_version_takes_the_place_of_the_one_before<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.alone(&[WORDS]).await;
    for word in [MORE, "and at the very end"] {
        hand.bench.write(compose, &format!("{WORDS} {word}"));
        hand.alone(&[WORDS, word]).await;
    }
    hand.is_settled().await;
    hand.bench.stop().await;
}

async fn while_it_is_open_not_every_word_goes_up<W: World>() {
    let mut hand = Hand::<W>::with(|config| config.save_there_every = LONG).await;
    let compose = hand.bench.written(WORDS).await;
    hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    tokio::time::sleep(MOMENT).await;
    let there = hand.alone(&[WORDS]).await;
    assert!(
        !there.html.contains(MORE),
        "all of it would go up each time"
    );
    let (_, body) = {
        let id = hand.rows().await[0].id;
        hand.bench.store.whole_draft(id).await.unwrap().unwrap()
    };
    assert!(body.contains(MORE), "on this computer it is saved");
    hand.closes(compose).await;
    hand.alone(&[WORDS, MORE]).await;
    hand.bench.stop().await;
}

async fn a_large_one_goes_up_when_its_window_is_closed<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.bench
        .attach(compose, "film.bin", &vec![7; 5 * 1024 * 1024 + 1]);
    let is_copied = async || {
        let rows = hand.rows().await;
        rows.iter()
            .any(|row| row.files.iter().any(|file| file.stored.is_some()))
    };
    hand.bench.until("the file is here", is_copied).await;
    tokio::time::sleep(MOMENT).await;
    assert!(hand.world.drafts().iter().all(|mail| mail.files.is_empty()));
    hand.closes(compose).await;
    let has_file = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && drafts[0].files.len() == 1
    };
    hand.bench.until("its file is there", has_file).await;
    hand.bench.stop().await;
}

async fn killed_before_that_is_written_down_it_is_there_once<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let gate = std::sync::Arc::clone(&hand.bench.config.save_gate);
    gate.hold();
    hand.bench.written(WORDS).await;
    gate.is_reached().await;
    hand.bench.kill().await;
    gate.open();
    assert_eq!(hand.world.drafts().len(), 1);
    hand.bench.start();
    hand.is_settled().await;
    tokio::time::sleep(MOMENT).await;
    hand.alone(&[WORDS]).await;
    hand.bench.stop().await;
}

async fn what_another_device_made_of_it_stays<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Text, "theirs");
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let has_both = |hand: &Hand<W>| {
        let drafts = hand.world.drafts();
        let has = |word: &str| drafts.iter().any(|mail| mail.html.contains(word));
        drafts.len() == 2 && has("theirs") && has(MORE)
    };
    hand.bench
        .until("both are there", async || has_both(&hand))
        .await;
    hand.closes(compose).await;
    tokio::time::sleep(MOMENT).await;
    assert!(has_both(&hand), "{:#?}", hand.world.drafts());
    hand.bench.stop().await;
}

async fn a_discarded_one_does_not_come_back<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.alone(&[WORDS]).await;
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    hand.bench.send(WritingCommand::Discard { compose });
    hand.bench.closed(compose).await;
    hand.is_nowhere().await;
    hand.bench.stop().await;
    hand.bench.start();
    tokio::time::sleep(MOMENT).await;
    assert!(hand.world.drafts().is_empty() && hand.rows().await.is_empty());
    hand.bench.stop().await;
}

async fn one_of_another_program_is_opened_and_stays_one<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: "di@example.com".to_owned(),
    });
    hand.bench.attach(compose, "plan.txt", b"the plan");
    let has_file = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && drafts[0].files.len() == 1
    };
    hand.bench.until("its file is there", has_file).await;
    hand.closes(compose).await;
    hand.is_settled().await;
    let mail = hand.alone(&[WORDS]).await;
    // Another program writes it anew, and nothing here knows of that.
    hand.world.act(&mail.id, Act::Text, "theirs");
    let mail = hand.alone(&[WORDS, "theirs"]).await;
    let account = hand.bench.account();
    let known = hand.world.known(&hand.bench, account, &mail.id, true).await;
    let (compose, content) = hand.bench.open(Start::Message(known)).await;
    assert!(content.body.contains("theirs"));
    hand.bench.write(compose, &format!("{WORDS} theirs {MORE}"));
    let mail = hand.alone(&[WORDS, "theirs", MORE]).await;
    assert_eq!(mail.bcc, ["di@example.com"]);
    assert_eq!(mail.files.len(), 1);
    assert_eq!(mail.files[0].bytes, b"the plan");
    hand.closes(compose).await;
    hand.bench.stop().await;
}

async fn it_moves_to_the_other_account<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let second = hand.both().await;
    let compose = hand.bench.written(WORDS).await;
    assert_eq!(hand.alone(&[WORDS]).await.owner, 1);
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let is_there = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && drafts[0].owner == 2
    };
    hand.bench.until("it is at the other one", is_there).await;
    hand.closes(compose).await;
    hand.alone(&[WORDS]).await;
    hand.bench.stop().await;
}

async fn one_that_is_gone_there_is_not_sent_unasked<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let draft = hand.bench.sends(compose).await;
    hand.bench.outbox(is_asked).await;
    let went = |hand: &Hand<W>| hand.world.record().went.len();
    assert_eq!(went(&hand), 0, "it may have been sent there");
    hand.bench.send(WritingCommand::SendAgain { draft });
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    assert_eq!(went(&hand), 1);
    assert!(hand.world.drafts().is_empty());
    hand.bench.stop().await;
}

/// Send is pressed while a save finds out that the version before is gone. The one it made is there, and goes with the mail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_a_mail_server_one_saved_beside_one_that_is_gone_goes_with_its_mail() {
    for is_opened in [false, true] {
        let mut hand = Hand::<Office<false>>::new().await;
        let compose = hand.bench.written(WORDS).await;
        let mail = hand.alone(&[WORDS]).await;
        hand.is_settled().await;
        hand.world.act(&mail.id, Act::Deleted, "theirs");
        let gate = std::sync::Arc::clone(&hand.bench.config.save_gate);
        gate.hold();
        hand.bench.write(compose, &format!("{WORDS} {MORE}"));
        gate.is_reached().await;
        let draft = hand.bench.sends(compose).await;
        gate.open();
        hand.bench.outbox(is_asked).await;
        assert!(hand.world.record().went.is_empty());
        hand.alone(&[WORDS, MORE]).await;
        hand.goes_after_the_answer(draft, is_opened).await;
        hand.bench.stop().await;
    }
}

/// my-mail ends while it finds out that the draft is gone. Nobody could be told, so the next start tells it, and Send does not go past that.
async fn that_it_is_gone_is_said_after_the_next_start<W: World>() {
    let mut hand = Hand::<W>::with(|config| {
        config.save_there_every = LONG;
        // Nobody reads as quickly as this test presses Send.
        config.time_to_see = LONG;
    })
    .await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    let draft = hand.is_settled().await.id;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let is_here = async || {
        let row = hand.rows().await.remove(0);
        row.revision > row.saved_revision
    };
    hand.bench.until("it is on this computer", is_here).await;
    hand.bench.stop().await;
    assert!(hand.rows().await[0].was_gone);
    hand.alone(&[WORDS, MORE]).await;
    hand.bench.start();
    let (compose, _) = hand.bench.open(Start::Draft(draft)).await;
    hand.bench.notice(is_said_to_be_gone).await;
    hand.bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    let blocker = hand.bench.find(|event| match event {
        WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
        WritingEvent::Closed { how, .. } => panic!("{how:?}"),
        _ => None,
    });
    assert_eq!(blocker.await, SendBlocker::SentElsewhere);
    let is_known = async || !hand.rows().await[0].was_gone;
    hand.bench.until("it was said", is_known).await;
    assert!(hand.world.record().went.is_empty());
    hand.bench.stop().await;
}

/// The same when Send was pressed before my-mail ended: the outbox asks after the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_a_mail_server_that_it_is_gone_is_asked_after_the_next_start() {
    let mut hand = Hand::<Office<false>>::new().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let gate = std::sync::Arc::clone(&hand.bench.config.save_gate);
    gate.hold();
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    gate.is_reached().await;
    let draft = hand.bench.sends(compose).await;
    // The version is there, and what it found is not written down.
    hand.bench.kill().await;
    gate.open();
    hand.bench.start();
    hand.bench.outbox(is_asked).await;
    assert!(hand.world.record().went.is_empty());
    hand.goes_after_the_answer(draft, false).await;
    hand.bench.stop().await;
}

async fn once_it_is_sent_nothing_of_it_is_in_drafts<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.alone(&[WORDS]).await;
    let draft = hand.bench.sends(compose).await;
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    hand.is_nowhere().await;
    assert_eq!(hand.world.record().went.len(), 1);
    hand.bench.stop().await;
}

/// Another device sent what was left in the first account, or deleted it: nobody can say, so the user hears of it while the mail is still open.
async fn what_was_left_behind_and_is_gone_is_told<W: World>() {
    let mut hand = Hand::<W>::new().await;
    let second = hand.both().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Sent, "theirs");
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    hand.bench.notice(is_said_to_be_gone).await;
    hand.bench.stop().await;
}

macro_rules! at_both {
    ($($name:ident),* $(,)?) => {
        mod at_a_mail_server {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::$name::<super::Office<false>>().await;
            })*
        }

        mod at_gmail {
            $(#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $name() {
                super::$name::<super::Google>().await;
            })*
        }
    };
}

at_both!(
    all_of_it_is_there,
    a_file_that_is_asked_about_comes_later,
    a_later_version_takes_the_place_of_the_one_before,
    while_it_is_open_not_every_word_goes_up,
    a_large_one_goes_up_when_its_window_is_closed,
    killed_before_that_is_written_down_it_is_there_once,
    what_another_device_made_of_it_stays,
    a_discarded_one_does_not_come_back,
    one_of_another_program_is_opened_and_stays_one,
    it_moves_to_the_other_account,
    what_was_left_behind_and_is_gone_is_told,
    one_that_is_gone_there_is_not_sent_unasked,
    that_it_is_gone_is_said_after_the_next_start,
    once_it_is_sent_nothing_of_it_is_in_drafts,
);

/// Lays a draft of another program into Drafts, and opens it.
async fn opened(hand: &mut Hand<Office<false>>, mail: &Mail) -> ComposeId {
    let raw = written(mail);
    let imap = &hand.world.post(1).imap;
    imap.folder("Drafts", |drafts| drafts.add(&raw));
    let there = hand.alone(&[WORDS]).await;
    let account = hand.bench.account();
    let known = hand
        .world
        .known(&hand.bench, account, &there.id, true)
        .await;
    hand.bench.open(Start::Message(known)).await.0
}

fn theirs(internet_id: Option<&str>) -> Mail {
    Mail {
        subject: "Lunch".to_owned(),
        html: format!("<p>{WORDS}</p>"),
        to: vec!["sam@example.com".to_owned()],
        answers: Some("question@example.org".to_owned()),
        internet_id: internet_id.map(str::to_owned),
        ..Mail::default()
    }
}

/// What another program answered with it stays so, although nobody here knows that message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_draft_of_another_program_stays_an_answer() {
    let mut hand = Hand::<Office<false>>::new().await;
    let compose = opened(&mut hand, &theirs(Some("one@example.org"))).await;
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let mail = hand.alone(&[WORDS, MORE]).await;
    assert_eq!(mail.answers.as_deref(), Some("question@example.org"));
    assert_ne!(mail.internet_id.as_deref(), Some("one@example.org"));
    let draft = hand.bench.sends(compose).await;
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    let (_, went) = hand.world.record().went.pop().unwrap();
    assert_eq!(went.answers.as_deref(), Some("question@example.org"));
    hand.is_nowhere().await;
    hand.bench.stop().await;
}

/// A message without a name cannot be found again, so nothing takes its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_without_a_name_is_opened_as_a_copy() {
    let mut hand = Hand::<Office<false>>::new().await;
    let compose = opened(&mut hand, &theirs(None)).await;
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let are_two = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 2 && drafts.iter().any(|mail| mail.html.contains(MORE))
    };
    hand.bench.until("ours is beside it", are_two).await;
    hand.bench.send(WritingCommand::Discard { compose });
    hand.bench.closed(compose).await;
    let mail = hand.alone(&[WORDS]).await;
    assert_eq!(
        mail.internet_id, None,
        "the other one is not ours to delete"
    );
    hand.bench.stop().await;
}

/// The server said that it took it, and it is not there: another device was quicker than our look.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_was_taken_and_never_seen_is_asked_about() {
    let mut hand = Hand::<Office<false>>::with(|config| config.late_patience = LONG).await;
    hand.world
        .act_around(Moment::Make, true, Act::Sent, "theirs".to_owned());
    let compose = hand.bench.written(WORDS).await;
    let is_gone = async || hand.world.record().acts.len() == 1;
    hand.bench.until("another device sent it", is_gone).await;
    let draft = hand.bench.sends(compose).await;
    hand.bench.outbox(is_asked).await;
    assert!(hand.world.record().went.iter().all(|(is_ours, _)| !is_ours));
    // It goes once more from here, as the user wants, and nobody is asked again.
    hand.bench.send(WritingCommand::SendAgain { draft });
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    hand.is_nowhere().await;
    let went = hand.world.record().went;
    assert_eq!(went.iter().filter(|(is_ours, _)| *is_ours).count(), 1);
    hand.bench.stop().await;
}

/// The answer to a draft was lost, and another device wrote in it at once. It kept the name we gave it, so it is known that ours was
/// there, and the user hears that there are two.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_was_never_heard_of_and_changed_is_known_by_its_name() {
    let mut hand = Hand::<Office<false>>::new().await;
    hand.world.fail(Moment::Make, Wrong::Lost);
    hand.world
        .act_around(Moment::Make, true, Act::Text, "theirs".to_owned());
    hand.bench.written(WORDS).await;
    hand.bench.notice(is_said_to_be_gone).await;
    let are_two = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 2 && drafts.iter().any(|mail| mail.html.contains("theirs"))
    };
    hand.bench.until("ours is beside it", are_two).await;
    // Said once, and nothing goes up again.
    tokio::time::sleep(hand.bench.config.late_patience * 2).await;
    assert_eq!(hand.world.drafts().len(), 2);
    hand.bench.stop().await;
}

/// The same, and the other device sends what it made of it before our look is given up. Nothing has our name any more by then, and it is known
/// all the same that ours was there: the user is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_was_never_heard_of_changed_and_sent_is_asked_about() {
    let mut hand = Hand::<Office<false>>::with(|config| config.late_patience = LONG).await;
    hand.world.fail(Moment::Make, Wrong::Lost);
    hand.world
        .act_around(Moment::Make, true, Act::Text, "theirs".to_owned());
    let compose = hand.bench.written(WORDS).await;
    let is_noted = async || {
        let rows = hand.rows().await;
        let mut copies = rows.iter().flat_map(|row| &row.copies);
        copies.any(|copy| copy.state == DraftCopyState::Asked && copy.remote.is_some())
    };
    hand.bench.until("its name was seen", is_noted).await;
    let theirs = hand.world.drafts().remove(0);
    hand.world.act(&theirs.id, Act::Sent, "theirs");
    let draft = hand.bench.sends(compose).await;
    hand.bench.outbox(is_asked).await;
    assert!(hand.world.record().went.iter().all(|(is_ours, _)| !is_ours));
    hand.bench.send(WritingCommand::SendAgain { draft });
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    hand.is_nowhere().await;
    hand.bench.stop().await;
}

/// Its upload was not heard of when the mail moved to the other account. It is found and noted there, another device sends it just before it
/// is removed, and the server's answer is lost: the next look knows that it was there, and the user is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_is_sent_while_it_is_removed_is_asked_about() {
    let mut hand = Hand::<Office<false>>::with(|config| config.late_patience = LONG).await;
    let second = hand.both().await;
    let gate = hand.world.hold(Spot::Make, 0, true);
    let compose = hand.bench.written(WORDS).await;
    gate.reached().await;
    hand.world
        .act_around(Moment::Bin, false, Act::Sent, "theirs".to_owned());
    hand.world.fail(Moment::Bin, Wrong::Lost);
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    hand.bench.sends(compose).await;
    hand.bench.outbox(is_asked).await;
    gate.open();
    let went = hand.world.record().went;
    assert!(went.len() == 1 && !went[0].0, "{went:?}");
    hand.bench.stop().await;
}

/// At Gmail it is known before the next version is there. Whoever presses Send meanwhile hears it first, and it goes when they press it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_gmail_send_stops_while_one_is_saved_beside_one_that_is_gone() {
    let mut hand = Hand::<Google>::new().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let gate = std::sync::Arc::clone(&hand.bench.config.save_gate);
    gate.hold();
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    gate.is_reached().await;
    hand.bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    let blocker = hand.bench.find(|event| match event {
        WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
        _ => None,
    });
    assert_eq!(blocker.await, SendBlocker::SentElsewhere);
    gate.open();
    hand.alone(&[WORDS, MORE]).await;
    assert!(hand.world.record().went.is_empty());
    // They have read it.
    tokio::time::sleep(hand.bench.config.time_to_see).await;
    let draft = hand.bench.sends(compose).await;
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    hand.is_nowhere().await;
    assert_eq!(hand.world.record().went.len(), 1);
    hand.bench.stop().await;
}

/// What was left in the first account is found gone late, when the window is closed and nothing is left to do for the mail: that is said right
/// then, not after the next start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_left_behind_and_is_gone_is_told_after_the_window_closed() {
    let mut hand = Hand::<Google>::new().await;
    let second = hand.both().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    let gate = hand.world.hold(Moment::Look, false);
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let is_there = async || {
        let drafts = hand.world.drafts();
        drafts.len() == 1 && drafts[0].owner == 2
    };
    hand.bench.until("it is at the other one", is_there).await;
    gate.reached().await;
    hand.closes(compose).await;
    assert!(hand.rows().await.iter().all(|row| !row.was_gone));
    gate.open();
    hand.bench.notice(is_said_to_be_gone).await;
    hand.bench.stop().await;
}

/// The same when the mail has gone from the second account by then: it is no draft of its own any more, and that is said as it is,
/// also when my-mail was started again in between and the mail is known no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_left_behind_and_is_gone_is_told_after_the_mail_went() {
    for is_ended in [false, true] {
        after_the_mail_went(is_ended).await;
    }
}

async fn after_the_mail_went(is_ended: bool) {
    let mut hand = Hand::<Google>::new().await;
    let second = hand.both().await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    // For longer than the mail waits to hear what became of it.
    let first = hand.world.gmail(1);
    first.fail("GET drafts/", 1000, Fault::status(503, "backendError"));
    hand.bench.send(WritingCommand::SetAccount {
        compose,
        account: second,
    });
    let draft = hand.bench.sends(compose).await;
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    let is_out = async || hand.rows().await.iter().all(|row| row.id != draft);
    hand.bench.until("nothing is left of it here", is_out).await;
    if is_ended {
        hand.bench.kill().await;
        let rows = hand.rows().await;
        assert!(rows.iter().all(|row| row.dropped && row.left_for.is_none()));
        hand.world.gmail(1).work_again();
        hand.bench.start();
    } else {
        hand.world.gmail(1).work_again();
    }
    let is_said = |notice: &Notice| {
        assert!(!is_said_to_be_gone(notice), "{notice:?}");
        matches!(notice, Notice::EarlierGone { draft: of, .. } if is_ended || *of == draft)
    };
    hand.bench.notice(is_said).await;
    hand.bench.stop().await;
}

/// The draft at Gmail is gone, and the answer to making another one is lost: that the first one was gone is said all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn that_it_was_gone_is_said_before_another_one_is_there() {
    let mut hand = Hand::<Google>::with(|config| config.late_patience = LONG).await;
    let compose = hand.bench.written(WORDS).await;
    let mail = hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.act(&mail.id, Act::Deleted, "theirs");
    hand.world.fail(Moment::Make, Wrong::NotDone);
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    hand.bench.notice(is_said_to_be_gone).await;
    assert!(hand.world.drafts().is_empty());
    let is_asked_for = async || {
        let rows = hand.rows().await;
        let copies = &rows[0].copies;
        !rows[0].was_gone && copies.len() == 1 && copies[0].state == DraftCopyState::Asked
    };
    hand.bench
        .until("only another one is asked for", is_asked_for)
        .await;
    assert!(hand.world.record().went.is_empty());
    hand.bench.stop().await;
}

/// An update nobody answered for, and nothing is tried again before Send is pressed.
async fn with_a_lost_update(how: Wrong) -> (Hand<Google>, ComposeId) {
    let mut hand = Hand::<Google>::with(|config| {
        config.late_patience = LONG;
        config.pauses = [LONG; 4];
        config.retry_after = LONG;
    })
    .await;
    let compose = hand.bench.written(WORDS).await;
    hand.alone(&[WORDS]).await;
    hand.is_settled().await;
    hand.world.fail(Moment::Write, how);
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let is_lost = |state: &DraftState| matches!(state.save, SaveState::Warning(_));
    hand.bench.state(compose, is_lost).await;
    let copies = hand.rows().await.remove(0).copies;
    let has = |state: DraftCopyState| copies.iter().any(|copy| copy.state == state);
    assert!(has(DraftCopyState::There) && has(DraftCopyState::Asked));
    (hand, compose)
}

/// What was asked for with the draft that is gone is forgotten with it, or its answer would be asked for again and again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_lost_update_it_is_asked_about_once() {
    for how in [Wrong::Lost, Wrong::NotDone] {
        for is_opened in [false, true] {
            let (mut hand, compose) = with_a_lost_update(how).await;
            let id = hand.world.drafts().remove(0).id;
            hand.world.act(&id, Act::Deleted, "theirs");
            let draft = hand.bench.sends(compose).await;
            hand.bench.outbox(is_asked).await;
            assert!(hand.world.record().went.is_empty(), "{how:?}");
            hand.goes_after_the_answer(draft, is_opened).await;
            hand.bench.stop().await;
        }
    }
}

/// Another device changed the draft after an update nobody answered for: that is said once, and the mail goes beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_lost_update_it_parts_once() {
    for how in [Wrong::Lost, Wrong::NotDone] {
        let (mut hand, compose) = with_a_lost_update(how).await;
        let id = hand.world.drafts().remove(0).id;
        hand.world.act(&id, Act::Text, "theirs");
        let draft = hand.bench.sends(compose).await;
        let mut partings = 0;
        let is_told = |event: &WritingEvent| match event {
            WritingEvent::Notice(Notice::ChangedElsewhere { still_draft, .. }) => {
                assert!(*still_draft);
                Some(false)
            }
            WritingEvent::Notice(Notice::Sent { draft: sent }) if *sent == draft => Some(true),
            _ => None,
        };
        while !hand.bench.find(&is_told).await {
            partings += 1;
        }
        assert_eq!(partings, 1, "{how:?}");
        assert_eq!(hand.world.record().went.len(), 1);
        hand.alone(&["theirs"]).await;
        hand.bench.stop().await;
    }
}

/// The folder was numbered anew and its search is behind: the draft that was thrown away is not taken for one that is gone, and is removed
/// once it is found. Only when that takes too long is it given up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_is_not_found_in_a_new_numbering_does_not_stay() {
    for is_found in [true, false] {
        let mut hand = Hand::<Office<false>>::with(|config| {
            if is_found {
                config.late_patience = LONG;
            }
        })
        .await;
        let compose = hand.bench.written(WORDS).await;
        hand.alone(&[WORDS]).await;
        hand.closes(compose).await;
        let draft = hand.is_settled().await.id;
        hand.bench.stop().await;
        let imap = hand.world.post(1).imap.clone();
        let ours = imap.folder("Drafts", |folder| {
            folder.validity += 1;
            let ours = folder.mails[0].uid;
            // Beyond those that are looked at one by one.
            for number in 0..250 {
                folder.add(&written(&theirs(Some(&format!("{number}@example.org")))));
            }
            ours
        });
        let hidden = std::iter::once(ours).collect();
        imap.state()
            .not_searchable
            .insert("Drafts".to_owned(), hidden);
        let is_there = || {
            imap.folder("Drafts", |folder| {
                let mut mails = folder.mails.iter();
                mails.any(|mail| mail.uid == ours && !mail.flags.contains("\\Deleted"))
            })
        };
        hand.bench.start();
        let (compose, _) = hand.bench.open(Start::Draft(draft)).await;
        hand.bench.send(WritingCommand::Discard { compose });
        hand.bench.closed(compose).await;
        if is_found {
            tokio::time::sleep(2 * MOMENT).await;
            assert!(is_there());
            assert_eq!(hand.rows().await.len(), 1, "it is still to be removed");
            imap.state().not_searchable.clear();
        }
        let is_given_up = async || hand.rows().await.is_empty();
        hand.bench
            .until("nothing is left to be done", is_given_up)
            .await;
        assert_eq!(is_there(), !is_found);
        hand.bench.stop().await;
    }
}

/// What goes out signed or encrypted is not at a server in a form that whoever reads the mailbox can read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_goes_out_protected_is_not_saved_readable() {
    let mut hand = Hand::<Office<false>>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.closes(compose).await;
    let draft = hand.is_settled().await.id;
    let store = &hand.bench.store;
    let (row, body) = store.whole_draft(draft).await.unwrap().unwrap();
    let in_outbox = |protection| DraftRow {
        outbox: Some(OutboxRow {
            state: "queued".to_owned(),
            attempts: 0,
            counted: 0,
            unanswered: false,
            uploads_pending: false,
            queued_at: my_mail_model::Timestamp::now(),
            agreed: Agreed {
                protection,
                ..row.as_it_is()
            },
        }),
        ..row.clone()
    };
    // Only the switch is on: nothing is in the outbox yet, and nothing after "Undo".
    let to_be = |protection| DraftRow {
        protection,
        ..row.clone()
    };
    let cases = [
        (row.clone(), true),
        (to_be(Protection::Signed), false),
        (to_be(Protection::Encrypted), false),
        (in_outbox(Protection::None), true),
        (in_outbox(Protection::Signed), false),
        (in_outbox(Protection::Encrypted), false),
    ];
    for (row, is_made) in cases {
        let from = Sender {
            account: row.account,
            address: Recipient::new("Ann", "ann@example.org".parse().unwrap()),
        };
        let made = versions::make(store, row, body.clone(), from).await;
        assert_eq!(made.unwrap().is_some(), is_made);
    }
    hand.bench.stop().await;
}

/// What is made here goes from here, also at Microsoft; and what was laid there as a message is taken away as one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_microsoft_a_protected_draft_goes_the_way_of_a_message() {
    let mut hand = Hand::<Office<false>>::new().await;
    let compose = hand.bench.written(WORDS).await;
    hand.closes(compose).await;
    let with_copy = hand.is_settled().await;
    assert_eq!(with_copy.copies.len(), 1);
    let without = DraftRow {
        copies: Vec::new(),
        ..with_copy.clone()
    };
    for protection in [Protection::Signed, Protection::Encrypted] {
        let row = DraftRow {
            protection,
            ..without.clone()
        };
        assert_eq!(Way::ServerDraft.of(&row), Way::Parcel);
    }
    assert_eq!(Way::ServerDraft.of(&with_copy), Way::Parcel);
    assert_eq!(Way::ServerDraft.of(&without), Way::ServerDraft);
    assert_eq!(Way::Parcel.of(&without), Way::Parcel);
    hand.bench.stop().await;
}

/// Lays the message `raw` into Drafts; its number here.
async fn lies(hand: &Hand<Office<false>>, raw: &str) -> MessageId {
    let imap = &hand.world.post(1).imap;
    imap.folder("Drafts", |drafts| drafts.add(raw.as_bytes()));
    let there = hand.alone(&[]).await;
    let account = hand.bench.account();
    let known = hand.world.known(&hand.bench, account, &there.id, true);
    known.await
}

const HEADER: &str = "From: Ann <ann@example.org>\r\nTo: sam@example.com\r\n\
    Date: Thu, 24 Dec 2026 08:00:00 +0000\r\nSubject: ...\r\nMessage-ID: <theirs@example.org>\r\n\
    MIME-Version: 1.0\r\n";

/// Another program encrypted it. Opened here it would be empty, and the first word would take its place: it is not opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_another_program_encrypted_is_not_taken_over() {
    let pgp = "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n\
        --b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
        --b\r\nContent-Type: application/octet-stream; name=encrypted.asc\r\n\r\n\
        -----BEGIN PGP MESSAGE-----\r\n\r\nwx4=\r\n-----END PGP MESSAGE-----\r\n--b--\r\n";
    let smime = "Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\r\n\
        Content-Transfer-Encoding: base64\r\n\r\nMIAG\r\n";
    for sealed in [pgp, smime] {
        let mut hand = Hand::<Office<false>>::new().await;
        let message = lies(&hand, &format!("{HEADER}{sealed}")).await;
        let before = hand.alone(&[]).await;
        let compose = hand.bench.next_compose();
        let start = Start::Message(message);
        hand.bench.send(WritingCommand::Open { compose, start });
        let why = hand.bench.find(|event| match event {
            WritingEvent::NotOpened { problem, .. } => Some(problem.reason),
            _ => None,
        });
        assert_eq!(why.await, crate::ProblemReason::EncryptedElsewhere);
        assert_eq!(hand.rows().await, [] as [my_mail_store::DraftRow; 0]);
        assert_eq!(hand.alone(&[]).await.id, before.id);
        hand.bench.stop().await;
    }
}

/// Another program signed it: what is written here has no signature, so it becomes another draft.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_another_program_signed_stays_beside_ours() {
    let signed = format!(
        "{HEADER}Content-Type: multipart/signed; micalg=pgp-sha256; protocol=\"application/pgp-signature\"; boundary=b\r\n\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\n{WORDS}\r\n\
         --b\r\nContent-Type: application/pgp-signature; name=signature.asc\r\n\r\n\
         -----BEGIN PGP SIGNATURE-----\r\n\r\nwsB=\r\n-----END PGP SIGNATURE-----\r\n--b--\r\n"
    );
    let mut hand = Hand::<Office<false>>::new().await;
    let message = lies(&hand, &signed).await;
    let before = hand.alone(&[WORDS]).await;
    let (compose, content) = hand.bench.open(Start::Message(message)).await;
    assert!(content.body.contains(WORDS));
    hand.bench.write(compose, &format!("{WORDS} {MORE}"));
    let are_two = async || {
        let drafts = hand.world.drafts();
        let is_theirs = |mail: &&Mail| mail.id == before.id && !mail.html.contains(MORE);
        drafts.len() == 2 && drafts.iter().filter(is_theirs).count() == 1
    };
    hand.bench.until("ours is beside it", are_two).await;
    hand.bench.stop().await;
}

/// Between Microsoft, which knows a draft by its number, and a server that knows messages only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_moves_from_a_mail_server_to_microsoft_and_back() {
    let mut hand = Hand::<Office<true>>::new().await;
    let first = hand.bench.account();
    let second = hand.both().await;
    let compose = hand.bench.written(WORDS).await;
    hand.bench.attach(compose, "plan.txt", b"the plan");
    let owner = hand.alone(&[WORDS]).await.owner;
    for (account, is_back) in [(second, false), (first, true)] {
        hand.bench
            .send(WritingCommand::SetAccount { compose, account });
        let is_there = async || {
            let drafts = hand.world.drafts();
            drafts.len() == 1 && (drafts[0].owner == owner) == is_back && drafts[0].files.len() == 1
        };
        hand.bench.until("it is at the other one", is_there).await;
    }
    hand.closes(compose).await;
    hand.alone(&[WORDS]).await;
    hand.bench.stop().await;
}

/// A server without a folder for drafts: it stays on this computer, which the window says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_place_for_drafts_it_is_on_this_computer() {
    let mut hand = Hand::<Office<false>>::new().await;
    let folders = hand.bench.store.folders(hand.bench.account()).await;
    let drafts = folders.unwrap();
    let drafts = drafts
        .iter()
        .find(|one| one.role == my_mail_model::FolderRole::Drafts);
    let name = drafts.unwrap().server_id.as_str().to_owned();
    hand.bench
        .execute(&format!("DELETE FROM folders WHERE server_id = '{name}'"));
    let compose = hand.bench.written(WORDS).await;
    let is_here = |state: &DraftState| matches!(state.save, SaveState::Here { .. });
    hand.bench.state(compose, is_here).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(hand.world.drafts().is_empty());
    hand.closes(compose).await;
    assert_eq!(hand.rows().await.len(), 1);
    hand.bench.stop().await;
}
