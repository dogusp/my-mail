//! What the user does with the calendars themselves.

use my_mail_model::{CalendarWork, Rgb};

use super::super::*;
use super::cases::{act, ask, calendar_work, change, names, only, shown, to_other};
use super::world::{Fate, Item, Kind, World, calendar_record, id, moment};

/// Which are hidden, and which is for new events: main, other, and the one of the other account.
async fn signs(world: &World) -> (Vec<bool>, Vec<bool>) {
    let all = world.store.calendars().await.unwrap();
    all.iter()
        .map(|one| (one.is_hidden, one.is_for_new))
        .unzip()
}

#[tokio::test]
async fn one_calendar_alone_is_shown_and_each_by_itself() {
    let world = World::new(Kind::Apart).await;
    let [main, other, far] = world.calendars[..] else {
        panic!("three calendars");
    };
    assert!(world.store.show_calendar(main, false).await.unwrap());
    assert_eq!(signs(&world).await.0, [true, false, false]);
    assert!(world.store.show_only_calendar(other).await.unwrap());
    assert_eq!(signs(&world).await.0, [true, false, true]);
    assert!(world.store.show_calendar(far, true).await.unwrap());
    assert_eq!(signs(&world).await.0, [true, false, false]);
    // One that is gone hides nobody.
    world
        .store
        .calendar_is_gone(other, moment(1))
        .await
        .unwrap();
    assert!(!world.store.show_only_calendar(other).await.unwrap());
    assert!(!world.store.show_calendar(other, true).await.unwrap());
    assert_eq!(signs(&world).await.0, [true, false]);
}

#[tokio::test]
async fn a_colour_is_kept_beside_the_shape_and_what_is_hidden() {
    let world = World::new(Kind::Apart).await;
    let calendar = world.calendars[0];
    let look = CalendarLook {
        is_hidden: true,
        own_colour: None,
        own_shape: Some(3),
    };
    world.store.set_calendar_look(calendar, look).await.unwrap();
    let colour = Rgb([0xff, 2, 0x10]);
    assert!(world.store.colour_calendar(calendar, colour).await.unwrap());
    let there = &world.store.calendars().await.unwrap()[0];
    assert_eq!(
        (there.is_hidden, there.own_colour, there.own_shape),
        (true, Some(colour), Some(3))
    );
    world
        .store
        .calendar_is_gone(calendar, moment(1))
        .await
        .unwrap();
    assert!(!world.store.colour_calendar(calendar, colour).await.unwrap());
}

#[tokio::test]
async fn new_events_go_to_one_calendar_whatever_account_it_is_in() {
    let world = World::new(Kind::Apart).await;
    let [_, other, far] = world.calendars[..] else {
        panic!("three calendars");
    };
    assert_eq!(signs(&world).await.1, [false, false, false]);
    assert!(world.store.use_for_new_events(other).await.unwrap());
    assert!(world.store.use_for_new_events(other).await.unwrap());
    assert_eq!(signs(&world).await.1, [false, true, false]);
    assert!(world.store.use_for_new_events(far).await.unwrap());
    assert_eq!(signs(&world).await.1, [false, false, true]);
    // A new list of the server changes nothing about it, and one that is gone can't be chosen.
    let list = vec![calendar_record("main", true)];
    world
        .store
        .put_calendars(world.account, list, 0, moment(1))
        .await
        .unwrap();
    assert!(!world.store.use_for_new_events(other).await.unwrap());
    assert_eq!(signs(&world).await.1, [false, true]);
}

/// The question said that they are lost: none of them is sent before the calendar goes.
#[tokio::test]
async fn what_waits_in_a_calendar_that_is_deleted_is_never_sent() {
    let mut world = World::new(Kind::Apart).await;
    let failed = world.server.create(Item::new(1, "dinner", 3, None));
    let stays = world.server.create(Item::new(0, "lunch", 4, None));
    world.sync().await;
    world.count().await;
    let event = shown(&world, "dinner").await.event;
    act(&mut world, 1, event, change(&failed, "supper")).await;
    let broken = only(&world).await.id;
    world
        .store
        .item_change_failed(broken, "no".to_owned())
        .await
        .unwrap();
    world.create(1, "made", 5, None).await;
    world.create_held(1, "held", 6, moment(9)).await;
    let lunch = shown(&world, "lunch").await.event;
    act(&mut world, 0, lunch, change(&stays, "brunch")).await;
    let calendar = world.calendars[1];
    let contents = world.store.calendar_contents(calendar, moment(0)).await;
    assert_eq!(contents.unwrap().changes, 3);

    let deleted = world.store.delete_calendar(calendar, moment(1)).await;
    assert_eq!(deleted.unwrap(), CalendarDeletion::Begun);
    let waiting = world.store.waiting_items().await.unwrap();
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    let is_deletion = |one: &WaitingItem| matches!(&one.call, ItemCall::Calendar(call) if matches!(call.work, CalendarWork::Delete { .. }));
    assert!(!is_deletion(&waiting[0]) && is_deletion(&waiting[1]));
    assert!(world.store.calendars().await.unwrap()[1].is_going);
    // It is begun once.
    let again = world.store.delete_calendar(calendar, moment(1)).await;
    assert_eq!(again.unwrap(), CalendarDeletion::Gone);
    assert!(world.ask(1, Fate::Fine).await);
    assert_eq!(names(&world).await, ["main"]);
    let gone = world.store.delete_calendar(calendar, moment(1)).await;
    assert_eq!(gone.unwrap(), CalendarDeletion::Gone);
    world.check().await;
}

/// What the server was asked for may be done: it is brought to its end, and the calendar goes after it.
#[tokio::test]
async fn what_the_server_was_asked_for_comes_to_its_end_before_the_calendar() {
    let mut world = World::new(Kind::Apart).await;
    world.create(1, "asked", 5, None).await;
    let asked = only(&world).await.id;
    ask(&world, asked).await;
    let calendar = world.calendars[1];
    let deleted = world.store.delete_calendar(calendar, moment(1)).await;
    assert_eq!(deleted.unwrap(), CalendarDeletion::Begun);
    let waiting = world.store.waiting_items().await.unwrap();
    assert_eq!((waiting.len(), waiting[0].id), (2, asked));
    // After a new start it is asked for again, and still before the calendar.
    world.restart().await;
    let due = world.store.items_to_ask(moment(100)).await.unwrap();
    assert_eq!(due.iter().map(|one| one.id).collect::<Vec<_>>(), [asked]);
}

#[tokio::test]
async fn a_calendar_is_not_deleted_while_an_event_moves() {
    let mut world = World::new(Kind::Files).await;
    let name = world.server.create(Item::new(0, "lunch", 10, None));
    world.sync().await;
    world.count().await;
    let event = shown(&world, "lunch").await.event;
    let call = to_other(&mut world, &name);
    world.add(call, Some(event), None).await;
    let moving = |calendars: Vec<ShownCalendar>| -> Vec<bool> {
        calendars.iter().map(|one| one.is_moving).collect()
    };
    let calendars = world.store.calendars().await.unwrap();
    assert_eq!(moving(calendars), [true, true, false]);
    for calendar in [world.calendars[0], world.calendars[1]] {
        let refused = world.store.delete_calendar(calendar, moment(1)).await;
        assert_eq!(refused.unwrap(), CalendarDeletion::StillMoving);
    }
    // One that failed moves no more, and is given up with the calendar it was to go to: the event is where it was.
    let waiting = only(&world).await.id;
    world
        .store
        .item_change_failed(waiting, "no".to_owned())
        .await
        .unwrap();
    let calendars = world.store.calendars().await.unwrap();
    assert_eq!(moving(calendars), [false, false, false]);
    let deleted = world
        .store
        .delete_calendar(world.calendars[1], moment(1))
        .await;
    assert_eq!(deleted.unwrap(), CalendarDeletion::Begun);
    assert_eq!(world.screen().await, [(0, "lunch".to_owned(), 10)]);
}

#[tokio::test]
async fn a_calendar_the_server_never_had_goes_without_asking_it() {
    let mut world = World::new(Kind::Apart).await;
    let garden = CalendarWork::Create {
        key: world.key(),
        name: "Garden".to_owned(),
        colour: None,
        known: vec![id("main"), id("other")],
    };
    let call = calendar_work(&mut world, garden);
    world.add(call, None, None).await;
    let made = world.store.calendars().await.unwrap()[2].clone();
    let remote = made.record.calendar.id.as_str().to_owned();
    world.server.calendars.push(remote);
    world.create(3, "seeds", 10, None).await;
    let deleted = world.store.delete_calendar(made.id, moment(1)).await;
    assert_eq!(deleted.unwrap(), CalendarDeletion::Begun);
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    assert_eq!(names(&world).await, ["main", "other"]);
}
