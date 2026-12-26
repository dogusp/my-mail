//! Mails about meetings, which nobody writes: an answer to an invitation goes the way of every parcel, is in no window and in no list
//! unless it needs the user, and whoever asked for it hears how it goes. It is sent once whatever breaks.

use std::time::Duration;

use my_mail_compose::{FailureReason, OutboxItem, Recipient, ThreadHeaders, UndoWindow};
use my_mail_ical::Method;
use my_mail_meeting_mail::MeetingMail;
use my_mail_model::{AccountId, Subject, Timestamp};
use my_mail_store::{InvitationAnswer, MeetingReply, NewMeetingReply};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot};

use super::super::*;
use super::google::Google;
use super::handing::{Hand, LONG, MOMENT};
use super::locks::Fails;
use super::post_office::{Keeps, Moment as Step, Trouble};
use super::support::{Bench, PATIENCE, Refusal};
use super::wire::{Fate, Spot};
use super::world::World as _;
use crate::protection::{Marked, NotProtected};
use crate::reading;

const UID: &str = "q1@example.org";

pub(super) fn mail(answer: InvitationAnswer) -> MeetingMail {
    let word = match answer {
        InvitationAnswer::Accepted => "Accepted",
        InvitationAnswer::Tentative => "Maybe",
        InvitationAnswer::Declined => "Declined",
    };
    let person = |name: &str, address: &str| Recipient::new(name, address.parse().unwrap());
    MeetingMail {
        from: person("Me", "me@example.com"),
        to: vec![person("Priya Raman", "priya@example.org")],
        subject: Subject::new(&format!("{word}: Q1 planning")),
        text: format!("Me: {word}."),
        method: Method::Reply,
        calendar: format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{UID}\r\nCOMMENT:{word}\r\n\
             END:VEVENT\r\nEND:VCALENDAR\r\n"
        ),
        thread: ThreadHeaders::default(),
    }
}

pub(super) fn reply(answer: InvitationAnswer, stamped_at: i64) -> NewMeetingReply {
    NewMeetingReply {
        uid: UID.to_owned(),
        occurrence: String::new(),
        about: "thursday".to_owned(),
        answer,
        propose: None,
        stamped_at: Timestamp::from_unix_millis(stamped_at),
    }
}

/// The user answers; what the hub says to that.
async fn asks(bench: &Bench, answer: InvitationAnswer, at: i64) -> Result<DraftId, NotQueued> {
    asks_agreed(bench, answer, at, None).await
}

/// The same, once the user agreed to have it go to these readable.
async fn asks_agreed(
    bench: &Bench,
    answer: InvitationAnswer,
    at: i64,
    agreed: Option<Marked>,
) -> Result<DraftId, NotQueued> {
    let (done, queued) = oneshot::channel();
    let task = MeetingTask::Answer {
        account: bench.account(),
        mail: Box::new(mail(answer)),
        title: "Q1 planning".to_owned(),
        reply: reply(answer, at),
        agreed,
        done,
    };
    bench.inputs.send(Input::Meeting(task)).unwrap();
    tokio::time::timeout(PATIENCE, queued)
        .await
        .unwrap()
        .unwrap()
}

async fn answers(bench: &Bench, answer: InvitationAnswer, at: i64) -> DraftId {
    asks(bench, answer, at).await.unwrap()
}

/// Waits until the reading hub is told this of `draft`.
async fn told(bench: &mut Bench, draft: DraftId, wanted: impl Fn(OrderState) -> bool) {
    let wait = async {
        loop {
            match bench.reading.recv().await.unwrap() {
                reading::Input::Order(news) if news.draft == draft && wanted(news.state) => break,
                _ => {}
            }
        }
    };
    tokio::time::timeout(PATIENCE, wait).await.unwrap();
}

async fn replies(bench: &Bench) -> Vec<MeetingReply> {
    let all = bench
        .store
        .meeting_replies(bench.account(), UID.to_owned())
        .await;
    all.unwrap()
}

/// The answers that are known, and whether each is still on its way.
async fn given(bench: &Bench) -> Vec<(InvitationAnswer, bool)> {
    let all = replies(bench).await;
    all.iter()
        .map(|one| (one.answer, one.on_its_way.is_some()))
        .collect()
}

fn undo(bench: &Bench, undo_send: UndoWindow) {
    bench
        .settings
        .send_modify(|settings| settings.undo_send = undo_send);
}

impl Hand {
    /// The mails the server took, as text.
    pub(super) fn took(&self) -> Vec<String> {
        let taken = self.office.post(1).taken();
        taken
            .iter()
            .map(|one| String::from_utf8_lossy(&one.message).into_owned())
            .collect()
    }

    /// It went once, with its calendar, and is the answer that was given.
    pub(super) async fn was_answered(
        &mut self,
        draft: DraftId,
        word: &str,
        answer: InvitationAnswer,
    ) {
        told(&mut self.bench, draft, |state| state == OrderState::Over).await;
        self.is_gone(draft).await;
        let took = self.took();
        assert_eq!(took.len(), 1);
        assert!(took[0].contains(&format!("Subject: {word}: Q1 planning")));
        assert!(took[0].contains("text/calendar"), "{}", took[0]);
        assert_eq!(given(&self.bench).await, [(answer, false)]);
    }
}

use InvitationAnswer::{Accepted, Declined, Tentative};

// ----- The way out -----

#[tokio::test]
async fn an_answer_goes_once_and_the_reading_hub_hears_the_end() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let ending = hand.office.hold(Spot::End, 0, false);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    told(&mut hand.bench, draft, |state| state == OrderState::Sending).await;
    ending.reached().await;
    // It is in no list as long as nobody has to do anything.
    hand.bench.outbox_is_empty().await;
    let listed = hand.bench.store.drafts_to_list().await.unwrap();
    assert!(listed.iter().all(|one| one.written.is_none()));
    ending.open();
    hand.bench
        .notice(|notice| *notice == Notice::MeetingOver { draft })
        .await;
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
    let heard = &hand.bench.heard;
    let is_sent = |event: &WritingEvent| matches!(event, WritingEvent::Notice(Notice::Sent { .. }));
    assert!(!heard.iter().any(is_sent), "its card says it, not a toast");
}

#[tokio::test]
async fn at_gmail_it_goes_the_same_way() {
    let (google, mut bench) = Google::open().await;
    let draft = answers(&bench, Declined, 1000).await;
    told(&mut bench, draft, |state| state == OrderState::Over).await;
    let is_gone = async || bench.store.draft(draft).await.unwrap().is_none();
    bench.until("it is gone from here", is_gone).await;
    let went = google.went();
    assert_eq!(went.len(), 1);
    assert_eq!(went[0].1.subject, "Declined: Q1 planning");
    assert_eq!(google.drafts().len(), 0);
    assert_eq!(given(&bench).await, [(Declined, false)]);
    bench.stop().await;
}

/// Before its end left it did not go, whatever happened, so it goes again without a word to the user.
#[tokio::test]
async fn cut_off_before_its_end_it_goes_again_by_itself() {
    for spot in [Spot::Sender, Spot::Recipient, Spot::Data, Spot::Inside] {
        let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
        hand.office.goes_wrong(spot, Fate::NotDone);
        let draft = answers(&hand.bench, Accepted, 1000).await;
        hand.was_answered(draft, "Accepted", Accepted).await;
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn my_mail_dies_at_any_step_and_it_goes_once() {
    for spot in [Spot::Sender, Spot::Recipient, Spot::Data] {
        let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
        let gate = hand.office.hold(spot, 0, false);
        let draft = answers(&hand.bench, Accepted, 1000).await;
        gate.reached().await;
        hand.bench.kill().await;
        gate.open();
        assert_eq!(given(&hand.bench).await, [(Accepted, true)], "{spot:?}");
        hand.bench.start();
        hand.was_answered(draft, "Accepted", Accepted).await;
        hand.bench.stop().await;
    }
}

/// It was put there, and my-mail died before anything else.
#[tokio::test]
async fn an_answer_that_only_the_store_has_goes_at_the_next_start() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    undo(&hand.bench, UndoWindow::Seconds30);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    hand.bench.kill().await;
    hand.bench.start();
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
}

/// The user pressed it and quits: it goes, or it is there at the next start.
#[tokio::test]
async fn quitting_ends_the_time_to_undo() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    undo(&hand.bench, UndoWindow::Seconds30);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    hand.bench.stop().await;
    hand.bench.start();
    let is_gone = async || hand.bench.store.draft(draft).await.unwrap().is_none();
    hand.bench.until("it is gone", is_gone).await;
    assert_eq!(hand.took().len(), 1);
    hand.bench.stop().await;
}

// ----- Undo -----

#[tokio::test]
async fn an_answer_can_be_taken_back_until_its_time_is_over() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let draft = answers(&hand.bench, Declined, 1000).await;
    told(&mut hand.bench, draft, |state| {
        matches!(state, OrderState::Held { .. })
    })
    .await;
    let notice = hand
        .bench
        .notice(|notice| matches!(notice, Notice::MeetingSending { .. }))
        .await;
    let Notice::MeetingSending { about, left, .. } = notice else {
        unreachable!()
    };
    assert_eq!(about.kind, MeetingMailKind::Answer(Declined));
    assert_eq!(about.title, "Q1 planning");
    assert_eq!(about.to[0].label(), "Priya Raman");
    assert!(left > 0);
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench
        .notice(|notice| *notice == Notice::MeetingOver { draft })
        .await;
    told(&mut hand.bench, draft, |state| state == OrderState::Over).await;
    assert!(hand.stored(draft).await.is_none());
    assert_eq!(given(&hand.bench).await, []);
    // It stays so.
    hand.bench.stop().await;
    hand.bench.start();
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 0);
    hand.bench.stop().await;
}

#[tokio::test]
async fn the_time_to_undo_ends_and_it_goes() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        config.undo_second = Duration::from_millis(20);
    })
    .await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let draft = answers(&hand.bench, Tentative, 1000).await;
    hand.bench
        .notice(|notice| matches!(notice, Notice::MeetingSending { left: 0, .. }))
        .await;
    hand.was_answered(draft, "Maybe", Tentative).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn on_its_way_it_is_too_late() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let ending = hand.office.hold(Spot::End, 0, false);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    ending.reached().await;
    let too_late = |notice: &Notice| *notice == Notice::TooLate { draft };
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench.notice(too_late).await;
    ending.open();
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench.notice(too_late).await;
    hand.bench.stop().await;
}

/// A draft of the user's is no order, and an order is no draft: neither command touches the other.
#[tokio::test]
async fn it_never_opens_in_a_window_and_takes_no_draft_back() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let order = answers(&hand.bench, Accepted, 1000).await;
    let compose = hand.bench.next_compose();
    let draft = order;
    hand.bench.send(WritingCommand::TakeBack { draft, compose });
    hand.bench
        .find(|event| matches!(event, WritingEvent::NotOpened { .. }).then_some(()))
        .await;
    assert_eq!(given(&hand.bench).await, [(Accepted, true)]);
    let draft = hand.sends("A mail of the user's").await;
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench
        .notice(|notice| *notice == Notice::TooLate { draft })
        .await;
    assert!(hand.stored(draft).await.is_some());
    hand.bench.stop().await;
}

/// The mail stays, and goes: the user hears that Undo did nothing.
#[tokio::test]
async fn an_undo_the_store_refuses_is_said() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    hand.bench.execute(
        "CREATE TRIGGER no_undo BEFORE DELETE ON drafts BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    assert!(hand.answered(OutboxTask::TakeMeetingBack).await.is_err());
    assert_eq!(given(&hand.bench).await, [(Accepted, true)]);
    hand.bench.execute("DROP TRIGGER no_undo");
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench
        .notice(|notice| *notice == Notice::MeetingOver { draft })
        .await;
    assert_eq!(given(&hand.bench).await, []);
    hand.bench.stop().await;
}

// ----- Two answers -----

#[tokio::test]
async fn a_second_answer_takes_the_place_of_one_that_has_not_left() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let first = answers(&hand.bench, Accepted, 1000).await;
    undo(&hand.bench, UndoWindow::Off);
    let second = answers(&hand.bench, Declined, 2000).await;
    told(&mut hand.bench, first, |state| state == OrderState::Over).await;
    hand.was_answered(second, "Declined", Declined).await;
    assert!(hand.stored(first).await.is_none());
    hand.bench.stop().await;
}

/// Both go, in whichever order the server takes them: the organiser's program takes the one with the later stamp.
#[tokio::test]
async fn a_second_answer_goes_beside_one_that_is_on_its_way() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let ending = hand.office.hold(Spot::End, 0, false);
    let first = answers(&hand.bench, Accepted, 1000).await;
    ending.reached().await;
    let second = answers(&hand.bench, Declined, 2000).await;
    let known = given(&hand.bench).await;
    assert_eq!(known.len(), 2);
    assert_eq!(known[0].0, Declined);
    ending.open();
    for draft in [first, second] {
        hand.is_gone(draft).await;
    }
    let mut took = hand.took();
    took.sort_by_key(|mail| mail.contains("Subject: Declined"));
    assert_eq!(took.len(), 2);
    assert!(took[0].contains("Subject: Accepted") && took[1].contains("Subject: Declined"));
    assert_eq!(given(&hand.bench).await, [(Declined, false)]);
    hand.bench.stop().await;
}

/// Nobody knows of the first, so it stays and the user is asked of it; the second goes all the same.
#[tokio::test]
async fn a_second_answer_never_takes_the_place_of_one_that_may_be_out() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.office.goes_wrong(Spot::End, Fate::Lost);
    let first = answers(&hand.bench, Accepted, 1000).await;
    hand.unsure().await;
    let second = answers(&hand.bench, Declined, 2000).await;
    told(&mut hand.bench, second, |state| state == OrderState::Over).await;
    assert_eq!(hand.took().len(), 2);
    assert!(hand.stored(first).await.is_some());
    // The later one counts, also when the first turns out to be sent.
    hand.bench.send(WritingCommand::WasSent { draft: first });
    hand.is_gone(first).await;
    // The first is forgotten when the copy of the second is in Sent.
    let is_so = async || given(&hand.bench).await == [(Declined, false)];
    hand.bench.until("the later one counts", is_so).await;
    hand.bench.stop().await;
}

// ----- What needs the user -----

#[tokio::test]
async fn without_an_answer_the_user_is_asked_and_nothing_goes_twice() {
    for (fate, count) in [(Fate::Lost, 1), (Fate::NotDone, 0)] {
        let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
        hand.office.goes_wrong(Spot::End, fate);
        let draft = answers(&hand.bench, Accepted, 1000).await;
        let notice = hand
            .bench
            .notice(|notice| matches!(notice, Notice::MeetingUnsure { .. }))
            .await;
        assert!(
            matches!(notice, Notice::MeetingUnsure { draft: of, about } if of == draft && about.title == "Q1 planning")
        );
        told(&mut hand.bench, draft, |state| state == OrderState::Unsure).await;
        let shown = hand
            .bench
            .outbox(|state| *state == OutboxState::Unsure)
            .await;
        assert!(shown.is_about_meeting);
        assert_eq!(shown.subject, "Accepted: Q1 planning");
        // Neither time nor a connection nor another start makes it known.
        hand.bench.network.send_replace(Connectivity::Offline);
        hand.bench.network.send_replace(Connectivity::Online);
        hand.bench.stop().await;
        hand.bench.start();
        hand.unsure().await;
        tokio::time::sleep(MOMENT).await;
        assert_eq!(hand.took().len(), count);
        hand.bench.send(WritingCommand::WasSent { draft });
        assert_eq!(hand.answered(OutboxTask::WasSent).await, Ok(()));
        hand.is_gone(draft).await;
        assert_eq!(hand.took().len(), count);
        assert_eq!(given(&hand.bench).await, [(Accepted, false)]);
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn refused_it_says_why_and_goes_when_the_user_says_so() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.office
        .post(1)
        .trouble(Step::Recipient(0), Trouble::Never);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    let refused = FailureReason::RecipientRefused;
    let notice = hand
        .bench
        .notice(|notice| matches!(notice, Notice::MeetingFailed { .. }))
        .await;
    assert!(
        matches!(notice, Notice::MeetingFailed { draft: of, reason, .. } if of == draft && reason == refused)
    );
    told(&mut hand.bench, draft, |state| {
        state == OrderState::Failed(refused)
    })
    .await;
    let is_it = |state: &OutboxState| matches!(state, OutboxState::Failed { reason, .. } if *reason == refused);
    assert!(hand.bench.outbox(is_it).await.is_about_meeting);
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 0, "it is not tried by itself");
    hand.bench.send(WritingCommand::SendAgain { draft });
    assert_eq!(hand.answered(OutboxTask::SendAgain).await, Ok(()));
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn one_that_failed_makes_room_for_another_answer() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.office
        .post(1)
        .trouble(Step::Recipient(0), Trouble::Never);
    let first = answers(&hand.bench, Accepted, 1000).await;
    told(&mut hand.bench, first, |state| {
        matches!(state, OrderState::Failed(_))
    })
    .await;
    let second = answers(&hand.bench, Declined, 2000).await;
    hand.was_answered(second, "Declined", Declined).await;
    assert!(hand.stored(first).await.is_none());
    hand.bench.stop().await;
}

#[tokio::test]
async fn deleted_from_the_outbox_it_was_never_given_until_it_is_brought_back() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_discard = LONG).await;
    hand.office
        .post(1)
        .trouble(Step::Recipient(0), Trouble::Never);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    told(&mut hand.bench, draft, |state| {
        matches!(state, OrderState::Failed(_))
    })
    .await;
    hand.bench.send(WritingCommand::DeleteUnsent { draft });
    assert_eq!(hand.answered(OutboxTask::DeleteUnsent).await, Ok(()));
    told(&mut hand.bench, draft, |state| state == OrderState::Over).await;
    assert_eq!(given(&hand.bench).await, []);
    let compose = None;
    hand.bench
        .send(WritingCommand::UndoDiscard { draft, compose });
    assert_eq!(hand.answered(OutboxTask::UndoDiscard).await, Ok(()));
    told(&mut hand.bench, draft, |state| {
        matches!(state, OrderState::Failed(_))
    })
    .await;
    assert_eq!(given(&hand.bench).await, [(Accepted, true)]);
    hand.bench.stop().await;
}

#[tokio::test]
async fn offline_it_waits_and_can_be_taken_back() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.bench.network.send_replace(Connectivity::Offline);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    hand.bench
        .notice(|notice| *notice == Notice::MeetingWaits { draft })
        .await;
    told(&mut hand.bench, draft, |state| {
        state == OrderState::Waits { delayed: true }
    })
    .await;
    hand.bench.outbox_is_empty().await;
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    hand.bench
        .notice(|notice| *notice == Notice::MeetingOver { draft })
        .await;
    assert_eq!(given(&hand.bench).await, []);
    let draft = answers(&hand.bench, Declined, 2000).await;
    hand.bench.stop().await;
    hand.bench.start();
    hand.bench.network.send_replace(Connectivity::Online);
    hand.was_answered(draft, "Declined", Declined).await;
    hand.bench.stop().await;
}

// ----- What was agreed to -----

/// Somebody changed the database: nobody agreed to that, so it does not go.
#[tokio::test]
async fn an_order_that_is_not_as_it_was_agreed_to_does_not_go() {
    for change in [
        "UPDATE drafts SET meeting = replace(meeting, 'priya@', 'eve@')",
        "UPDATE drafts SET meeting = '{}'",
    ] {
        let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
        hand.bench.network.send_replace(Connectivity::Offline);
        let draft = answers(&hand.bench, Accepted, 1000).await;
        hand.bench.stop().await;
        hand.bench.execute("DELETE FROM parcels");
        hand.bench.execute(change);
        hand.bench.start();
        hand.bench.network.send_replace(Connectivity::Online);
        told(&mut hand.bench, draft, |state| {
            state == OrderState::Failed(FailureReason::NotAsAgreed)
        })
        .await;
        assert_eq!(hand.took().len(), 0);
        hand.bench.stop().await;
    }
}

#[tokio::test]
async fn what_the_disk_does_not_take_is_said_and_nothing_goes() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.bench.execute(
        "CREATE TRIGGER no_order BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    assert!(asks(&hand.bench, Accepted, 1000).await.is_err());
    assert_eq!(given(&hand.bench).await, []);
    assert_eq!(
        hand.bench.store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
    hand.bench.execute("DROP TRIGGER no_order");
    let draft = answers(&hand.bench, Accepted, 1000).await;
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
}

/// The end of one may not be marked: it waits, and goes once it can be.
#[tokio::test]
async fn what_cannot_be_written_down_does_not_go() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.bench.refuse(Refusal::Mark);
    let draft = answers(&hand.bench, Accepted, 1000).await;
    told(&mut hand.bench, draft, |state| {
        state == OrderState::Waits { delayed: true }
    })
    .await;
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 0);
    hand.bench.allow(Refusal::Mark);
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
}

#[tokio::test]
async fn an_account_that_is_not_there_answers_nothing() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let (done, queued) = oneshot::channel();
    let task = MeetingTask::Answer {
        account: my_mail_model::AccountId::random(),
        mail: Box::new(mail(Accepted)),
        title: String::new(),
        reply: reply(Accepted, 1000),
        agreed: None,
        done,
    };
    hand.bench.inputs.send(Input::Meeting(task)).unwrap();
    assert_eq!(queued.await.unwrap(), Err(Problem::no_account().into()));
    assert_eq!(
        hand.bench.store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
    hand.bench.stop().await;
}

// ----- What an organiser tells the guests -----

/// To one guest, with this subject.
fn letter(bench: &Bench, kind: MeetingMailKind, subject: &str) -> MeetingLetter {
    let mail = MeetingMail {
        subject: Subject::new(subject),
        method: Method::Request,
        calendar: format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:{UID}\r\nSUMMARY:x\r\n\
             END:VEVENT\r\nEND:VCALENDAR\r\n"
        ),
        ..mail(Accepted)
    };
    MeetingLetter {
        account: bench.account(),
        mail,
        kind,
        title: "Q1 planning".to_owned(),
        reply: None,
    }
}

/// The question whether the guests were told, as the calendar leaves it.
async fn question(bench: &Bench) -> i64 {
    bench.execute(
        "INSERT INTO item_notices (account_id, what, at) SELECT id, 'x', 0 FROM accounts LIMIT 1",
    );
    let all = bench.store.item_notices().await.unwrap();
    all.last().unwrap().id
}

/// "Send it by mail": an invitation and a change, as an answer to `notice`.
async fn mailed(bench: &Bench, notice: i64) -> Result<Vec<DraftId>, NotQueued> {
    mailed_agreed(bench, notice, None).await
}

async fn mailed_agreed(
    bench: &Bench,
    notice: i64,
    agreed: Option<Marked>,
) -> Result<Vec<DraftId>, NotQueued> {
    let (done, queued) = oneshot::channel();
    let letters = vec![
        letter(
            bench,
            MeetingMailKind::Invitation,
            "Invitation: Q1 planning",
        ),
        letter(bench, MeetingMailKind::Change, "Changed: Q1 planning"),
    ];
    let task = MeetingTask::Tell {
        letters,
        notices: vec![notice],
        agreed,
        done,
    };
    bench.inputs.send(Input::Meeting(task)).unwrap();
    let queued = tokio::time::timeout(PATIENCE, queued).await.unwrap();
    queued.unwrap()?;
    Ok(orders(bench).await)
}

/// The orders that are stored.
async fn orders(bench: &Bench) -> Vec<DraftId> {
    let drafts = bench.store.drafts().await.unwrap();
    let orders = drafts.iter().filter(|draft| draft.meeting.is_some());
    orders.map(|draft| draft.id).collect()
}

async fn questions(bench: &Bench) -> Vec<i64> {
    let all = bench.store.item_notices().await.unwrap();
    all.iter().map(|notice| notice.id).collect()
}

/// Where the calendar's hub would hear.
fn calendar(bench: &Bench) -> mpsc::UnboundedReceiver<crate::calendar::Input> {
    let (inputs, hears) = mpsc::unbounded_channel();
    let task = MeetingTask::Calendar(inputs);
    bench.inputs.send(Input::Meeting(task)).unwrap();
    hears
}

async fn is_told(hears: &mut mpsc::UnboundedReceiver<crate::calendar::Input>) {
    let input = tokio::time::timeout(PATIENCE, hears.recv()).await.unwrap();
    assert!(matches!(input, Some(crate::calendar::Input::Mailed)));
}

/// The calendar stored them with what it did, and tells it more than once or not at all: each goes once, and at once.
#[tokio::test]
async fn mails_that_came_with_a_change_go_once() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds30);
    let now = Timestamp::now();
    let item = OutboxItem::new(now, UndoWindow::Off, false);
    let store = async |bench: &Bench, subject: &str| {
        let letter = letter(bench, MeetingMailKind::Change, subject);
        let order = order_of(letter, &item, now).unwrap();
        bench.store.queue_meeting(order, None).await.unwrap()
    };
    let first = store(&hand.bench, "Changed: one").await;
    for _ in 0..2 {
        let task = MeetingTask::Stored(vec![first]);
        hand.bench.inputs.send(Input::Meeting(task)).unwrap();
    }
    told(&mut hand.bench, first, |state| state == OrderState::Over).await;
    hand.is_gone(first).await;
    assert_eq!(hand.took().len(), 1);
    // It is not there any more: nothing comes of it.
    let task = MeetingTask::Stored(vec![first]);
    hand.bench.inputs.send(Input::Meeting(task)).unwrap();
    // The second one was only stored when my-mail ended.
    let second = store(&hand.bench, "Changed: two").await;
    hand.bench.stop().await;
    hand.bench.start();
    hand.is_gone(second).await;
    let took = hand.took();
    assert_eq!(took.len(), 2);
    assert!(took[1].contains("Subject: Changed: two"), "{}", took[1]);
    hand.bench.stop().await;
}

#[tokio::test]
async fn mails_of_one_press_are_taken_back_together_and_the_question_returns() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let mut hears = calendar(&hand.bench);
    let notice = question(&hand.bench).await;
    let ids = mailed(&hand.bench, notice).await.unwrap();
    assert_eq!(ids.len(), 2);
    is_told(&mut hears).await;
    assert_eq!(questions(&hand.bench).await, [0_i64; 0], "it is answered");
    while hears.try_recv().is_ok() {}
    // Whichever of them the toast is about.
    hand.bench
        .send(WritingCommand::TakeMeetingBack { draft: ids[1] });
    let mut over = Vec::new();
    while over.len() < 2 {
        let notice = hand
            .bench
            .notice(|notice| matches!(notice, Notice::MeetingOver { .. }))
            .await;
        if let Notice::MeetingOver { draft } = notice {
            over.push(draft);
        }
    }
    over.sort_unstable();
    assert_eq!(over, ids);
    is_told(&mut hears).await;
    assert_eq!(orders(&hand.bench).await, []);
    assert_eq!(questions(&hand.bench).await, [notice]);
    hand.bench.stop().await;
    hand.bench.start();
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 0);
    hand.bench.stop().await;
}

/// One of them can be out: nobody can take back what the other says any more.
#[tokio::test]
async fn once_one_of_them_is_on_its_way_none_is_taken_back() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    undo(&hand.bench, UndoWindow::Off);
    let ending = hand.office.hold(Spot::End, 0, false);
    let notice = question(&hand.bench).await;
    let ids = mailed(&hand.bench, notice).await.unwrap();
    ending.reached().await;
    for draft in &ids {
        let draft = *draft;
        hand.bench.send(WritingCommand::TakeMeetingBack { draft });
        hand.bench
            .notice(|notice| *notice == Notice::TooLate { draft })
            .await;
    }
    ending.open();
    for draft in ids {
        hand.is_gone(draft).await;
    }
    assert_eq!(hand.took().len(), 2);
    assert_eq!(questions(&hand.bench).await, [0_i64; 0]);
    hand.bench.stop().await;
}

/// One is out and the other one was refused: that can be sent again or thrown away, and "all or none" is over, also after a start.
#[tokio::test]
async fn once_one_of_them_is_out_the_other_is_not_taken_back() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    undo(&hand.bench, UndoWindow::Off);
    hand.office
        .post(1)
        .trouble(Step::Recipient(0), Trouble::Never);
    let notice = question(&hand.bench).await;
    let ids = mailed(&hand.bench, notice).await.unwrap();
    let is_one = async || orders(&hand.bench).await.len() == 1;
    hand.bench.until("one is out", is_one).await;
    let draft = orders(&hand.bench).await[0];
    assert!(ids.contains(&draft));
    for _ in 0..2 {
        hand.bench.send(WritingCommand::TakeMeetingBack { draft });
        hand.bench
            .notice(|notice| *notice == Notice::TooLate { draft })
            .await;
        hand.bench.stop().await;
        hand.bench.start();
    }
    assert!(hand.stored(draft).await.is_some());
    assert_eq!(questions(&hand.bench).await, [0_i64; 0]);
    hand.bench.stop().await;
}

/// The user throws a refused mail away, is asked again and has it sent: Undo of the deletion does not send it a second time.
#[tokio::test]
async fn a_mail_thrown_away_does_not_come_back_beside_its_second_try() {
    let mut hand = Hand::at(Keeps::Nothing, |config| {
        config.undo_discard = LONG;
        config.undo_second = LONG;
    })
    .await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let notice = question(&hand.bench).await;
    let ids = mailed(&hand.bench, notice).await.unwrap();
    for draft in &ids {
        let draft = *draft;
        hand.bench.send(WritingCommand::DeleteUnsent { draft });
        assert_eq!(hand.answered(OutboxTask::DeleteUnsent).await, Ok(()));
    }
    assert_eq!(questions(&hand.bench).await, [notice]);
    let all = mailed(&hand.bench, notice).await.unwrap();
    assert_eq!(all.len(), 4);
    let compose = None;
    for draft in ids {
        hand.bench
            .send(WritingCommand::UndoDiscard { draft, compose });
        assert_eq!(
            hand.answered(OutboxTask::UndoDiscard).await,
            Err(Problem::not_found())
        );
        assert!(hand.stored(draft).await.is_none_or(|row| row.dropped));
    }
    hand.bench.stop().await;
}

#[tokio::test]
async fn a_second_press_and_a_full_disk_send_nothing() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    undo(&hand.bench, UndoWindow::Off);
    let notice = question(&hand.bench).await;
    hand.bench.execute(
        "CREATE TRIGGER full BEFORE INSERT ON outbox BEGIN SELECT RAISE(ABORT, 'full'); END",
    );
    assert!(mailed(&hand.bench, notice).await.is_err());
    assert_eq!(orders(&hand.bench).await, []);
    assert_eq!(questions(&hand.bench).await, [notice]);
    hand.bench.execute("DROP TRIGGER full");
    mailed(&hand.bench, notice).await.unwrap();
    // The question is over by now, whether the mails are out or not.
    mailed(&hand.bench, notice).await.unwrap();
    let is_done = async || orders(&hand.bench).await.is_empty();
    hand.bench.until("all are out", is_done).await;
    assert_eq!(hand.took().len(), 2);
    hand.bench.stop().await;
}

#[tokio::test]
async fn an_account_that_is_not_there_tells_nobody() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    let notice = question(&hand.bench).await;
    let (done, queued) = oneshot::channel();
    let mut nobodys = letter(&hand.bench, MeetingMailKind::Change, "Changed: x");
    nobodys.account = AccountId::random();
    let task = MeetingTask::Tell {
        letters: vec![nobodys],
        notices: vec![notice],
        agreed: None,
        done,
    };
    hand.bench.inputs.send(Input::Meeting(task)).unwrap();
    assert!(queued.await.unwrap().is_err());
    assert_eq!(questions(&hand.bench).await, [notice]);
    hand.bench.stop().await;
}

// ----- To somebody the user always encrypts to -----

const PRIYA: &str = "priya@example.org";
const PASSING: Fails = || NotProtected::Passing;

fn is_marked(bench: &Bench, people: &[&str]) {
    let people = people.iter().map(|one| (*one).to_owned());
    bench.locks.state().always = people.collect();
}

/// Whom the user is asked about.
fn asked<T: std::fmt::Debug>(queued: Result<T, NotQueued>) -> Marked {
    match queued {
        Err(NotQueued::Marked(marked)) => marked,
        other => panic!("{other:?}"),
    }
}

/// It would go readable, so the user is asked, and until then there is nothing that could go: not now, and not at the next start.
#[tokio::test]
async fn an_answer_to_somebody_marked_goes_only_after_a_second_yes() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    is_marked(&hand.bench, &[PRIYA]);
    let marked = asked(asks(&hand.bench, Accepted, 1000).await);
    assert!(marked.is_certain);
    let named: Vec<_> = marked
        .people
        .iter()
        .map(my_mail_model::Mailbox::label)
        .collect();
    assert_eq!(named, ["Priya Raman"]);
    assert_eq!(
        hand.bench.store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
    assert_eq!(given(&hand.bench).await, []);
    hand.bench.kill().await;
    hand.bench.start();
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 0);

    let queued = asks_agreed(&hand.bench, Accepted, 1000, Some(marked)).await;
    hand.was_answered(queued.unwrap(), "Accepted", Accepted)
        .await;
    hand.bench.stop().await;
}

/// The one that waits is what the user wanted last, as long as the new one is only asked about.
#[tokio::test]
async fn an_earlier_answer_stays_while_the_user_is_asked() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds30);
    let first = answers(&hand.bench, Accepted, 1000).await;
    is_marked(&hand.bench, &[PRIYA]);
    let marked = asked(asks(&hand.bench, Declined, 2000).await);
    assert_eq!(given(&hand.bench).await, [(Accepted, true)]);
    assert!(hand.stored(first).await.is_some());
    let second = asks_agreed(&hand.bench, Declined, 2000, Some(marked)).await;
    assert!(second.is_ok());
    assert!(hand.stored(first).await.is_none());
    assert_eq!(given(&hand.bench).await, [(Declined, true)]);
    hand.bench.stop().await;
}

/// Not being able to find it out is not a no.
#[tokio::test]
async fn whoever_nobody_can_ask_about_counts_as_marked() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.bench.locks.state().standing_fails = Some((PASSING, false));
    let marked = asked(asks(&hand.bench, Accepted, 1000).await);
    assert!(!marked.is_certain);
    assert_eq!(marked.people.len(), 1);
    assert_eq!(
        hand.bench.store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
    // The user's yes counts, also when it is known by then.
    is_marked(&hand.bench, &[PRIYA]);
    hand.bench.locks.state().standing_fails = None;
    let queued = asks_agreed(&hand.bench, Accepted, 1000, Some(marked)).await;
    hand.was_answered(queued.unwrap(), "Accepted", Accepted)
        .await;
    hand.bench.stop().await;
}

/// All mails of a press or none, and a yes is for the people it named.
#[tokio::test]
async fn mails_to_guests_who_are_marked_wait_for_a_yes_that_names_them() {
    let mut hand = Hand::at(Keeps::Nothing, |config| config.undo_second = LONG).await;
    undo(&hand.bench, UndoWindow::Seconds5);
    let notice = question(&hand.bench).await;
    is_marked(&hand.bench, &[PRIYA]);
    let marked = asked(mailed(&hand.bench, notice).await);
    assert_eq!(marked.people.len(), 1, "one person, whose mails are two");
    assert_eq!(orders(&hand.bench).await, []);
    assert_eq!(questions(&hand.bench).await, [notice]);

    let mut another = marked.clone();
    another.people[0].address = my_mail_model::ClaimedAddress::new("sam@example.org");
    let again = asked(mailed_agreed(&hand.bench, notice, Some(another)).await);
    assert_eq!(again, marked);
    assert_eq!(orders(&hand.bench).await, []);

    let queued = mailed_agreed(&hand.bench, notice, Some(marked)).await;
    let queued = queued.unwrap();
    assert_eq!(queued.len(), 2);
    assert_eq!(questions(&hand.bench).await, [0_i64; 0]);
    // Undo asks again, and nothing went.
    let draft = queued[0];
    hand.bench.send(WritingCommand::TakeMeetingBack { draft });
    let is_asked = async || questions(&hand.bench).await == [notice];
    hand.bench.until("it is asked again", is_asked).await;
    assert_eq!(orders(&hand.bench).await, []);
    assert_eq!(hand.took().len(), 0);
    hand.bench.stop().await;
}
