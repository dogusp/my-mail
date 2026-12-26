//! What is wished of a series, and the meetings in it that differ: shown at once as each kind of server will have them.

use my_mail_model::{
    Answer, AttendeeKind, EventDraft, EventId, EventRecord, EventSeen, EventWish, EventWork,
    Invitee,
};

use super::super::*;
use super::cases::{act, change, shown};
use super::world::{Fate, Kind, World, id, key, time};

const KINDS: [Kind; 3] = [Kind::There, Kind::Apart, Kind::Files];
const FIRST: i64 = 10;

/// The hour the `day`th meeting is planned for.
const fn planned(day: i64) -> i64 {
    FIRST + day * 24
}

/// The series the server or we call so.
async fn series_called(world: &World, name: &str) -> EventId {
    let name = name.to_owned();
    let row = world.store.step(move |db| {
        db.first(
            "SELECT id FROM events WHERE remote_id = ?1 AND key = ''",
            [name],
            |row| row.get::<_, i64>(0),
        )
    });
    EventId::from_raw(row.await.unwrap().unwrap()).unwrap()
}

/// Every day, five times. The second was only moved by an hour, the third has a title of its own, and the fifth is called off.
async fn daily(kind: Kind) -> (World, String, EventId) {
    let mut world = World::new(kind).await;
    world.create(0, "daily", FIRST, Some((1, 5))).await;
    all_done(&mut world).await;
    let name = world.server.items.keys().next().unwrap().clone();
    let later = EventWish {
        time: Some(time(planned(1) + 1)),
        ..EventWish::default()
    };
    let exam = EventWish {
        title: Some("exam".to_owned()),
        ..EventWish::default()
    };
    for (day, wish) in [(1, Some(later)), (2, Some(exam)), (4, None)] {
        let rows = world.view().await;
        let one = rows.into_iter().nth(usize::try_from(day).unwrap()).unwrap();
        let open = world.store.open_event(one.event, one.key).await;
        let seen = EventSeen {
            id: open.unwrap().unwrap().event.id,
            occurrence: Some(key(planned(day))),
        };
        let work = match wish {
            Some(wish) => EventWork::Change {
                seen,
                wish: Box::new(wish),
                loses: Box::default(),
            },
            None => EventWork::Delete {
                seen,
                note: String::new(),
            },
        };
        act(&mut world, 0, one.event, work).await;
        all_done(&mut world).await;
    }
    let series = series_called(&world, &name).await;
    (world, name, series)
}

async fn settle(world: &mut World) {
    for _ in 0..2 {
        world.sync().await;
        world.read_whole().await;
        world.count().await;
    }
}

/// What is on the screen of the first calendar, by its hour: title and hour.
async fn screen(world: &World) -> Vec<(String, i64)> {
    let all = world.screen().await.into_iter();
    let mut all: Vec<_> = all.map(|(_, title, at)| (title, at)).collect();
    all.sort_by_key(|(_, at)| *at);
    all
}

fn lines(all: &[(&str, i64)]) -> Vec<(String, i64)> {
    all.iter()
        .map(|(title, at)| ((*title).to_owned(), *at))
        .collect()
}

async fn all_done(world: &mut World) {
    while world.ask(0, Fate::Fine).await {}
    settle(world).await;
    assert_eq!(world.store.waiting_items().await.unwrap(), []);
    world.check().await;
}

/// Another title for the series: a meeting that was only moved has it at once where the server writes it there, and its own title stays
/// everywhere.
#[tokio::test]
async fn a_new_title_is_shown_where_the_server_writes_it() {
    for kind in KINDS {
        let (mut world, name, series) = daily(kind).await;
        act(&mut world, 0, series, change(&name, "newer")).await;
        world.count().await;
        let moved = if kind == Kind::Files {
            "newer"
        } else {
            "daily"
        };
        let expected = lines(&[
            ("newer", planned(0)),
            (moved, planned(1) + 1),
            ("exam", planned(2)),
            ("newer", planned(3)),
        ]);
        assert_eq!(screen(&world).await, expected, "{kind:?}, while it waits");
        world.check().await;
        all_done(&mut world).await;
        assert_eq!(screen(&world).await, expected, "{kind:?}, once it is done");
    }
}

/// A cut that waits: what was called off stays so everywhere, and in a file what differs comes along with what is its own.
#[tokio::test]
async fn single_meetings_of_a_new_series_keep_what_is_theirs_while_it_waits() {
    for kind in KINDS {
        let (mut world, name, series) = daily(kind).await;
        let cut = EventWork::Cut {
            seen: EventSeen {
                id: id(&name),
                occurrence: Some(key(planned(1))),
            },
            wish: Box::new(EventWish {
                title: Some("later".to_owned()),
                ..EventWish::default()
            }),
            key: world.key(),
        };
        act(&mut world, 0, series, cut).await;
        world.count().await;
        let (moved, exam) = if kind == Kind::Files {
            (planned(1) + 1, "exam")
        } else {
            (planned(1), "later")
        };
        let expected = lines(&[
            ("daily", planned(0)),
            ("later", moved),
            (exam, planned(2)),
            ("later", planned(3)),
        ]);
        assert_eq!(screen(&world).await, expected, "{kind:?}, while it waits");
        world.check().await;
        if kind == Kind::Files {
            // It is one of the new series, and can be changed as such.
            let exam = shown(&world, "exam").await.event;
            let open = world.store.open_event(exam, None).await.unwrap().unwrap();
            assert!(
                open.event.id.as_str().starts_with("new:"),
                "{:?}",
                open.event.id
            );
            let mut own = change(open.event.id.as_str(), "test");
            if let EventWork::Change { seen, .. } = &mut own {
                seen.occurrence = open.event.key();
            }
            act(&mut world, 0, exam, own).await;
            assert_eq!(shown(&world, "test").await.event, exam);
        }
        all_done(&mut world).await;
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(title, at)| match title.as_str() {
                "exam" => ("test".to_owned(), at),
                _ => (title, at),
            })
            .collect();
        assert_eq!(screen(&world).await, expected, "{kind:?}, once it is done");
    }
}

/// A cut of a series that waits itself takes along what came along into that one.
#[tokio::test]
async fn what_came_along_once_comes_along_again() {
    let (mut world, name, series) = daily(Kind::Files).await;
    let cut = |name: &str, day, title: &str, key_of| EventWork::Cut {
        seen: EventSeen {
            id: id(name),
            occurrence: Some(key(planned(day))),
        },
        wish: Box::new(EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        }),
        key: key_of,
    };
    let first = world.key();
    let made = first.as_id().unwrap();
    act(&mut world, 0, series, cut(&name, 1, "later", first)).await;
    world.count().await;
    let later = series_called(&world, made.as_str()).await;
    let second = world.key();
    let made = first.as_id().unwrap();
    act(&mut world, 0, later, cut(made.as_str(), 2, "last", second)).await;
    world.count().await;
    let expected = lines(&[
        ("daily", planned(0)),
        ("later", planned(1) + 1),
        ("exam", planned(2)),
        ("last", planned(3)),
    ]);
    assert_eq!(screen(&world).await, expected);
    world.check().await;
    all_done(&mut world).await;
    assert_eq!(screen(&world).await, expected);
}

/// Microsoft puts back what differs, and what was called off, when a series takes place otherwise. Elsewhere it stays.
#[tokio::test]
async fn another_time_puts_back_what_differs_at_microsoft_alone() {
    for kind in KINDS {
        let (mut world, name, series) = daily(kind).await;
        let mut move_it = change(&name, "");
        if let EventWork::Change { wish, .. } = &mut move_it {
            **wish = EventWish {
                time: Some(time(FIRST + 3)),
                ..EventWish::default()
            };
        }
        act(&mut world, 0, series, move_it).await;
        world.count().await;
        let expected = if kind == Kind::There {
            lines(&[0, 1, 2, 3, 4].map(|day| ("daily", planned(day) + 3)))
        } else {
            lines(&[
                ("daily", planned(0) + 3),
                ("daily", planned(1) + 1),
                ("exam", planned(2)),
                ("daily", planned(3) + 3),
            ])
        };
        assert_eq!(screen(&world).await, expected, "{kind:?}");
        world.check().await;
    }
}

fn guest(name: &str) -> Invitee {
    Invitee {
        address: format!("{name}@example.com").parse().unwrap(),
        name: name.to_owned(),
        kind: AttendeeKind::Required,
    }
}

fn invites(names: &[&str]) -> EventWish {
    EventWish {
        people: Some(names.iter().map(|name| guest(name)).collect()),
        ..EventWish::default()
    }
}

/// Ben and Lena are invited to all of it, and Ben has accepted.
async fn invite_both(world: &World) {
    let set = world.store.step(|db| {
        let all: Vec<i64> = db.all("SELECT event_id FROM event_texts", [], |row| row.get(0))?;
        let draft = EventDraft {
            time: time(0),
            says: invites(&["ben", "lena"]),
        };
        let mut people = EventRecord::of_draft(id("e"), &draft, &[]).people;
        people[0].answer = Answer::Accepted;
        let mut touched = shown::Touched::default();
        for event in all {
            let text = rows::text(db, event)?.unwrap();
            let record = EventRecord {
                people: people.clone(),
                description: None,
                ..text.event
            };
            db.run(
                "UPDATE event_texts SET record = ?2 WHERE event_id = ?1",
                rusqlite::params![event, record.to_stored().unwrap()],
            )?;
            changes::touch_event(db, event, &mut touched)?;
        }
        shown::work_out(db, touched)
    });
    set.await.unwrap();
}

async fn people(world: &World, event: EventId) -> Vec<(String, Answer)> {
    let open = world.store.open_event(event, None).await.unwrap().unwrap();
    let people = open.event.people.into_iter();
    people
        .map(|one| (one.who.name.as_str().to_owned(), one.answer))
        .collect()
}

/// Ben is uninvited from the series while the network is away. In a file he is in none of its meetings, so whoever changes the people of one of
/// them meanwhile starts from a list without him.
#[tokio::test]
async fn who_is_uninvited_is_not_in_a_meeting_that_was_only_moved() {
    for kind in KINDS {
        let (mut world, name, series) = daily(kind).await;
        invite_both(&world).await;
        let moved = world.view().await.remove(1).event;
        let mut out = change(&name, "");
        if let EventWork::Change { wish, .. } = &mut out {
            **wish = invites(&["lena"]);
        }
        act(&mut world, 0, series, out).await;
        let now = people(&world, moved).await;
        let ben = ("ben".to_owned(), Answer::Accepted);
        let lena = ("lena".to_owned(), Answer::None);
        if kind == Kind::Files {
            assert_eq!(now, [lena]);
        } else {
            assert_eq!(
                now,
                [ben, lena],
                "{kind:?}: there he is still invited to it"
            );
        }
    }
}

/// The other way round: Sam is invited to one meeting, and then Ben leaves the series. In the order it was done, Sam stays and Ben goes.
#[tokio::test]
async fn changes_of_a_meeting_and_of_its_series_are_laid_in_their_order() {
    let (mut world, name, series) = daily(Kind::Files).await;
    invite_both(&world).await;
    for day in [1, 3] {
        let mut one = change(&name, "");
        if let EventWork::Change { seen, wish, .. } = &mut one {
            seen.occurrence = Some(key(planned(day)));
            **wish = invites(&["ben", "lena", "sam"]);
        }
        act(&mut world, 0, series, one).await;
    }
    let mut out = change(&name, "newer");
    if let EventWork::Change { wish, .. } = &mut out {
        wish.people = invites(&["lena"]).people;
    }
    act(&mut world, 0, series, out).await;
    world.count().await;
    for row in world.view().await {
        let names: Vec<_> = people_of(&world, &row).await;
        let expected: &[&str] = match row.title.as_str() {
            "newer" if names.len() == 2 => &["lena", "sam"],
            _ => &["lena"],
        };
        assert_eq!(names, expected, "{}", row.title.as_str());
    }
    let with_sam = {
        let mut count = 0;
        for row in world.view().await {
            count += usize::from(people_of(&world, &row).await.contains(&"sam".to_owned()));
        }
        count
    };
    assert_eq!(
        with_sam, 2,
        "the moved one, and one that had nothing of its own"
    );
}

async fn people_of(world: &World, row: &ViewRow) -> Vec<String> {
    let open = world.store.open_event(row.event, row.key).await;
    let people = open.unwrap().unwrap().event.people.into_iter();
    people.map(|one| one.who.name.as_str().to_owned()).collect()
}
