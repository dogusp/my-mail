//! A mail that left without an answer is looked for: what its server shows can say that it was sent, never that it was not, and
//! the user is asked only when nothing says so. What is found is never sent again.

use std::time::Duration;

use my_mail_compose::FailureReason;
use my_mail_sync::Connectivity;

use super::super::*;
use super::handing::{Hand, LONG, MOMENT, WORDS};
use super::office::{INBOX, SENT};
use super::post_office::imap::Trick;
use super::post_office::{Keeps, field};
use super::support::Refusal;
use super::wire::{Fate, Spot};
use super::world::World as _;

/// Long enough for whatever has to happen before it is over, also on a busy machine.
const SOON: Duration = Duration::from_secs(3);

/// One look at once and one much later; the user is asked in between only when a test says so.
fn patient(config: &mut WritingConfig) {
    config.look_pauses = [LONG; 3];
}

/// The user is asked at once, and nothing is looked for by itself any more.
fn asks_at_once(config: &mut WritingConfig) {
    config.look_pauses = [Duration::ZERO; 3];
    config.look_quietly = LONG;
}

impl Hand {
    /// How many commands to the mailbox had this word in them.
    fn asked(&self, word: &str) -> usize {
        let state = self.office.post(1).imap.state();
        let asked = state.commands.iter().filter(|line| line.contains(word));
        asked.count()
    }

    /// A whole look at the Inbox, which comes last, is over.
    async fn has_looked(&self) {
        let is_so = async || self.asked("SEARCH") >= 2;
        self.bench.until("it is looked for", is_so).await;
        tokio::time::sleep(MOMENT).await;
    }

    /// The copy of what was taken comes into Sent now.
    fn copy_comes(&self) {
        let taken = self.office.post(1).taken();
        let imap = &self.office.post(1).imap;
        imap.folder(SENT, |sent| sent.add(&taken[0].message));
    }

    /// It leaves, and no answer comes.
    async fn sends_unheard(&mut self) -> DraftId {
        self.office.goes_wrong(Spot::End, Fate::Lost);
        self.sends(WORDS).await
    }

    /// The user hears that it was sent and was never asked; it went once.
    async fn found_unasked(&mut self, draft: DraftId) {
        self.found(draft).await;
        let was_asked = self.bench.heard.iter().any(|event| match event {
            WritingEvent::Notice(Notice::Unsure { .. }) => true,
            WritingEvent::Outbox(mails) => mails
                .iter()
                .any(|mail| matches!(mail.state, OutboxState::Unsure)),
            _ => false,
        });
        assert!(!was_asked, "it was asked for nothing");
    }

    async fn found(&mut self, draft: DraftId) {
        self.bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
        self.is_over(draft, WORDS).await;
    }
}

#[tokio::test]
async fn found_in_sent_it_was_sent_and_nobody_is_asked() {
    let mut hand = Hand::at(Keeps::AtOnce, patient).await;
    let draft = hand.sends_unheard().await;
    hand.found_unasked(draft).await;
    hand.bench.stop().await;
}

/// The server's search does not know of it yet: what came into Sent since is looked at one by one.
#[tokio::test]
async fn a_search_that_is_behind_hides_nothing() {
    let mut hand = Hand::at(Keeps::AtOnce, patient).await;
    hand.office.post(1).search_lags(LONG);
    let draft = hand.sends_unheard().await;
    hand.found_unasked(draft).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn where_sent_ended_is_written_down_with_the_attempt() {
    let mut hand = Hand::at(Keeps::Nothing, asks_at_once).await;
    let imap = &hand.office.post(1).imap;
    let next = imap.folder(SENT, |sent| sent.add(b"Subject: Older\r\n\r\n")) + 1;
    let draft = hand.sends_unheard().await;
    hand.unsure().await;
    let row = hand.row(draft).await;
    let end = row.parcels[0].sent_end.as_ref().expect("where Sent ended");
    assert_eq!(end.folder, hand.office.token(1, SENT));
    assert_eq!(end.numbers.unwrap().1, next);
    hand.bench.stop().await;
}

/// A mailbox that does not say where Sent ends holds no mail back for long.
#[tokio::test]
async fn a_mailbox_that_is_silent_does_not_keep_a_mail_from_going() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        config.end_patience = Duration::from_millis(100);
    })
    .await;
    let trick = ("LOGIN".to_owned(), Trick::Silence);
    let imap = &hand.office.post(1).imap;
    imap.state().tricks.push(trick);
    let trick = ("AUTHENTICATE".to_owned(), Trick::Silence);
    imap.state().tricks.push(trick);
    let begun = tokio::time::Instant::now();
    let draft = hand.sends(WORDS).await;
    hand.found_unasked(draft).await;
    // The mailbox itself is given up only after a minute.
    assert!(begun.elapsed() < Duration::from_secs(40));
    hand.bench.stop().await;
}

/// The copy comes some time after the first look.
#[tokio::test]
async fn a_copy_that_comes_later_is_found_by_the_next_look() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        config.look_pauses = [SOON; 3];
    })
    .await;
    let draft = hand.sends_unheard().await;
    hand.has_looked().await;
    let shown = hand
        .bench
        .outbox(|state| *state == OutboxState::Checking)
        .await;
    assert_eq!(shown.draft, draft);
    hand.copy_comes();
    hand.found_unasked(draft).await;
    hand.bench.stop().await;
}

/// The question answers itself while the user is asked, and also when a later attempt was refused.
#[tokio::test]
async fn a_copy_that_comes_when_the_user_is_asked_already_closes_the_question() {
    for is_refused in [false, true] {
        let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
        let draft = if is_refused {
            hand.sends_in_vain().await
        } else {
            let draft = hand.sends_unheard().await;
            hand.unsure().await;
            draft
        };
        hand.copy_comes();
        hand.found(draft).await;
        hand.bench.stop().await;
    }
}

/// Whoever is told that it could not be delivered had sent it.
#[tokio::test]
async fn a_report_that_it_was_not_delivered_says_that_it_was_sent() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        config.look_pauses = [SOON; 3];
    })
    .await;
    let draft = hand.sends_unheard().await;
    hand.has_looked().await;
    let taken = hand.office.post(1).taken();
    let id = field(&taken[0].message, "Message-ID").unwrap();
    let report = format!(
        "From: Mail Delivery <postmaster@example.com>\r\nSubject: Undelivered\r\n\
         Message-ID: <report@example.com>\r\nReferences: {id}\r\n\r\nNobody is there.\r\n"
    );
    let imap = &hand.office.post(1).imap;
    imap.folder(INBOX, |inbox| inbox.add(report.as_bytes()));
    hand.found_unasked(draft).await;
    hand.bench.stop().await;
}

/// The user cannot look for it before the connection is back, and then need not.
#[tokio::test]
async fn offline_nothing_is_looked_for_and_the_connection_brings_a_look() {
    let mut hand = Hand::at(Keeps::Nothing, asks_at_once).await;
    let draft = hand.sends_unheard().await;
    hand.unsure().await;
    hand.bench.network.send_replace(Connectivity::Offline);
    let look = WritingCommand::Look { draft };
    // What it says of the connection comes on another way than the command.
    let offline = Err(Problem::offline());
    loop {
        hand.bench.send(look.clone());
        if hand.answered(OutboxTask::Look).await == offline {
            break;
        }
        hand.unsure().await;
    }
    hand.unsure().await;
    hand.copy_comes();
    let looks = hand.asked("SEARCH");
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.asked("SEARCH"), looks);
    hand.bench.network.send_replace(Connectivity::Online);
    hand.found(draft).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn the_user_can_have_it_looked_for_now() {
    let mut hand = Hand::at(Keeps::Nothing, asks_at_once).await;
    let draft = hand.sends_unheard().await;
    hand.unsure().await;
    // Once for nothing: the user is asked again.
    hand.bench.heard.clear();
    hand.bench.send(WritingCommand::Look { draft });
    assert_eq!(hand.answered(OutboxTask::Look).await, Ok(()));
    hand.bench
        .notice(|notice| matches!(notice, Notice::Unsure { .. }))
        .await;
    hand.copy_comes();
    hand.bench.send(WritingCommand::Look { draft });
    assert_eq!(hand.answered(OutboxTask::Look).await, Ok(()));
    hand.found(draft).await;
    hand.bench.stop().await;
}

/// "Send again", but by now its copy is there: nobody gets it twice.
#[tokio::test]
async fn sent_again_it_does_not_go_when_the_first_is_found() {
    for is_refused in [false, true] {
        let mut hand = Hand::at(Keeps::Nothing, asks_at_once).await;
        let draft = if is_refused {
            hand.sends_in_vain().await
        } else {
            let draft = hand.sends_unheard().await;
            hand.unsure().await;
            draft
        };
        hand.copy_comes();
        hand.bench.send(WritingCommand::SendAgain { draft });
        hand.found(draft).await;
        hand.bench.stop().await;
    }
}

/// The user has decided: a mailbox that does not answer does not stand in the way.
#[tokio::test]
async fn sent_again_it_goes_when_nobody_can_look() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        asks_at_once(config);
        config.look_patience = MOMENT;
    })
    .await;
    let draft = hand.sends_unheard().await;
    hand.unsure().await;
    hand.office.post(1).imap.state().is_down = true;
    hand.bench.send(WritingCommand::SendAgain { draft });
    hand.bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    assert_eq!(hand.taken().len(), 2);
    hand.bench.stop().await;
}

/// my-mail ended in the middle of it. The next start finds it, also with an account that nothing was synced of yet.
#[tokio::test]
async fn after_a_crash_it_is_looked_for() {
    let mut hand = Hand::at(Keeps::AtOnce, patient).await;
    let gate = hand.office.hold(Spot::End, 0, true);
    let draft = hand.sends(WORDS).await;
    gate.reached().await;
    hand.bench.kill().await;
    gate.open();
    hand.bench.heard.clear();
    hand.bench.is_unsynced = true;
    hand.bench.start();
    hand.found_unasked(draft).await;
    hand.bench.stop().await;
}

/// It is known that it was sent, and the disk does not take that: it is not sent again, and the store hears it later.
#[tokio::test]
async fn found_on_a_disk_that_refuses_it_is_not_forgotten() {
    let mut hand = Hand::at(Keeps::Nothing, asks_at_once).await;
    let draft = hand.sends_unheard().await;
    hand.unsure().await;
    hand.copy_comes();
    hand.bench.refuse(Refusal::Settle);
    hand.bench.send(WritingCommand::Look { draft });
    assert_eq!(hand.answered(OutboxTask::Look).await, Ok(()));
    tokio::time::sleep(MOMENT).await;
    assert!(hand.stored(draft).await.is_some());
    hand.bench.allow(Refusal::Settle);
    hand.is_over(draft, WORDS).await;
    hand.bench.stop().await;
}

/// Without a connection the user is not kept waiting for a look that cannot be made.
#[tokio::test]
async fn offline_after_a_crash_the_user_can_say_so() {
    let mut hand = Hand::at(Keeps::Nothing, patient).await;
    let gate = hand.office.hold(Spot::End, 0, true);
    let draft = hand.sends(WORDS).await;
    gate.reached().await;
    hand.bench.kill().await;
    gate.open();
    hand.bench.network.send_replace(Connectivity::Offline);
    hand.bench.start();
    hand.unsure().await;
    hand.bench.send(WritingCommand::WasSent { draft });
    assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
    hand.bench.outbox_is_empty().await;
    assert_eq!(hand.asked("SEARCH"), 0);
    hand.bench.stop().await;
}

/// Whoever ends my-mail does not wait for a mailbox: it is looked for at the next start.
#[tokio::test]
async fn ending_does_not_wait_for_a_look() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        patient(config);
        config.look_patience = LONG;
        config.quit_patience = LONG;
    })
    .await;
    let trick = ("SEARCH".to_owned(), Trick::Silence);
    hand.office.post(1).imap.state().tricks.push(trick);
    let draft = hand.sends_unheard().await;
    let is_so = async || hand.asked("SEARCH") > 0;
    hand.bench.until("it is looked for", is_so).await;
    // It would not end in time otherwise.
    hand.bench.stop().await;
    hand.copy_comes();
    hand.bench.start();
    hand.found(draft).await;
    hand.bench.stop().await;
}

/// my-mail knows no way to send at Gmail yet, and says so instead of keeping a mail in the outbox for ever.
#[tokio::test]
async fn at_gmail_send_says_that_it_cannot() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let account = hand.bench.account();
    let mut tokens = hand.office.mailbox(1);
    tokens.is_at_gmail = true;
    let mailboxes = vec![(account, tokens)];
    hand.bench.mailboxes.send_replace(mailboxes);
    let compose = hand.bench.written(WORDS).await;
    let anyway = false;
    hand.bench.send(WritingCommand::Send { compose, anyway });
    let blocker = hand
        .bench
        .find(|event| match event {
            WritingEvent::Blocked { blocker, .. } => Some(blocker.clone()),
            _ => None,
        })
        .await;
    assert_eq!(blocker, SendBlocker::NoWay);
    let kept = hand.bench.store.drafts().await.unwrap();
    assert!(kept.iter().all(|row| row.outbox.is_none()));
    hand.bench.stop().await;
}

/// Refused for good, and nobody could have it: that is no question, and nothing is looked for.
#[tokio::test]
async fn what_certainly_did_not_leave_is_not_looked_for() {
    use super::post_office::{Moment as Step, Trouble};
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.office.post(1).trouble(Step::End, Trouble::Never);
    let draft = hand.sends(WORDS).await;
    let is_it = |state: &OutboxState| matches!(state, OutboxState::Failed { reason, .. } if *reason == FailureReason::Refused);
    hand.bench.outbox(is_it).await;
    tokio::time::sleep(MOMENT * 2).await;
    assert_eq!(hand.asked("SEARCH"), 0);
    assert!(hand.stored(draft).await.is_some());
    hand.bench.stop().await;
}
