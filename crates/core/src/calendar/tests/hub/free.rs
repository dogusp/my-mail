//! When everybody can, the places used before, and what was written and not sent: as the hub finds and tells them.

use my_mail_model::{AttendeeKind, Invitee, OccurrenceTime};

use super::form::{Sent, place, sam, title};
use super::*;
use crate::calendar::{
    Agreed, Cannot, FormAct, FormEnd, FormValue, FreeTimes, Meaning, NotFree, UsedPlace,
};

/// A server that says when others are free. Jonas is busy from two to three in Berlin.
async fn telling() -> FakeDav {
    let fake = FakeDav::start(Manner {
        schedules: true,
        ..Manner::default()
    })
    .await;
    fake.put(
        "work",
        "stand-up.ics",
        at_half_past_nine("stand-up", "20261222"),
    );
    fake.set_busy("jonas@example.org", "20261222T130000Z/PT1H");
    fake
}

fn jonas() -> Invitee {
    Invitee {
        address: "jonas@example.org".parse().unwrap(),
        name: "Jonas Weber".to_owned(),
        kind: AttendeeKind::Required,
    }
}

fn asked(fake: &FakeDav) -> usize {
    fake.count("POST")
}

impl Bench {
    async fn free(&mut self, form: u64, wanted: impl Fn(&FreeTimes) -> bool) -> FreeTimes {
        let mut last = None;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let CalendarEvent::FreeTimes { form: of, times } = self.event().await
                    && of == form
                {
                    if wanted(&times) {
                        return *times;
                    }
                    last = Some(times);
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last one was {last:?}"))
    }

    async fn places(&mut self, form: u64) -> Vec<UsedPlace> {
        loop {
            if let CalendarEvent::Places { form: of, places } = self.event().await
                && of == form
            {
                return places;
            }
        }
    }
}

#[tokio::test]
async fn people_are_asked_about_once_they_are_in_the_form() {
    let fake = telling().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    // Alone the user sees their own day, and nobody is asked for anything.
    let own = bench
        .free(1, |times| times.can_ask.is_some() && times.mine.is_some())
        .await;
    assert_eq!((own.can_ask, own.people.len()), (Some(true), 0));
    let mine = own.mine.as_deref().unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].from, local("2026-12-22T09:30"));
    assert_eq!(
        own.suggestions,
        [] as [(my_mail_model::Timestamp, my_mail_model::Timestamp); 0]
    );
    assert_eq!(asked(&fake), 0);

    bench.sets(1, FormValue::People(vec![jonas(), sam()]));
    let known = bench
        .free(1, |times| {
            !times.is_asking && times.people.iter().any(|one| one.taken.is_some())
        })
        .await;
    assert_eq!(known.people.len(), 2);
    assert_eq!(known.people[1].taken, None, "nothing is known of Sam");
    let verdict = known.verdict(local("2026-12-22T14:00"), local("2026-12-22T15:00"));
    assert_eq!((verdict.free, &verdict.not_known), (0, &vec![1]));
    assert_eq!(verdict.not_free[0].how, NotFree::Busy);
    assert_eq!(verdict.not_free[0].until, local("2026-12-22T15:00"));
    assert_eq!(known.suggestions.len(), 3);
    for (from, until) in &known.suggestions {
        assert_eq!(
            known.verdict(*from, *until).not_free,
            [] as [crate::calendar::free::NotFreeThen; 0]
        );
    }
    // Another time on the same days needs no other question.
    let before = asked(&fake);
    assert!(before > 0);
    bench.sets(1, title("Lunch"));
    bench.form(1, |shown| shown.says.title == "Lunch").await;
    bench.settle().await;
    assert_eq!(asked(&fake), before);
    // Some time later it may be otherwise.
    fake.set_busy("jonas@example.org", "20261222T080000Z/PT1H");
    bench.clock.pass(6 * 60_000, false);
    bench
        .free(1, |times| {
            let busy = times.people[0].taken.as_ref();
            busy.is_some_and(|busy| busy[0].from == local("2026-12-22T09:00"))
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn another_stretch_of_days_is_asked_for_when_the_user_goes_there() {
    let fake = telling().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens_new(1);
    bench.sets(1, FormValue::People(vec![jonas()]));
    let first = bench
        .free(1, |times| !times.is_asking && times.people.len() == 1)
        .await;
    assert!(first.covers(day(2026, 12, 22)) && !first.covers(day(2027, 1, 20)));
    let before = asked(&fake);
    // A day that is known changes nothing.
    bench.fills(1, FormAct::LookAtDay(day(2026, 12, 28)));
    bench.fills(1, FormAct::LookAtDay(day(2027, 1, 20)));
    let far = bench
        .free(1, |times| {
            times.covers(day(2027, 1, 20)) && times.people[0].taken.is_some()
        })
        .await;
    assert!(!far.covers(day(2026, 12, 28)));
    assert!(asked(&fake) > before);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_cannot_ask_says_so() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens_new(1);
    bench.sets(1, FormValue::People(vec![jonas()]));
    let times = bench.free(1, |times| times.can_ask.is_some()).await;
    assert_eq!(times.can_ask, Some(false));
    assert!(times.people.is_empty() && times.suggestions.is_empty());
    assert!(!times.is_asking);
    assert_eq!(asked(&fake), 0);
    bench.stop().await;
}

/// A server that has trouble says nothing of anybody, and is asked again.
#[tokio::test]
async fn whoever_could_not_be_asked_about_is_not_known() {
    let fake = telling().await;
    fake.fail("POST", "outbox", Fault::status(403), 1);
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.opens_new(1);
    bench.free(1, |times| times.can_ask == Some(true)).await;
    bench.sets(1, FormValue::People(vec![jonas()]));
    bench.free(1, |times| times.is_asking).await;
    let times = bench.free(1, |times| !times.is_asking).await;
    assert_eq!(times.people[0].taken, None);
    assert!(times.suggestions.is_empty(), "not known is not free");
    bench.clock.pass(2 * 60_000, false);
    bench.free(1, |times| times.people[0].taken.is_some()).await;
    bench.stop().await;
}

/// The meeting that is written to keeps its people busy at its own time, when they said that they come.
#[tokio::test]
async fn a_meeting_is_not_in_its_own_way() {
    // Of anybody else nothing shows what they are busy with: it is said.
    for (answer, taken) in [("ACCEPTED", 0), ("DECLINED", 1), ("NEEDS-ACTION", 1)] {
        let fake = telling().await;
        let people = format!(
            "ORGANIZER:mailto:me1@example.com\r\n\
             ATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\n\
             ATTENDEE;PARTSTAT={answer}:mailto:jonas@example.org"
        );
        let review = event(
            "review",
            &format!("DTSTART:20261222T130000Z\r\nDTEND:20261222T140000Z\r\n{people}"),
        );
        fake.put("work", "review.ics", review);
        let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
        bench.opens(1, "review").await;
        let times = bench
            .free(1, |times| {
                times.people.len() == 1 && times.people[0].taken.is_some() && times.mine.is_some()
            })
            .await;
        let of_jonas = times.people[0].taken.as_ref().map(Vec::len);
        assert_eq!(of_jonas, Some(taken), "{answer}");
        assert_eq!(
            times.mine.as_deref().map(<[_]>::len),
            Some(1),
            "the stand-up"
        );
        bench.stop().await;
    }
}

#[tokio::test]
async fn places_used_before_are_told_once_and_a_room_is_invited() {
    let fake = dav().await;
    let lines = "DTSTART:20261221T083000Z\r\nDTEND:20261221T090000Z\r\nLOCATION:Room 4\r\n\
                 ORGANIZER:mailto:me1@example.com\r\nATTENDEE;CUTYPE=ROOM;CN=Room 4:mailto:room4@example.org";
    fake.put("work", "review.ics", event("review", lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    let places = bench.places(1).await;
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].name.as_str(), "Room 4");
    let address = places[0].room.clone().unwrap();
    assert_eq!(address.as_str(), "room4@example.org");

    let room = |name: &str, address| FormValue::Room {
        name: name.to_owned(),
        address,
    };
    bench.sets(1, FormValue::People(vec![sam()]));
    bench.sets(1, room("Room 4", address.clone()));
    let shown = bench.form(1, |shown| shown.says.people.len() == 2).await;
    assert_eq!(shown.says.place, "Room 4");
    assert_eq!(shown.says.people[1].kind, AttendeeKind::Resource);
    // Another room takes its place, and other words leave no room booked.
    let other = "room5@example.org".parse().unwrap();
    bench.sets(1, room("Room 5", other));
    let shown = bench.form(1, |shown| shown.says.place == "Room 5").await;
    let there: Vec<&str> = shown
        .says
        .people
        .iter()
        .map(|one| one.address.as_str())
        .collect();
    assert_eq!(there, ["sam@example.org", "room5@example.org"]);
    bench.sets(1, place("At Sam's desk"));
    let shown = bench
        .form(1, |shown| shown.says.place == "At Sam's desk")
        .await;
    assert_eq!(shown.says.people, [sam()]);
    bench.stop().await;
}

/// The same words are typed again, or others about the same room: a room that was invited before stays until another one is chosen.
#[tokio::test]
async fn a_room_that_was_there_stays_while_words_are_typed() {
    let fake = dav().await;
    let lines = "DTSTART:20261222T123000Z\r\nDTEND:20261222T130000Z\r\nLOCATION:Room 4\r\n\
                 ORGANIZER:mailto:me1@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:me1@example.com\r\n\
                 ATTENDEE;CUTYPE=ROOM;CN=Room 4:mailto:room4@example.org";
    fake.put("work", "review.ics", event("review", lines));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    let (_, shown) = bench.opens(1, "review").await;
    assert_eq!(shown.says.people.len(), 1);
    bench.sets(1, place("Room 4, third floor"));
    let shown = bench.form(1, |shown| shown.is_changed).await;
    assert_eq!(shown.says.people.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_draft_stands_in_the_grid_until_it_is_sent_or_dropped() {
    let fake = dav().await;
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up"]).await;
    bench.opens_new(1);
    bench.sets(1, title("Lunch"));
    bench.fills(1, FormAct::Close);
    let FormEnd::Kept { draft } = bench.ends(1).await else {
        panic!("it is kept")
    };
    let view = bench.has(&["stand-up", "Lunch"]).await;
    let row = &view.rows[1];
    assert_eq!(
        (&row.key, row.meaning),
        (&Key::Draft(draft), Meaning::Draft)
    );
    assert_eq!(
        row.time,
        OccurrenceTime::Timed(local("2026-12-22T14:00"), local("2026-12-22T15:00"))
    );

    // One that is open is thrown away in its window.
    bench.fills(2, FormAct::Resume { draft });
    bench.form(2, |_| true).await;
    bench.fills(3, FormAct::Drop { draft });
    assert_eq!(bench.ends(3).await, FormEnd::IsOpen { form: 2 });
    bench.fills(2, FormAct::Close);
    assert_eq!(bench.ends(2).await, FormEnd::Kept { draft });
    assert_eq!(bench.drafts().await, 1);

    // Dropped without a window, and brought back into one.
    bench.fills(4, FormAct::Drop { draft });
    loop {
        match bench.event().await {
            CalendarEvent::FormEnded { form: 4, end } => {
                assert_eq!(end, FormEnd::Discarded);
                break;
            }
            CalendarEvent::Form { form: 4, .. } => panic!("nobody opened it"),
            _ => {}
        }
    }
    bench.has(&["stand-up"]).await;
    assert_eq!(bench.drafts().await, 0);
    bench.fills(5, FormAct::Drop { draft });
    assert_eq!(bench.ends(5).await, FormEnd::Cannot(Cannot::Gone));
    bench.fills(6, FormAct::BringBack);
    bench.form(6, |shown| shown.says.title == "Lunch").await;
    bench.has(&["stand-up", "Lunch"]).await;
    let sent = bench.sends(6, Agreed::default()).await;
    assert!(matches!(sent, Sent::As(_)));
    let view = bench
        .view(|view| {
            let lunch = view.rows.iter().find(|row| row.title == "Lunch");
            lunch.is_some_and(|row| !matches!(row.key, Key::Draft(_)))
        })
        .await;
    assert_eq!(names(&view), ["stand-up", "Lunch"], "it is there once");
    bench.stop().await;
}
