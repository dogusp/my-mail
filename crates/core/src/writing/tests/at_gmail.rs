//! The hub sends at Gmail: a sealed mail is laid into a draft there, and that draft is sent. Whatever is lost, stopped or done elsewhere,
//! it goes once, nobody is asked who need not be, and nothing of ours stays there that is not wanted any more.

use std::time::Duration;

use my_mail_compose::FailureReason;
use my_mail_gmail::fake::Fault;
use my_mail_graph::TokenProblem;
use my_mail_store::{DraftRow, ParcelState};
use my_mail_sync::Connectivity;

use super::super::*;
use super::google::Google;
use super::handing::{LONG, MOMENT, WORDS};
use super::support::{Act, Bench, Refusal};
use super::world::{Moment, World as _, Wrong};

struct Hand {
    google: Google,
    bench: Bench,
}

impl Hand {
    async fn new() -> Self {
        let (google, bench) = Google::open().await;
        Self { google, bench }
    }

    /// No draft of it is at Gmail before it is sent: nothing was saved yet.
    async fn unsaved() -> Self {
        Self::with(|config| (config.save_after, config.save_at_least) = (LONG, LONG)).await
    }

    /// With other times.
    async fn with(change: impl FnOnce(&mut WritingConfig)) -> Self {
        let mut hand = Self::new().await;
        hand.bench.stop().await;
        change(&mut hand.bench.config);
        hand.bench.start();
        hand
    }

    async fn sends(&mut self, words: &str) -> DraftId {
        if self.bench.config.save_after == LONG {
            let compose = self.bench.typed().await;
            return self.bench.sends_typed(compose, words).await;
        }
        let compose = self.bench.written(words).await;
        self.bench.sends(compose).await
    }

    async fn row(&self, draft: DraftId) -> DraftRow {
        self.bench.store.draft(draft).await.unwrap().unwrap()
    }

    /// The user hears that it was sent before anything else is said of it; it went once, and nothing of it is left here or there.
    async fn is_over(&mut self, draft: DraftId) {
        let first = self
            .bench
            .notice(|notice| {
                matches!(
                    notice,
                    Notice::Sent { .. } | Notice::Unsure { .. } | Notice::Failed { .. }
                )
            })
            .await;
        assert_eq!(first, Notice::Sent { draft });
        self.bench.outbox_is_empty().await;
        let is_gone = async || self.bench.store.draft(draft).await.unwrap().is_none();
        self.bench.until("it is gone from here", is_gone).await;
        let went = self.google.went();
        assert_eq!(went.len(), 1);
        assert!(went[0].0 && went[0].1.html.contains(WORDS));
        assert_eq!(self.google.drafts().len(), 0);
    }

    async fn unsure(&mut self) {
        let is_it = |state: &OutboxState| *state == OutboxState::Unsure;
        self.bench.outbox(is_it).await;
    }

    async fn failed(&mut self, wanted: FailureReason) {
        let is_it = |state: &OutboxState| matches!(state, OutboxState::Failed { reason, .. } if *reason == wanted);
        self.bench.outbox(is_it).await;
    }

    /// It waits in the outbox, and its draft lies at Gmail.
    async fn waits_there(&mut self) -> DraftId {
        self.bench.config.pauses = [LONG; 4];
        self.bench.stop().await;
        self.bench.start();
        self.google.fail(Moment::Send, Wrong::Busy);
        self.google.fail(Moment::Send, Wrong::Busy);
        let draft = self.sends(WORDS).await;
        let is_later = |state: &OutboxState| matches!(state, OutboxState::Later { .. });
        self.bench.outbox(is_later).await;
        assert_eq!(self.google.drafts().len(), 1);
        draft
    }

    async fn is_taken_away(&self) {
        let is_so = async || self.google.drafts().is_empty();
        self.bench.until("its draft is taken away", is_so).await;
        let is_known = async || self.bench.store.laid_behind().await.unwrap().is_empty();
        self.bench.until("that is written down", is_known).await;
    }
}

// ----- What is written down, and when -----

#[tokio::test]
async fn it_goes_once_and_every_step_is_written_down_before_it() {
    let mut hand = Hand::unsaved().await;
    let making = hand.google.hold(Moment::Make, false);
    let sending = hand.google.hold(Moment::Send, false);
    let compose = hand.bench.typed().await;
    hand.bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: "di@example.com".to_owned(),
    });
    let draft = hand.bench.sends_typed(compose, WORDS).await;
    making.reached().await;
    let row = hand.row(draft).await;
    let one = &row.parcels[0];
    let asked = one.remote.as_deref().unwrap();
    assert!(
        asked.contains(one.internet_id.as_str()),
        "it is known by its name"
    );
    assert_eq!(one.marked_at, None);
    assert_eq!(hand.google.drafts().len(), 0);
    making.open();
    sending.reached().await;
    let row = hand.row(draft).await;
    let (id, _) = hand.google.gmail(1).drafts().pop().unwrap();
    let one = &row.parcels[0];
    assert!(one.remote.as_deref().unwrap().contains(id.as_str()));
    assert!(one.marked_at.is_some(), "nobody can know now");
    assert_eq!(one.state, ParcelState::Waiting);
    sending.open();
    hand.is_over(draft).await;
    // Gmail reads from the header who gets it.
    let (_, mail) = hand.google.went().pop().unwrap();
    assert_eq!(
        (mail.to.len(), mail.bcc),
        (1, vec!["di@example.com".to_owned()])
    );
    // And it keeps the copy itself. That is read once: this Gmail gives it a `Message-ID` of its own.
    let copy = "GET /gmail/v1/users/me/messages/";
    let looked = async || hand.google.asked(copy) > 0;
    hand.bench.until("what went is looked at", looked).await;
    hand.bench.stop().await;
    assert_eq!(hand.google.asked(copy), 1, "{:#?}", hand.google.log());
    assert_eq!(hand.google.gmail(1).messages().len(), 1);
}

#[tokio::test]
async fn what_cannot_be_written_down_is_not_asked_for() {
    for refusal in [Refusal::Begin, Refusal::Lay, Refusal::Mark] {
        let mut hand = Hand::unsaved().await;
        hand.bench.refuse(refusal);
        let draft = hand.sends(WORDS).await;
        let is_later = |state: &OutboxState| matches!(state, OutboxState::Later { .. });
        hand.bench.outbox(is_later).await;
        tokio::time::sleep(MOMENT).await;
        assert_eq!(hand.google.went().len(), 0, "{refusal:?}");
        assert!(hand.row(draft).await.parcels[0].is_certainly_here());
        let laid = usize::from(refusal == Refusal::Mark);
        assert_eq!(hand.google.drafts().len(), laid, "{refusal:?}");
        hand.bench.allow(refusal);
        hand.is_over(draft).await;
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn an_answer_goes_into_its_conversation() {
    let mut hand = Hand::new().await;
    let account = hand.bench.account();
    let id = hand.google.put("<p>Shall we?</p>", &[]);
    let message = hand.google.known(&hand.bench, account, &id, false).await;
    let kind = AnswerKind::Reply;
    let (compose, _) = hand.bench.open(Start::Answer { message, kind }).await;
    hand.bench.write(compose, WORDS);
    let draft = hand.bench.sends(compose).await;
    let sent = hand
        .bench
        .notice(|notice| *notice == Notice::Sent { draft });
    sent.await;
    let messages = hand.google.gmail(1).messages();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].thread, messages[1].thread);
    hand.bench.stop().await;
}

// ----- What is lost -----

/// The draft is there or it is not: nobody has to be asked, and it goes once.
#[tokio::test]
async fn whatever_is_lost_it_goes_once_and_nobody_is_asked() {
    for keeps in [0, 1] {
        for at in [Moment::Make, Moment::Look, Moment::Send] {
            for how in [
                Wrong::Lost,
                Wrong::NotDone,
                Wrong::Late,
                Wrong::Busy,
                Wrong::Conflict,
            ] {
                let mut hand = Hand::new().await;
                hand.google.keeps(keeps);
                for _ in 0..3 {
                    hand.google.fail(at, how);
                }
                let draft = hand.sends(WORDS).await;
                hand.is_over(draft).await;
                hand.bench.stop().await;
            }
        }
    }
}

/// While its draft is there it was not sent, so it goes again, but not for ever.
#[tokio::test]
async fn a_request_that_never_arrives_is_given_up_in_the_end() {
    let mut hand = Hand::new().await;
    for _ in 0..40 {
        hand.google.fail(Moment::Send, Wrong::NotDone);
    }
    let draft = hand.sends(WORDS).await;
    let reason = FailureReason::TriedTooOften;
    let state = OutboxState::NotSentAgain { reason };
    hand.bench.outbox(|is| *is == state).await;
    assert_eq!(hand.google.went().len(), 0);
    assert_eq!(hand.google.drafts().len(), 1);
    // The same after a restart; and once it arrives it is the same draft.
    hand.bench.stop().await;
    hand.bench.start();
    hand.bench.outbox(|is| *is == state).await;
    hand.google.heal();
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.is_over(draft).await;
    assert_eq!(
        hand.google.asked("POST /upload"),
        1,
        "one draft for all of it"
    );
    hand.bench.stop().await;
}

#[tokio::test]
async fn when_its_task_dies_or_my_mail_ends_it_goes_once() {
    for (is_after, ends) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut hand = Hand::new().await;
        let mut held = None;
        if ends {
            let at = if is_after { Moment::Send } else { Moment::Make };
            held = Some(hand.google.hold(at, true));
        } else {
            hand.bench.config.handing_dies.comes(is_after);
        }
        let draft = hand.sends(WORDS).await;
        if let Some(gate) = held {
            gate.reached().await;
            // The end of the computer: nothing is written down any more.
            hand.bench.kill().await;
            gate.open();
            hand.bench.start();
        }
        hand.is_over(draft).await;
        hand.bench.stop().await;
    }
}

// ----- What another device does -----

/// Theirs stays, ours goes in a draft of its own, and the user hears of both, also when the other draft can't be made at once.
#[tokio::test]
async fn a_draft_changed_elsewhere_stays_and_the_mail_goes_in_another() {
    for (at, is_cut) in [
        (Moment::Look, false),
        (Moment::Make, false),
        (Moment::Look, true),
        (Moment::Make, true),
    ] {
        let mut hand = Hand::unsaved().await;
        if is_cut {
            hand.google
                .fail_after(Moment::Make, Moment::Make, Wrong::NotDone);
        }
        let word = "theirs-0".to_owned();
        let is_after = at == Moment::Make;
        hand.google.act_around(at, is_after, Act::Text, word);
        let draft = hand.sends(WORDS).await;
        let kept = hand
            .bench
            .notice(|notice| matches!(notice, Notice::OtherKept { .. } | Notice::Sent { .. }))
            .await;
        let is_it = matches!(&kept, Notice::OtherKept { draft: of, was_sent: false, subject, .. } if *of == draft && subject == "Lunch");
        assert!(is_it, "{at:?} {is_cut}: {kept:?}");
        hand.bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        let went = hand.google.went();
        assert_eq!(went.len(), 1);
        assert!(went[0].1.html.contains(WORDS) && !went[0].1.html.contains("theirs-0"));
        let left = hand.google.drafts();
        assert_eq!(left.len(), 1);
        assert!(left[0].html.contains("theirs-0"));
        hand.bench.stop().await;
    }
}

/// Another device writes into the draft between the last look at it and the sending: it goes with that, and the user hears it.
#[tokio::test]
async fn what_slips_in_right_before_it_goes_is_told() {
    for keeps in [true, false] {
        let mut hand = Hand::unsaved().await;
        hand.google.gmail(1).keep_message_ids(keeps);
        hand.google
            .act_around(Moment::Send, false, Act::Text, "theirs-0".to_owned());
        let draft = hand.sends(WORDS).await;
        let is_told = |notice: &Notice| matches!(notice, Notice::SentChanged { draft: of, subject } if *of == draft && subject == "Lunch");
        hand.bench.notice(is_told).await;
        let went = hand.google.went();
        assert_eq!(went.len(), 1);
        assert!(went[0].1.html.contains("theirs-0"));
        hand.bench.stop().await;
    }
}

/// When Gmail shows that it was sent from there, the user hears it; nothing of ours goes besides.
#[tokio::test]
async fn a_draft_sent_from_another_device_is_the_mail() {
    // The first: right after it was laid down, before anything else is known of it.
    for at in [Moment::Make, Moment::Look, Moment::Send] {
        for keeps in [true, false] {
            let mut hand = Hand::unsaved().await;
            hand.google.gmail(1).keep_message_ids(keeps);
            hand.google
                .act_around(at, at == Moment::Make, Act::Sent, "theirs-0".to_owned());
            let draft = hand.sends(WORDS).await;
            hand.bench
                .notice(|notice| {
                    assert!(!matches!(notice, Notice::Unsure { .. }));
                    *notice == Notice::Sent { draft }
                })
                .await;
            hand.bench.outbox_is_empty().await;
            assert_eq!(hand.google.went().len(), 1);
            hand.bench.stop().await;
        }
    }
}

/// my-mail ended while the draft was made, and the user sent it from the phone.
#[tokio::test]
async fn a_draft_sent_from_another_device_while_my_mail_is_closed_is_the_mail() {
    let mut hand = Hand::new().await;
    let made = hand.google.hold(Moment::Make, true);
    let draft = hand.sends(WORDS).await;
    made.reached().await;
    hand.bench.kill().await;
    made.open();
    let there = hand.google.drafts().pop().unwrap();
    hand.google.act(&there.id, Act::Sent, "theirs-0");
    hand.bench.start();
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    hand.bench.outbox_is_empty().await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(
        (hand.google.went().len(), hand.google.drafts().len()),
        (1, 0)
    );
    hand.bench.stop().await;
}

/// An attempt had no answer, and by the next one the draft is somebody else's, or gone. The first can still come through, or did, so
/// no second mail goes without the user.
#[tokio::test]
async fn a_draft_changed_or_gone_after_an_attempt_without_an_answer_is_a_question() {
    for (act, left) in [(Act::Text, 1), (Act::Deleted, 0)] {
        let mut hand = Hand::with(|config| {
            config.look_pauses = [Duration::ZERO; 3];
            // Long enough to be seen on a slow computer.
            config.pauses = [Duration::from_millis(1500); 4];
        })
        .await;
        hand.google.fail(Moment::Send, Wrong::NotDone);
        let draft = hand.sends(WORDS).await;
        let is_later = |state: &OutboxState| matches!(state, OutboxState::Later { .. });
        hand.bench.outbox(is_later).await;
        let there = hand.google.drafts().pop().unwrap();
        hand.google.act(&there.id, act, "theirs-0");
        hand.unsure().await;
        tokio::time::sleep(MOMENT).await;
        let count = || (hand.google.went().len(), hand.google.drafts().len());
        assert_eq!(count(), (0, left), "{act:?}");
        hand.bench.send(WritingCommand::SendAgain { draft });
        let sent = hand
            .bench
            .notice(|notice| *notice == Notice::Sent { draft });
        sent.await;
        // What somebody else wrote stays, and nothing of it went.
        assert_eq!(count(), (1, left), "{act:?}");
        assert!(!hand.google.went()[0].1.html.contains("theirs-0"));
        hand.bench.stop().await;
    }
}

/// The user agreed that a mail may arrive twice, and that one has no answer either. It is the same question again: the agreement was for
/// one sending, and no third mail goes because of it.
#[tokio::test]
async fn that_it_may_arrive_twice_is_agreed_to_for_one_sending() {
    for (act, left) in [(Act::Text, 1), (Act::Deleted, 0)] {
        let mut hand = Hand::with(|config| {
            config.look_pauses = [Duration::ZERO; 3];
            // Long enough to be seen on a slow computer.
            config.pauses = [Duration::from_millis(1500); 4];
        })
        .await;
        let is_later = |state: &OutboxState| matches!(state, OutboxState::Later { .. });
        hand.google
            .act_around(Moment::Send, false, Act::Deleted, "theirs-0".to_owned());
        let draft = hand.sends(WORDS).await;
        hand.unsure().await;
        hand.google.fail(Moment::Send, Wrong::NotDone);
        hand.bench.send(WritingCommand::SendAgain { draft });
        hand.bench.outbox(is_later).await;
        let there = hand.google.drafts().pop().unwrap();
        hand.google.act(&there.id, act, "theirs-1");
        hand.unsure().await;
        tokio::time::sleep(MOMENT).await;
        let count = || (hand.google.went().len(), hand.google.drafts().len());
        assert_eq!(count(), (0, left), "{act:?}");
        // Asked once more, it goes once more.
        hand.bench.send(WritingCommand::SendAgain { draft });
        let sent = hand
            .bench
            .notice(|notice| *notice == Notice::Sent { draft });
        sent.await;
        assert_eq!(count(), (1, left), "{act:?}");
        hand.bench.stop().await;
    }
}

/// While it waits for the next attempt the draft is sent or deleted on the phone. It is laid down no second time.
#[tokio::test]
async fn a_draft_that_goes_while_the_mail_waits_is_not_made_again() {
    for act in [Act::Sent, Act::Deleted] {
        let mut hand = Hand::with(|config| {
            config.look_pauses = [Duration::ZERO; 3];
            // Long enough to be seen on a slow computer.
            config.pauses = [Duration::from_millis(1500); 4];
        })
        .await;
        // The client asks a second time by itself.
        hand.google.fail(Moment::Send, Wrong::Busy);
        hand.google.fail(Moment::Send, Wrong::Busy);
        let draft = hand.sends(WORDS).await;
        let is_later = |state: &OutboxState| matches!(state, OutboxState::Later { .. });
        hand.bench.outbox(is_later).await;
        let there = hand.google.drafts().pop().unwrap();
        hand.google.act(&there.id, act, "theirs-0");
        if act == Act::Sent {
            let sent = hand
                .bench
                .notice(|notice| *notice == Notice::Sent { draft });
            sent.await;
        } else {
            hand.unsure().await;
        }
        tokio::time::sleep(MOMENT).await;
        let went = hand.google.went().len();
        assert_eq!(went, usize::from(act == Act::Sent), "{act:?}");
        assert_eq!(hand.google.drafts().len(), 0, "{act:?}");
        hand.bench.stop().await;
    }
}

/// Nobody can say whether it was sent. The user knows, and only the user sends another.
#[tokio::test]
async fn a_draft_that_is_gone_is_a_question() {
    for at in [Moment::Make, Moment::Look, Moment::Send] {
        let mut hand = Hand::with(|config| {
            config.look_pauses = [Duration::ZERO; 3];
            (config.save_after, config.save_at_least) = (LONG, LONG);
        })
        .await;
        hand.google
            .act_around(at, at == Moment::Make, Act::Deleted, "theirs-0".to_owned());
        let draft = hand.sends(WORDS).await;
        hand.unsure().await;
        // It stays a question over a restart.
        hand.bench.stop().await;
        hand.bench.start();
        hand.unsure().await;
        tokio::time::sleep(MOMENT).await;
        assert_eq!(
            (hand.google.went().len(), hand.google.drafts().len()),
            (0, 0)
        );
        hand.bench.send(WritingCommand::SendAgain { draft });
        let sent = hand
            .bench
            .notice(|notice| *notice == Notice::Sent { draft });
        sent.await;
        hand.bench.outbox_is_empty().await;
        assert_eq!(
            (hand.google.went().len(), hand.google.drafts().len()),
            (1, 0)
        );
        hand.bench.stop().await;
    }
}

// ----- What is not to go any more -----

#[tokio::test]
async fn taken_back_it_leaves_no_draft_there() {
    for (is_deleted, is_offline) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut hand = Hand::new().await;
        let draft = hand.waits_there().await;
        if is_offline {
            hand.bench.network.send_replace(Connectivity::Offline);
        }
        if is_deleted {
            hand.bench.send(WritingCommand::DeleteUnsent { draft });
            let is_gone = async || hand.bench.store.draft(draft).await.unwrap().is_none();
            hand.bench.until("it is thrown away", is_gone).await;
        } else {
            let compose = hand.bench.next_compose();
            hand.bench.send(WritingCommand::TakeBack { draft, compose });
            let content = hand.bench.content(compose).await;
            assert!(content.body.contains(WORDS));
        }
        if is_offline {
            tokio::time::sleep(MOMENT).await;
            assert_eq!(hand.google.drafts().len(), 1);
            // It is not forgotten over a restart.
            hand.bench.stop().await;
            hand.bench.start();
            hand.bench.network.send_replace(Connectivity::Online);
        }
        hand.is_taken_away().await;
        assert_eq!(hand.google.went().len(), 0);
        hand.bench.stop().await;
    }
}

/// Gmail does not answer, or not now: it is asked again.
#[tokio::test]
async fn a_draft_that_cannot_be_taken_away_yet_is_later() {
    let mut hand = Hand::new().await;
    let draft = hand.waits_there().await;
    hand.bench.stop().await;
    hand.bench.config.pauses = [Duration::from_millis(20); 4];
    hand.bench.network.send_replace(Connectivity::Offline);
    hand.bench.start();
    for _ in 0..4 {
        hand.google.fail(Moment::Bin, Wrong::Refused);
        hand.google.fail(Moment::Look, Wrong::NotDone);
    }
    hand.bench.send(WritingCommand::DeleteUnsent { draft });
    hand.bench.outbox_is_empty().await;
    hand.bench.network.send_replace(Connectivity::Online);
    hand.is_taken_away().await;
    assert!(hand.google.asked("DELETE") >= 5);
    hand.bench.stop().await;
}

/// Somebody else's words are not thrown away with ours, and the user hears where they are, once.
#[tokio::test]
async fn a_draft_changed_elsewhere_is_not_taken_away() {
    let mut hand = Hand::new().await;
    let draft = hand.waits_there().await;
    let there = hand.google.drafts().pop().unwrap();
    hand.google.act(&there.id, Act::Text, "theirs-0");
    hand.bench.send(WritingCommand::DeleteUnsent { draft });
    let kept = hand
        .bench
        .notice(|notice| matches!(notice, Notice::CopyKept { .. }))
        .await;
    let expected = Notice::CopyKept {
        subject: "Lunch".to_owned(),
        was_sent: false,
        changed_at: None,
    };
    assert_eq!(kept, expected);
    assert_eq!(hand.google.drafts().len(), 1);
    assert_eq!(hand.bench.store.laid_behind().await.unwrap(), []);
    hand.bench.stop().await;
}

/// It goes from the other account, and the first keeps nothing of it.
#[tokio::test]
async fn sent_from_another_account_it_leaves_no_draft_in_the_first() {
    let mut hand = Hand::new().await;
    let first = hand.bench.account();
    let second = hand.google.second_account(&hand.bench).await;
    let mailboxes = vec![
        (first, hand.google.mailbox(1)),
        (second, hand.google.mailbox(2)),
    ];
    hand.bench.mailboxes.send_replace(mailboxes);
    let draft = hand.waits_there().await;
    let compose = hand.bench.next_compose();
    hand.bench.send(WritingCommand::TakeBack { draft, compose });
    hand.bench.content(compose).await;
    hand.google.heal();
    let account = second;
    hand.bench
        .send(WritingCommand::SetAccount { compose, account });
    let draft = hand.bench.sends(compose).await;
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    hand.is_taken_away().await;
    let went = hand.google.went();
    assert_eq!((went.len(), went[0].1.owner), (1, 2));
    hand.bench.stop().await;
}

// ----- What Gmail says -----

#[tokio::test]
async fn refused_for_good_the_user_hears_why() {
    let cases = [
        (
            Fault::status(400, "invalidArgument"),
            FailureReason::Refused,
        ),
        (
            Fault::status(403, "domainPolicy"),
            FailureReason::SendingNotAllowed,
        ),
    ];
    for (fault, reason) in cases {
        let mut hand = Hand::new().await;
        hand.google.gmail(1).fail("POST drafts/send", 1, fault);
        let draft = hand.sends(WORDS).await;
        hand.failed(reason).await;
        assert_eq!(hand.google.went().len(), 0);
        // Nobody has it, for certain: sent again it is the same draft.
        assert!(hand.row(draft).await.parcels[0].is_certainly_here());
        hand.bench.send(WritingCommand::SendAgain { draft });
        hand.is_over(draft).await;
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn signed_out_it_waits_for_the_sign_in() {
    let mut hand = Hand::new().await;
    let tokens = hand.google.mailbox(1);
    tokens.problem(Some(TokenProblem::SignInAgain));
    let account = hand.bench.account();
    hand.bench.mailboxes.send_replace(vec![(account, tokens)]);
    let draft = hand.sends(WORDS).await;
    hand.bench
        .outbox(|state| matches!(state, OutboxState::SignIn))
        .await;
    assert_eq!(hand.google.asked("PUT"), 0);
    let mailboxes = vec![(account, hand.google.mailbox(1))];
    hand.bench.mailboxes.send_replace(mailboxes);
    hand.is_over(draft).await;
    hand.bench.stop().await;
}

/// The bytes here are not those that were sealed: Gmail hears nothing of them.
#[tokio::test]
async fn a_damaged_mail_does_not_go() {
    let mut hand = Hand::new().await;
    hand.bench.network.send_replace(Connectivity::Offline);
    let draft = hand.sends(WORDS).await;
    let is_sealed = async || !hand.row(draft).await.parcels.is_empty();
    hand.bench.until("it is sealed", is_sealed).await;
    let file = hand.row(draft).await.parcels[0].bytes.file.clone();
    std::fs::write(hand.bench.data().join("drafts").join(file), "other").unwrap();
    hand.bench.network.send_replace(Connectivity::Online);
    hand.failed(FailureReason::NotAsAgreed).await;
    assert_eq!(hand.google.asked("drafts"), 0);
    hand.bench.stop().await;
}
