//! What the hub asks the store before and while it stores what the user does with an event they look at.

use my_mail_model::{EventOutcome, EventWork, Kept, PlaceName, Telling, Timestamp};

use super::super::*;
use super::cases::{act, ask, change, delete, end, only, shown};
use super::reviewed::{accept, page, put, read, said};
use super::world::{Kind, World, moment};
use crate::NewItemChange;

async fn lunch() -> (World, my_mail_model::EventId) {
    let world = World::new(Kind::Apart).await;
    put(&world, page(vec![said("lunch", Some("1"), |_| {})], "1")).await;
    let event = shown(&world, "lunch").await.event;
    (world, event)
}

fn kept(version: &str) -> Kept {
    Kept::new(version.to_owned())
}

fn made(world: &mut World, work: EventWork, version: &str) -> NewItemChange {
    NewItemChange {
        account: world.account,
        call: world.event_call(0, work),
        kept: Some(kept(version)),
    }
}

/// The server did an earlier change of the user's while they looked: theirs goes with what is known by now, and nobody is asked.
#[tokio::test]
async fn an_own_change_that_ends_meanwhile_is_no_change_of_somebody_else() {
    let (mut world, event) = lunch().await;
    act(&mut world, 0, event, change("lunch", "dinner")).await;
    let sight = world.store.event_sight(event).await.unwrap().unwrap();
    let first = only(&world).await.id;
    ask(&world, first).await;
    let news = said("lunch", Some("2"), |event| {
        event.title = my_mail_model::Subject::new("dinner");
    });
    let done = EventOutcome::Done(my_mail_model::EventSaved {
        news: vec![news],
        told: my_mail_model::Told::Nobody,
        is_as_wished: true,
    });
    end(&world, first, ItemOutcome::Event(done)).await;
    let later = made(&mut world, delete("lunch"), "1");
    let added = world.store.add_seen_change(later, event, sight, None).await;
    assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
    let waiting = only(&world).await.id;
    assert_eq!(ask(&world, waiting).await.kept, Some(kept("2")));
}

/// Somebody else wrote to it: nothing is stored.
#[tokio::test]
async fn what_somebody_else_wrote_since_they_looked_stops_it() {
    let (mut world, event) = lunch().await;
    let sight = world.store.event_sight(event).await.unwrap().unwrap();
    let news = said("lunch", Some("2"), |event| {
        event.place = PlaceName::new("roof");
    });
    read(&world, news).await;
    let later = made(&mut world, delete("lunch"), "1");
    let added = world.store.add_seen_change(later, event, sight, None).await;
    assert_eq!(added.unwrap(), ItemsAdded::Changed);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
}

/// A question for which nothing was sent leaves no trace of mail to guests; whoever may have got one is named beforehand, and nothing is
/// stored by looking.
#[tokio::test]
async fn only_mail_that_can_have_left_is_named_before() {
    let (mut world, _) = lunch().await;
    let telling = |world: &mut World| {
        let mut change = made(world, accept("lunch"), "1");
        if let ItemCall::Event(call) = &mut change.call {
            call.telling = Telling::People;
        }
        change
    };
    let first = telling(&mut world);
    let nobody = ToldGuests::default();
    assert_eq!(
        world.store.told_before(first.clone()).await.unwrap(),
        nobody
    );
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    world
        .store
        .add_item_changes(vec![first], None)
        .await
        .unwrap();
    let waiting = only(&world).await.id;
    ask(&world, waiting).await;
    let asks = world.store.item_change_not_sent(waiting, "who".to_owned());
    asks.await.unwrap();
    let one = only(&world).await;
    assert_eq!((one.told, one.told_before), (nobody, nobody));
    // Its place is taken by another one in one step, which is something new to the server.
    let other = telling(&mut world);
    let exchanged = world.store.exchange_item_change(waiting, other, Vec::new());
    let exchanged = exchanged.await.unwrap();
    assert!(matches!(exchanged, Exchanged::Added(ItemsAdded::Step(_))));
    let second = only(&world).await.id;
    assert_ne!(second, waiting);
    assert_eq!(
        world.store.item_kept(second).await.unwrap(),
        Some(kept("1"))
    );
    assert_eq!(world.store.item_kept(waiting).await.unwrap(), None);
    // One that is on its way, or over, keeps its place.
    let third = telling(&mut world);
    for id in [second, waiting] {
        let exchanged = world
            .store
            .exchange_item_change(id, third.clone(), Vec::new());
        assert_eq!(exchanged.await.unwrap(), Exchanged::TooLate);
    }
    assert_eq!(only(&world).await.id, second);
    assert_eq!(ask(&world, second).await.last_at, None);
    let again = world
        .store
        .item_change_again(second, moment(1), None, false);
    again.await.unwrap();
}

/// Two changes one right after the other: while the server is about to answer to the first, nobody is asked whether guests may get mail twice. Once
/// that answer is lost they may, however often the first one is on its way again, and once it came nothing is open.
#[tokio::test]
async fn a_change_on_its_way_for_the_first_time_leaves_nothing_open() {
    let (mut world, event) = lunch().await;
    let telling = |world: &mut World, title: &str| {
        let mut one = made(world, change("lunch", title), "1");
        if let ItemCall::Event(call) = &mut one.call {
            call.telling = Telling::People;
        }
        one
    };
    let (first, second) = (telling(&mut world, "dinner"), telling(&mut world, "supper"));
    let added = world.store.add_item_changes(vec![first], None).await;
    assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
    let id = only(&world).await.id;
    let nobody = ToldGuests::default();
    let invited = ToldGuests {
        invited: true,
        called_off: false,
    };
    let start = world.now + 100;
    let at = |later: i64| Timestamp::from_unix_millis(start + later);
    let store = world.store.clone();
    let before = async || store.told_before(second.clone()).await.unwrap();
    let ask = async |later: i64| {
        let asked = store.ask_item_change(id, at(later)).await.unwrap();
        asked.expect("it goes out")
    };

    ask(0).await;
    assert_eq!(only(&world).await.told, invited);
    assert_eq!(before().await, nobody, "the answer is about to come");

    let lost = store.item_change_doubted(id, at(5), None, false).await;
    assert_eq!(lost.unwrap(), Some(ItemState::Ready));
    assert_eq!(before().await, invited, "the answer was lost");
    ask(10).await;
    assert_eq!(before().await, invited, "it is asked again");

    // my-mail ended meanwhile.
    let back = store.item_changes_after_start(world.account).await;
    assert_eq!(back.unwrap(), 1);
    assert_eq!(before().await, invited, "nobody waits for the answer");
    ask(20).await;
    let news = said("lunch", Some("2"), |event| {
        event.title = my_mail_model::Subject::new("dinner");
    });
    let done = EventOutcome::Done(my_mail_model::EventSaved {
        news: vec![news],
        told: my_mail_model::Told::Nobody,
        is_as_wished: true,
    });
    end(&world, id, ItemOutcome::Event(done)).await;
    assert_eq!(before().await, nobody, "it is over");
    assert_eq!(shown(&world, "dinner").await.event, event);
}
