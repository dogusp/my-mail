//! "Done" is said only of what was looked at: when somebody else was there meanwhile, when an answer was lost, and when what
//! is there cannot be read.

use my_mail_google::fake::ADDRESS;
use my_mail_model::{
    Answer, CutLosses, CutStart, EventNews, EventOutcome, EventTime, EventWish, EventWork,
    RepeatEnd, RepeatOn, RepeatRule, Reply, Telling, Told,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::Attempt;
use serde_json::json;

use crate::world::*;
use crate::{ben, weekly, with_series};

fn is_elsewhere(outcome: &EventOutcome) -> bool {
    matches!(outcome, EventOutcome::ChangedElsewhere(_))
}

fn leave(days: u32) -> (EventTime, EventWish) {
    let ends = RepeatEnd::After(days);
    let (every, on) = (1, RepeatOn::Days);
    let says = EventWish {
        repeats: Some(Some(RepeatRule { every, on, ends })),
        ..titled("Leave")
    };
    let (first, until) = (day(3, 15), day(3, 16));
    (EventTime::AllDay { first, until }, says)
}

/// The series, moved on another device.
async fn move_elsewhere(world: &mut World, to: EventTime) {
    let seen = world.seen("Stand-up", None);
    let kept = world.kept(&seen);
    let wish = Box::new(EventWish {
        time: Some(to),
        ..EventWish::default()
    });
    let other = world.call(
        EventWork::Change {
            seen,
            wish,
            loses: Box::default(),
        },
        Telling::Nobody,
    );
    done(
        world
            .send(&other, Some(&kept), Attempt::First)
            .await
            .unwrap(),
    );
}

#[tokio::test]
async fn whole_days_that_repeat_are_whole_days() {
    for mut world in World::all().await {
        let (time, says) = leave(3);
        done(world.create(time, says, Telling::Nobody).await.unwrap());
        world.read().await;
        let expected = [
            "03-15 all day Leave",
            "03-16 all day Leave",
            "03-17 all day Leave",
        ];
        assert_eq!(world.agenda(), expected, "{}", world.name);
    }
}

#[tokio::test]
async fn one_of_a_series_changed_elsewhere_is_asked_about() {
    for delete in [false, true] {
        for mut world in World::all().await {
            with_series(&mut world).await;
            let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
            let kept = world.kept(&seen);
            let work = |title| EventWork::Change {
                seen: seen.clone(),
                wish: Box::new(titled(title)),
                loses: Box::default(),
            };
            let other = world.call(work("Board meeting"), Telling::Nobody);
            done(
                world
                    .send(&other, Some(&kept), Attempt::First)
                    .await
                    .unwrap(),
            );
            let mine = if delete {
                let note = String::new();
                EventWork::Delete {
                    seen: seen.clone(),
                    note,
                }
            } else {
                work("Mine")
            };
            let mine = world.call(mine, Telling::Nobody);
            let outcome = world
                .send(&mine, Some(&kept), Attempt::First)
                .await
                .unwrap();
            assert!(
                is_elsewhere(&outcome),
                "{} {delete}: {outcome:?}",
                world.name
            );
            let shown = world.agenda_anew().await;
            assert_eq!(shown[1], "03-22 09:00 Board meeting", "{}", world.name);
        }
    }
}

#[tokio::test]
async fn one_of_a_series_that_moved_elsewhere_is_not_said_to_be_deleted() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let one = world.seen("Stand-up", Some(key(3, 22, 9)));
        let kept = world.kept(&one);
        move_elsewhere(&mut world, hour(3, 15, 11)).await;
        let note = String::new();
        let mine = world.call(EventWork::Delete { seen: one, note }, Telling::Nobody);
        let outcome = world
            .send(&mine, Some(&kept), Attempt::First)
            .await
            .unwrap();
        assert!(is_elsewhere(&outcome), "{}: {outcome:?}", world.name);
    }
}

#[tokio::test]
async fn all_later_ones_of_a_series_that_moved_elsewhere_are_not_said_to_be_deleted() {
    // Within its days, and so far back that it is over before.
    for to in [hour(3, 15, 11), hour(2, 1, 9)] {
        for mut world in World::all().await {
            with_series(&mut world).await;
            let plan = world.plan("Stand-up", key(4, 5, 9), None).await.unwrap();
            let CutStart::Cut(plan) = plan else {
                panic!("{}: {plan:?}", world.name);
            };
            move_elsewhere(&mut world, to.clone()).await;
            let seen = world.seen("Stand-up", Some(key(4, 5, 9)));
            let mine = world.call(EventWork::End { seen }, Telling::Nobody);
            let kept = Some(&plan.kept);
            let outcome = world.send(&mine, kept, Attempt::First).await.unwrap();
            assert!(is_elsewhere(&outcome), "{} {to:?}: {outcome:?}", world.name);
        }
    }
}

/// Tentative was said before. Now it is said again with a question, and that never arrives.
#[tokio::test]
async fn words_that_were_not_sent_are_not_said_to_be() {
    for mut world in World::all().await {
        world.put_invitation();
        world.read().await;
        let plain = Reply::new(Answer::Tentative);
        done(
            world
                .answer("Planning", plain.clone(), Telling::People)
                .await
                .unwrap(),
        );
        world.read().await;
        let seen = world.seen("Planning", None);
        let kept = world.kept(&seen);
        let note = "Could we start later?".to_owned();
        let reply = Reply { note, ..plain };
        let call = world.call(EventWork::Answer { seen, reply }, Telling::People);
        let before = world.told();
        // Nothing of the first try arrived.
        let saved = done(
            world
                .send(&call, Some(&kept), Attempt::Again)
                .await
                .unwrap(),
        );
        let is_sent = world.told() > before;
        assert!(
            is_sent || matches!(saved.told, Told::Unknown | Told::ByMail),
            "{}: {:?}",
            world.name,
            saved.told
        );
    }
}

#[tokio::test]
async fn who_heard_of_a_deletion_is_not_nobody_when_it_is_tried_again() {
    for one in [true, false] {
        for mut world in World::all().await {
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
            let seen = world.seen("Stand-up", one.then(|| key(3, 22, 9)));
            let kept = world.kept(&seen);
            let note = String::new();
            let call = world.call(EventWork::Delete { seen, note }, Telling::People);
            let first = done(
                world
                    .send(&call, Some(&kept), Attempt::First)
                    .await
                    .unwrap(),
            );
            assert_ne!(first.told, Told::Nobody, "{}", world.name);
            let again = done(
                world
                    .send(&call, Some(&kept), Attempt::Again)
                    .await
                    .unwrap(),
            );
            assert_ne!(again.told, Told::Nobody, "{} one: {one}", world.name);
            if one {
                // Read anew meanwhile, the series is known without it.
                world.agenda_anew().await;
                let kept = world.kept(&world.seen("Stand-up", None));
                let again = done(
                    world
                        .send(&call, Some(&kept), Attempt::Again)
                        .await
                        .unwrap(),
                );
                assert_ne!(again.told, Told::Nobody, "{} read anew", world.name);
            }
        }
    }
}

#[tokio::test]
async fn one_that_cannot_be_read_is_not_said_to_be_deleted() {
    let mut world = World::google().await;
    with_series(&mut world).await;
    let id = world.shelf.event("Stand-up").event.id.as_str().to_owned();
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let one = format!("{id}_20270322T080000Z");
    let original = json!({"dateTime": "2027-03-22T09:00:00+01:00", "timeZone": BERLIN});
    let nonsense = json!({"dateTime": "nonsense"});
    let event = json!({
        "recurringEventId": id, "originalStartTime": original, "summary": "X", "start": nonsense, "end": nonsense,
    });
    fake.put_event(ADDRESS, &one, &event);
    let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
    let kept = world.kept(&seen);
    let note = String::new();
    let call = world.call(EventWork::Delete { seen, note }, Telling::Nobody);
    let outcome = world.send(&call, Some(&kept), Attempt::First).await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let is_there = fake.event_ids(ADDRESS).contains(&one);
    match outcome {
        Err(error) => assert_ne!(error.kind(), ErrorKind::OutcomeUnknown),
        Ok(outcome) => assert!(!is_there, "{outcome:?}"),
    }
}

/// The same at Microsoft, where one near it says nothing of when it is.
#[tokio::test]
async fn one_that_may_be_an_unreadable_one_is_not_said_to_be_deleted() {
    let mut world = World::microsoft().await;
    with_series(&mut world).await;
    let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
    let kept = world.kept(&seen);
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let call = |of: &str| format!("GET {of}/events/{}/instances", seen.id.as_str());
    let answer = json!({"value": [{"id": "FAKE-odd", "type": "exception", "subject": "X"}]});
    let answer = wiremock::ResponseTemplate::new(200).set_body_json(answer);
    for of in ["", "/calendars/c-main"] {
        fake.mailbox().serve(&call(of), answer.clone());
    }
    let note = String::new();
    let mine = world.call(EventWork::Delete { seen, note }, Telling::Nobody);
    let outcome = world.send(&mine, Some(&kept), Attempt::First).await;
    let refusal = outcome.err().and_then(|error| error.refusal());
    assert_eq!(
        refusal,
        Some(my_mail_provider::calendar::Refusal::NotReadWhole)
    );
}

/// Five whole days in Auckland, whose midnight is noon in UTC, or eleven, the day before.
#[tokio::test]
async fn all_later_days_far_in_the_east_are_those_and_not_the_one_before() {
    let mut world = World::microsoft().await;
    world.client = world.client.clone().in_zone("Pacific/Auckland").unwrap();
    let (time, says) = leave(5);
    done(world.create(time, says, Telling::Nobody).await.unwrap());
    world.read().await;
    assert_eq!(world.agenda().len(), 5);
    let third = my_mail_model::OccurrenceKey::Day(day(3, 17));
    let plan = world.plan("Leave", third, None).await.unwrap();
    let CutStart::Cut(plan) = plan else {
        panic!("{plan:?}")
    };
    let seen = world.seen("Leave", Some(third));
    let work = EventWork::End { seen };
    world
        .act_from(work, Telling::Nobody, Some(plan.kept))
        .await
        .unwrap();
    let left = ["03-15 all day Leave", "03-16 all day Leave"];
    assert_eq!(world.agenda_anew().await, left);
}

/// A file whose series is not in it: whoever was invited to some of its meetings only has one.
#[tokio::test]
async fn a_file_of_single_meetings_is_kept_once() {
    let mut world = World::dav(true).await;
    let mut text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//T//EN\r\n".to_owned();
    for hour in 0..20 {
        let when = format!("20270322T{hour:02}");
        let one = format!(
            "BEGIN:VEVENT\r\nUID:one\r\nDTSTAMP:20270101T000000Z\r\nRECURRENCE-ID:{when}0000Z\r\n\
             DTSTART:{when}0000Z\r\nDTEND:{when}3000Z\r\nSUMMARY:At {hour}\r\nEND:VEVENT\r\n"
        );
        text.push_str(&one);
    }
    text += "END:VCALENDAR\r\n";
    let size = text.len();
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.put("work", "one.ics", text);
    let round = world.read().await.remove(0);
    let kept = round.news.iter().filter_map(|news| match news {
        EventNews::Event(stored) => stored.kept.as_ref(),
        _ => None,
    });
    let kept: usize = kept.map(|kept| kept.as_str().len()).sum();
    assert!(kept > 0 && kept < 3 * size, "{kept} of {size}");
    assert_eq!(world.agenda().len(), 20);
    // Each of them is changed with the text that one of them has.
    let seen = world.seen_apart("At 7", Some(key(3, 22, 8)));
    done(
        world
            .change(seen, titled("Later"), Telling::Nobody)
            .await
            .unwrap(),
    );
    let shown = world.agenda_anew().await;
    assert_eq!((shown.len(), shown[7].as_str()), (20, "03-22 08:00 Later"));
}

#[test]
fn the_names_of_files_stay_out_of_the_log() {
    let losses = CutLosses {
        files: vec!["Offer for Lena.pdf".to_owned()],
        other: vec!["X-SECRET".to_owned()],
        ..CutLosses::default()
    };
    let shown = format!("{losses:?}");
    assert!(!shown.contains("Lena") && shown.contains('1'), "{shown}");
}
