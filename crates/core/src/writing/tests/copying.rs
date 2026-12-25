//! The copy in Sent of what went out through an outgoing server: it is there once, whoever puts it there, and whatever becomes of it
//! nothing is sent again.

use std::time::Duration;

use my_mail_model::SentCopy as Keeper;
use my_mail_store::{CopyState, SentCopies};
use my_mail_sync::Connectivity;

use super::super::*;
use super::handing::{Hand, LONG, MOMENT, WORDS};
use super::office::SENT;
use super::post_office::Keeps;
use super::post_office::imap::Trick;
use super::support::Refusal;
use super::wire::{Fate, Spot};
use crate::Command;
use crate::accounts::manager::Input;

impl Hand {
    /// The messages in Sent that are not marked as deleted.
    fn copies(&self) -> Vec<Vec<u8>> {
        self.office.post(1).imap.folder(SENT, |sent| {
            let there = sent.mails.iter();
            let there = there.filter(|mail| !mail.flags.contains("\\Deleted"));
            there.map(|mail| mail.raw.clone()).collect()
        })
    }

    fn uploads(&self) -> usize {
        let state = self.office.post(1).imap.state();
        let uploads = state.commands.iter();
        uploads.filter(|line| line.contains("APPEND")).count()
    }

    async fn sent(&mut self, draft: DraftId) {
        self.bench
            .notice(|notice| *notice == Notice::Sent { draft })
            .await;
    }

    /// Everything about it is done.
    async fn is_filed(&mut self, draft: DraftId) {
        self.is_over(draft, WORDS).await;
        self.office.post(1).settled().await;
    }

    async fn known(&self) -> SentCopies {
        let account = self.bench.account();
        self.bench.store.sent_copies(account).await.unwrap()
    }

    async fn copy_is(&self, draft: DraftId, wanted: CopyState) {
        let is_so = async || {
            let row = self.stored(draft).await;
            row.is_some_and(|row| {
                row.parcels
                    .first()
                    .is_some_and(|one| one.copy.state == wanted)
            })
        };
        self.bench.until("the copy is as wanted", is_so).await;
    }

    /// The next searches are refused.
    fn no_look(&self, times: usize) {
        let trick = |_| {
            let no = "{tag} NO [CANNOT] not this\r\n".to_owned();
            ("SEARCH".to_owned(), Trick::Say(no))
        };
        let mut state = self.office.post(1).imap.state();
        state.tricks.extend((0..times).map(trick));
    }

    fn looks(&self) -> usize {
        self.office.post(1).imap.count("SEARCH")
    }

    fn append_goes_wrong(&self, lines: &str) {
        let trick = Trick::Say(format!("{{tag}} {lines}\r\n"));
        let mut state = self.office.post(1).imap.state();
        state.tricks.push(("APPEND".to_owned(), trick));
    }
}

#[tokio::test]
async fn where_the_server_keeps_none_ours_is_put_there_with_bcc_and_read() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    let compose = hand.bench.typed().await;
    hand.bench.send(WritingCommand::AddRecipients {
        compose,
        field: Field::Bcc,
        text: "Paul <paul@example.org>".to_owned(),
    });
    let draft = hand.bench.sends_typed(compose, WORDS).await;
    hand.sent(draft).await;
    hand.is_filed(draft).await;
    let copies = hand.copies();
    assert_eq!(copies.len(), 1);
    let copy = String::from_utf8(copies[0].clone()).unwrap();
    assert!(
        copy.contains("paul@example.org"),
        "the user's own names Bcc"
    );
    let went = hand.office.post(1).taken();
    let went = String::from_utf8(went[0].message.clone()).unwrap();
    assert!(!went.contains("paul@example.org"));
    let imap = &hand.office.post(1).imap;
    assert!(imap.folder(SENT, |sent| sent.mails[0].flags.contains("\\Seen")));
    assert_eq!(hand.known().await.seen, Some(Keeper::Ours));
    // An open page of the account says it, and hears nothing when the next mail shows the same.
    let account = hand.bench.account();
    let told = hand.bench.accounts.try_recv().unwrap();
    assert!(
        matches!(told, Input::Command(Command::ShowAccount { account: one }) if one == account)
    );
    let draft = hand.sends(WORDS).await;
    hand.bench
        .until("the second is filed", async || {
            hand.office.post(1).taken().len() == 2 && hand.stored(draft).await.is_none()
        })
        .await;
    assert!(hand.bench.accounts.try_recv().is_err());
    assert_eq!(hand.copies().len(), 2);
    hand.bench.stop().await;
}

#[tokio::test]
async fn where_the_server_keeps_one_ours_is_not_put_there() {
    for keeps in [Keeps::AtOnce, Keeps::After(Duration::from_millis(100))] {
        let mut hand = Hand::unsaved_at(keeps, |config| {
            config.copy_pauses = [Duration::from_secs(1), Duration::from_secs(5)];
        })
        .await;
        let draft = hand.sends(WORDS).await;
        hand.sent(draft).await;
        hand.is_filed(draft).await;
        assert_eq!((hand.copies().len(), hand.uploads()), (1, 0));
        assert_eq!(hand.known().await.seen, Some(Keeper::Server));
        hand.bench.stop().await;
    }
}

/// The server's own comes when ours is there already: ours goes, and the next mail waits longer.
#[tokio::test]
async fn a_copy_of_the_server_that_comes_late_takes_the_place_of_ours() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.copy_late = [Duration::from_secs(1), Duration::from_secs(4)];
    })
    .await;
    let draft = hand.sends(WORDS).await;
    hand.copy_is(draft, CopyState::There).await;
    assert_eq!((hand.copies().len(), hand.uploads()), (1, 1));
    let mut late = b"Received: from client by mail.example.org\r\n".to_vec();
    late.extend_from_slice(&hand.office.post(1).taken()[0].message);
    let imap = hand.office.post(1).imap.clone();
    imap.folder(SENT, |sent| sent.add(&late));
    hand.is_filed(draft).await;
    assert_eq!(hand.copies(), [late], "the server's stays");
    assert_eq!(hand.known().await.seen, Some(Keeper::Server));
    hand.bench.stop().await;
}

/// The user does not want one of ours there.
#[tokio::test]
async fn none_is_put_there_against_the_user_s_wish() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    let account = hand.bench.account();
    let chosen = hand
        .bench
        .store
        .choose_sent_copy(account, Keeper::Server)
        .await;
    chosen.unwrap();
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    hand.is_filed(draft).await;
    assert_eq!((hand.copies().len(), hand.uploads()), (0, 0));
    hand.bench.stop().await;
}

/// The answer to the upload is lost: it is there, or not, and in the end it is there once.
#[tokio::test]
async fn an_upload_without_an_answer_is_not_made_twice() {
    for fate in [Fate::Lost, Fate::NotDone, Fate::Late] {
        let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
        hand.office.goes_wrong(Spot::Copy, fate);
        let draft = hand.sends(WORDS).await;
        hand.sent(draft).await;
        hand.is_filed(draft).await;
        assert_eq!(hand.copies().len(), 1);
        hand.bench.stop().await;
    }
}

/// my-mail ends before the upload, in the middle of it or right after: the next start goes on, and nobody hears of it again.
#[tokio::test]
async fn after_a_crash_the_copy_goes_on() {
    for is_after in [false, true] {
        let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
        let gate = hand.office.hold(Spot::Copy, 0, is_after);
        let draft = hand.sends(WORDS).await;
        gate.reached().await;
        hand.sent(draft).await;
        hand.bench.kill().await;
        gate.open();
        hand.bench.heard.clear();
        hand.bench.start();
        hand.is_filed(draft).await;
        assert_eq!(hand.copies().len(), 1);
        let is_told = |event: &WritingEvent| {
            matches!(event, WritingEvent::Notice(_))
                || matches!(event, WritingEvent::Outbox(mails) if !mails.is_empty())
        };
        assert!(
            !hand.bench.heard.iter().any(is_told),
            "it was sent long ago"
        );
        hand.bench.stop().await;
    }
}

/// my-mail ends right after the upload, and the server's search does not know yet what came: it is found among the newest.
#[tokio::test]
async fn a_search_that_lags_makes_no_second_copy() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    let gate = hand.office.hold(Spot::Copy, 0, true);
    let draft = hand.sends(WORDS).await;
    gate.reached().await;
    hand.bench.kill().await;
    gate.open();
    {
        let mut state = hand.office.post(1).imap.state();
        for _ in 0..2 {
            let nothing = "* ESEARCH (TAG \"{tag}\") UID\r\n{tag} OK done\r\n".to_owned();
            state
                .tricks
                .push(("HEADER Message-ID".to_owned(), Trick::Say(nothing)));
        }
    }
    hand.bench.start();
    hand.is_filed(draft).await;
    assert_eq!((hand.copies().len(), hand.uploads()), (1, 1));
    hand.bench.stop().await;
}

/// my-mail ends without waiting for it, and what was sent is not in the outbox meanwhile.
#[tokio::test]
async fn ending_does_not_wait_for_a_copy() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.copy_pauses = [LONG; 2];
        config.quit_patience = LONG;
    })
    .await;
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    hand.bench.outbox_is_empty().await;
    hand.copy_is(draft, CopyState::Looking).await;
    hand.bench.stop().await;
    hand.bench.config.copy_pauses = [MOMENT, MOMENT];
    hand.bench.start();
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}

/// Nor for an upload that has begun and gets no answer.
#[tokio::test]
async fn ending_does_not_wait_for_an_upload() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| config.quit_patience = LONG).await;
    let gate = hand.office.hold(Spot::Copy, 0, true);
    let draft = hand.sends(WORDS).await;
    gate.reached().await;
    // Nor does it begin anything for it: that would have no answer either.
    let silence = ("HEADER Message-ID".to_owned(), Trick::Silence);
    hand.office.post(1).imap.state().tricks.push(silence);
    let begun = tokio::time::Instant::now();
    hand.bench.stop().await;
    assert!(begun.elapsed() < Duration::from_secs(20));
    hand.office.post(1).imap.state().tricks.clear();
    gate.open();
    hand.bench.start();
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}

/// Offline it waits, for as long as it takes.
#[tokio::test]
async fn without_a_connection_the_copy_waits() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.copy_pauses = [MOMENT; 2];
    })
    .await;
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    hand.bench.network.send_replace(Connectivity::Offline);
    tokio::time::sleep(MOMENT * 3).await;
    assert!(hand.stored(draft).await.is_some());
    hand.bench.network.send_replace(Connectivity::Online);
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}

/// A mailbox that is full takes none, and the user hears that the only copy is here. With room again it goes there.
#[tokio::test]
async fn a_copy_the_server_does_not_take_is_said_and_can_be_tried_again() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    hand.append_goes_wrong("NO [OVERQUOTA] full");
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    let shown = hand
        .bench
        .outbox(|state| *state == OutboxState::CopyMissing)
        .await;
    assert!(shown.needs_you());
    // It stays so, and it is no mail that could be sent.
    hand.bench.stop().await;
    hand.bench.start();
    hand.bench
        .outbox(|state| *state == OutboxState::CopyMissing)
        .await;
    hand.bench.send(WritingCommand::SendAgain { draft });
    assert!(hand.answered(OutboxTask::SendAgain).await.is_err());
    tokio::time::sleep(MOMENT).await;
    assert_eq!((hand.copies().len(), hand.taken().len()), (0, 1));

    hand.bench.send(WritingCommand::CopyAgain { draft });
    assert_eq!(hand.answered(OutboxTask::CopyAgain).await, Ok(()));
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.send(WritingCommand::CopyAgain { draft });
    assert!(hand.answered(OutboxTask::CopyAgain).await.is_err());
    hand.bench.stop().await;
}

/// Refused for another reason it is tried some times, and then said. The user can let it go.
#[tokio::test]
async fn a_copy_that_is_refused_again_and_again_can_be_deleted() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.pauses = [Duration::from_millis(5); 4];
        config.undo_discard = Duration::from_millis(50);
    })
    .await;
    for _ in 0..5 {
        hand.append_goes_wrong("NO [CANNOT] not this");
    }
    let draft = hand.sends(WORDS).await;
    hand.bench
        .outbox(|state| *state == OutboxState::CopyMissing)
        .await;
    assert_eq!(hand.uploads(), 5);
    hand.bench.send(WritingCommand::DeleteUnsent { draft });
    assert_eq!(hand.answered(OutboxTask::DeleteUnsent).await, Ok(()));
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 0);
    hand.bench.stop().await;
}

/// Sent cannot even be looked into. That ends too: the user hears that the copy is only here, and it stays here.
#[tokio::test]
async fn a_look_that_is_always_refused_is_said() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.pauses = [Duration::from_millis(5); 4];
    })
    .await;
    hand.no_look(1000);
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    hand.bench
        .outbox(|state| *state == OutboxState::CopyMissing)
        .await;
    // Five looks, and the last word is the server's when it is asked to take ours.
    assert_eq!((hand.looks(), hand.uploads()), (6, 0));
    hand.bench.stop().await;
    hand.bench.start();
    hand.bench
        .outbox(|state| *state == OutboxState::CopyMissing)
        .await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!((hand.looks(), hand.taken().len()), (6, 1));
    let row = hand.stored(draft).await.unwrap();
    assert!(
        hand.bench
            .store
            .open_draft_file(&row.parcels[0].bytes.file)
            .is_ok()
    );

    hand.office.post(1).imap.state().tricks.clear();
    hand.bench.send(WritingCommand::CopyAgain { draft });
    assert_eq!(hand.answered(OutboxTask::CopyAgain).await, Ok(()));
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}

/// The refusals are counted over a restart, and a few of them are no reason to say anything.
#[tokio::test]
async fn a_look_that_is_refused_a_few_times_goes_on() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.pauses = [Duration::from_millis(5), LONG, LONG, LONG];
    })
    .await;
    hand.no_look(2);
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    let is_refused = async || hand.stored(draft).await.unwrap().parcels[0].copy.tries == 2;
    hand.bench.until("it was refused twice", is_refused).await;
    hand.copy_is(draft, CopyState::Looking).await;
    hand.bench.stop().await;
    hand.no_look(2);
    hand.bench.config.pauses = [Duration::from_millis(5); 4];
    hand.bench.execute("UPDATE parcels SET next_look_at = NULL");
    hand.bench.start();
    hand.is_filed(draft).await;
    assert_eq!((hand.copies().len(), hand.uploads()), (1, 1));
    hand.bench.stop().await;
}

/// Where the user wants none of ours, there is none to be missed.
#[tokio::test]
async fn a_look_that_is_refused_is_no_loss_when_the_server_is_to_keep_it() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
        config.pauses = [Duration::from_millis(5); 4];
    })
    .await;
    let account = hand.bench.account();
    let store = &hand.bench.store;
    store
        .choose_sent_copy(account, Keeper::Server)
        .await
        .unwrap();
    hand.no_look(1000);
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    hand.is_filed(draft).await;
    assert_eq!((hand.looks(), hand.uploads()), (5, 0));
    // Nothing was seen, so nothing was learned.
    assert_eq!(hand.known().await.seen, None);
    hand.bench.stop().await;
}

/// A damaged file is not put there as what was sent.
#[tokio::test]
async fn a_damaged_copy_is_not_put_there() {
    for is_cut in [true, false] {
        let mut hand = Hand::unsaved_at(Keeps::Nothing, |config| {
            config.copy_pauses = [Duration::from_secs(1); 2];
        })
        .await;
        let draft = hand.sends(WORDS).await;
        hand.sent(draft).await;
        if is_cut {
            hand.bench.cut_parcels();
        } else {
            hand.bench.spoil_parcels();
        }
        hand.bench
            .outbox(|state| *state == OutboxState::CopyMissing)
            .await;
        assert_eq!((hand.copies().len(), hand.uploads()), (0, 0));
        assert!(hand.stored(draft).await.is_some());
        hand.bench.stop().await;
    }
}

/// The disk does not take where the copy is: nothing is uploaded that is not written down, and it is there once.
#[tokio::test]
async fn a_full_disk_makes_no_second_copy() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    hand.bench.refuse(Refusal::SetCopy);
    let draft = hand.sends(WORDS).await;
    hand.sent(draft).await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.uploads(), 0);
    hand.bench.allow(Refusal::SetCopy);
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}

/// The user says that it was sent, and nobody knows of a copy: then there is to be one.
#[tokio::test]
async fn what_the_user_takes_as_sent_gets_a_copy_too() {
    let mut hand = Hand::unsaved_at(Keeps::Nothing, |_| ()).await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let draft = hand.sends(WORDS).await;
    hand.unsure().await;
    hand.bench.send(WritingCommand::WasSent { draft });
    assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
    hand.is_filed(draft).await;
    assert_eq!(hand.copies().len(), 1);
    hand.bench.stop().await;
}
