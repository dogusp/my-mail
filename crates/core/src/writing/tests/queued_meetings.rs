//! Answers that came into the outbox with the change of a calendar: the hub is only told that there may be some.

use my_mail_compose::{OutboxItem, UndoWindow};
use my_mail_model::Timestamp;
use my_mail_store::InvitationAnswer::Accepted;

use super::super::*;
use super::handing::{Hand, MOMENT};
use super::meetings::{mail, reply};
use super::post_office::Keeps;
use crate::writing::{MeetingLetter, order_of};

/// Puts an answer into the outbox behind the hub's back, as the calendar's outcome does.
async fn is_there(hand: &Hand) -> DraftId {
    let now = Timestamp::now();
    let item = OutboxItem::new(now, UndoWindow::Off, false);
    let letter = MeetingLetter {
        account: hand.bench.account(),
        kind: MeetingMailKind::Answer(Accepted),
        title: "Q1".to_owned(),
        reply: Some(reply(Accepted, 1000)),
        mail: mail(Accepted),
    };
    let order = order_of(letter, &item, now);
    let store = &hand.bench.store;
    store.queue_meeting(order.unwrap(), None).await.unwrap()
}

fn tells(hand: &Hand) {
    let task = Input::Meeting(MeetingTask::Queued);
    hand.bench.inputs.send(task).unwrap();
}

#[tokio::test]
async fn an_answer_the_calendar_let_go_is_sent_once_however_often_it_is_told() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    // Nothing is there yet.
    tells(&hand);
    let draft = is_there(&hand).await;
    for _ in 0..3 {
        tells(&hand);
    }
    hand.was_answered(draft, "Accepted", Accepted).await;
    tells(&hand);
    tokio::time::sleep(MOMENT).await;
    assert_eq!(hand.took().len(), 1);
    hand.bench.stop().await;
}

/// my-mail ended before the hub was told.
#[tokio::test]
async fn it_goes_at_the_next_start_too() {
    let mut hand = Hand::at(Keeps::Nothing, |_| ()).await;
    hand.bench.kill().await;
    let draft = is_there(&hand).await;
    hand.bench.start();
    // While all are read, being told adds none.
    tells(&hand);
    hand.was_answered(draft, "Accepted", Accepted).await;
    hand.bench.stop().await;
    assert_eq!(hand.took().len(), 1);
}
