//! The hub sends through an outgoing server: every end of an attempt, at every point where it can break, and what is stored of it.
//! What goes, goes once, and of whatever nobody can know the user is asked.

use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::FailureReason;
use my_mail_store::{DraftRow, ParcelState};
use my_mail_sync::Connectivity;

use super::super::*;
use super::office::{Office, read};
use super::post_office::imap::EVERYTHING;
use super::post_office::{Keeps, Moment as Step, Trouble, field};
use super::support::{Bench, Refusal};
use super::wire::{Fate, Spot};
use super::world::World as _;

pub(super) const WORDS: &str = "The words that must not be lost";
/// What the user would come back to only another day.
pub(super) const LONG: Duration = Duration::from_hours(1);
/// More than any attempt takes that would begin although it must not.
pub(super) const MOMENT: Duration = Duration::from_millis(400);

pub(super) struct Hand {
    pub(super) office: Office<false>,
    pub(super) bench: Bench,
}

impl Hand {
    /// At a server that puts no copies into Sent, where nothing tells whether a mail left.
    async fn new() -> Self {
        Self::at(Keeps::Nothing, |_| ()).await
    }

    /// At a server that does so or not, with other times.
    pub(super) async fn at(keeps: Keeps, change: impl FnOnce(&mut WritingConfig)) -> Self {
        let (office, bench) = Office::with(EVERYTHING, keeps).await;
        let mut hand = Self { office, bench };
        hand.bench.stop().await;
        change(&mut hand.bench.config);
        hand.bench.start();
        hand
    }

    /// No draft of it is at the server before it is sent, so all that is uploaded and looked for is the copy.
    pub(super) async fn unsaved_at(keeps: Keeps, change: impl FnOnce(&mut WritingConfig)) -> Self {
        let calm = |config: &mut WritingConfig| {
            (config.save_after, config.save_at_least) = (LONG, LONG);
            change(config);
        };
        Self::at(keeps, calm).await
    }

    /// With other times.
    async fn with(change: impl FnOnce(&mut WritingConfig)) -> Self {
        Self::at(Keeps::Nothing, change).await
    }

    pub(super) async fn sends(&mut self, words: &str) -> DraftId {
        if self.bench.config.save_after == LONG {
            let compose = self.bench.typed().await;
            return self.bench.sends_typed(compose, words).await;
        }
        let compose = self.bench.written(words).await;
        self.bench.sends(compose).await
    }

    pub(super) async fn row(&self, draft: DraftId) -> DraftRow {
        self.stored(draft).await.unwrap()
    }

    pub(super) async fn stored(&self, draft: DraftId) -> Option<DraftRow> {
        self.bench.store.draft(draft).await.unwrap()
    }

    /// The texts of what the server took, in order.
    pub(super) fn taken(&self) -> Vec<String> {
        let taken = self.office.post(1).taken();
        taken.iter().map(|one| read(&one.message).html).collect()
    }

    /// It is in the outbox no more, and once its copy in Sent is settled nothing of it is here.
    pub(super) async fn is_gone(&mut self, draft: DraftId) {
        self.bench.outbox_is_empty().await;
        let is_so = async || self.stored(draft).await.is_none();
        self.bench.until("it is gone from here", is_so).await;
    }

    /// It was sent once, and nothing is left of it here.
    pub(super) async fn is_over(&mut self, draft: DraftId, words: &str) {
        self.is_gone(draft).await;
        let taken = self.taken();
        assert_eq!(taken.len(), 1);
        assert!(taken[0].contains(words));
    }

    /// Its account signs in anew, as after a new password.
    pub(super) fn renewed(&self) {
        let account = self.bench.account();
        let mailboxes = vec![(account, self.office.mailbox(1))];
        self.bench.mailboxes.send_replace(mailboxes);
    }

    fn commands(&self, word: &str) -> usize {
        let all = self.office.post(1).commands();
        all.iter().filter(|line| line.starts_with(word)).count()
    }

    pub(super) async fn answered(&mut self, task: OutboxTask) -> Result<(), Problem> {
        self.bench
            .find(|event| match event {
                WritingEvent::Answered { to, result, .. } if *to == task => Some(result.clone()),
                _ => None,
            })
            .await
    }

    pub(super) async fn unsure(&mut self) {
        self.bench
            .outbox(|state| *state == OutboxState::Unsure)
            .await;
    }

    pub(super) async fn refused_in_doubt(&mut self, reason: FailureReason) {
        let state = OutboxState::NotSentAgain { reason };
        self.bench.outbox(|is| *is == state).await;
    }

    /// The first attempt has no answer, and the next one is refused for good.
    pub(super) async fn sends_in_vain(&mut self) -> DraftId {
        self.office.goes_wrong(Spot::End, Fate::Lost);
        let draft = self.sends(WORDS).await;
        self.unsure().await;
        self.office.post(1).trouble(Step::End, Trouble::Never);
        self.bench.send(WritingCommand::SendAgain { draft });
        self.refused_in_doubt(FailureReason::Refused).await;
        draft
    }

    async fn failed(&mut self, wanted: FailureReason) {
        let is_it = |state: &OutboxState| matches!(state, OutboxState::Failed { reason, .. } if *reason == wanted);
        self.bench.outbox(is_it).await;
    }
}

fn state_of(row: &DraftRow) -> &str {
    &row.outbox.as_ref().unwrap().state
}

// ----- What is written down, and when -----

#[tokio::test]
async fn it_goes_once_and_every_step_is_written_down_before_it() {
    let mut hand = Hand::new().await;
    let begun = hand.office.hold(Spot::Data, 0, false);
    let ending = hand.office.hold(Spot::End, 0, false);
    let draft = hand.sends(WORDS).await;
    begun.reached().await;
    let row = hand.row(draft).await;
    assert_eq!(state_of(&row), "sending:1");
    assert_eq!(row.parcels[0].marked_at, None);
    begun.open();
    ending.reached().await;
    let row = hand.row(draft).await;
    assert!(row.parcels[0].marked_at.is_some(), "nobody can know now");
    assert_eq!(row.parcels[0].state, ParcelState::Waiting);
    ending.open();
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    hand.is_over(draft, WORDS).await;
    let taken = hand.office.post(1).taken();
    let row = &row.parcels[0];
    let sent = read(&taken[0].message);
    assert_eq!(
        sent.internet_id.as_deref(),
        Some(row.internet_id.as_str().trim_matches(['<', '>']))
    );
    assert_eq!(taken[0].from, row.sender.as_str());
    hand.bench.stop().await;
}

#[tokio::test]
async fn what_cannot_be_written_down_does_not_go() {
    for refusal in [Refusal::Begin, Refusal::Mark] {
        let mut hand = Hand::new().await;
        hand.bench.refuse(refusal);
        let draft = hand.sends(WORDS).await;
        hand.bench
            .outbox(|state| matches!(state, OutboxState::Later { .. }))
            .await;
        tokio::time::sleep(MOMENT).await;
        assert_eq!(hand.taken().len(), 0, "{refusal:?}");
        assert!(hand.row(draft).await.parcels[0].is_certainly_here());
        hand.bench.allow(refusal);
        hand.is_over(draft, WORDS).await;
        hand.bench.stop().await;
    }
}

/// The disk is full right when the server has it: nothing is done again, and the user is told once.
#[tokio::test]
async fn an_end_that_cannot_be_written_down_is_not_forgotten() {
    let mut hand = Hand::new().await;
    hand.bench.refuse(Refusal::Settle);
    let draft = hand.sends(WORDS).await;
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    tokio::time::sleep(MOMENT).await;
    let row = hand.row(draft).await;
    assert!(!row.parcels[0].is_certainly_here(), "{row:?}");
    assert_eq!(hand.taken().len(), 1);
    hand.bench.allow(Refusal::Settle);
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

// ----- How an attempt ends -----

/// Before its end left it did not go, whatever happened, so it goes again without a word to the user.
#[tokio::test]
async fn cut_off_before_its_end_it_goes_again_by_itself() {
    for spot in [Spot::Sender, Spot::Recipient, Spot::Data, Spot::Inside] {
        let mut hand = Hand::new().await;
        hand.office.goes_wrong(spot, Fate::NotDone);
        let draft = hand.sends(WORDS).await;
        let first = hand
            .bench
            .notice(|notice| matches!(notice, Notice::Sent { .. } | Notice::Unsure { .. }))
            .await;
        assert_eq!(first, Notice::Sent { draft }, "{spot:?}");
        hand.is_over(draft, WORDS).await;
        assert!(hand.commands("MAIL") >= 1);
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn without_an_answer_the_user_is_asked_and_nothing_goes_twice() {
    for (fate, count) in [(Fate::Lost, 1), (Fate::NotDone, 0)] {
        let mut hand = Hand::new().await;
        hand.office.goes_wrong(Spot::End, fate);
        let draft = hand.sends(WORDS).await;
        hand.bench
            .notice(|notice| matches!(notice, Notice::Unsure { .. }))
            .await;
        // Neither time nor a connection nor another start makes it known.
        hand.bench.network.send_replace(Connectivity::Offline);
        hand.bench.network.send_replace(Connectivity::Online);
        hand.renewed();
        hand.bench.send(WritingCommand::Look { draft });
        assert_eq!(hand.answered(OutboxTask::Look).await, Ok(()));
        hand.unsure().await;
        hand.bench.stop().await;
        hand.bench.start();
        hand.unsure().await;
        tokio::time::sleep(MOMENT).await;
        assert_eq!(hand.taken().len(), count);
        let row = hand.row(draft).await;
        assert_eq!(row.parcels[0].state, ParcelState::Unknown);

        hand.bench.send(WritingCommand::WasSent { draft });
        assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
        hand.is_gone(draft).await;
        assert_eq!(hand.taken().len(), count);
        hand.bench.stop().await;
    }
}

/// The user was told that it may arrive twice: then it is the same message, which a mailbox can tell.
#[tokio::test]
async fn sent_again_in_doubt_it_is_the_same_message() {
    let mut hand = Hand::new().await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let draft = hand.sends(WORDS).await;
    hand.unsure().await;
    hand.bench.send(WritingCommand::SendAgain { draft });
    assert_eq!(hand.answered(OutboxTask::SendAgain).await, Ok(()));
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    hand.bench.outbox_is_empty().await;
    let taken = hand.office.post(1).taken();
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].message, taken[1].message);
    hand.bench.stop().await;
}

#[tokio::test]
async fn a_disk_that_does_not_note_what_the_user_says_changes_nothing() {
    let mut hand = Hand::new().await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let draft = hand.sends(WORDS).await;
    hand.unsure().await;
    hand.bench.refuse(Refusal::Settle);
    hand.bench.send(WritingCommand::WasSent { draft });
    assert!(hand.answered(OutboxTask::WasSent).await.is_err());
    hand.unsure().await;
    hand.bench.allow(Refusal::Settle);
    hand.bench.refuse(Refusal::Again);
    hand.bench.send(WritingCommand::SendAgain { draft });
    assert!(hand.answered(OutboxTask::SendAgain).await.is_err());
    hand.unsure().await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 1);
    hand.bench.allow(Refusal::Again);
    hand.bench.send(WritingCommand::WasSent { draft });
    assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn refused_for_good_it_says_why_and_can_be_changed() {
    let mut hand = Hand::new().await;
    let no = Trouble::Never;
    hand.office.post(1).trouble(Step::Recipient(0), no);
    let draft = hand.sends(WORDS).await;
    hand.failed(FailureReason::RecipientRefused).await;
    let row = hand.row(draft).await;
    assert_eq!(row.parcels[0].state, ParcelState::Refused);
    let said = row.parcels[0].refused.as_deref().unwrap();
    let said: serde_json::Value = serde_json::from_str(said).unwrap();
    let refused = row.parcels[0].recipients[0].as_str();
    assert_eq!(said["people"][0]["address"], refused);
    assert!(said["people"][0]["said"].is_string());
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 0, "it is not tried by itself");

    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::TakeBack { draft, compose });
    assert!(hand.bench.content(compose).await.body.contains(WORDS));
    hand.bench.write(compose, "Other words");
    let draft = hand.bench.sends(compose).await;
    hand.is_over(draft, "Other words").await;
    hand.bench.stop().await;
}

/// An attempt nobody knows of stays in doubt although the next one was refused: a mail beside it would be a second one.
#[tokio::test]
async fn refused_after_a_doubt_it_cannot_become_another_mail() {
    let mut hand = Hand::new().await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let compose = hand.bench.written(WORDS).await;
    hand.bench.attach(compose, "notes.txt", b"some notes");
    let draft = hand.bench.sends(compose).await;
    hand.unsure().await;
    hand.office.post(1).trouble(Step::End, Trouble::Never);
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.refused_in_doubt(FailureReason::Refused).await;
    let files = Vec::new();
    hand.bench
        .send(WritingCommand::SendWithoutFiles { draft, files });
    assert!(
        hand.answered(OutboxTask::SendWithoutFiles).await.is_err(),
        "it may have gone with them"
    );
    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::TakeBack { draft, compose });
    hand.bench
        .find(|event| matches!(event, WritingEvent::NotOpened { .. }).then_some(()))
        .await;
    assert_eq!(hand.taken().len(), 1);
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(hand.taken().len(), 2);
    hand.bench.stop().await;
}

#[tokio::test]
async fn a_no_for_now_is_waited_for() {
    let mut hand = Hand::with(|config| config.pauses = [Duration::from_secs(1); 4]).await;
    hand.office.post(1).trouble(Step::Sender, Trouble::Later);
    let draft = hand.sends(WORDS).await;
    hand.bench
        .outbox(|state| matches!(state, OutboxState::Later { .. }))
        .await;
    let row = hand.row(draft).await;
    assert!(state_of(&row).starts_with("queued:"), "{row:?}");
    assert!(row.parcels[0].is_certainly_here());
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

/// A server that is not there for an hour is asked again as soon as there is a connection anew.
#[tokio::test]
async fn a_new_connection_ends_the_wait_for_a_server_that_hung_up() {
    let mut hand = Hand::with(|config| config.reached_pauses = [LONG; 6]).await;
    hand.office.post(1).trouble(Step::Sender, Trouble::Cut);
    let draft = hand.sends(WORDS).await;
    hand.bench
        .until("it waits", async || {
            state_of(&hand.row(draft).await).starts_with("queued:reached:")
        })
        .await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 0);
    hand.bench.network.send_replace(Connectivity::Offline);
    hand.bench
        .outbox(|state| *state == OutboxState::Offline)
        .await;
    hand.bench.network.send_replace(Connectivity::Online);
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

// ----- One account -----

/// Servers count wrong passwords and lock the account: one try, for however many mails, until there is another sign-in.
#[tokio::test]
async fn a_refused_password_is_not_shown_again() {
    let mut hand = Hand::new().await;
    hand.office.post(1).trouble(Step::SignIn, Trouble::Never);
    hand.sends("one").await;
    hand.bench
        .outbox(|state| *state == OutboxState::SignIn)
        .await;
    hand.sends("two").await;
    hand.bench
        .find(|event| match event {
            WritingEvent::Outbox(all) => (all.len() == 2
                && all.iter().all(|one| one.state == OutboxState::SignIn))
            .then_some(()),
            _ => None,
        })
        .await;
    hand.bench.network.send_replace(Connectivity::Offline);
    hand.bench.network.send_replace(Connectivity::Online);
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 0);
    hand.renewed();
    hand.bench.outbox_is_empty().await;
    let taken = hand.taken();
    assert_eq!(taken.len(), 2);
    assert!(
        ["one", "two"]
            .iter()
            .all(|one| taken.iter().any(|all| all.contains(one)))
    );
    hand.bench.stop().await;
}

#[tokio::test]
async fn an_account_sends_one_mail_after_the_other() {
    let mut hand = Hand::new().await;
    let gate = hand.office.hold(Spot::End, 0, false);
    let first = hand.sends("one").await;
    gate.reached().await;
    let second = hand.sends("two").await;
    tokio::time::sleep(MOMENT).await;
    assert!(state_of(&hand.row(first).await).starts_with("sending"));
    assert!(state_of(&hand.row(second).await).starts_with("queued"));
    assert_eq!(hand.commands("MAIL"), 1);
    gate.open();
    hand.bench.outbox_is_empty().await;
    let taken = hand.taken();
    assert!(taken[0].contains("one") && taken[1].contains("two") && taken.len() == 2);
    hand.bench.stop().await;
}

/// Another sign-in, another server, or no account any more: what did not reach its end goes later, and what did is waited for.
#[tokio::test]
async fn an_account_that_changes_meanwhile_stops_only_what_is_not_out() {
    for (spot, is_out) in [(Spot::Data, false), (Spot::End, true)] {
        let mut hand = Hand::new().await;
        let gate = hand.office.hold(spot, 0, false);
        let draft = hand.sends(WORDS).await;
        gate.reached().await;
        let account = hand.bench.account();
        hand.bench.mailboxes.send_replace(Vec::new());
        if is_out {
            tokio::time::sleep(MOMENT).await;
            assert!(state_of(&hand.row(draft).await).starts_with("sending"));
        } else {
            hand.bench
                .until("it waits again", async || {
                    state_of(&hand.row(draft).await).starts_with("queued")
                })
                .await;
        }
        gate.open();
        let mailboxes = vec![(account, hand.office.mailbox(1))];
        hand.bench.mailboxes.send_replace(mailboxes);
        hand.is_over(draft, WORDS).await;
        hand.bench.stop().await;
    }
}

/// The disk does not take that, and my-mail is killed: stored is an attempt that never came to its end, which would go again by itself.
#[tokio::test]
async fn refused_for_good_on_a_full_disk_it_does_not_go_after_a_restart() {
    let mut hand = Hand::new().await;
    hand.bench.refuse(Refusal::Settle);
    let no = Trouble::Never;
    hand.office.post(1).trouble(Step::Recipient(0), no);
    let draft = hand.sends(WORDS).await;
    hand.bench
        .notice(|notice| matches!(notice, Notice::Failed { .. }))
        .await;
    hand.bench.kill().await;
    let row = hand.row(draft).await;
    assert!(state_of(&row).starts_with("sending"), "{row:?}");
    assert!(row.parcels[0].is_certainly_here());
    hand.bench.allow(Refusal::Settle);
    hand.bench.start();
    hand.failed(FailureReason::RecipientRefused).await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 0);
    hand.bench.stop().await;
}

/// What the server said with the last mail is known while the next one is written, also after a restart.
#[tokio::test]
async fn an_address_the_server_cannot_take_stops_the_next_mail_before_it_goes() {
    const JÖRG: &str = "jörg@example.net";
    let mut hand = Hand::new().await;
    hand.office.post(1).takes(10_000_000, true, false);
    let draft = hand.sends(WORDS).await;
    hand.is_over(draft, WORDS).await;
    for is_restarted in [false, true] {
        if is_restarted {
            hand.bench.stop().await;
            hand.bench.start();
        }
        let bench = &mut hand.bench;
        let compose = bench.written(WORDS).await;
        bench.state(compose, |state| state.is_ascii_only).await;
        bench.address(compose, JÖRG);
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
        assert_eq!(blocker, SendBlocker::International);
        // Without it, nothing stops the mail.
        bench.send(WritingCommand::RemoveRecipient {
            compose,
            field: Field::To,
            index: 1,
        });
        bench
            .state(compose, |state| state.to.entries().len() == 1)
            .await;
        let draft = bench.sends(compose).await;
        hand.is_gone(draft).await;
    }
    assert_eq!(hand.taken().len(), 3);
    hand.bench.stop().await;
}

// ----- my-mail ends -----

#[tokio::test]
async fn killed_before_the_mark_it_goes_and_after_it_the_user_is_asked() {
    for (spot, is_after, is_out) in [
        (Spot::Data, false, false),
        (Spot::End, false, true),
        (Spot::End, true, true),
    ] {
        let mut hand = Hand::new().await;
        let gate: Arc<_> = hand.office.hold(spot, 0, is_after);
        let draft = hand.sends(WORDS).await;
        gate.reached().await;
        hand.bench.kill().await;
        gate.open();
        hand.bench.start();
        if is_out {
            hand.unsure().await;
            tokio::time::sleep(MOMENT).await;
            assert!(hand.taken().len() <= 1);
        } else {
            hand.is_over(draft, WORDS).await;
        }
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn quitting_sends_what_is_held_and_waits_for_the_answer() {
    let mut hand = Hand::with(|config| config.quit_patience = Duration::from_secs(15)).await;
    let long = |all: &mut Settings| all.undo_send = my_mail_compose::UndoWindow::Seconds5;
    hand.bench.settings.send_modify(long);
    let gate = hand.office.hold(Spot::End, 0, true);
    let draft = hand.sends(WORDS).await;
    let open = async {
        gate.reached().await;
        tokio::time::sleep(MOMENT).await;
        gate.open();
    };
    tokio::join!(hand.bench.stop(), open);
    assert_eq!(hand.taken().len(), 1);
    // Only its copy in Sent is left to the next start.
    assert_eq!(state_of(&hand.row(draft).await), "sent");
    hand.bench.start();
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

/// A server that says nothing keeps my-mail from ending no longer than that, and what did not reach its end goes at the next start.
#[tokio::test]
async fn quitting_stops_what_did_not_reach_its_end() {
    let mut hand = Hand::with(|config| config.quit_patience = Duration::from_secs(1)).await;
    let gate = hand.office.hold(Spot::Data, 0, false);
    let draft = hand.sends(WORDS).await;
    gate.reached().await;
    hand.bench.stop().await;
    let row = hand.row(draft).await;
    assert_eq!(state_of(&row), "queued", "{row:?}");
    assert!(row.parcels[0].is_certainly_here());
    gate.open();
    hand.bench.start();
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

/// The answer comes when the time to end is over, while a mail whose file never came is still put aside: it is read all the same.
#[tokio::test]
async fn an_answer_that_came_last_is_not_lost() {
    let patience = Duration::from_millis(600);
    let mut hand = Hand::with(|config| config.quit_patience = patience).await;
    let gate = hand.office.hold(Spot::End, 0, true);
    let first = hand.sends("one").await;
    gate.reached().await;
    let compose = hand.bench.written("two").await;
    let (copying, writing) = (
        Arc::clone(&hand.bench.config.copy_gate),
        Arc::clone(&hand.bench.config.outbox_gate),
    );
    copying.hold(1);
    hand.bench.attach(compose, "a.bin", b"some bytes");
    hand.bench.send(WritingCommand::Send {
        compose,
        anyway: false,
    });
    writing.hold(1);
    let answer = async {
        // By then nothing is waited for any more.
        tokio::time::sleep(patience * 2).await;
        gate.open();
        tokio::time::sleep(MOMENT).await;
        writing.open();
    };
    tokio::join!(hand.bench.stop(), answer);
    assert_eq!(
        hand.bench.holds_left(),
        0,
        "the hub was busy with the other"
    );
    assert_eq!(state_of(&hand.row(first).await), "sent");
    assert_eq!(hand.taken().len(), 1);
    assert_eq!(hand.bench.store.drafts().await.unwrap().len(), 2);
}

/// Nobody is stuck with it: the user looked, and says that the first one was sent. Also after a restart.
#[tokio::test]
async fn refused_after_a_doubt_it_can_be_taken_as_sent() {
    for is_restarted in [false, true] {
        let mut hand = Hand::new().await;
        let draft = hand.sends_in_vain().await;
        if is_restarted {
            hand.bench.stop().await;
            hand.bench.start();
            hand.refused_in_doubt(FailureReason::Refused).await;
        }
        hand.bench.send(WritingCommand::WasSent { draft });
        assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
        hand.is_gone(draft).await;
        assert_eq!(hand.taken().len(), 1);
        hand.bench.stop().await;
    }
}

/// Refused at once, nobody has it: it cannot be taken as sent, which would throw it away.
#[tokio::test]
async fn refused_without_a_doubt_it_is_not_taken_as_sent() {
    let mut hand = Hand::new().await;
    hand.office.post(1).trouble(Step::End, Trouble::Never);
    let draft = hand.sends(WORDS).await;
    hand.failed(FailureReason::Refused).await;
    hand.bench.send(WritingCommand::WasSent { draft });
    assert!(hand.answered(OutboxTask::WasSent).await.is_err());
    assert!(hand.stored(draft).await.is_some());
    hand.bench.stop().await;
}

/// What was sealed is damaged on the disk, and nothing of it is out: "Try again" makes it anew from what was written. Also when my-mail ends
/// before it is made.
#[tokio::test]
async fn a_damaged_mail_is_sealed_anew_when_it_is_tried_again() {
    for is_killed in [false, true] {
        let mut hand = Hand::with(|config| config.pauses = [MOMENT; 4]).await;
        hand.office.post(1).trouble(Step::Sender, Trouble::Later);
        let draft = hand.sends(WORDS).await;
        hand.bench
            .until("it is sealed", async || {
                hand.row(draft).await.parcels.len() == 1
            })
            .await;
        hand.bench.cut_parcels();
        hand.failed(FailureReason::NotAsAgreed).await;
        assert_eq!(hand.taken().len(), 0);
        if is_killed {
            hand.bench.hold_sealing(1);
        }
        hand.bench.send(WritingCommand::SendAgain { draft });
        assert_eq!(hand.answered(OutboxTask::SendAgain).await, Ok(()));
        if is_killed {
            hand.bench.sealing_is_held().await;
            hand.bench.kill().await;
            hand.bench.start();
        }
        hand.is_over(draft, WORDS).await;
        hand.bench.stop().await;
    }
}

/// The same after an attempt without an answer: one that is made anew would be another mail beside it.
#[tokio::test]
async fn a_damaged_mail_that_may_be_out_is_not_made_anew() {
    let mut hand = Hand::new().await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let draft = hand.sends(WORDS).await;
    hand.unsure().await;
    hand.bench.cut_parcels();
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.refused_in_doubt(FailureReason::NotAsAgreed).await;
    hand.bench.heard.clear();
    hand.bench.send(WritingCommand::SendAgain { draft });
    assert!(hand.answered(OutboxTask::SendAgain).await.is_err());
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.taken().len(), 1);
    hand.bench.send(WritingCommand::WasSent { draft });
    assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
    hand.bench.outbox_is_empty().await;
    hand.bench.stop().await;
}

/// Its text is all there is: whoever opens it has a draft again, with its files, and what is sent of that is another message.
#[tokio::test]
async fn a_damaged_mail_that_may_be_out_can_be_opened_as_a_draft() {
    let mut hand = Hand::new().await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let compose = hand.bench.written(WORDS).await;
    hand.bench.attach(compose, "notes.txt", b"some notes");
    let draft = hand.bench.sends(compose).await;
    hand.unsure().await;
    hand.bench.cut_parcels();
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.refused_in_doubt(FailureReason::NotAsAgreed).await;

    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::TakeBack { draft, compose });
    let content = hand.bench.content(compose).await;
    assert!(content.body.contains(WORDS));
    hand.bench.outbox_is_empty().await;
    // It stays a draft, also after a restart, and nothing looks for the first any more.
    hand.bench.stop().await;
    let row = hand.row(draft).await;
    assert!(row.outbox.is_none() && row.parcels.is_empty());
    hand.bench.start();
    let (compose, _) = hand.bench.open(Start::Draft(draft)).await;
    let draft = hand.bench.sends(compose).await;
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let taken = hand.office.post(1).taken();
    assert_eq!(taken.len(), 2);
    let ids = [0, 1].map(|one: usize| field(&taken[one].message, "Message-ID"));
    assert_ne!(ids[0], ids[1], "it is another message");
    assert_eq!(read(&taken[1].message).files.len(), 1);
    hand.bench.stop().await;
}

/// The task that hands it over dies. Before the mark nothing can be out, and it goes again by itself; after it nobody knows, and it never does.
#[tokio::test]
async fn when_its_task_dies_only_what_is_certainly_here_goes_again() {
    for is_after in [false, true] {
        let mut hand = Hand::new().await;
        hand.bench.config.handing_dies.comes(is_after);
        let draft = hand.sends(WORDS).await;
        if is_after {
            hand.unsure().await;
            hand.renewed();
            tokio::time::sleep(MOMENT).await;
            hand.bench.stop().await;
            hand.bench.start();
            hand.unsure().await;
            tokio::time::sleep(MOMENT).await;
            assert_eq!(hand.taken().len(), 0, "it was sent again unasked");
            assert_eq!(hand.row(draft).await.parcels[0].state, ParcelState::Unknown);
        } else {
            hand.is_over(draft, WORDS).await;
        }
        hand.bench.stop().await;
    }
}
