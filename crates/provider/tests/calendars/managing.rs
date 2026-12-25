//! The user's own calendars: made once, changed and deleted whichever call fails, and nobody else's touched.

use my_mail_dav::Kind;
use my_mail_model::{
    CalendarCall, CalendarOutcome, CalendarRecord, CalendarWork, Day, EventTime, NewItemKey,
    RemoteId, Rgb, Telling,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};
use serde_json::json;

use crate::world::{Fake, Mishap, World, at, done, titled};

/// Outlook's teal, which all of them can say.
const TEAL: Rgb = Rgb([0x03, 0x83, 0x87]);

async fn list(world: &World) -> Vec<CalendarRecord> {
    let list = world.client.calendars(&[]).await.unwrap();
    assert_eq!(list.unreadable, 0, "{}", world.name);
    list.calendars
}

async fn names(world: &World) -> Vec<String> {
    let mut names: Vec<_> = list(world)
        .await
        .into_iter()
        .map(|one| one.calendar.name)
        .collect();
    names.sort();
    names
}

async fn act(world: &World, work: CalendarWork) -> Result<CalendarOutcome, CalendarError> {
    let call = CalendarCall {
        work,
        at: at("2027-03-01T08:00:00Z"),
    };
    let call = CalendarCall::from_stored(&call.to_stored().unwrap()).unwrap();
    let mut attempt = Attempt::First;
    for _ in 0..4 {
        match world.client.write_calendar(&call, attempt).await {
            Err(error) if error.refusal().is_none() => attempt = Attempt::Again,
            outcome => return outcome,
        }
    }
    panic!("{}: it comes to no end", world.name);
}

async fn create(world: &World, name: &str) -> CalendarWork {
    CalendarWork::Create {
        key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
        name: name.to_owned(),
        colour: Some(TEAL),
        known: list(world)
            .await
            .into_iter()
            .map(|one| one.calendar.id)
            .collect(),
    }
}

fn rename(calendar: &RemoteId) -> CalendarWork {
    CalendarWork::Change {
        calendar: calendar.clone(),
        name: Some("Rowing".to_owned()),
        colour: Some(Rgb([0xd1, 0x34, 0x38])),
    }
}

fn saved(outcome: CalendarOutcome) -> CalendarRecord {
    match outcome {
        CalendarOutcome::Saved {
            calendar,
            is_as_wished: true,
        } => *calendar,
        other => panic!("{other:?}"),
    }
}

/// Everything one after the other, with a failure at one request or none. Returns how many there were.
async fn all_of_it(world: &World, failure: Option<(usize, Mishap)>) -> usize {
    let what = format!("{}, {failure:?}", world.name);
    let before = names(world).await;
    let work = create(world, " Club ").await;
    let first = world.requests();
    if let Some((after, mishap)) = failure {
        world.fail_after(after, mishap);
    }
    let made = saved(act(world, work).await.unwrap()).calendar;
    assert_eq!(
        (made.name.as_str(), made.colour),
        ("Club", Some(TEAL)),
        "{what}"
    );
    assert!(
        made.rights.rename && made.rights.remove && made.rights.add,
        "{what}"
    );
    let changed = saved(act(world, rename(&made.id)).await.unwrap()).calendar;
    assert_eq!(
        (&changed.id, changed.name.as_str()),
        (&made.id, "Rowing"),
        "{what}"
    );
    let delete = CalendarWork::Delete {
        calendar: made.id.clone(),
    };
    let deleted = act(world, delete.clone()).await;
    assert!(
        matches!(deleted, Ok(CalendarOutcome::Gone)),
        "{what}: {deleted:?}"
    );
    let requests = world.requests() - first;
    world.recover();
    assert_eq!(names(world).await, before, "{what}");
    // What is not there any more is said to be so.
    for work in [rename(&made.id), delete] {
        let outcome = act(world, work).await;
        assert!(
            matches!(outcome, Ok(CalendarOutcome::Gone)),
            "{what}: {outcome:?}"
        );
    }
    requests
}

#[tokio::test]
async fn a_calendar_is_made_changed_and_deleted_once_whichever_call_fails() {
    for which in 0..4 {
        let requests = all_of_it(&World::gated(which).await, None).await;
        assert!(requests >= 3);
        for request in 0..requests {
            for mishap in [Mishap::Refused, Mishap::LostAnswer] {
                all_of_it(&World::gated(which).await, Some((request, mishap))).await;
            }
        }
    }
}

/// One of the same name that was there before is not taken for the new one.
#[tokio::test]
async fn a_namesake_is_not_the_new_one() {
    for which in 0..4 {
        let world = World::gated(which).await;
        saved(act(&world, create(&world, "Club").await).await.unwrap());
        let work = create(&world, "Club").await;
        world.fail_after(0, Mishap::Refused);
        saved(act(&world, work).await.unwrap());
        let clubs = names(&world).await;
        let clubs = clubs.iter().filter(|name| *name == "Club").count();
        assert_eq!(clubs, 2, "{}", world.name);
    }
}

#[tokio::test]
async fn a_name_alone_or_a_colour_alone_leaves_the_other() {
    for which in 0..4 {
        let world = World::gated(which).await;
        let made = saved(act(&world, create(&world, "Club").await).await.unwrap());
        let calendar = made.calendar.id;
        let work = CalendarWork::Change {
            calendar: calendar.clone(),
            name: Some("Rowing".to_owned()),
            colour: None,
        };
        let now = saved(act(&world, work).await.unwrap()).calendar;
        assert_eq!((now.name.as_str(), now.colour), ("Rowing", Some(TEAL)));
        // A colour Outlook does not have becomes the nearest, and that is said.
        let work = CalendarWork::Change {
            calendar,
            name: None,
            colour: Some(Rgb([0xd0, 0x30, 0x30])),
        };
        let Ok(CalendarOutcome::Saved {
            calendar,
            is_as_wished,
        }) = act(&world, work).await
        else {
            panic!("{}", world.name);
        };
        assert_eq!(calendar.calendar.name, "Rowing", "{}", world.name);
        assert_eq!(is_as_wished, !world.is_microsoft(), "{}", world.name);
        let red = if world.is_microsoft() {
            Rgb([0xd1, 0x34, 0x38])
        } else {
            Rgb([0xd0, 0x30, 0x30])
        };
        assert_eq!(calendar.calendar.colour, Some(red), "{}", world.name);
    }
}

#[tokio::test]
async fn those_of_others_are_not_touched() {
    for world in World::all().await {
        let theirs = match &world.fake {
            Fake::Microsoft(fake) => {
                let mut mailbox = fake.mailbox();
                let calendar = mailbox.calendar();
                calendar.add_calendar("c-lena", "Lena", "lena@example.com", true);
                "c-lena"
            }
            Fake::Google(fake) => {
                let entry = json!({"accessRole": "writer", "dataOwner": "lena@example.com"});
                fake.add_calendar("lena@example.com", "Lena", &entry);
                "lena@example.com"
            }
            Fake::Dav(fake) => {
                fake.add_collection(Kind::Calendars, "lena", "Lena");
                fake.set_privileges("lena", &["read", "write-content"]);
                "https://dav.example.org/calendars/ann@example.org/lena/"
            }
        };
        let theirs: RemoteId = theirs.parse().unwrap();
        let writes = world.writes();
        let all = list(&world).await;
        let one = all.iter().find(|one| one.calendar.id == theirs).unwrap();
        let rights = one.calendar.rights;
        assert!(!rights.rename && !rights.remove, "{}", world.name);
        assert!(!one.calendar.is_own, "{}", world.name);
        let mine = all.iter().find(|one| one.calendar.id == world.calendar);
        assert!(mine.unwrap().calendar.is_own, "{}", world.name);
        let delete = |calendar: &RemoteId| CalendarWork::Delete {
            calendar: calendar.clone(),
        };
        let refused = vec![rename(&theirs), delete(&theirs)];
        for work in refused {
            let outcome = act(&world, work.clone()).await;
            let refusal = outcome.unwrap_err().refusal();
            assert_eq!(refusal, Some(Refusal::NotYours), "{}: {work:?}", world.name);
        }
        for work in [
            CalendarWork::Change {
                calendar: theirs.clone(),
                name: None,
                colour: None,
            },
            CalendarWork::Change {
                calendar: theirs.clone(),
                name: Some("  ".to_owned()),
                colour: None,
            },
        ] {
            let refusal = act(&world, work).await.unwrap_err().refusal();
            assert!(
                matches!(refusal, Some(Refusal::Invalid(_))),
                "{}",
                world.name
            );
        }
        assert_eq!(world.writes(), writes, "{}", world.name);
        assert_eq!(list(&world).await, all, "{}", world.name);
    }
}

async fn delete(world: &World, calendar: &RemoteId) -> Result<CalendarOutcome, CalendarError> {
    let calendar = calendar.clone();
    act(world, CalendarWork::Delete { calendar }).await
}

fn is_the_main_one(outcome: Result<CalendarOutcome, CalendarError>) -> bool {
    outcome.is_err_and(|error| error.refusal() == Some(Refusal::MainCalendar))
}

/// Where invitations arrive, at each of them, however many others there are.
#[tokio::test]
async fn the_main_calendar_is_never_deleted() {
    for world in World::all().await {
        let name = world.name;
        let club = saved(act(&world, create(&world, "Club").await).await.unwrap());
        let all = list(&world).await;
        let main: Vec<_> = all.iter().filter(|one| one.calendar.is_main).collect();
        if name == "a plain server" {
            // Nothing arrives there by itself, and there is another one.
            assert!(main.is_empty(), "{name}");
            let deleted = delete(&world, &club.calendar.id).await;
            assert!(matches!(deleted, Ok(CalendarOutcome::Gone)), "{name}");
        } else {
            assert_eq!(main.len(), 1, "{name}");
            assert_eq!(main[0].calendar.id, world.calendar, "{name}");
            assert!(!main[0].calendar.rights.remove, "{name}");
        }
        // At the plain server it is the last one by now.
        let writes = world.writes();
        let outcome = delete(&world, &world.calendar).await;
        assert!(is_the_main_one(outcome), "{name}");
        assert_eq!(world.writes(), writes, "{name}");
        let left = list(&world).await;
        let left = left.iter().find(|one| one.calendar.id == world.calendar);
        assert!(left.unwrap().calendar.is_main, "{name}");
        // Another name does not make it an ordinary one.
        let renamed = saved(act(&world, rename(&world.calendar)).await.unwrap());
        assert!(renamed.calendar.is_main, "{name}");
    }
}

#[tokio::test]
async fn a_calendar_server_says_which_one_is_the_main_one_when_it_matters() {
    let world = World::dav(true).await;
    let Fake::Dav(fake) = &world.fake else {
        panic!("no server of one's own");
    };
    let club = saved(act(&world, create(&world, "Club").await).await.unwrap());
    let club = club.calendar.id;
    let name = club.as_str().trim_end_matches('/').rsplit('/').next();
    let name = name.unwrap();
    // It was another one when the list was read.
    fake.set_main(name, true);
    assert!(is_the_main_one(delete(&world, &club).await));
    // Where it does not say so, its refusal does.
    fake.set_main(name, false);
    let all = list(&world).await;
    assert!(all.iter().all(|one| !one.calendar.is_main));
    assert!(is_the_main_one(delete(&world, &club).await));
    assert_eq!(list(&world).await.len(), 2);
    // Any other one goes.
    let deleted = delete(&world, &world.calendar).await;
    assert!(matches!(deleted, Ok(CalendarOutcome::Gone)));
}

/// The one an earlier try made can be the one that cannot be read: a second one is not made.
#[tokio::test]
async fn with_a_calendar_nobody_can_read_google_is_not_asked_twice() {
    let world = World::google().await;
    let work = create(&world, "Rowing").await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let odd = "odd@group.calendar.example.com";
    fake.add_calendar(odd, "Rowing", &json!({"accessRole": null}));
    assert_eq!(world.client.calendars(&[]).await.unwrap().unreadable, 1);
    let before = fake.calendar_ids().len();
    let call = CalendarCall {
        work,
        at: at("2027-03-01T08:00:00Z"),
    };
    let outcome = world.client.write_calendar(&call, Attempt::Again).await;
    assert_eq!(outcome.unwrap_err().kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(fake.calendar_ids().len(), before);
}

/// Whatever is in it counts, in any year: only an empty calendar may go without a question.
#[tokio::test]
async fn whether_anything_is_in_a_calendar_is_known() {
    for mut world in World::all().await {
        let work = create(&world, "Club").await;
        let made = saved(act(&world, work).await.unwrap()).calendar;
        assert!(
            !world.client.has_events(&made.id).await.unwrap(),
            "{}",
            world.name
        );
        let day = |day| Day::new(2061, 5, day).unwrap();
        let time = EventTime::AllDay {
            first: day(2),
            until: day(3),
        };
        world.calendar = made.id.clone();
        done(
            world
                .create(time, titled("Far away"), Telling::Nobody)
                .await
                .unwrap(),
        );
        assert!(
            world.client.has_events(&made.id).await.unwrap(),
            "{}",
            world.name
        );
        // One that is gone is not an empty one.
        let gone = act(
            &world,
            CalendarWork::Delete {
                calendar: made.id.clone(),
            },
        )
        .await;
        assert!(matches!(gone, Ok(CalendarOutcome::Gone)));
        let error = world.client.has_events(&made.id).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound, "{}", world.name);
    }
}

/// A server gives the user every right to its copy of a calendar they subscribed to, and whoever shares one can let others do everything
/// in it. Neither is the user's own.
#[tokio::test]
async fn whose_a_calendar_is_does_not_follow_from_the_rights() {
    for schedules in [true, false] {
        let world = World::dav(schedules).await;
        let Fake::Dav(fake) = &world.fake else {
            panic!("no server of one's own");
        };
        for name in ["feed", "ben", "mine", "unsaid"] {
            fake.add_collection(Kind::Calendars, name, name);
        }
        fake.subscribe("feed");
        fake.set_owner("ben", "ben@example.org");
        // May write in it, and give it another name.
        fake.set_privileges("ben", &["read", "write"]);
        fake.set_owner("mine", "ann@example.org");
        fake.set_owner("work", "ann@example.org");
        let all = list(&world).await;
        let own = |name: &str| {
            let one = all.iter().find(|one| one.calendar.name == name).unwrap();
            assert!(one.calendar.rights.rename, "{name}");
            one.calendar.is_own
        };
        assert!(!own("feed") && !own("ben"), "{}", world.name);
        assert!(own("mine") && own("unsaid"), "{}", world.name);
        // Also when it is the only one that takes events.
        for name in ["work", "mine", "unsaid", "feed"] {
            fake.remove_collection(name);
        }
        if !schedules {
            let all = list(&world).await;
            assert!(all[0].calendar.is_main && !all[0].calendar.is_own);
        }
    }
}

/// A server can know the user under two addresses and write the other one to their calendar. Where it puts their invitations is theirs all
/// the same; that it is the only one they can write in says nothing.
#[tokio::test]
async fn the_calendar_invitations_land_in_is_the_users_own_whoever_owns_it() {
    let world = World::dav(true).await;
    let Fake::Dav(fake) = &world.fake else {
        panic!("no server of one's own");
    };
    fake.set_owner("work", "ann.other@example.org");
    fake.add_collection(Kind::Calendars, "ben", "ben");
    fake.set_owner("ben", "ben@example.org");
    for is_said in [true, false] {
        fake.set_main("work", is_said);
        let all = list(&world).await;
        let one = |is_ben: bool| {
            let mut all = all.iter().map(|one| &one.calendar);
            all.find(|one| (one.name == "ben") == is_ben).unwrap()
        };
        assert_eq!((one(false).is_main, one(false).is_own), (is_said, is_said));
        assert!(!one(true).is_main && !one(true).is_own);
    }
    // Not said, and the only one that takes events.
    fake.remove_collection("ben");
    let all = list(&world).await;
    assert_eq!(all.len(), 1);
    assert!(all[0].calendar.is_main && !all[0].calendar.is_own);
}
