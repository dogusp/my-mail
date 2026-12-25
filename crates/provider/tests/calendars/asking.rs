//! What is asked by itself: one event as it is now, the event a mail is about, others' busy times, and reminders.

use my_mail_dav::fake::{Fault, USER};
use my_mail_model::{EmailAddress, EventKind, EventNews, EventRecord, RemoteId, ShowAs, Telling};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{BusyTime, CalendarError, Refusal, Span};
use serde_json::json;

use crate::with_series;
use crate::world::{BEN, Fake, LENA, World, at, done, hour, key, titled};

fn span(from: &str, until: &str) -> Span {
    let (from, until) = (at(from), at(until));
    Span { from, until }
}

fn events(news: &[EventNews]) -> Vec<&EventRecord> {
    news.iter()
        .filter_map(|one| match one {
            EventNews::Event(stored) => Some(&stored.event),
            _ => None,
        })
        .collect()
}

/// An id of the same kind that nothing has.
fn nobodys(world: &World) -> RemoteId {
    match &world.fake {
        Fake::Microsoft(_) => "event-999".parse().unwrap(),
        Fake::Google(_) => "nobodysevent".parse().unwrap(),
        Fake::Dav(_) => format!("{}none.ics", world.calendar.as_str())
            .parse()
            .unwrap(),
    }
}

#[tokio::test]
async fn one_event_is_read_as_it_is_now() {
    for mut world in World::all().await {
        let name = world.name;
        let id = world.put_review(true);
        world.read().await;
        world.rename_elsewhere(&id, "Second review");
        let news = world.client.event(&world.calendar, &id).await.unwrap();
        let [event] = events(&news)[..] else {
            panic!("{name}: {news:?}");
        };
        assert_eq!(event.title.as_str(), "Second review", "{name}");
        // All of it, whatever a round says of an event.
        assert!(event.description.is_some(), "{name}");
        assert_eq!(event.people.len(), 1, "{name}");
        // It says the same as the round that comes after it.
        world.read().await;
        assert_eq!(world.shelf.event("Second review").event.time, event.time);

        world.delete_elsewhere(&id).await;
        let news = world.client.event(&world.calendar, &id).await.unwrap();
        assert_eq!(news, [EventNews::Removed(id)], "{name}");
        assert_eq!(world.writes() > 0, world.is_microsoft(), "{name}");
    }
}

#[tokio::test]
async fn an_event_nobody_ever_had_is_not_there() {
    for world in World::all().await {
        let id = nobodys(&world);
        let news = world.client.event(&world.calendar, &id).await;
        assert_eq!(news.unwrap(), [EventNews::Removed(id)], "{}", world.name);
    }
}

#[tokio::test]
async fn a_series_is_read_by_itself() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let id = world.shelf.event("Stand-up").event.id.clone();
        let news = world.client.event(&world.calendar, &id).await.unwrap();
        let events = events(&news);
        assert_eq!(events[0].id, id, "{}", world.name);
        assert!(
            matches!(events[0].kind, EventKind::Series(_)),
            "{}",
            world.name
        );
    }
}

/// A calendar that is gone says nothing about its events: none of them may be deleted here for it.
#[tokio::test]
async fn without_the_calendar_nothing_is_known_of_its_events() {
    for world in World::all().await {
        let id = world.put_review(false);
        let (gone, id): (RemoteId, RemoteId) = match &world.fake {
            Fake::Microsoft(_) => ("c-gone".parse().unwrap(), id),
            Fake::Google(_) => ("gone@group.calendar.google.com".parse().unwrap(), id),
            Fake::Dav(_) => {
                let calendar = world.calendar.as_str().replace("/work/", "/gone/");
                let event = id.as_str().replace("/work/", "/gone/");
                (calendar.parse().unwrap(), event.parse().unwrap())
            }
        };
        let answer = world.client.event(&gone, &id).await;
        let error = answer.expect_err(world.name);
        assert_eq!(error.kind(), ErrorKind::NotFound, "{}: {error}", world.name);
        assert_eq!(error.refusal(), None);
    }
}

#[tokio::test]
async fn a_server_that_fails_has_not_said_that_the_event_is_gone() {
    for which in 0..4 {
        let world = World::gated(which).await;
        let id = world.put_review(false);
        world.client.calendars(&[]).await.unwrap();
        world.fail_after(world.requests(), crate::Mishap::Refused);
        // Either it was asked again and is there, or nothing is known.
        if let Ok(news) = world.client.event(&world.calendar, &id).await {
            assert_eq!(events(&news).len(), 1, "{}: {news:?}", world.name);
        }
    }
}

#[tokio::test]
async fn an_event_is_found_by_the_name_a_mail_has_for_it() {
    for mut world in World::all().await {
        let name = world.name;
        let id = world.put_invitation();
        world.put_review(false);
        world.read().await;
        let uid = world.shelf.event("Planning").event.uid.clone();
        assert_ne!(uid, "", "{name}");
        let news = world.client.find(&world.calendar, &uid).await.unwrap();
        let [event] = events(&news)[..] else {
            panic!("{name}: {news:?}");
        };
        assert_eq!((&event.id, &event.uid), (&id, &uid), "{name}");
        for other in ["nobody's 'event'", "<&> it's"] {
            let news = world.client.find(&world.calendar, other).await.unwrap();
            assert_eq!(news, [], "{name}");
        }
        for bad in [String::new(), "x".repeat(1_001), "a\r\nb".to_owned()] {
            let refused = world.client.find(&world.calendar, &bad).await;
            let error = refused.expect_err(name);
            assert!(matches!(error.refusal(), Some(Refusal::Invalid(_))));
        }
    }
}

/// A server that leaves the event out of its answer has said neither what it is nor that it is gone.
#[tokio::test]
async fn an_answer_without_the_event_says_nothing_of_it() {
    for schedules in [true, false] {
        let world = World::dav(schedules).await;
        let id = world.put_review(false);
        let Fake::Dav(fake) = &world.fake else {
            unreachable!()
        };
        world.client.calendars(&[]).await.unwrap();
        let nothing = "<D:multistatus xmlns:D=\"DAV:\"></D:multistatus>";
        fake.fail("REPORT", "/work/", Fault::body(nothing), 99);
        fake.fail("GET", "/work/", Fault::status(403), 99);
        let error = world.client.event(&world.calendar, &id).await.unwrap_err();
        assert_ne!(error.kind(), ErrorKind::NotFound, "{error}");
        assert_eq!(error.refusal(), None);
    }
}

// ----- Others' busy times -----

/// Ben is busy on 15 December 2026 from nine to eleven (UTC).
fn make_ben_busy(world: &World) {
    let (from, until) = (at("2026-12-15T09:00:00Z"), at("2026-12-15T11:00:00Z"));
    match &world.fake {
        Fake::Microsoft(fake) => {
            let times = [
                (from.unix_millis(), until.unix_millis(), "oof".to_owned()),
                (
                    until.unix_millis(),
                    until.unix_millis() + 1,
                    "free".to_owned(),
                ),
            ];
            let mut mailbox = fake.mailbox();
            let busy = &mut mailbox.calendar().busy;
            busy.insert(BEN.to_owned(), times.to_vec());
        }
        Fake::Google(fake) => {
            fake.share_calendar(BEN, "Ben");
            let event = json!({
                "summary": "Secret", "start": {"dateTime": "2026-12-15T09:00:00Z"},
                "end": {"dateTime": "2026-12-15T11:00:00Z"},
            });
            fake.put_event(BEN, "secret", &event);
        }
        Fake::Dav(fake) => fake.set_busy(BEN, "20261215T090000Z/PT2H"),
    }
}

#[tokio::test]
async fn others_are_busy_and_who_is_not_known_is_not_free() {
    for world in World::all().await {
        let name = world.name;
        make_ben_busy(&world);
        let who: Vec<EmailAddress> = [LENA, BEN, "Ben@Example.com"]
            .map(|who| who.parse().unwrap())
            .to_vec();
        let december = span("2026-12-10T00:00:00Z", "2026-12-20T00:00:00Z");
        let answers = world.client.busy(&who, december).await.unwrap();
        let named: Vec<_> = answers.iter().map(|one| one.who.clone()).collect();
        assert_eq!(named, who, "{name}");
        assert_eq!(answers[0].busy, None, "{name}");
        let can = world.client.abilities().await.unwrap();
        let expected = can.free_busy.then(|| {
            vec![BusyTime {
                from: at("2026-12-15T09:00:00Z"),
                until: at("2026-12-15T11:00:00Z"),
                show_as: if world.is_microsoft() {
                    ShowAs::Away
                } else {
                    ShowAs::Busy
                },
            }]
        });
        // However the address is written.
        assert_eq!(answers[1].busy, expected, "{name}");
        assert_eq!(answers[2].busy, expected, "{name}");
        assert_eq!(can.free_busy, name != "a plain server", "{name}");
        // Known, and free all day.
        let later = span("2026-12-16T00:00:00Z", "2026-12-17T00:00:00Z");
        let answers = world.client.busy(&who[1..2], later).await.unwrap();
        assert_eq!(answers[0].busy, can.free_busy.then(Vec::new), "{name}");
        assert_eq!(world.told(), 0, "{name}: nobody hears of it");
        assert_eq!(world.client.busy(&[], december).await.unwrap(), []);
    }
}

/// Longer than a server takes at once, and an event across the place where the questions meet.
#[tokio::test]
async fn half_a_year_of_somebody_is_one_answer() {
    // 60 days after the beginning is midnight of 2 March. The other one is in the last piece.
    let times = [
        ("2027-03-01T22:00:00Z", "2027-03-02T02:00:00Z"),
        ("2027-06-29T08:00:00Z", "2027-06-29T09:00:00Z"),
    ];
    for world in [World::microsoft().await, World::google().await] {
        match &world.fake {
            Fake::Microsoft(fake) => {
                let busy = times.map(|(from, until)| {
                    let (from, until) = (at(from).unix_millis(), at(until).unix_millis());
                    (from, until, "busy".to_owned())
                });
                let mut mailbox = fake.mailbox();
                let of = &mut mailbox.calendar().busy;
                of.insert(BEN.to_owned(), busy.to_vec());
            }
            Fake::Google(fake) => {
                fake.share_calendar(BEN, "Ben");
                for (name, (from, until)) in ["night", "morning"].into_iter().zip(times) {
                    let event = json!({"start": {"dateTime": from}, "end": {"dateTime": until}});
                    fake.put_event(BEN, name, &event);
                }
            }
            Fake::Dav(_) => unreachable!(),
        }
        let half_a_year = span("2027-01-01T00:00:00Z", "2027-07-01T00:00:00Z");
        let who = [BEN.parse().unwrap()];
        let answers = world.client.busy(&who, half_a_year).await.unwrap();
        let expected = times.map(|(from, until)| BusyTime {
            from: at(from),
            until: at(until),
            show_as: ShowAs::Busy,
        });
        assert_eq!(answers[0].busy, Some(expected.to_vec()), "{}", world.name);
    }
}

#[tokio::test]
async fn a_question_no_server_could_answer_is_not_asked() {
    for world in World::all().await {
        let ben: EmailAddress = BEN.parse().unwrap();
        let day = span("2026-12-15T00:00:00Z", "2026-12-16T00:00:00Z");
        for (people, span) in [
            (1, span("2026-12-15T00:00:00Z", "2026-12-15T00:00:00Z")),
            (1, span("2026-12-15T00:00:00Z", "2030-12-15T00:00:00Z")),
            (201, day),
        ] {
            let error = world.client.busy(&vec![ben.clone(); people], span).await;
            let error = error.expect_err(world.name);
            assert!(matches!(error.refusal(), Some(Refusal::Invalid(_))));
        }
    }
}

#[tokio::test]
async fn a_failed_question_says_nothing_of_anybody() {
    let world = World::dav(true).await;
    make_ben_busy(&world);
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.fail("POST", "", Fault::status(403), 1);
    let day = span("2026-12-15T00:00:00Z", "2026-12-16T00:00:00Z");
    let who = [BEN.parse().unwrap(), USER.parse().unwrap()];
    assert!(world.client.busy(&who, day).await.is_err());
}

// ----- Reminders -----

#[tokio::test]
async fn a_reminder_put_off_or_done_is_so_on_every_device() {
    let march = span("2027-03-01T00:00:00Z", "2027-04-01T00:00:00Z");
    for mut world in World::all().await {
        let name = world.name;
        let id = world.put_review(false);
        let can = world.client.abilities().await.unwrap();
        assert_eq!(can.shared_reminders, world.is_microsoft(), "{name}");
        if !can.shared_reminders {
            let until = at("2027-03-16T12:30:00Z");
            assert_eq!(world.client.reminders(march).await.unwrap(), None);
            assert!(!world.client.snooze(&id, until).await.unwrap(), "{name}");
            assert!(!world.client.dismiss(&id).await.unwrap(), "{name}");
            continue;
        }
        let words = json!({"isReminderOn": true, "reminderMinutesBeforeStart": 15});
        world.set_elsewhere(&id, &words);
        let due = async |world: &World| {
            let found = world.client.reminders(march).await.unwrap().unwrap();
            assert_eq!(found.unreadable, 0);
            let times = found.all.into_iter().map(|one| (one.event, one.at));
            times.collect::<Vec<_>>()
        };
        let usual = at("2027-03-16T11:45:00Z");
        assert_eq!(due(&world).await, [(id.clone(), usual)]);
        let until = at("2027-03-16T11:55:00Z");
        assert!(world.client.snooze(&id, until).await.unwrap());
        assert_eq!(due(&world).await, [(id.clone(), until)]);
        assert!(world.client.dismiss(&id).await.unwrap());
        assert_eq!(due(&world).await, []);
        // Of one that is gone there is nothing to put off.
        let gone = nobodys(&world);
        assert!(!world.client.snooze(&gone, until).await.unwrap());
        assert!(!world.client.dismiss(&gone).await.unwrap());

        // One without a reminder.
        let made = world.create(hour(3, 17, 9), titled("Lunch"), Telling::Nobody);
        done(made.await.unwrap());
        assert_eq!(due(&world).await, []);
    }
}

/// Of a series each occurrence has its own reminder, under an id that has to be asked for.
#[tokio::test]
async fn one_occurrence_is_put_off_by_itself() {
    let month = span("2027-03-01T00:00:00Z", "2027-04-30T00:00:00Z");
    for mut world in World::all().await {
        let name = world.name;
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
        let one = key(3, 22, 9);
        let ask = |world: &World, key| {
            let (client, calendar, series) = (
                world.client.clone(),
                world.calendar.clone(),
                seen.id.clone(),
            );
            async move { client.occurrence_id(&calendar, &series, key).await }
        };
        if !world.is_microsoft() {
            assert_eq!(ask(&world, one).await.unwrap(), None, "{name}");
            continue;
        }
        world.set_elsewhere(
            &seen.id,
            &json!({"isReminderOn": true, "reminderMinutesBeforeStart": 15}),
        );
        let id = ask(&world, one).await.unwrap().unwrap();
        assert_ne!(id, seen.id);
        let before = world.client.reminders(month).await.unwrap().unwrap().all;
        assert!(before.iter().any(|due| due.event == id));
        assert!(world.client.dismiss(&id).await.unwrap());
        let after = world.client.reminders(month).await.unwrap().unwrap().all;
        assert_eq!(after.len(), before.len() - 1);
        assert!(after.iter().all(|due| due.event != id));
        // There is none at this hour.
        assert_eq!(ask(&world, key(3, 22, 11)).await.unwrap(), None);
        let Fake::Microsoft(fake) = &world.fake else {
            unreachable!()
        };
        fake.mailbox()
            .fail("/instances", 1, wiremock::ResponseTemplate::new(403));
        assert!(ask(&world, one).await.is_err());
    }
}

#[tokio::test]
async fn reminders_of_no_time_are_not_asked_for() {
    let world = World::microsoft().await;
    let nothing = span("2027-03-01T00:00:00Z", "2027-03-01T00:00:00Z");
    let error: CalendarError = world.client.reminders(nothing).await.unwrap_err();
    assert!(matches!(error.refusal(), Some(Refusal::Invalid(_))));
}

/// What cannot be read is counted: an event that is not among the others may still have its reminder.
#[tokio::test]
async fn reminders_that_cannot_be_read_are_counted() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let time =
        |hour: u8| json!({"dateTime": format!("2027-03-16T{hour}:00:00"), "timeZone": "UTC"});
    let good = json!({"eventId": "event-1", "eventStartTime": time(12), "eventEndTime": time(13),
        "reminderFireTime": time(11)});
    let mut timeless = good.clone();
    timeless["reminderFireTime"] = json!(null);
    let body = json!({"value": [{"eventId": 3}, good, timeless]});
    let answer = wiremock::ResponseTemplate::new(200).set_body_json(body);
    fake.mailbox().fail("reminderView", 1, answer);
    let march = span("2027-03-01T00:00:00Z", "2027-04-01T00:00:00Z");
    let found = world.client.reminders(march).await.unwrap().unwrap();
    assert_eq!((found.all.len(), found.unreadable), (1, 2));
    assert_eq!(found.all[0].event.as_str(), "event-1");
    assert_eq!(found.all[0].at, at("2027-03-16T11:00:00Z"));
}
