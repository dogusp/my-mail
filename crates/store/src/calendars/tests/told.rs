//! The mails to the guests of a meeting: stored with the outcome of the change they are about, and tied to the question whether the
//! guests were told by the server.

use my_mail_model::{
    AccountId, Day, DraftId, EventId, EventNews, EventOutcome, EventSaved, InternetId, Subject,
    Told,
};

use super::cases::{act, ask, change, delete, one_event, only, shown};
use super::reviewed::said;
use super::world::{Kind, World, id, moment, span};
use crate::{
    CopyState, ItemEnd, ItemOutcome, ItemState, MonthSpan, NewBytes, NewMeetingOrder, NewParcel,
    ParcelEnd, Protection, StoreError,
};

fn mail(account: AccountId, key: &str) -> NewMeetingOrder {
    NewMeetingOrder {
        account,
        key: key.to_owned(),
        fields: "{}".to_owned(),
        order: format!("the mail {key}"),
        reply: None,
        state: "queued:0".to_owned(),
        queued_at: moment(9),
    }
}

fn done(name: &str, told: Told) -> ItemOutcome {
    ItemOutcome::Event(EventOutcome::Done(EventSaved {
        news: vec![EventNews::Removed(id(name))],
        told,
        is_as_wished: true,
    }))
}

/// The mails about meetings in the outbox, by what is in them.
async fn mails(world: &World) -> Vec<String> {
    let rows = world.store.drafts().await.unwrap();
    let mut mails: Vec<_> = rows.into_iter().filter_map(|row| row.meeting).collect();
    mails.sort_unstable();
    mails
}

async fn notices(world: &World) -> Vec<i64> {
    let notices = world.store.item_notices().await.unwrap();
    notices.iter().map(|notice| notice.id).collect()
}

async fn is_unsure(world: &World, title: &str) -> bool {
    let event = shown(world, title).await.event;
    let open = world.store.open_event(event, None).await.unwrap();
    open.unwrap().told_unknown
}

/// A meeting that was changed, and nobody knows whether its guests were told.
pub(super) async fn unsure() -> (World, i64) {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, change(&name, "dinner")).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let news = said(&name, Some("2"), |event| {
        event.title = Subject::new("dinner");
    });
    let outcome = ItemOutcome::Event(EventOutcome::Done(EventSaved {
        news: vec![news],
        told: Told::Unknown,
        is_as_wished: true,
    }));
    let what = Some("told?".to_owned());
    let end = world
        .store
        .item_change_done(waiting, outcome, what, moment(3));
    assert_eq!(end.await.unwrap(), ItemEnd::Over);
    let all = world.store.item_notices().await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].what, "told?");
    assert_eq!(all[0].event, Some(shown(&world, "dinner").await.event));
    assert!(is_unsure(&world, "dinner").await);
    (world, all[0].id)
}

async fn queue(world: &World, keys: &[&str], notice: i64) -> Vec<DraftId> {
    let orders = keys.iter().map(|key| mail(world.account, key)).collect();
    let queued = world.store.queue_for_notices(orders, vec![notice]);
    queued.await.unwrap()
}

/// It is sealed and marked, so nobody can know any more whether it left.
async fn may_be_out(world: &World, id: DraftId) {
    let row = world.store.draft(id).await.unwrap().unwrap();
    let file = world
        .store
        .copy_for_draft(&mut &b"the mail"[..], 1000, &|| true);
    let parcel = NewParcel {
        protection: Protection::None,
        internet_id: InternetId::new(&format!("{}@example.com", id.raw())).unwrap(),
        written_at: moment(10),
        offset_minutes: 0,
        sender: "me@example.com".parse().unwrap(),
        recipients: vec!["ann@example.org".parse().unwrap()],
        bytes: NewBytes {
            file: file.unwrap(),
            sha256: [7; 32],
        },
        is_8bit: false,
        is_international: false,
        for_sent: None,
    };
    assert!(
        world
            .store
            .seal(id, row.as_it_is(), vec![parcel])
            .await
            .unwrap()
    );
    let row = world.store.draft(id).await.unwrap().unwrap();
    let marked = world
        .store
        .mark_parcel(row.parcels[0].id, row.outbox.unwrap(), None, None);
    assert!(marked.await.unwrap());
}

/// The server took it, and its draft goes.
async fn is_out(world: &World, id: DraftId) {
    let row = world.store.draft(id).await.unwrap().unwrap();
    let ends = vec![(row.parcels[0].id, ParcelEnd::Sent(CopyState::There))];
    let settled = world
        .store
        .settle_parcels(id, row.outbox.unwrap(), ends)
        .await;
    assert!(settled.unwrap());
    world.store.delete_draft(id).await.unwrap();
}

/// The outcome and the mails are one: before it none is there, after it all are, and a second time brings none.
#[tokio::test]
async fn the_mails_come_with_the_outcome_and_once() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, delete(&name)).await;
    let waiting = only(&world).await.id;
    let both = |world: &World| vec![mail(world.account, "a"), mail(world.account, "b")];
    let tell = async |world: &World| {
        let outcome = done(&name, Told::ByMail);
        let mails = both(world);
        let told = world
            .store
            .item_change_told(waiting, outcome, Vec::new(), mails, moment(3));
        told.await.unwrap()
    };
    assert_eq!(tell(&world).await, (ItemEnd::Unknown, Vec::new()));
    assert_eq!(mails(&world).await, [""; 0], "nobody had asked for it");
    ask(&world, waiting).await;
    // my-mail stops after the server did it and before that is stored: it is asked again, and nothing is on its way.
    world.restart().await;
    assert_eq!(mails(&world).await, [""; 0]);
    ask(&world, waiting).await;
    let (end, queued) = tell(&world).await;
    assert_eq!((end, queued.len()), (ItemEnd::Over, 2));
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    // Whoever comes too late with the same outcome brings nothing.
    assert_eq!(tell(&world).await, (ItemEnd::Unknown, Vec::new()));
    world.restart().await;
    assert_eq!(mails(&world).await, ["the mail a", "the mail b"]);
}

/// Where a mail cannot be stored the change is not over either: it is asked again, and nobody is forgotten.
#[tokio::test]
async fn an_outcome_without_its_mails_is_not_stored() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, delete(&name)).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let nobody = AccountId::random();
    let orders = vec![mail(world.account, "a"), mail(nobody, "b")];
    let told = world.store.item_change_told(
        waiting,
        done(&name, Told::ByMail),
        vec!["left".to_owned()],
        orders,
        moment(3),
    );
    assert!(told.await.is_err());
    assert_eq!(only(&world).await.state, ItemState::Asked);
    assert_eq!(mails(&world).await, [""; 0]);
    assert_eq!(notices(&world).await, [0; 0]);
}

/// What goes on, or was refused after all, has told nobody anything.
#[tokio::test]
async fn only_what_is_over_has_mails() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    act(&mut world, 0, event, delete(&name)).await;
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let gone = ItemOutcome::Event(EventOutcome::ChangedElsewhere(Vec::new()));
    let orders = vec![mail(world.account, "a")];
    let told = world
        .store
        .item_change_told(waiting, gone, Vec::new(), orders, moment(3));
    assert_eq!(told.await.unwrap(), (ItemEnd::Question, Vec::new()));
    assert_eq!(mails(&world).await, [""; 0]);
}

/// "Send it by mail", then Undo: the question is away while the mails wait, and back when they are.
#[tokio::test]
async fn undo_brings_the_question_back() {
    let (mut world, notice) = unsure().await;
    let queued = queue(&world, &["a", "b"], notice).await;
    assert_eq!(queued.len(), 2);
    assert_eq!(notices(&world).await, [0; 0]);
    assert!(!is_unsure(&world, "dinner").await);
    world.restart().await;
    assert_eq!(notices(&world).await, [0; 0]);
    let mut taken = world.store.take_meeting_back(queued[0]).await.unwrap();
    taken.sort_unstable_by_key(|id| id.raw());
    assert_eq!(taken, queued, "they were one press");
    assert_eq!(mails(&world).await, [""; 0]);
    assert_eq!(notices(&world).await, [notice]);
    assert!(is_unsure(&world, "dinner").await);
}

#[tokio::test]
async fn a_second_press_queues_nothing() {
    let (world, notice) = unsure().await;
    assert_eq!(queue(&world, &["a"], notice).await.len(), 1);
    assert_eq!(queue(&world, &["b"], notice).await, []);
    assert_eq!(mails(&world).await, ["the mail a"]);
    assert_eq!(queue(&world, &["c"], notice + 1).await, [], "there is none");
}

/// One of two is out: the question is over, and Undo comes too late for both.
#[tokio::test]
async fn a_mail_that_was_sent_settles_the_question() {
    let (mut world, notice) = unsure().await;
    let queued = queue(&world, &["a", "b"], notice).await;
    may_be_out(&world, queued[0]).await;
    for id in &queued {
        let back = world.store.take_meeting_back(*id).await;
        assert!(matches!(back, Err(StoreError::MayBeOut { .. })), "{back:?}");
    }
    assert_eq!(mails(&world).await.len(), 2, "none went alone");
    is_out(&world, queued[0]).await;
    world.restart().await;
    assert_eq!(notices(&world).await, [0; 0]);
    assert!(!is_unsure(&world, "dinner").await);
    // They were one press: the other one goes as well, also after a start.
    assert_eq!(world.store.meetings_beside(queued[1]).await.unwrap(), None);
    let back = world.store.take_meeting_back(queued[1]).await;
    assert!(matches!(back, Err(StoreError::MayBeOut { .. })), "{back:?}");
    assert_eq!(mails(&world).await, ["the mail b"]);
    assert_eq!(notices(&world).await, [0; 0]);
}

/// Undo of a deletion brings a mail back only as long as nothing else answered its question.
#[tokio::test]
async fn a_mail_does_not_come_back_beside_another_that_says_the_same() {
    let overtaken = async |world: &World, id: DraftId| {
        let back = world.store.drop_draft(id, false).await;
        assert!(matches!(back, Err(StoreError::Overtaken { draft }) if draft == id));
        assert!(world.store.draft(id).await.unwrap().unwrap().dropped);
    };
    // Nothing else did: the other one of the same press tells other people.
    let (world, notice) = unsure().await;
    let queued = queue(&world, &["a", "b"], notice).await;
    world.store.drop_draft(queued[0], true).await.unwrap();
    assert_eq!(notices(&world).await, [0; 0], "the other one answers it");
    world.store.drop_draft(queued[0], false).await.unwrap();
    for id in &queued {
        world.store.drop_draft(*id, true).await.unwrap();
    }
    assert_eq!(notices(&world).await, [notice]);
    world.store.drop_draft(queued[0], false).await.unwrap();
    assert_eq!(notices(&world).await, [0; 0]);
    may_be_out(&world, queued[0]).await;
    is_out(&world, queued[0]).await;
    world.store.drop_draft(queued[1], false).await.unwrap();

    // Another press answers it, while that mail waits and once it is out.
    let (mut world, notice) = unsure().await;
    let first = queue(&world, &["a"], notice).await[0];
    world.store.drop_draft(first, true).await.unwrap();
    let second = queue(&world, &["b"], notice).await[0];
    overtaken(&world, first).await;
    world.restart().await;
    overtaken(&world, first).await;
    // Taken back it leaves the question to the first one.
    let taken = world.store.take_meeting_back(second).await.unwrap();
    assert_eq!(taken, [second], "another press is not touched");
    world.store.drop_draft(first, false).await.unwrap();
    world.store.drop_draft(first, true).await.unwrap();
    let third = queue(&world, &["c"], notice).await[0];
    may_be_out(&world, third).await;
    is_out(&world, third).await;
    overtaken(&world, first).await;

    // The user left it as it is.
    let (world, notice) = unsure().await;
    let first = queue(&world, &["a"], notice).await[0];
    world.store.drop_draft(first, true).await.unwrap();
    let event = shown(&world, "dinner").await.event;
    let left = world.store.leave_notices(Some(event), vec![notice]);
    left.await.unwrap();
    overtaken(&world, first).await;
}

#[tokio::test]
async fn leaving_it_ends_the_question_and_sends_nothing() {
    let (mut world, notice) = unsure().await;
    let event = shown(&world, "dinner").await.event;
    let left = world.store.leave_notices(Some(event), vec![notice]);
    left.await.unwrap();
    world.restart().await;
    assert_eq!(notices(&world).await, [0; 0]);
    assert!(!is_unsure(&world, "dinner").await);
    assert_eq!(mails(&world).await, [""; 0]);
    // Nobody is left to be told: the same.
    let (world, notice) = unsure().await;
    assert_eq!(queue(&world, &[], notice).await, []);
    assert_eq!(notices(&world).await, [0; 0]);
    assert!(!is_unsure(&world, "dinner").await);
}

/// The sign in the grid: there while the question is open, away while a mail answers it, and the same in a month as in a view.
#[tokio::test]
async fn an_event_has_its_sign_while_the_question_is_open() {
    let signs = async |world: &World| -> Vec<EventId> {
        let view = world.store.calendar_view(span(0, 7)).await.unwrap();
        let month = world.store.calendar_month(MonthSpan {
            first: Day::from_epoch_days(0).unwrap(),
            begins: (0..7).map(|day| moment(day * 24)).collect(),
            until: moment(7 * 24),
            most: 3,
        });
        assert_eq!(month.await.unwrap().untold, view.untold);
        view.untold
    };
    let (world, notice) = unsure().await;
    let event = shown(&world, "dinner").await.event;
    assert_eq!(signs(&world).await, [event]);
    let queued = queue(&world, &["a"], notice).await;
    assert_eq!(signs(&world).await, []);
    world.store.take_meeting_back(queued[0]).await.unwrap();
    assert_eq!(signs(&world).await, [event]);
    let left = world.store.leave_notices(Some(event), vec![notice]);
    left.await.unwrap();
    assert_eq!(signs(&world).await, []);
}

#[tokio::test]
async fn only_mails_of_one_press_stand_beside_each_other() {
    let (world, notice) = unsure().await;
    let queued = queue(&world, &["a", "b", "c"], notice).await;
    let alone = world.store.queue_meeting(mail(world.account, "d"), None);
    let alone = alone.await.unwrap();
    let beside = world.store.meetings_beside(queued[1]).await.unwrap();
    assert_eq!(beside, Some(vec![queued[0], queued[2]]));
    let beside = world.store.meetings_beside(alone).await.unwrap();
    assert_eq!(beside, Some(Vec::new()));
}
