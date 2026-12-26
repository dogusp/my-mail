//! A cut whose new series was deleted again is made under another key, with everything that hangs on that series; and nothing else ever is.

use my_mail_model::{
    EventNews, EventOutcome, EventSeen, EventWish, EventWork, Kept, NewItemKey, RemoteId, Telling,
    Timestamp,
};

use super::super::*;
use super::cases::{act, ask, change, end, one_event, shown};
use super::world::{Fate, Kind, World, id, key};

/// "This one and all later ones" of a daily series, whose guests hear of it, and then another title for the new series and for its second
/// meeting. All three wait.
async fn cut_with_later_changes() -> World {
    let (mut world, name) = one_event(Kind::Apart, "daily", 10, Some((1, 5))).await;
    let event = shown(&world, "daily").await.event;
    let cut = EventWork::Cut {
        seen: EventSeen {
            id: id(&name),
            occurrence: Some(key(10 + 48)),
        },
        wish: Box::new(EventWish {
            title: Some("later".to_owned()),
            ..EventWish::default()
        }),
        key: world.key(),
    };
    let ItemCall::Event(mut call) = world.event_call(0, cut) else {
        unreachable!()
    };
    call.telling = Telling::People;
    let added = world.add(ItemCall::Event(call), Some(event), None).await;
    assert!(matches!(added, ItemsAdded::Step(_)));
    world.count().await;
    let made = shown(&world, "later").await.event;
    let open = world.store.open_event(made, None).await.unwrap().unwrap();
    let made_id = open.event.id;
    act(&mut world, 0, made, change(made_id.as_str(), "newer")).await;
    let mut one = change(made_id.as_str(), "exam");
    if let EventWork::Change { seen, .. } = &mut one {
        seen.occurrence = Some(key(10 + 72));
    }
    act(&mut world, 0, made, one).await;
    world.count().await;
    world
}

fn key_of(one: &WaitingItem) -> NewItemKey {
    *one.call.key().unwrap()
}

/// The event a later change is about.
fn about(one: &WaitingItem) -> &RemoteId {
    let ItemCall::Event(call) = &one.call else {
        panic!("{one:?}")
    };
    &call.work.seen().unwrap().id
}

/// Both later changes are about what the cut makes, by the name it has now.
async fn hangs_together(world: &World) -> NewItemKey {
    let waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 3);
    let key = key_of(&waiting[0]);
    let name = key.as_id().unwrap();
    assert_eq!([&waiting[1], &waiting[2]].map(about), [&name, &name]);
    assert_eq!(waiting[0].needed_by, [waiting[1].id, waiting[2].id]);
    key
}

#[tokio::test]
async fn a_cut_that_was_taken_back_is_tried_again_under_another_key() {
    let mut world = cut_with_later_changes().await;
    let first = hangs_together(&world).await;
    let cut = world.store.waiting_items().await.unwrap()[0].id;
    let screen = world.screen().await;
    assert_eq!(ask(&world, cut).await.last_at, None);
    let failed = world.store.item_change_taken_back(cut, "no".to_owned());
    failed.await.unwrap();
    // Until the user says so nothing is another one.
    let stopped = world.store.waiting_items().await.unwrap().remove(0);
    assert_eq!(
        (stopped.state, key_of(&stopped)),
        (ItemState::Failed, first)
    );
    world.store.retry_item_change(cut).await.unwrap();
    let second = hangs_together(&world).await;
    assert_ne!(second.id(), first.id());
    world.count().await;
    assert_eq!(world.screen().await, screen);
    let again = world.store.waiting_items().await.unwrap().remove(0);
    assert_eq!(again.state, ItemState::Ready);
    assert!(again.told.invited, "people may have heard of the first one");

    // Once more, as a try that nobody knows the end of: from here on it is this key, whatever is pressed.
    let asked = ask(&world, cut).await;
    assert!(asked.last_at.is_some());
    assert_eq!(asked.call.key(), Some(&second));
    let failed = world.store.item_change_failed(cut, "NotSeen: ?".to_owned());
    failed.await.unwrap();
    world.store.retry_item_change(cut).await.unwrap();
    assert_eq!(hangs_together(&world).await, second);

    // The server lets it, and the later changes follow to the id it gives.
    for _ in 0..3 {
        assert!(world.ask(0, Fate::Fine).await);
    }
    for _ in 0..2 {
        world.sync().await;
        world.count().await;
    }
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(world.server.items.len(), 2, "done once");
    assert!(
        world
            .server
            .items
            .contains_key(&format!("n{}", second.id()))
    );
    assert_eq!(world.screen().await, screen);
    world.check().await;
}

/// While nobody knows what is there, or nothing was ever made, the key is what finds it.
#[tokio::test]
async fn every_other_cut_keeps_its_key() {
    let world = cut_with_later_changes().await;
    let first = hangs_together(&world).await;
    let cut = world.store.waiting_items().await.unwrap()[0].id;
    for problem in ["AccessDenied: no", "NotSeen: ?", "OutcomeUnknown: ?"] {
        ask(&world, cut).await;
        let failed = world.store.item_change_failed(cut, problem.to_owned());
        failed.await.unwrap();
        world.store.retry_item_change(cut).await.unwrap();
        assert_eq!(hangs_together(&world).await, first, "{problem}");
    }
    ask(&world, cut).await;
    let later = Timestamp::from_unix_millis(world.now);
    let doubted =
        world
            .store
            .item_change_doubted(cut, later, Some("OutcomeUnknown: ?".to_owned()), true);
    doubted.await.unwrap();
    world.store.retry_item_change(cut).await.unwrap();
    assert_eq!(hangs_together(&world).await, first);
}

/// The user was asked, and wants what they wished. Where the new series was taken back before that, it gets another key; where both stand, a
/// third one would come of that.
#[tokio::test]
async fn keep_mine_makes_a_cut_anew_only_when_it_was_taken_back() {
    for is_taken_back in [true, false] {
        let mut world = cut_with_later_changes().await;
        let first = hangs_together(&world).await;
        let cut = world.store.waiting_items().await.unwrap()[0].clone();
        ask(&world, cut.id).await;
        let name = about(&cut).as_str().to_owned();
        world
            .server
            .change(&name, |item| "Daily".clone_into(&mut item.title));
        let news: Vec<EventNews> = world.server.news(&name, true);
        let mut outcome = EventOutcome::ChangedElsewhere(news);
        if is_taken_back {
            outcome = outcome.after_taking_back();
        }
        let ended = end(&world, cut.id, ItemOutcome::Event(outcome)).await;
        assert_eq!(ended, ItemEnd::Question);
        // What somebody else wrote was stored with it, however it is wrapped.
        world.count().await;
        shown(&world, "Daily").await;
        let asks = world.store.waiting_items().await.unwrap().remove(0);
        assert_eq!(asks.problem.as_deref(), Some(CHANGED_ELSEWHERE));

        world.keep_mine(&asks).await;
        let now = hangs_together(&world).await;
        assert_eq!(now != first, is_taken_back);
        // It is said once: the next time is another story.
        let plan = Kept::new("a plan of what is there now".to_owned());
        let planned = world.store.plan_item_change(cut.id, plan).await.unwrap();
        assert_eq!(planned, ItemEnd::GoesOn);
        ask(&world, cut.id).await;
        let failed = world.store.item_change_failed(cut.id, "no".to_owned());
        failed.await.unwrap();
        world.store.retry_item_change(cut.id).await.unwrap();
        assert_eq!(hangs_together(&world).await, now);
    }
}

/// Other changes make nothing under a key a second time, so nothing about them changes.
#[tokio::test]
async fn only_a_cut_gets_another_key() {
    let mut world = World::new(Kind::Apart).await;
    world.create(0, "lunch", 10, None).await;
    let one = world.store.waiting_items().await.unwrap().remove(0);
    ask(&world, one.id).await;
    let failed = world.store.item_change_taken_back(one.id, "no".to_owned());
    failed.await.unwrap();
    world.store.retry_item_change(one.id).await.unwrap();
    let again = world.store.waiting_items().await.unwrap().remove(0);
    assert_eq!((again.call, again.state), (one.call, ItemState::Ready));
}
