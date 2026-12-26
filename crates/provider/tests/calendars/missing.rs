//! What a check is for that nothing went by yet: what others do between two requests of a cut, and what a server names badly
//! or does not give.

use std::sync::Arc;

use my_mail_dav::fake::Fault;
use my_mail_google::fake::ADDRESS;
use my_mail_graph::{GraphClient, GraphEndpoint};
use my_mail_model::{
    AccountKind, EventNews, EventOutcome, EventWish, EventWork, NewItemKey, Telling,
};
use my_mail_provider::calendar::{Attempt, CalendarRound, Calendars, Cursor};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use crate::graph::FakeTokens;
use crate::world::*;
use crate::{ben, weekly};

/// "Stand-up" on six Mondays with Ben; 12 April has another title and 19 April is called off.
pub(crate) async fn furnish(world: &mut World) {
    let says = EventWish {
        repeats: Some(Some(weekly())),
        people: Some(vec![ben()]),
        ..titled("Stand-up")
    };
    done(
        world
            .create(hour(3, 15, 9), says, Telling::People)
            .await
            .unwrap(),
    );
    world.read().await;
    let seen = world.seen("Stand-up", Some(key(4, 12, 9)));
    done(
        world
            .change(seen, titled("Review"), Telling::People)
            .await
            .unwrap(),
    );
    let seen = world.seen("Stand-up", Some(key(4, 19, 9)));
    done(world.delete(seen, Telling::People).await.unwrap());
    world.agenda_anew().await;
}

fn cut(world: &World) -> EventWork {
    EventWork::Cut {
        seen: world.seen("Stand-up", Some(key(4, 5, 9))),
        wish: Box::new(titled("Short stand-up")),
        key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
    }
}

async fn agreed(world: &World) -> my_mail_model::Kept {
    let wish = titled("Short stand-up");
    let plan = world
        .plan("Stand-up", key(4, 5, 9), Some(&wish))
        .await
        .unwrap();
    let my_mail_model::CutStart::Cut(plan) = plan else {
        panic!("{}: {plan:?}", world.name);
    };
    plan.kept
}

/// What was agreed to is that these meetings are lost and those stay away: with others, it is asked anew.
#[tokio::test]
async fn a_cut_loses_nothing_that_was_not_agreed_to() {
    for off in [None, Some(key(3, 22, 9))] {
        for mut world in World::all().await {
            furnish(&mut world).await;
            let kept = agreed(&world).await;
            let work = cut(&world);
            if let Some(off) = off {
                let seen = world.seen("Stand-up", Some(off));
                let note = String::new();
                let from = world.kept(&seen);
                let call = world.call(EventWork::Delete { seen, note }, Telling::People);
                done(
                    world
                        .send(&call, Some(&from), Attempt::First)
                        .await
                        .unwrap(),
                );
            } else {
                let seen = world.seen_apart("Review", Some(key(4, 12, 9)));
                let from = world.kept(&seen);
                let wish = Box::new(EventWish {
                    place: Some("Room 9".to_owned()),
                    ..EventWish::default()
                });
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
                        .send(&call, Some(&from), Attempt::First)
                        .await
                        .unwrap(),
                );
            }
            let call = world.call(work, Telling::People);
            let outcome = world
                .send(&call, Some(&kept), Attempt::First)
                .await
                .unwrap();
            if off.is_some() && !world.is_microsoft() && matches!(outcome, EventOutcome::Cut { .. })
            {
                // Google leaves what is before the cut as it is: nothing of it is lost.
                let shown = world.agenda_anew().await;
                assert!(
                    !shown.iter().any(|line| line.starts_with("03-22")),
                    "{shown:?}"
                );
                continue;
            }
            let is_asked = matches!(outcome, EventOutcome::ChangedElsewhere(_));
            assert!(is_asked, "{} {off:?}: {outcome:?}", world.name);
            assert_eq!(world.count(), 1, "{} {off:?}", world.name);
        }
    }
}

/// Whenever somebody renames the series, there are never two that hold the same meetings.
#[tokio::test]
async fn a_cut_overtaken_at_any_moment_leaves_nothing_twice() {
    for which in [0, 1] {
        let mut taken_back = 0;
        for moment in 0.. {
            let mut world = World::gated(which).await;
            furnish(&mut world).await;
            let kept = agreed(&world).await;
            let series = world.seen("Stand-up", None).id;
            let work = cut(&world);
            let call = world.call(work, Telling::People);
            let (mut was_made, mut is_past) = (false, true);
            let sent = world.send_among(&call, &kept, async |world: &World, step| {
                if step == moment {
                    is_past = false;
                    was_made = world.count() == 2;
                    world.rename_elsewhere(&series, "Daily");
                }
            });
            let outcome = sent.await.unwrap();
            if is_past {
                break;
            }
            let what = format!("{} at {moment}: {outcome:?}", world.name);
            match outcome {
                EventOutcome::ChangedElsewhere(_) => {
                    assert_eq!((world.count(), was_made), (1, false), "{what}");
                }
                // The next try needs another key.
                EventOutcome::TakenBack(why)
                    if matches!(*why, EventOutcome::ChangedElsewhere(_)) =>
                {
                    assert_eq!(world.count(), 1, "{what}");
                    taken_back += usize::from(was_made);
                }
                EventOutcome::Cut { .. } => assert_eq!(world.count(), 2, "{what}"),
                _ => panic!("{what}"),
            }
            let shown = world.agenda_anew().await;
            let mut days: Vec<_> = shown.iter().map(|line| &line[..5]).collect();
            days.dedup();
            assert_eq!(days.len(), shown.len(), "{what}: {shown:?}");
        }
        assert!(taken_back > 0);
    }
}

/// Exchange that brings a day back when people are invited.
#[tokio::test]
async fn a_day_that_comes_back_with_the_invitations_is_called_off_again() {
    let mut world = World::gated(0).await;
    furnish(&mut world).await;
    let kept = agreed(&world).await;
    let first = world.seen("Stand-up", None).id;
    let work = cut(&world);
    let call = world.call(work, Telling::People);
    let told = world.told();
    let mut is_back = false;
    let sent = world.send_among(&call, &kept, async |world: &World, _| {
        if is_back || world.count() < 2 || world.told() == told {
            return;
        }
        let Fake::Microsoft(fake) = &world.fake else {
            unreachable!()
        };
        let client = GraphClient::new(fake.config(), Arc::new(FakeTokens::default())).unwrap();
        let client: Client = Calendars::microsoft(client, AccountKind::WorkOrSchool);
        let round = client.round(&world.calendar, None, spring()).await.unwrap();
        let second = round.news.iter().find_map(|news| match news {
            EventNews::Event(one) if one.event.title.as_str() == "Short stand-up" => {
                match &one.event.kind {
                    my_mail_model::EventKind::Series(_) => Some(one.event.id.clone()),
                    _ => None,
                }
            }
            _ => None,
        });
        let second = second.unwrap();
        assert_ne!(second, first);
        // The same time said again is what makes Exchange count the series anew.
        let time = json!({"dateTime": "2027-04-05T09:00:00", "timeZone": BERLIN});
        let mut mailbox = fake.mailbox();
        mailbox
            .calendar()
            .change_elsewhere(second.as_str(), &json!({"start": time}));
        is_back = true;
    });
    let outcome = sent.await.unwrap();
    assert!(is_back);
    assert!(matches!(outcome, EventOutcome::Cut { .. }), "{outcome:?}");
    let shown = world.agenda_anew().await;
    assert!(
        !shown.iter().any(|line| line.starts_with("04-19")),
        "{shown:?}"
    );
}

#[tokio::test]
async fn google_cuts_no_series_it_does_not_show_whole() {
    for is_people in [true, false] {
        let mut world = World::google().await;
        furnish(&mut world).await;
        let id = world.seen("Stand-up", None).id;
        let Fake::Google(fake) = &world.fake else {
            unreachable!()
        };
        if is_people {
            fake.put_event(ADDRESS, id.as_str(), &json!({"attendeesOmitted": true}));
        } else {
            let nonsense = json!({"dateTime": "nonsense"});
            let original = json!({"dateTime": "2027-03-22T09:00:00+01:00", "timeZone": BERLIN});
            let uid = fake.event(ADDRESS, id.as_str()).unwrap()["iCalUID"].clone();
            let one = json!({
                "iCalUID": uid, "recurringEventId": id.as_str(), "originalStartTime": original, "start": nonsense, "end": nonsense,
            });
            fake.put_event(ADDRESS, &format!("{}_20270322T080000Z", id.as_str()), &one);
        }
        world.cursor = None;
        world.read().await;
        let plan = world.plan("Stand-up", key(4, 5, 9), None).await;
        let refusal = plan.err().and_then(|error| error.refusal());
        let expected = my_mail_provider::calendar::Refusal::NotReadWhole;
        assert_eq!(refusal, Some(expected), "people: {is_people}");
    }
}

// ----- What is named badly -----

async fn answering(answer: impl FnOnce(&str) -> Value) -> MockServer {
    let server = MockServer::start().await;
    let answer = ResponseTemplate::new(200).set_body_json(answer(&server.uri()));
    let any = Mock::given(matchers::any());
    any.respond_with(answer).mount(&server).await;
    server
}

/// One without an id may be one that is stored: the round says so, and nothing is concluded from what it does not name.
#[tokio::test]
async fn one_without_a_name_is_counted() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let server = answering(|at| {
        let link = format!("{at}/v1.0/me/calendarView/delta?$deltatoken=x");
        json!({"value": [{"subject": "No id"}], "@odata.deltaLink": link})
    });
    let server = server.await;
    let at = GraphEndpoint::at(format!("{}/v1.0", server.uri()).parse().unwrap()).unwrap();
    let config = fake.config().with_endpoint(at);
    let client = GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap();
    let client: Client = Calendars::microsoft(client, AccountKind::WorkOrSchool);
    let round = client.round(&world.calendar, None, spring()).await.unwrap();
    assert_eq!((round.unnamed, round.news.len()), (1, 0));

    let world = World::google().await;
    let server = answering(
        |_| json!({"items": [{"summary": "No id"}], "nextSyncToken": "x", "timeZone": BERLIN}),
    );
    let server = server.await;
    let client = world.google_at(&format!("{}/", server.uri()).parse().unwrap());
    let round = client.round(&world.calendar, None, spring()).await.unwrap();
    assert_eq!((round.unnamed, round.news.len()), (1, 0));

    let mut world = World::dav(true).await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    // Longer than an id can be.
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//T//EN\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTAMP:20270101T000000Z\r\n\
                DTSTART:20270322T080000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    fake.put("work", &format!("{}.ics", "a".repeat(4_100)), text);
    let round = world.read().await.remove(0);
    assert_eq!((round.unnamed, round.news.len()), (1, 0));
}

/// The cursor as it is after the file was asked for so often, the last time long ago.
fn after_tries(round: &CalendarRound, tries: u32) -> Cursor {
    fn set(value: &mut Value, tries: u32) {
        match value {
            Value::Object(object) => {
                if object.contains_key("tries") {
                    object.insert("tries".to_owned(), json!(tries));
                    let since = object["since"].clone();
                    object.insert("next".to_owned(), since);
                }
                object.values_mut().for_each(|value| set(value, tries));
            }
            Value::Array(all) => all.iter_mut().for_each(|value| set(value, tries)),
            _ => {}
        }
    }
    let mut value: Value = serde_json::from_str(round.cursor.as_str()).unwrap();
    set(&mut value, tries);
    Cursor::from_stored(value.to_string())
}

/// A file the server names and does not give stays as it is stored, also when everything is read anew, and after many tries it
/// is said.
#[tokio::test]
async fn a_file_that_does_not_come_is_not_gone_and_is_said_in_the_end() {
    let mut world = World::dav(false).await;
    let id = world.put_review(false);
    world.read().await;
    assert!(world.shelf.has("Design review"));
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.fail("GET", "review.ics", Fault::status(500), 1_000);
    fake.fail("REPORT", "", Fault::status(500), 1_000);
    world.cursor = None;
    let round = world.read().await.pop().unwrap();
    assert!(round.is_full && round.stuck.is_empty(), "{round:?}");
    assert_eq!(round.news, [EventNews::Unreadable(id.clone())]);
    assert!(world.shelf.has("Design review"));
    world.cursor = Some(after_tries(&round, 4));
    let round = world.read().await.pop().unwrap();
    assert_eq!(round.stuck, [id]);
    assert!(world.shelf.has("Design review"));
}
