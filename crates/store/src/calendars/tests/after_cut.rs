//! The meetings that are named after a series was cut are found again.

use my_mail_model::{Day, EventId, OccurrenceKey, Timestamp};

use crate::FoundBy;

use super::cases::{one_event, shown};
use super::told::unsure;
use super::world::{Item, Kind, World, id, key, moment};

/// The day of an hour in UTC, with its first moment and that of the next one.
fn day_of(hour: i64) -> (Day, (Timestamp, Timestamp)) {
    let number = hour.div_euclid(24);
    let day = Day::from_epoch_days(number).unwrap();
    (day, (moment(number * 24), moment((number + 1) * 24)))
}

async fn found(world: &World, series: EventId, planned: i64) -> Option<(OccurrenceKey, FoundBy)> {
    let (day, moments) = day_of(planned);
    let meeting = world.store.meeting_on(series, key(planned), day, moments);
    meeting.await.unwrap()
}

#[tokio::test]
async fn a_meeting_is_found_by_its_plan_and_otherwise_by_its_day() {
    for kind in [Kind::Files, Kind::Apart] {
        let (mut world, name) = one_event(kind, "daily", 10, Some((1, 5))).await;
        let series = shown(&world, "daily").await.event;
        // Another one on the same days is none of it.
        world.server.create(Item::new(0, "other", 8, Some((1, 9))));
        // The third was moved to another day, and the fourth called off.
        world.server.change(&name, |item| {
            item.own.insert(58, Some(("moved".to_owned(), 80)));
            item.own.insert(82, None);
        });
        world.sync().await;
        world.count().await;
        for (planned, wanted) in [
            (34, Some((34, FoundBy::Key))),
            // The old series was at noon.
            (36, Some((34, FoundBy::Plan))),
            // Wherever it was moved to, it is that one.
            (58, Some((58, FoundBy::Key))),
            (60, Some((58, FoundBy::Plan))),
            // Its own is gone, and the one that was moved is on that day now: it is not the one that was named.
            (82, Some((58, FoundBy::Day))),
            (84, Some((58, FoundBy::Day))),
            // It is over by then.
            (24 * 9, None),
        ] {
            let found = found(&world, series, planned).await;
            let wanted = wanted.map(|(hour, by)| (key(hour), by));
            assert_eq!(found, wanted, "{kind:?}, {planned}");
        }
    }
}

/// What was moved to a day and is earlier there does not stand in the way of the one that was planned for it.
#[tokio::test]
async fn the_one_that_was_planned_comes_before_an_earlier_one_that_was_moved_there() {
    for kind in [Kind::Files, Kind::Apart] {
        let (mut world, name) = one_event(kind, "daily", 10, Some((1, 5))).await;
        let series = shown(&world, "daily").await.event;
        world.server.change(&name, |item| {
            item.own.insert(58, Some(("moved".to_owned(), 74)));
        });
        world.sync().await;
        world.count().await;
        let at_noon = found(&world, series, 84).await;
        assert_eq!(at_noon, Some((key(82), FoundBy::Plan)), "{kind:?}");
    }
}

/// With two of them planned for a day nobody can say which one is meant, also when one is only hidden.
#[tokio::test]
async fn of_two_that_were_planned_for_a_day_none_is_taken_for_the_one_that_was_named() {
    let (world, _) = one_event(Kind::Files, "daily", 10, Some((1, 5))).await;
    let series = shown(&world, "daily").await.event;
    for is_shown in [true, false] {
        let (one, other) = (key(34).to_string(), key(40).to_string());
        let twice = world.store.step(move |db| {
            db.run(
                "INSERT OR REPLACE INTO occurrences SELECT event_id, ?2, all_day, ?3, ?4, is_long, ?5, calendar_id, title, place, show_as, \
                 privacy, answer, reminder, signs, waits FROM occurrences WHERE key = ?1",
                rusqlite::params![one, other, moment(40).unix_millis(), moment(41).unix_millis(), is_shown],
            )
        });
        assert_eq!(twice.await.unwrap(), 1);
        let at_noon = found(&world, series, 36).await;
        assert_eq!(at_noon, Some((key(34), FoundBy::Day)), "{is_shown}");
        let by_key = found(&world, series, 34).await;
        assert_eq!(by_key, Some((key(34), FoundBy::Key)), "{is_shown}");
    }
}

/// What takes place once has no meetings that could be told apart.
#[tokio::test]
async fn a_single_event_is_no_meeting_of_a_series() {
    let (world, _) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    assert_eq!(found(&world, event, 10).await, None);
}

#[tokio::test]
async fn an_event_is_found_by_what_the_server_calls_it() {
    let (mut world, name) = one_event(Kind::Files, "lunch", 10, None).await;
    let event = shown(&world, "lunch").await.event;
    for (account, calendar, called, wanted) in [
        (world.account, "main", name.as_str(), Some(event)),
        (world.account, "other", name.as_str(), None),
        (world.far, "main", name.as_str(), None),
        (world.account, "main", "nothing", None),
    ] {
        let found = world.store.event_called(account, id(calendar), id(called));
        assert_eq!(found.await.unwrap(), wanted, "{calendar}, {called}");
    }
    world.server.delete(&name);
    world.sync().await;
    let found = world
        .store
        .event_called(world.account, id("main"), id(&name));
    assert_eq!(found.await.unwrap(), None);
}

#[tokio::test]
async fn the_rest_of_what_is_left_to_say_stays() {
    let (world, notice) = unsure().await;
    let before = world.store.item_notices().await.unwrap();
    let said = world.store.item_notice_said(notice, "the rest".to_owned());
    said.await.unwrap();
    let after = world.store.item_notices().await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].what, "the rest");
    assert_eq!((after[0].id, after[0].at), (before[0].id, before[0].at));
    assert_eq!(after[0].event, before[0].event);
    // One that is over does not come back.
    world.store.item_notice_seen(notice).await.unwrap();
    let said = world.store.item_notice_said(notice, "the rest".to_owned());
    said.await.unwrap();
    assert_eq!(world.store.item_notices().await.unwrap(), []);
}
