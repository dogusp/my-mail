//! The rooms and places events were at, for the next one.

use my_mail_model::{
    Answer, AttendeeKind, ClaimedAddress, DisplayName, Invited, Mailbox, PlaceName,
};

use super::super::*;
use super::reviewed::{page, put, said};
use super::world::{Kind, World, calendar_record, moment, time, window};

fn person(name: &str, kind: AttendeeKind) -> Invited {
    Invited {
        who: Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(&format!(
                "{}@example.com",
                name.replace(' ', "").to_lowercase()
            )),
        },
        kind,
        answer: Answer::None,
        note: String::new(),
        proposes: None,
    }
}

/// An event of this hour at a place, with these people.
fn at(name: &str, hour: i64, place: &str, people: Vec<Invited>) -> my_mail_model::EventNews {
    said(name, None, |event| {
        event.time = time(hour);
        event.moments = Some((moment(hour), moment(hour + 1)));
        event.place = PlaceName::new(place);
        event.people = people;
    })
}

async fn used(world: &World) -> Vec<(String, Option<String>)> {
    let places = world.store.used_places(world.account).await.unwrap();
    places
        .into_iter()
        .map(|one| {
            let room = one.room.map(|room| room.as_str().to_owned());
            (one.name.as_str().to_owned(), room)
        })
        .collect()
}

#[tokio::test]
async fn places_come_once_and_the_latest_first() {
    let world = World::new(Kind::Apart).await;
    assert_eq!(used(&world).await, []);
    let room = |name| person(name, AttendeeKind::Resource);
    let mara = || person("Mara", AttendeeKind::Required);
    let news = vec![
        at("one", 10, "Room 4", vec![mara(), room("Room 4")]),
        at("two", 40, "Café Nord", vec![mara()]),
        // The same room later, when it was not booked: the last time counts.
        at("three", 30, "Room 2", vec![room("Second floor")]),
        at("four", 12, "Room 2", Vec::new()),
        // Two rooms, of which one is called so; and two of which none is.
        at("five", 20, "Hall", vec![room("Room 4"), room("Hall")]),
        at("six", 15, "Garden", vec![room("Room 4"), room("Hall")]),
        // Neither is a place.
        at("seven", 50, "", vec![room("Room 4")]),
        at("eight", 51, "https://meet.example.com/abc", Vec::new()),
        at(
            "nine",
            52,
            "Room 9, https://meet.example.com/abc",
            Vec::new(),
        ),
    ];
    put(&world, page(news, "1")).await;
    let of = |name: &str, room: Option<&str>| (name.to_owned(), room.map(str::to_owned));
    assert_eq!(
        used(&world).await,
        [
            of("Café Nord", None),
            of("Room 2", Some("secondfloor@example.com")),
            of("Hall", Some("hall@example.com")),
            of("Garden", None),
            of("Room 4", Some("room4@example.com")),
        ]
    );
    let places = world.store.used_places(world.account).await.unwrap();
    assert!(!format!("{places:?}").contains("Nord"));
    // Another account has none of it.
    assert_eq!(world.store.used_places(world.far).await.unwrap(), []);
}

/// Where a colleague's events are is not where the user goes.
#[tokio::test]
async fn an_opened_calendar_says_no_places() {
    let world = World::new(Kind::Apart).await;
    let shared = calendar_record("colleague", false);
    let shared = world
        .store
        .open_calendar(world.account, shared)
        .await
        .unwrap();
    let put = world
        .store
        .put_calendar_window(shared, window(-10, 40, true), moment(0));
    put.await.unwrap();
    let windows = world.store.calendar_windows(shared).await.unwrap();
    let news = vec![at("theirs", 10, "Their office", Vec::new())];
    let applied = world
        .store
        .apply_calendar_page(windows[0].id, page(news, "1"), moment(1));
    assert!(applied.await.unwrap());
    assert_eq!(used(&world).await, []);
}

/// No more than a hundred are remembered.
#[tokio::test]
async fn only_the_last_hundred_are_remembered() {
    let world = World::new(Kind::Apart).await;
    let news = (0..130)
        .map(|one| {
            at(
                &format!("event{one}"),
                one,
                &format!("Place {one}"),
                Vec::new(),
            )
        })
        .collect();
    put(&world, page(news, "1")).await;
    let places = used(&world).await;
    assert_eq!(places.len(), 100);
    assert_eq!(places[0].0, "Place 129");
    assert_eq!(places[99].0, "Place 30");
}
