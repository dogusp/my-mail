//! A calendar behaves the same whoever keeps it: every test here runs against the fakes of Microsoft Graph, of Google, and
//! of two `CalDAV` servers, one that tells people about meetings by itself and one that does not.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod asking;
mod colleagues;
mod counting;
mod cutting;
mod files;
mod gate;
#[path = "../../../sync/tests/common/fake.rs"]
mod graph;
mod looking;
mod managing;
mod missing;
mod moving;
mod own_ways;
mod saving;
mod taking;
mod world;

use my_mail_model::{
    Answer, Changeable, Clock, Description, EventField, EventKind, EventOutcome, EventTime,
    EventWish, EventWork, Invitations, Invitee, NewItemKey, Privacy, RepeatEnd, RepeatOn,
    RepeatRule, Repeats, Reply, ShowAs, Telling, TellingChoice, Told, Weekday,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, Cursor, Refusal};
use world::{BEN, BERLIN, LENA, Mishap, World, Write, at, day, done, hour, key, spring, titled};

/// Every Monday, from 15 March, six times.
fn weekly() -> RepeatRule {
    RepeatRule {
        every: 1,
        on: RepeatOn::Weeks {
            days: [Weekday::Monday].into_iter().collect(),
            starts: Weekday::Monday,
        },
        ends: RepeatEnd::After(6),
    }
}

fn ben() -> Invitee {
    Invitee {
        address: BEN.parse().unwrap(),
        name: "Ben".to_owned(),
        kind: my_mail_model::AttendeeKind::Required,
    }
}

/// A world with "Stand-up" in it, every Monday at nine.
async fn with_series(world: &mut World) {
    let says = EventWish {
        repeats: Some(Some(weekly())),
        ..titled("Stand-up")
    };
    let made = world.create(hour(3, 15, 9), says, Telling::Nobody).await;
    assert!(done(made.unwrap()).is_as_wished, "{}", world.name);
    world.read().await;
}

#[tokio::test]
async fn the_calendars_are_listed_with_what_can_be_done() {
    for world in World::all().await {
        let list = world.client.calendars(&[]).await.unwrap();
        assert_eq!(list.unreadable, 0, "{}", world.name);
        let main = list
            .calendars
            .iter()
            .find(|one| one.calendar.id == world.calendar)
            .unwrap_or_else(|| panic!("{}", world.name));
        assert_ne!(main.calendar.name, "");
        assert!(main.calendar.rights.add && main.calendar.rights.see_details);
        // One that was there before is asked for by name, and is there still.
        let again = world
            .client
            .calendars(std::slice::from_ref(&world.calendar))
            .await;
        assert_eq!(again.unwrap(), list);
        let can = world.client.abilities().await.unwrap();
        assert!(can.show_as.contains(&ShowAs::Busy) && can.show_as.contains(&ShowAs::Free));
        let tells = match world.name {
            "a plain server" => Invitations::ByMail,
            _ => Invitations::ByServer,
        };
        assert_eq!(can.invitations, tells, "{}", world.name);
    }
}

#[tokio::test]
async fn a_new_event_is_there_as_it_was_wished() {
    for mut world in World::all().await {
        let says = EventWish {
            description: Some(Description::Plain("Bring the drawings".to_owned())),
            place: Some("Room 4".to_owned()),
            show_as: Some(ShowAs::Free),
            privacy: Some(Privacy::Private),
            reminder: Some(Some(20)),
            ..titled("Design review")
        };
        let saved = world.create(hour(3, 16, 13), says, Telling::Nobody).await;
        let saved = done(saved.unwrap());
        assert_eq!(
            (saved.told, saved.is_as_wished),
            (Told::Nobody, true),
            "{}",
            world.name
        );
        // What the call said is what a reading says.
        let told = world.shelf.event("Design review").event.clone();
        world.agenda_anew().await;
        let event = &world.shelf.event("Design review").event;
        assert_eq!(told.id, event.id);
        assert_eq!(event.time, hour(3, 16, 13), "{}", world.name);
        assert_eq!(event.place.as_str(), "Room 4");
        assert_eq!(
            (event.show_as, event.privacy),
            (ShowAs::Free, Privacy::Private)
        );
        assert_eq!(event.reminders.shown(&[]), Some(20), "{}", world.name);
        assert_eq!((event.changeable, event.is_own), (Changeable::All, true));
        assert_eq!(event.kind, EventKind::Single);
        let words = event.description.as_ref().unwrap().as_str();
        assert!(words.contains("Bring the drawings"), "{}", world.name);
        assert_eq!(
            world.agenda(),
            ["03-16 13:00 Design review"],
            "{}",
            world.name
        );
        assert_eq!(world.told(), 0);
    }
}

#[tokio::test]
async fn whole_days_are_days_everywhere() {
    for mut world in World::all().await {
        let time = EventTime::AllDay {
            first: day(3, 27),
            until: day(3, 29),
        };
        let saved = world
            .create(time.clone(), titled("Away"), Telling::Nobody)
            .await;
        done(saved.unwrap());
        assert_eq!(
            world.agenda_anew().await,
            ["03-27 all day Away"],
            "{}",
            world.name
        );
        assert_eq!(world.shelf.event("Away").event.time, time, "{}", world.name);
    }
}

#[tokio::test]
async fn nothing_is_made_twice_whatever_goes_wrong() {
    for mishap in [Mishap::LostAnswer, Mishap::Refused] {
        for mut world in World::all().await {
            world.next_write(Write::Create, mishap);
            let says = EventWish {
                people: Some(vec![ben()]),
                ..titled("Design review")
            };
            let saved = done(
                world
                    .create(hour(3, 16, 13), says, Telling::People)
                    .await
                    .unwrap(),
            );
            assert!(saved.is_as_wished, "{} {mishap:?}", world.name);
            assert_eq!(world.count(), 1, "{} {mishap:?}", world.name);
            assert_eq!(world.agenda_anew().await.len(), 1);
        }
    }
}

#[tokio::test]
async fn the_same_call_is_the_same_call() {
    for mut world in World::all().await {
        let draft = Box::new(my_mail_model::EventDraft {
            time: hour(3, 16, 13),
            says: titled("Design review"),
        });
        let key = NewItemKey::random(at("2027-03-01T08:00:00Z"));
        let new = world.call(EventWork::Create { key, draft }, Telling::Nobody);
        for attempt in [Attempt::First, Attempt::Again, Attempt::Again] {
            let saved = done(world.send(&new, None, attempt).await.unwrap());
            world.shelf.apply(&saved.news);
            assert_eq!(world.count(), 1, "{}", world.name);
        }
        let kept = world.shelf.event("Design review").kept.clone();
        let seen = world.seen("Design review", None);
        let wish = Box::new(titled("Review"));
        let change = world.call(
            EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            },
            Telling::Nobody,
        );
        for attempt in [Attempt::First, Attempt::Again] {
            let saved = world.send(&change, kept.as_ref(), attempt).await;
            let saved = done(saved.unwrap());
            assert!(saved.is_as_wished, "{} {attempt:?}", world.name);
            world.shelf.apply(&saved.news);
        }
        let kept = world.shelf.event("Review").kept.clone();
        let seen = world.seen("Review", None);
        let note = String::new();
        let delete = world.call(EventWork::Delete { seen, note }, Telling::Nobody);
        for attempt in [Attempt::First, Attempt::Again] {
            done(world.send(&delete, kept.as_ref(), attempt).await.unwrap());
            assert_eq!(world.count(), 0, "{}", world.name);
        }
        // It was made and deleted since: nobody makes it again.
        let again = world.send(&new, None, Attempt::Again).await.unwrap();
        if matches!(again, EventOutcome::Gone) {
            assert_eq!(world.count(), 0, "{}", world.name);
        }
    }
}

#[tokio::test]
async fn a_change_touches_nothing_else() {
    for mut world in World::all().await {
        world.put_review(false);
        world.read().await;
        let seen = world.seen("Design review", None);
        let wish = EventWish {
            time: Some(hour(3, 18, 10)),
            place: Some("Room 5".to_owned()),
            reminder: Some(Some(5)),
            ..EventWish::default()
        };
        let saved = done(world.change(seen, wish, Telling::Nobody).await.unwrap());
        assert!(saved.is_as_wished, "{}", world.name);
        assert_eq!(
            world.agenda_anew().await,
            ["03-18 10:00 Design review"],
            "{}",
            world.name
        );
        let event = &world.shelf.event("Design review").event;
        assert_eq!(event.place.as_str(), "Room 5");
        assert_eq!(event.reminders.shown(&[]), Some(5), "{}", world.name);
        let words = event.description.as_ref().unwrap().as_str();
        assert!(words.contains("Bring the drawings"), "{}", world.name);
    }
}

#[tokio::test]
async fn a_change_whose_answer_is_lost_is_found_out() {
    for mishap in [Mishap::LostAnswer, Mishap::Refused] {
        for mut world in World::all().await {
            world.put_review(true);
            world.read().await;
            world.next_write(Write::Change, mishap);
            let seen = world.seen("Design review", None);
            let made = world.change(seen, titled("Review"), Telling::People).await;
            let saved = done(made.unwrap());
            assert!(saved.is_as_wished, "{} {mishap:?}", world.name);
            assert_eq!(
                world.agenda_anew().await,
                ["03-16 13:00 Review"],
                "{}",
                world.name
            );
        }
    }
}

#[tokio::test]
async fn nothing_of_others_is_written_over() {
    for mut world in World::all().await {
        let id = world.put_review(false);
        world.read().await;
        world.rename_elsewhere(&id, "Final review");
        let seen = world.seen("Design review", None);
        let wish = EventWish {
            place: Some("Room 5".to_owned()),
            ..EventWish::default()
        };
        let work = world.seen("Design review", None);
        let outcome = world
            .change(seen, wish.clone(), Telling::Nobody)
            .await
            .unwrap();
        assert!(
            matches!(outcome, EventOutcome::ChangedElsewhere(_)),
            "{}",
            world.name
        );
        // Its news are what is there; made on top of that the change goes through.
        let now = &world.shelf.event("Final review").event;
        assert_eq!(now.place.as_str(), "Room 4", "{}", world.name);
        done(world.change(work, wish, Telling::Nobody).await.unwrap());
        world.agenda_anew().await;
        let now = &world.shelf.event("Final review").event;
        assert_eq!(now.place.as_str(), "Room 5", "{}", world.name);
        // The same for deleting it.
        world.rename_elsewhere(&id, "The last review");
        let seen = world.seen("Final review", None);
        let outcome = world.delete(seen, Telling::Nobody).await.unwrap();
        assert!(
            matches!(outcome, EventOutcome::ChangedElsewhere(_)),
            "{}",
            world.name
        );
        assert_eq!(world.count(), 1, "{}", world.name);
    }
}

#[tokio::test]
async fn a_deletion_whose_answer_is_lost_calls_off_once() {
    for mishap in [Mishap::LostAnswer, Mishap::Refused] {
        for mut world in World::all().await {
            world.put_review(true);
            world.read().await;
            world.next_write(Write::Delete, mishap);
            let seen = world.seen("Design review", None);
            let saved = done(world.delete(seen, Telling::People).await.unwrap());
            assert_eq!(world.count(), 0, "{} {mishap:?}", world.name);
            assert!(!world.shelf.has("Design review"));
            match world.name {
                // It went before anybody could say who has to hear of it.
                "a plain server" => assert_eq!(world.told(), 0),
                "Google" => assert_ne!(saved.told, Told::Nobody),
                _ => {
                    assert_eq!(world.told(), 1, "{} {mishap:?}", world.name);
                    assert_ne!(saved.told, Told::Nobody, "{} {mishap:?}", world.name);
                }
            }
        }
    }
}

#[tokio::test]
async fn an_answer_that_came_in_is_no_conflict_and_is_kept() {
    for mut world in World::all().await {
        let id = world.put_review(true);
        world.read().await;
        world.ben_accepts(&id);
        let seen = world.seen("Design review", None);
        done(
            world
                .change(seen, titled("Review"), Telling::People)
                .await
                .unwrap(),
        );
        world.agenda_anew().await;
        let event = &world.shelf.event("Review").event;
        let ben = event
            .people
            .iter()
            .find(|one| one.who.address.as_str() == BEN);
        assert_eq!(ben.unwrap().answer, Answer::Accepted, "{}", world.name);
    }
}

#[tokio::test]
async fn a_lost_answer_is_found_out_though_somebody_answered_since() {
    for mut world in World::all().await {
        let id = world.put_review(true);
        world.read().await;
        let kept = world.shelf.event("Design review").kept.clone();
        let seen = world.seen("Design review", None);
        let wish = Box::new(titled("Review"));
        let call = world.call(
            EventWork::Change {
                seen,
                wish,
                loses: Box::default(),
            },
            Telling::People,
        );
        done(
            world
                .send(&call, kept.as_ref(), Attempt::First)
                .await
                .unwrap(),
        );
        world.ben_accepts(&id);
        let told = world.told();
        let saved = done(
            world
                .send(&call, kept.as_ref(), Attempt::Again)
                .await
                .unwrap(),
        );
        assert!(saved.is_as_wished, "{}", world.name);
        assert_ne!(saved.told, Told::Nobody, "{}", world.name);
        // Nobody is told a second time.
        assert_eq!(world.told(), told, "{}", world.name);
        world.shelf.apply(&saved.news);
        let event = &world.shelf.event("Review").event;
        assert_eq!(event.people[0].answer, Answer::Accepted, "{}", world.name);
    }
}

#[tokio::test]
async fn a_meeting_is_called_off_though_somebody_answered_meanwhile() {
    for mut world in World::all().await {
        let id = world.put_review(true);
        world.read().await;
        world.ben_accepts(&id);
        let seen = world.seen("Design review", None);
        let saved = done(world.delete(seen, Telling::People).await.unwrap());
        assert_ne!(saved.told, Told::Nobody, "{}", world.name);
        assert_eq!(world.count(), 0, "{}", world.name);
    }
}

#[tokio::test]
async fn what_is_gone_is_gone() {
    for mut world in World::all().await {
        let id = world.put_review(false);
        world.read().await;
        world.delete_elsewhere(&id).await;
        let seen = world.seen("Design review", None);
        let outcome = world
            .change(seen.clone(), titled("Review"), Telling::Nobody)
            .await;
        assert_eq!(outcome.unwrap(), EventOutcome::Gone, "{}", world.name);
        assert_eq!(world.count(), 0, "{}", world.name);
        done(world.delete(seen, Telling::Nobody).await.unwrap());
        assert!(!world.shelf.has("Design review"));
        world.read().await;
        assert_eq!(world.agenda(), [""; 0], "{}", world.name);
    }
}

#[tokio::test]
async fn nobody_hears_of_anything_unasked() {
    for mut world in World::all().await {
        world.put_review(true);
        world.read().await;
        let seen = world.seen("Design review", None);
        let wish = EventWish {
            time: Some(hour(3, 18, 10)),
            ..EventWish::default()
        };
        let changed = world
            .change(seen.clone(), wish.clone(), Telling::Nobody)
            .await;
        let deleted = world.delete(seen, Telling::Nobody).await;
        let says = EventWish {
            people: Some(vec![ben()]),
            ..titled("Lunch")
        };
        let made = world.create(hour(3, 19, 12), says, Telling::Nobody).await;
        assert_eq!(world.told(), 0, "{}", world.name);
        for outcome in [changed, deleted, made] {
            match outcome {
                Ok(outcome) => assert_eq!(done(outcome).told, Told::Nobody, "{}", world.name),
                Err(error) => {
                    assert_eq!(error.refusal(), Some(Refusal::WouldTell), "{}", world.name);
                }
            }
        }
    }
}

#[tokio::test]
async fn people_hear_of_what_is_sent_to_them() {
    for mut world in World::all().await {
        let is_heard = |world: &World, told: &Told, before: usize| match told {
            Told::ByServer { not_reached } => {
                assert_eq!(not_reached, &[], "{}", world.name);
                assert!(world.told() > before, "{}", world.name);
            }
            Told::ByMail => assert_eq!((world.name, world.told()), ("a plain server", 0)),
            other => panic!("{}: {other:?}", world.name),
        };
        let says = EventWish {
            people: Some(vec![ben()]),
            ..titled("Lunch")
        };
        let saved = done(
            world
                .create(hour(3, 19, 12), says, Telling::People)
                .await
                .unwrap(),
        );
        is_heard(&world, &saved.told, 0);
        world.read().await;
        let event = &world.shelf.event("Lunch").event;
        assert!(event.is_own && event.has_people(), "{}", world.name);
        assert_eq!(event.organizer.as_ref().unwrap().address.as_str(), world.me);
        let before = world.told();
        let seen = world.seen("Lunch", None);
        let wish = EventWish {
            time: Some(hour(3, 19, 13)),
            ..EventWish::default()
        };
        let saved = done(
            world
                .change(seen.clone(), wish, Telling::People)
                .await
                .unwrap(),
        );
        is_heard(&world, &saved.told, before);
        // What is only the user's own is nobody's business.
        let before = world.told();
        let own = EventWish {
            show_as: Some(ShowAs::Free),
            reminder: Some(None),
            ..EventWish::default()
        };
        let saved = world.change(seen.clone(), own, Telling::People).await;
        assert_eq!(done(saved.unwrap()).told, Told::Nobody, "{}", world.name);
        if world.name != "a scheduling server" {
            // The fake one tells everybody of every change; RFC 6638 has only those that matter to them in mind.
            assert_eq!(world.told(), before, "{}", world.name);
        }
        let before = world.told();
        let saved = done(world.delete(seen, Telling::People).await.unwrap());
        is_heard(&world, &saved.told, before);
        assert_eq!(world.count(), 0);
    }
}

#[tokio::test]
async fn a_series_is_shown_on_all_its_days_whoever_counts_them() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let all: Vec<String> = ["03-15", "03-22", "03-29", "04-05", "04-12", "04-19"]
            .iter()
            .map(|day| format!("{day} 09:00 Stand-up"))
            .collect();
        assert_eq!(world.agenda(), all, "{}", world.name);
        assert_eq!(world.agenda_anew().await, all, "{}", world.name);
        // Where the server counts, the series itself comes with the calendar as well.
        let series = &world.shelf.event("Stand-up").event;
        assert_eq!(
            series.kind,
            EventKind::Series(Repeats::By(weekly())),
            "{}",
            world.name
        );
    }
}

#[tokio::test]
async fn one_occurrence_is_changed_and_the_others_are_not() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", Some(key(3, 29, 9)));
        let wish = EventWish {
            time: Some(hour(3, 30, 14)),
            ..titled("Late stand-up")
        };
        let saved = done(world.change(seen, wish, Telling::Nobody).await.unwrap());
        assert!(saved.is_as_wished, "{}", world.name);
        let all = [
            "03-15 09:00 Stand-up",
            "03-22 09:00 Stand-up",
            "03-30 14:00 Late stand-up",
            "04-05 09:00 Stand-up",
            "04-12 09:00 Stand-up",
            "04-19 09:00 Stand-up",
        ];
        world.read().await;
        assert_eq!(world.agenda(), all, "{}", world.name);
        assert_eq!(world.agenda_anew().await, all, "{}", world.name);
        // It is found again though it is somewhere else now, by the time it was planned for.
        let seen = world.seen_apart("Late stand-up", Some(key(3, 29, 9)));
        done(
            world
                .change(seen, titled("Moved"), Telling::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            world.agenda_anew().await[2],
            "03-30 14:00 Moved",
            "{}",
            world.name
        );
        // There is none on a day the series is not on.
        let seen = world.seen("Stand-up", Some(key(3, 31, 9)));
        let outcome = world.change(seen, titled("None"), Telling::Nobody).await;
        assert_eq!(outcome.unwrap(), EventOutcome::Gone, "{}", world.name);
    }
}

#[tokio::test]
async fn one_occurrence_is_left_out_and_stays_so() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        for of in [22, 15] {
            let seen = world.seen("Stand-up", Some(key(3, of, 9)));
            let saved = world.delete(seen.clone(), Telling::Nobody).await;
            done(saved.unwrap());
            // Once more says the same.
            done(world.delete(seen, Telling::Nobody).await.unwrap());
        }
        let all = [
            "03-29 09:00 Stand-up",
            "04-05 09:00 Stand-up",
            "04-12 09:00 Stand-up",
            "04-19 09:00 Stand-up",
        ];
        world.read().await;
        assert_eq!(world.agenda(), all, "{}", world.name);
        assert_eq!(world.agenda_anew().await, all, "{}", world.name);
    }
}

#[tokio::test]
async fn a_series_moves_with_its_rule() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", None);
        let wish = EventWish {
            time: Some(hour(3, 16, 10)),
            ..EventWish::default()
        };
        let saved = done(world.change(seen, wish, Telling::Nobody).await.unwrap());
        assert!(saved.is_as_wished, "{}", world.name);
        let all: Vec<String> = ["03-16", "03-23", "03-30", "04-06", "04-13", "04-20"]
            .iter()
            .map(|day| format!("{day} 10:00 Stand-up"))
            .collect();
        assert_eq!(world.agenda_anew().await, all, "{}", world.name);
    }
}

#[tokio::test]
async fn once_becomes_often_and_often_once() {
    for mut world in World::all().await {
        done(
            world
                .create(hour(3, 15, 9), titled("Stand-up"), Telling::Nobody)
                .await
                .unwrap(),
        );
        for (rule, count) in [(Some(weekly()), 6), (None, 1)] {
            let seen = world.seen("Stand-up", None);
            let wish = EventWish {
                repeats: Some(rule),
                ..EventWish::default()
            };
            let saved = world.change(seen, wish, Telling::Nobody).await;
            assert!(done(saved.unwrap()).is_as_wished, "{}", world.name);
            assert_eq!(world.agenda_anew().await.len(), count, "{}", world.name);
        }
    }
}

#[tokio::test]
async fn a_whole_series_is_deleted_with_all_that_differs() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
        done(
            world
                .change(seen, titled("Other"), Telling::Nobody)
                .await
                .unwrap(),
        );
        world.read().await;
        let seen = world.seen("Stand-up", None);
        done(world.delete(seen, Telling::Nobody).await.unwrap());
        world.read().await;
        assert_eq!(world.agenda(), [""; 0], "{}", world.name);
        assert_eq!(world.count(), 0, "{}", world.name);
    }
}

#[tokio::test]
async fn an_invitation_is_answered() {
    for (answer, telling) in [
        (Answer::Accepted, Telling::People),
        (Answer::Tentative, Telling::People),
        (Answer::Declined, Telling::People),
        (Answer::Accepted, Telling::Nobody),
    ] {
        for mut world in World::all().await {
            world.put_invitation();
            world.read().await;
            let event = &world.shelf.event("Planning").event;
            assert_eq!((event.is_own, event.answer), (false, Some(Answer::None)));
            assert!(event.wants_answer, "{}", world.name);
            assert_eq!(event.changeable, Changeable::OwnPart);
            assert_eq!(event.organizer.as_ref().unwrap().address.as_str(), LENA);
            let outcome = world.answer("Planning", Reply::new(answer), telling).await;
            match outcome {
                Ok(outcome) => {
                    let told = done(outcome).told;
                    let is_heard = !matches!(told, Told::Nobody);
                    assert_eq!(is_heard, telling == Telling::People, "{}", world.name);
                    world.agenda_anew().await;
                    // Exchange takes out what was declined.
                    if world.shelf.has("Planning") {
                        let event = &world.shelf.event("Planning").event;
                        assert_eq!(event.answer, Some(answer), "{}", world.name);
                    } else {
                        assert!(world.is_microsoft() && answer == Answer::Declined);
                    }
                }
                Err(error) => {
                    assert_eq!(error.refusal(), Some(Refusal::WouldTell), "{}", world.name);
                    assert_eq!(world.writes(), 0, "{}", world.name);
                }
            }
            if telling == Telling::Nobody {
                assert_eq!(world.told(), 0, "{}", world.name);
            }
        }
    }
}

#[tokio::test]
async fn what_makes_no_sense_or_is_not_the_users_is_refused_before_anything_is_sent() {
    for mut world in World::all().await {
        world.put_review(false);
        world.put_invitation();
        world.read().await;
        let review = world.seen("Design review", None);
        let planning = world.seen("Planning", None);
        let time = |time| EventWish {
            time: Some(time),
            ..EventWish::default()
        };
        let EventTime::Timed { start, end } = hour(3, 16, 9) else {
            panic!("a timed event");
        };
        let backwards = time(EventTime::Timed {
            start: end.clone(),
            end: start.clone(),
        });
        let no_zone = Clock::Zone("Nowhere/Land".to_owned());
        let nowhere = time(EventTime::Timed {
            start: (start.0, no_zone.clone()),
            end: (end.0, no_zone),
        });
        let mut wrong = weekly();
        wrong.every = 0;
        let rule = EventWish {
            repeats: Some(Some(wrong)),
            ..EventWish::default()
        };
        for wish in [EventWish::default(), backwards, nowhere, rule] {
            let error = world.change(review.clone(), wish, Telling::Nobody).await;
            assert!(error.unwrap_err().refusal().is_some(), "{}", world.name);
        }
        let error = world
            .change(planning, titled("Mine"), Telling::People)
            .await;
        assert_eq!(
            error.unwrap_err().refusal(),
            Some(Refusal::NotYours),
            "{}",
            world.name
        );
        let error = world
            .answer(
                "Design review",
                Reply::new(Answer::Accepted),
                Telling::People,
            )
            .await;
        assert_eq!(
            error.unwrap_err().refusal(),
            Some(Refusal::NotInvited),
            "{}",
            world.name
        );
        let error = world
            .answer("Planning", Reply::new(Answer::None), Telling::People)
            .await;
        assert!(error.unwrap_err().refusal().is_some());
        let floating = EventTime::Timed {
            start: (start.0, Clock::Floating),
            end: (end.0, Clock::Floating),
        };
        let error = world
            .create(floating, titled("Anywhere"), Telling::Nobody)
            .await;
        assert!(error.unwrap_err().refusal().is_some());
        // What was kept of one event is not good for another.
        let kept = world.shelf.event("Planning").kept.clone();
        let wish = Box::new(titled("Review"));
        let call = world.call(
            EventWork::Change {
                seen: review,
                wish,
                loses: Box::default(),
            },
            Telling::Nobody,
        );
        for from in [
            kept.as_ref(),
            Some(&my_mail_model::Kept::new("{}".to_owned())),
            None,
        ] {
            let error = world.send(&call, from, Attempt::First).await.unwrap_err();
            assert_eq!(error.refusal(), Some(Refusal::Kept), "{}", world.name);
        }
        assert_eq!(world.writes(), 0, "{}", world.name);
    }
}

#[tokio::test]
async fn what_a_server_cannot_keep_is_said() {
    for mut world in World::all().await {
        let wishes = [
            EventWish {
                categories: Some(vec![my_mail_model::CategoryName::new("Blue").unwrap()]),
                ..titled("One")
            },
            EventWish {
                show_as: Some(ShowAs::Away),
                ..titled("Two")
            },
            EventWish {
                description: Some(Description::Html("<b>Bring</b> them".to_owned())),
                ..titled("Three")
            },
            EventWish {
                online: Some(true),
                ..titled("Four")
            },
        ];
        let can = world.client.abilities().await.unwrap();
        let list = world.client.calendars(&[]).await.unwrap().calendars;
        let main = list.iter().find(|one| one.calendar.id == world.calendar);
        let expected = [
            (can.categories, EventField::Categories),
            (can.show_as.contains(&ShowAs::Away), EventField::ShowAs),
            (world.client.habits().rich_text, EventField::Description),
            (main.unwrap().makes_links.is_some(), EventField::Online),
        ];
        for (wish, (is_kept, field)) in wishes.into_iter().zip(expected) {
            let outcome = world.create(hour(3, 16, 9), wish, Telling::Nobody).await;
            if is_kept {
                assert!(
                    done(outcome.unwrap()).is_as_wished,
                    "{} {field:?}",
                    world.name
                );
            } else {
                let error = outcome.unwrap_err();
                let refusal = Some(Refusal::Unsupported(field));
                assert_eq!(error.refusal(), refusal, "{}", world.name);
                assert_eq!(error.kind(), ErrorKind::Unsupported);
            }
        }
    }
}

#[tokio::test]
async fn a_round_brings_what_changed_and_nothing_else() {
    for mut world in World::all().await {
        let id = world.put_review(false);
        world.put_invitation();
        let first = world.read().await;
        assert!(first.iter().all(|round| round.is_full), "{}", world.name);
        assert_eq!(world.shelf.events.len(), 2, "{}", world.name);
        let quiet = world.read().await;
        assert!(
            quiet
                .iter()
                .all(|round| !round.is_full && round.news.is_empty()),
            "{}",
            world.name
        );
        world.rename_elsewhere(&id, "Final review");
        world.read().await;
        assert!(world.shelf.has("Final review") && !world.shelf.has("Design review"));
        world.delete_elsewhere(&id).await;
        world.read().await;
        assert_eq!(world.agenda(), ["03-17 09:00 Planning"], "{}", world.name);
    }
}

#[tokio::test]
async fn a_cursor_that_is_no_good_any_more_begins_anew_and_loses_nothing() {
    for mut world in World::all().await {
        let id = world.put_review(false);
        world.put_invitation();
        world.read().await;
        world.expire_cursors();
        world.delete_elsewhere(&id).await;
        world.read().await;
        assert_eq!(world.agenda(), ["03-17 09:00 Planning"], "{}", world.name);
        for text in ["", "{}", "not a cursor", "{\"form\":99}"] {
            world.cursor = Some(Cursor::from_stored(text.to_owned()));
            let rounds = world.read().await;
            assert!(rounds[0].is_full, "{}: {text}", world.name);
            assert_eq!(world.agenda(), ["03-17 09:00 Planning"], "{}", world.name);
        }
    }
}

#[tokio::test]
async fn another_providers_cursor_and_kept_text_are_not_taken() {
    let mut worlds = World::all().await;
    for world in &mut worlds {
        world.put_review(false);
        world.read().await;
    }
    let texts: Vec<_> = worlds
        .iter()
        .map(|world| {
            (
                world.name,
                world.cursor.clone(),
                world.shelf.event("Design review").kept.clone(),
            )
        })
        .collect();
    for world in &mut worlds {
        for (name, cursor, kept) in &texts {
            let is_ones_own =
                *name == world.name || (name.ends_with("server") && world.name.ends_with("server"));
            if is_ones_own {
                continue;
            }
            let seen = world.seen("Design review", None);
            let wish = Box::new(titled("Review"));
            let call = world.call(
                EventWork::Change {
                    seen,
                    wish,
                    loses: Box::default(),
                },
                Telling::Nobody,
            );
            let error = world.send(&call, kept.as_ref(), Attempt::First).await;
            assert_eq!(error.unwrap_err().refusal(), Some(Refusal::Kept), "{name}");
            let round = world
                .client
                .round(&world.calendar, cursor.as_ref(), spring())
                .await;
            assert!(round.unwrap().is_full, "{name}");
        }
    }
}

#[tokio::test]
async fn a_calendar_that_is_not_there_is_an_error_and_not_an_empty_one() {
    for world in World::all().await {
        let other = match world.name {
            "Microsoft" | "Google" => "nobody-knows",
            _ => "https://dav.example.org/calendars/ann@example.org/other/",
        };
        let round = world
            .client
            .round(&other.parse().unwrap(), None, spring())
            .await;
        assert_eq!(
            round.unwrap_err().kind(),
            ErrorKind::NotFound,
            "{}",
            world.name
        );
        let mut empty = spring();
        empty.until = empty.from;
        let error = world.client.round(&world.calendar, None, empty).await;
        assert!(error.unwrap_err().refusal().is_some());
    }
}

#[tokio::test]
async fn a_zone_nobody_knows_is_none() {
    let world = World::google().await;
    assert!(world.client.clone().in_zone(BERLIN).is_some());
    assert!(world.client.in_zone("Nowhere/Land").is_none());
}

#[tokio::test]
async fn the_users_own_decision_about_invitations_counts_where_a_server_says_nothing() {
    // Where the server says who tells people, the decision is not needed and changes nothing.
    for choice in [TellingChoice::ByMail, TellingChoice::Nobody] {
        let mut world = World::dav(false).await;
        let says = EventWish {
            people: Some(vec![ben()]),
            ..titled("Lunch")
        };
        let saved = world
            .create(hour(3, 19, 12), says, Telling::Chosen(choice))
            .await;
        let told = done(saved.unwrap()).told;
        let expected = match choice {
            TellingChoice::ByMail => Told::ByMail,
            TellingChoice::Nobody => Told::Nobody,
        };
        assert_eq!(told, expected);
    }
}
