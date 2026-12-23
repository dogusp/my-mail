//! Making, changing, answering, deleting, moving and cutting events, against the fake.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use my_mail_google::fake::{ADDRESS, FakeGoogle, Fault};
use my_mail_google::{
    CalendarId, ChangeOutcome, CutOutcome, ErrorKind, EventChanges, EventDraft, EventId,
    EventRecord, GoogleError, Online, Part, Reminder, ReminderMethod, Reminders, SeriesCut,
    SeriesExceptions, Settled, Since, SinceAgreed, Tell,
};
use my_mail_ical::{Answer, Frequency, Rule};
use serde_json::{Value, json};

fn draft() -> EventDraft {
    let mut draft = EventDraft::new(
        "Retrospective".to_owned(),
        berlin("20261216T110000"),
        berlin("20261216T120000"),
    );
    draft.people = vec![person("jonas@example.com")];
    draft
}

fn titled(title: &str) -> EventChanges {
    EventChanges {
        title: Some(title.to_owned()),
        ..EventChanges::default()
    }
}

fn changed(outcome: ChangeOutcome) -> EventRecord {
    match outcome {
        ChangeOutcome::Changed(event) => *event,
        other => panic!("{other:?}"),
    }
}

fn elsewhere(outcome: ChangeOutcome) -> EventRecord {
    match outcome {
        ChangeOutcome::ChangedElsewhere(event) => *event,
        other => panic!("{other:?}"),
    }
}

fn first_of(outcome: CutOutcome) -> EventRecord {
    match outcome {
        CutOutcome::Cut { first, since } => {
            assert!(!matches!(since, Since::These(_)), "{since:?}");
            *first
        }
        other => panic!("{other:?}"),
    }
}

/// What happened besides, of a cut.
fn these(outcome: CutOutcome) -> SinceAgreed {
    match outcome {
        CutOutcome::Cut {
            since: Since::These(since),
            ..
        } => *since,
        other => panic!("{other:?}"),
    }
}

fn outdated(outcome: CutOutcome) -> (EventRecord, SeriesExceptions) {
    match outcome {
        CutOutcome::Outdated { series, exceptions } => (*series, exceptions),
        other => panic!("{other:?}"),
    }
}

fn invited(event: &Value) -> Vec<&str> {
    let people = event["attendees"].as_array().unwrap();
    people
        .iter()
        .map(|person| person["email"].as_str().unwrap_or("?"))
        .collect()
}

/// What was sent by the last request that changed something.
fn sent(google: &FakeGoogle) -> Value {
    let asked = google.asked();
    let last = asked
        .iter()
        .rev()
        .find(|asked| !asked.line.starts_with("GET"));
    last.unwrap().body.clone()
}

#[tokio::test]
async fn a_new_event_is_made_once_whatever_is_lost() {
    limited(async {
        let (google, client) = calendar().await;
        let mut draft = draft();
        draft.online = true;
        let new = EventId::random().unwrap();
        google.fail("POST calendars", 1, Fault::LostRequest);
        let error = client
            .create_event(&own(), &draft, &new, Tell::Everybody)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert_eq!(
            client.settle_new_event(&own(), &new, ZONE).await.unwrap(),
            Settled::NotDone
        );
        google.fail("POST calendars", 1, Fault::LostAnswer);
        client
            .create_event(&own(), &draft, &new, Tell::Everybody)
            .await
            .unwrap_err();
        let Settled::Done(event) = client.settle_new_event(&own(), &new, ZONE).await.unwrap()
        else {
            panic!("it is there");
        };
        assert!(matches!(event.online, Online::Link { .. }));
        // Asked for once more it is not made twice.
        let again = client
            .create_event(&own(), &draft, &new, Tell::Everybody)
            .await
            .unwrap();
        assert_eq!(again, *event);
        assert_eq!(google.event_ids(ADDRESS).len(), 1);
        google.delete_event(ADDRESS, new.as_str());
        assert_eq!(
            client.settle_new_event(&own(), &new, ZONE).await.unwrap(),
            Settled::Gone
        );
        assert_eq!(
            client
                .create_event(&own(), &draft, &new, Tell::Nobody)
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        for (tell, name) in [
            (Tell::Everybody, "all"),
            (Tell::OnlyOutside, "externalOnly"),
            (Tell::Nobody, "none"),
        ] {
            google.take_asked();
            client
                .create_event(&own(), &draft, &EventId::random().unwrap(), tell)
                .await
                .unwrap();
            assert_eq!(count(&google, &format!("sendUpdates={name}")), 1);
        }
    })
    .await;
}

#[tokio::test]
async fn an_answer_nobody_understands_is_not_a_failure() {
    limited(async {
        let (google, client) = calendar().await;
        for body in ["{}", "not json", r#"{"id": 1}"#] {
            let new = EventId::random().unwrap();
            google.fail("POST calendars", 1, Fault::Body(body.to_owned()));
            let error = client
                .create_event(&own(), &draft(), &new, Tell::Nobody)
                .await
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown, "{body}: {error:?}");
            assert!(matches!(
                client.settle_new_event(&own(), &new, ZONE).await.unwrap(),
                Settled::Done(_)
            ));
        }
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let seen = seen(&client, "single").await;
        google.fail("PATCH", 1, Fault::Body("{}".to_owned()));
        let now = changed(
            client
                .change_event(&own(), &seen, &titled("New"), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!((now.title.as_str(), count(&google, "PATCH")), ("New", 1));
    })
    .await;
}

#[tokio::test]
async fn a_change_is_never_made_from_an_old_record() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({"attendees": [{"email": "jonas@example.com"}]})));
        let old = seen(&client, "single").await;
        // Somebody else invites Mira and writes more.
        google.put_event(ADDRESS, "single", &json!({
            "attendees": [{"email": "jonas@example.com"}, {"email": "mira@example.com"}], "description": "Longer"
        }));
        let mut people = old.people.clone();
        people.push(person("tom@example.com"));
        let changes = EventChanges { people: Some(people.clone()), ..titled("Mine") };
        let now = elsewhere(client.change_event(&own(), &old, &changes, Tell::Everybody).await.unwrap());
        assert_eq!((now.people.len(), now.description.as_str()), (2, "Longer"));
        assert_eq!(count(&google, "PATCH"), 0, "nobody was uninvited");
        // On the newer one it works, and nothing else is sent.
        let mut people = now.people.clone();
        people.push(person("tom@example.com"));
        let changes = EventChanges { people: Some(people), ..EventChanges::default() };
        let done = changed(client.change_event(&own(), &now, &changes, Tell::Everybody).await.unwrap());
        assert_eq!(done.description, "Longer");
        assert_eq!(invited(&google.event(ADDRESS, "single").unwrap()), ["jonas@example.com", "mira@example.com", "tom@example.com"]);
        assert_eq!(sent(&google).as_object().unwrap().len(), 1);
        let asked = google.asked();
        assert_eq!(asked.last().unwrap().version, now.version);
        assert!(asked.last().unwrap().line.contains("conferenceDataVersion=1"));
    })
    .await;
}

#[tokio::test]
async fn a_change_in_the_last_instant_is_noticed() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(
            ADDRESS,
            "single",
            &review(&json!({"attendees": [{"email": "jonas@example.com"}]})),
        );
        let old = seen(&client, "single").await;
        // Between the look and the change: the version is another one.
        google.fail("PATCH", 1, Fault::status(412, "conditionNotMet"));
        google.put_event(
            ADDRESS,
            "single",
            &json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "accepted"}]}),
        );
        let done = changed(
            client
                .change_event(&own(), &old, &titled("New"), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            done.people[0].answer,
            Answer::Accepted,
            "an answer is no conflict, and stays"
        );
        assert_eq!(count(&google, "PATCH"), 2);
        google.fail("PATCH", 9, Fault::status(412, "conditionNotMet"));
        elsewhere(
            client
                .change_event(&own(), &done, &titled("Newer"), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(google.event(ADDRESS, "single").unwrap()["summary"], "New");
    })
    .await;
}

#[tokio::test]
async fn a_lost_answer_to_a_change_is_looked_into() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let old = seen(&client, "single").await;
        google.fail("PATCH", 1, Fault::LostAnswer);
        let done = changed(
            client
                .change_event(&own(), &old, &titled("New"), Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(
            (done.title.as_str(), count(&google, "PATCH")),
            ("New", 1),
            "nobody gets a second mail"
        );
        google.fail("PATCH", 1, Fault::LostRequest);
        changed(
            client
                .change_event(&own(), &done, &titled("Newer"), Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(count(&google, "PATCH"), 3);
        // Offline in the middle: not known, and a second call with the same record finds out.
        let old = seen(&client, "single").await;
        google.fail("PATCH", 1, Fault::LostAnswer);
        let task = client
            .change_event(&own(), &old, &titled("Last"), Tell::Everybody)
            .await;
        assert_eq!(changed(task.unwrap()).title, "Last");
        let again = changed(
            client
                .change_event(&own(), &old, &titled("Last"), Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!((again.title.as_str(), count(&google, "PATCH")), ("Last", 4));
        google.fail("PATCH", 9, Fault::LostRequest);
        let error = client
            .change_event(&own(), &again, &titled("Never"), Tell::Everybody)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        google.fail("PATCH", 1, Fault::status(403, "quotaExceeded"));
        let error = client
            .change_event(&own(), &again, &titled("Never"), Tell::Everybody)
            .await
            .unwrap_err();
        assert_eq!(
            error.kind(),
            ErrorKind::OutcomeUnknown,
            "the first fault still stands"
        );
    })
    .await;
}

#[tokio::test]
async fn somebody_nobody_can_read_stays_invited() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({"attendees": [
            {"email": "jonas@example.com"}, {"displayName": "A group"}, {"id": "7", "email": "new form"}
        ]})));
        let event = seen(&client, "single").await;
        assert_eq!((event.people.len(), event.unread_people), (1, 2));
        let changes = EventChanges { people: Some(vec![person("mira@example.com")]), ..EventChanges::default() };
        changed(client.change_event(&own(), &event, &changes, Tell::Everybody).await.unwrap());
        assert_eq!(invited(&google.event(ADDRESS, "single").unwrap()), ["?", "new form", "mira@example.com"]);
        // Google left people out: the list cannot be written.
        google.put_event(ADDRESS, "large", &review(&json!({"attendeesOmitted": true, "attendees": [{"email": ADDRESS, "self": true}]})));
        let large = seen(&client, "large").await;
        let result = client.change_event(&own(), &large, &changes, Tell::Everybody).await;
        assert!(matches!(result, Err(GoogleError::InvalidInput(_))));
        changed(client.change_event(&own(), &large, &titled("Renamed"), Tell::Everybody).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn what_is_the_users_own_is_changed_in_any_event() {
    limited(async {
        let (google, client) = calendar().await;
        let theirs = json!({"organizer": {"email": "jonas@example.com", "self": false}, "attendees": [
            {"email": ADDRESS, "self": true, "responseStatus": "needsAction"}, {"email": "mira@example.com"}]});
        google.put_event(ADDRESS, "theirs", &review(&theirs));
        let event = seen(&client, "theirs").await;
        let result = client.change_event(&own(), &event, &titled("Mine"), Tell::Nobody).await;
        assert!(matches!(result, Err(GoogleError::InvalidInput(_))));
        assert_eq!(count(&google, "PATCH"), 0);
        google.put_event(ADDRESS, "theirs", &json!({"summary": "Moved title"}));
        let reminders = Reminders { are_usual: false, own: vec![Reminder { method: ReminderMethod::Popup, minutes: 5 }] };
        let changes = EventChanges { reminders: Some(reminders), ..EventChanges::default() };
        let now = changed(client.change_event(&own(), &event, &changes, Tell::Nobody).await.unwrap());
        assert_eq!((now.title.as_str(), now.reminders.own.len()), ("Moved title", 1));
    })
    .await;
}

#[tokio::test]
async fn an_answer_changes_only_the_users_entry() {
    limited(async {
        let (google, client) = calendar().await;
        let theirs = json!({"organizer": {"email": "jonas@example.com"}, "attendees": [
            {"email": ADDRESS, "self": true, "responseStatus": "needsAction", "additionalGuests": 1}, {"email": "mira@example.com", "responseStatus": "accepted"}]});
        google.put_event(ADDRESS, "theirs", &review(&theirs));
        let event = seen(&client, "theirs").await;
        let answer = |seen: EventRecord, answer, note: &'static str| {
            let client = client.clone();
            async move { client.answer_event(&own(), &seen, answer, note, Tell::Everybody).await }
        };
        let now = changed(answer(event.clone(), Answer::Tentative, "Maybe late").await.unwrap());
        assert_eq!((now.answer, now.answer_note.as_str()), (Some(Answer::Tentative), "Maybe late"));
        assert_eq!(sent(&google), json!({"attendeesOmitted": true, "attendees": [
            {"email": ADDRESS, "self": true, "responseStatus": "tentative", "comment": "Maybe late", "additionalGuests": 1}]}));
        assert_eq!(google.event(ADDRESS, "theirs").unwrap()["attendees"][1]["responseStatus"], "accepted");
        // The same answer again is not sent.
        changed(answer(event.clone(), Answer::Tentative, "Maybe late").await.unwrap());
        assert_eq!(count(&google, "PATCH"), 1);
        // The meeting was moved: the user said yes to another time.
        google.put_event(ADDRESS, "theirs", &json!({"start": {"dateTime": "2026-12-15T13:30:00+01:00"}}));
        elsewhere(answer(event.clone(), Answer::Accepted, "").await.unwrap());
        assert_eq!(count(&google, "PATCH"), 1);
        assert!(answer(event, Answer::Delegated, "").await.is_err());
        google.put_event(ADDRESS, "group", &review(&json!({"organizer": {"email": "jonas@example.com"}, "attendees": [{"email": "all@example.com"}]})));
        let group = seen(&client, "group").await;
        assert!(matches!(answer(group, Answer::Accepted, "").await, Err(GoogleError::InvalidInput(_))));
    })
    .await;
}

#[tokio::test]
async fn deleting_is_done_once_and_not_blindly() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let event = seen(&client, "single").await;
        google.put_event(ADDRESS, "single", &json!({"description": "Do not delete"}));
        let now = elsewhere(
            client
                .delete_event(&own(), &event, Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(count(&google, "DELETE"), 0);
        google.fail("DELETE", 1, Fault::LostAnswer);
        assert_eq!(
            client
                .delete_event(&own(), &now, Tell::Everybody)
                .await
                .unwrap(),
            ChangeOutcome::Gone
        );
        assert_eq!(
            client
                .delete_event(&own(), &now, Tell::Everybody)
                .await
                .unwrap(),
            ChangeOutcome::Gone
        );
        assert_eq!(count(&google, "DELETE"), 1);
        assert_eq!(
            client.event(&own(), &id("single"), ZONE).await.unwrap(),
            None
        );
        // One meeting of a series: the others stay.
        google.put_event(
            ADDRESS,
            "weekly",
            &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY;COUNT=3"]})),
        );
        let meeting = seen(&client, "weekly_20261222T120000Z").await;
        client
            .delete_event(&own(), &meeting, Tell::Nobody)
            .await
            .unwrap();
        let found = client
            .events_in(
                &own(),
                at("2026-12-01T00:00:00Z"),
                at("2027-02-01T00:00:00Z"),
            )
            .await
            .unwrap();
        assert_eq!(found.events.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn one_meeting_and_the_whole_series_change_apart() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(
            ADDRESS,
            "weekly",
            &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY;COUNT=4"]})),
        );
        let meeting = seen(&client, "weekly_20261222T120000Z").await;
        let later = EventChanges {
            time: Some((berlin("20261222T150000"), berlin("20261222T160000"))),
            ..EventChanges::default()
        };
        let moved = changed(
            client
                .change_event(&own(), &meeting, &later, Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(moved.start, berlin("20261222T150000"));
        assert_eq!(moved.kind, meeting.kind);
        let series = seen(&client, "weekly").await;
        let exceptions = client.series_exceptions(&own(), &series).await.unwrap();
        assert_eq!(
            (
                exceptions.changed.len(),
                exceptions.left_out.len(),
                exceptions.unreadable
            ),
            (1, 0, 0)
        );
        assert!(client.series_exceptions(&own(), &meeting).await.is_err());
        let daily = EventChanges {
            rule: Some(Some(Rule::every(Frequency::Daily))),
            ..EventChanges::default()
        };
        changed(
            client
                .change_event(&own(), &series, &daily, Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            google.event(ADDRESS, "weekly").unwrap()["recurrence"],
            json!(["RRULE:FREQ=DAILY"])
        );
        assert_eq!(seen(&client, "weekly").await.start, series.start);
    })
    .await;
}

#[tokio::test]
async fn an_event_moves_to_another_calendar() {
    limited(async {
        let (google, client) = calendar().await;
        google.add_calendar("team@example.com", "Team", &json!({}));
        let team = my_mail_google::CalendarId::new("team@example.com").unwrap();
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let event = seen(&client, "single").await;
        google.fail("/move", 1, Fault::LostAnswer);
        let error = client
            .move_event(&own(), &event, &team, Tell::Nobody)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert!(matches!(
            client
                .settle_move(&own(), &event.id, &team, ZONE)
                .await
                .unwrap(),
            Settled::Done(_)
        ));
        assert_eq!(
            client
                .move_event(&own(), &event, &team, Tell::Nobody)
                .await
                .unwrap(),
            ChangeOutcome::Gone
        );
        let there = client.event(&team, &event.id, ZONE).await.unwrap().unwrap();
        google.put_event("team@example.com", "single", &json!({"summary": "New"}));
        let now = elsewhere(
            client
                .move_event(&team, &there, &own(), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            client
                .settle_move(&team, &event.id, &own(), ZONE)
                .await
                .unwrap(),
            Settled::NotDone
        );
        changed(
            client
                .move_event(&team, &now, &own(), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            client
                .settle_move(&own(), &id("nothing"), &team, ZONE)
                .await
                .unwrap(),
            Settled::Gone
        );
        google.put_event(ADDRESS, "birth", &review(&json!({"eventType": "birthday"})));
        let birthday = seen(&client, "birth").await;
        assert!(
            client
                .move_event(&own(), &birthday, &team, Tell::Nobody)
                .await
                .is_err()
        );
        assert!(
            client
                .move_event(&own(), &event, &own(), Tell::Nobody)
                .await
                .is_err()
        );
    })
    .await;
}

async fn cut(
    google: &FakeGoogle,
    client: &my_mail_google::CalendarClient<my_mail_google::fake::FakeTokens>,
) -> SeriesCut {
    google.put_event(ADDRESS, "weekly", &review(&json!({
        "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=6"], "attendees": [{"email": "jonas@example.com"}],
        "extendedProperties": {"private": {"other-app": "1"}}
    })));
    let off = seen(client, "weekly_20270105T120000Z").await;
    client
        .delete_event(&own(), &off, Tell::Nobody)
        .await
        .unwrap();
    let series = seen(client, "weekly").await;
    let exceptions = client.series_exceptions(&own(), &series).await.unwrap();
    assert_eq!(exceptions.left_out, [berlin("20270105T130000")]);
    google.take_asked();
    SeriesCut::new(series, exceptions, berlin("20261229T130000"), id("second")).unwrap()
}

async fn starts(
    client: &my_mail_google::CalendarClient<my_mail_google::fake::FakeTokens>,
) -> Vec<String> {
    let found = client
        .events_in(
            &own(),
            at("2026-12-01T00:00:00Z"),
            at("2027-03-01T00:00:00Z"),
        )
        .await
        .unwrap();
    found
        .events
        .iter()
        .map(|event| event.start.value())
        .collect()
}

const WHOLE: [&str; 5] = [
    "20261215T130000",
    "20261222T130000",
    "20261229T130000",
    "20270112T130000",
    "20270119T130000",
];

#[tokio::test]
async fn a_series_is_cut_in_two_without_a_meeting_lost_or_double() {
    limited(async {
        let (google, client) = calendar().await;
        let mut cut = cut(&google, &client).await;
        cut.following.title = "Standup, later".to_owned();
        let agreed = cut.losses();
        assert!(agreed.is_empty(), "{agreed:?}");
        let first = first_of(
            client
                .split_series(&own(), &mut cut, &agreed, Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(
            starts(&client).await,
            WHOLE,
            "what was called off is not back"
        );
        assert_eq!(first.title, "Design review");
        let second = google.event(ADDRESS, "second").unwrap();
        assert_eq!(
            (second["summary"].as_str(), invited(&second)),
            (Some("Standup, later"), vec!["jonas@example.com"])
        );
        assert_eq!(second["extendedProperties"]["private"]["other-app"], "1");
        // Once more changes nothing.
        google.take_asked();
        first_of(
            client
                .split_series(&own(), &mut cut, &agreed, Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(count(&google, "POST") + count(&google, "PATCH"), 0);
    })
    .await;
}

#[tokio::test]
async fn a_cut_goes_on_where_it_stopped() {
    limited(async {
        for (what, fault) in [
            ("POST", Fault::LostAnswer),
            ("POST", Fault::LostRequest),
            ("PATCH", Fault::LostAnswer),
            ("PATCH", Fault::LostRequest),
            ("PATCH", Fault::status(403, "forbidden")),
            ("POST", Fault::status(403, "quotaExceeded")),
            ("GET", Fault::status(403, "forbidden")),
        ] {
            let (google, client) = calendar().await;
            let mut cut = cut(&google, &client).await;
            let agreed = cut.losses();
            google.fail(what, 1, fault.clone());
            let mut result = client
                .split_series(&own(), &mut cut, &agreed, Tell::Everybody)
                .await;
            if result.is_err() {
                // As it was stored and read again.
                result = client
                    .split_series(&own(), &mut cut.clone(), &agreed, Tell::Everybody)
                    .await;
            }
            first_of(result.unwrap());
            assert_eq!(starts(&client).await, WHOLE, "{what} {fault:?}");
            assert_eq!(google.event_ids(ADDRESS).len(), 2);
        }
    })
    .await;
}

#[tokio::test]
async fn a_series_that_changed_is_not_cut_from_an_old_record() {
    limited(async {
        let (google, client) = calendar().await;
        let mut stale = cut(&google, &client).await;
        let agreed = stale.losses();
        google.put_event(
            ADDRESS,
            "weekly",
            &json!({"attendees": [{"email": "jonas@example.com"}, {"email": "mira@example.com"}]}),
        );
        outdated(
            client
                .split_series(&own(), &mut stale, &agreed, Tell::Everybody)
                .await
                .unwrap(),
        );
        assert!(stale.created.is_none());
        assert_eq!(count(&google, "POST"), 0);
    })
    .await;
}

#[tokio::test]
async fn a_first_series_that_changed_after_the_second_was_made_is_said_to_be_so() {
    limited(Box::pin(async {
        let (google, client) = calendar().await;
        let mut half = cut(&google, &client).await;
        let agreed = half.losses();
        google.fail("PATCH", 1, Fault::status(403, "forbidden"));
        client
            .split_series(&own(), &mut half, &agreed, Tell::Everybody)
            .await
            .unwrap_err();
        google.put_event(ADDRESS, "weekly", &json!({"description": "New words"}));
        let (now, exceptions) = outdated(
            client
                .split_series(&own(), &mut half, &agreed, Tell::Everybody)
                .await
                .unwrap(),
        );
        // As it says: the second one goes, and the cut is made anew.
        let created = half.created.unwrap();
        client
            .delete_event(&own(), &created, Tell::Nobody)
            .await
            .unwrap();
        let at = berlin("20261229T130000");
        let mut anew = SeriesCut::new(now, exceptions, at, id("third")).unwrap();
        let agreed = anew.losses();
        let ended = first_of(
            client
                .split_series(&own(), &mut anew, &agreed, Tell::Everybody)
                .await
                .unwrap(),
        );
        assert_eq!(ended.description, "New words");
        assert_eq!(anew.created.unwrap().description, "New words");
        assert_eq!(starts(&client).await, WHOLE);
    }))
    .await;
}

#[tokio::test]
async fn a_second_series_somebody_deleted_is_not_made_again() {
    limited(async {
        let (google, client) = calendar().await;
        let mut lost = cut(&google, &client).await;
        let agreed = lost.losses();
        google.fail("POST", 1, Fault::LostAnswer);
        client
            .split_series(&own(), &mut lost, &agreed, Tell::Everybody)
            .await
            .unwrap_err();
        google.delete_event(ADDRESS, "second");
        assert!(
            client
                .split_series(&own(), &mut lost, &agreed, Tell::Everybody)
                .await
                .is_err()
        );
        google.delete_event(ADDRESS, "weekly");
        lost.in_doubt = false;
        assert_eq!(
            client
                .split_series(&own(), &mut lost, &agreed, Tell::Everybody)
                .await
                .unwrap(),
            CutOutcome::Gone
        );
    })
    .await;
}

#[tokio::test]
async fn all_later_meetings_are_called_off() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "weekly", &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY"]})));
        let series = seen(&client, "weekly").await;
        for wrong in ["20261215T130000", "20261216T130000"] {
            assert!(client.end_series(&own(), &series, &berlin(wrong), Tell::Nobody).await.is_err());
        }
        google.fail("PATCH", 1, Fault::LostAnswer);
        changed(client.end_series(&own(), &series, &berlin("20261229T130000"), Tell::Nobody).await.unwrap());
        assert_eq!(starts(&client).await, WHOLE[..2]);
        assert_eq!(count(&google, "PATCH"), 1);
        let theirs = json!({"organizer": {"email": "jonas@example.com", "self": false}, "recurrence": ["RRULE:FREQ=WEEKLY"]});
        google.put_event(ADDRESS, "theirs", &review(&theirs));
        let theirs = seen(&client, "theirs").await;
        assert!(client.end_series(&own(), &theirs, &berlin("20261229T130000"), Tell::Nobody).await.is_err());
        let mut cut = SeriesCut::new(theirs, SeriesExceptions::default(), berlin("20261229T130000"), id("second")).unwrap();
        let agreed = cut.losses();
        assert!(client.split_series(&own(), &mut cut, &agreed, Tell::Nobody).await.is_err());
    })
    .await;
}

#[tokio::test]
async fn what_happens_between_the_question_and_the_cut_is_noticed() {
    limited(Box::pin(async {
        for is_called_off in [true, false] {
            for is_made in [false, true] {
                let (google, client) = calendar().await;
                let mut old = cut(&google, &client).await;
                let agreed = old.losses();
                if is_made {
                    // The second series is there, and the first not ended.
                    google.fail("PATCH", 1, Fault::status(403, "forbidden"));
                    client
                        .split_series(&own(), &mut old, &agreed, Tell::Nobody)
                        .await
                        .unwrap_err();
                }
                let later = seen(&client, "weekly_20270112T120000Z").await;
                if is_called_off {
                    client
                        .delete_event(&own(), &later, Tell::Nobody)
                        .await
                        .unwrap();
                } else {
                    let own_title = titled("With the customer");
                    client
                        .change_event(&own(), &later, &own_title, Tell::Nobody)
                        .await
                        .unwrap();
                }
                google.take_asked();
                let result = client
                    .split_series(&own(), &mut old, &agreed, Tell::Nobody)
                    .await;
                let (series, exceptions) = outdated(result.unwrap());
                assert_eq!(count(&google, "POST") + count(&google, "PATCH"), 0);
                assert_eq!(old.created.is_some(), is_made);
                if let Some(created) = &old.created {
                    client
                        .delete_event(&own(), created, Tell::Nobody)
                        .await
                        .unwrap();
                }
                let at = berlin("20261229T130000");
                let mut anew = SeriesCut::new(series, exceptions, at, id("third")).unwrap();
                let losses = anew.losses();
                assert_eq!(losses.changed.len(), usize::from(!is_called_off));
                if !is_called_off {
                    // What was agreed to before is not enough.
                    assert!(
                        client
                            .split_series(&own(), &mut anew, &agreed, Tell::Nobody)
                            .await
                            .is_err()
                    );
                    assert_eq!(count(&google, "POST"), 0);
                }
                first_of(
                    client
                        .split_series(&own(), &mut anew, &losses, Tell::Nobody)
                        .await
                        .unwrap(),
                );
                let starts = starts(&client).await;
                let is_there = starts.contains(&"20270112T130000".to_owned());
                assert_eq!(is_there, !is_called_off, "{starts:?}");
            }
        }
    }))
    .await;
}

#[tokio::test]
async fn a_new_answer_or_an_unreadable_meeting_stops_a_cut() {
    limited(async {
        let (google, client) = calendar().await;
        let mut old = cut(&google, &client).await;
        let agreed = old.losses();
        let answered = json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "accepted"}]});
        google.put_event(ADDRESS, "weekly", &answered);
        let result = client.split_series(&own(), &mut old, &agreed, Tell::Nobody).await;
        let (series, exceptions) = outdated(result.unwrap());
        let at = berlin("20261229T130000");
        let mut anew = SeriesCut::new(series, exceptions, at.clone(), id("third")).unwrap();
        let agreed = anew.losses();
        assert_eq!(agreed.answers.len(), 1);
        let odd = json!({"items": [{"id": "weekly_1", "status": "cancelled", "recurringEventId": "weekly", "originalStartTime": {"dateTime": "odd"}}]});
        google.fail("iCalUID", 1, Fault::Body(odd.to_string()));
        assert!(client.split_series(&own(), &mut anew, &agreed, Tell::Nobody).await.is_err());
        assert_eq!((count(&google, "POST"), anew.in_doubt), (0, false));
        // Once the second one is there, another answer is no reason to take it back, and is said.
        google.fail("PATCH", 1, Fault::status(403, "forbidden"));
        client.split_series(&own(), &mut anew, &agreed, Tell::Nobody).await.unwrap_err();
        let declined = json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "declined"}]});
        google.put_event(ADDRESS, "weekly", &declined);
        let outcome = client.split_series(&own(), &mut anew, &agreed, Tell::Nobody).await;
        let since = these(outcome.unwrap());
        assert_eq!(since.answers[0].person.answer, Answer::Declined);
    })
    .await;
}

/// Every request that changed something since the last look says once whom Google tells, and as chosen.
fn told(google: &FakeGoogle, name: &str, requests: usize) {
    let asked = google.asked();
    let writing: Vec<&str> = asked
        .iter()
        .map(|asked| asked.line.as_str())
        .filter(|line| !line.starts_with("GET"))
        .collect();
    assert_eq!(writing.len(), requests, "{writing:?}");
    for line in writing {
        assert_eq!(line.matches("sendUpdates=").count(), 1, "{line}");
        assert!(line.contains(&format!("sendUpdates={name}")), "{line}");
    }
    google.take_asked();
}

#[tokio::test]
async fn people_are_told_as_the_user_chose_whatever_is_done() {
    limited(Box::pin(async {
        for (tell, name) in [
            (Tell::Everybody, "all"),
            (Tell::OnlyOutside, "externalOnly"),
            (Tell::Nobody, "none"),
        ] {
            let (google, client) = calendar().await;
            google.add_calendar("team@example.com", "Team", &json!({}));
            let team = CalendarId::new("team@example.com").unwrap();
            let mut two = cut(&google, &client).await;
            let agreed = two.losses();
            let result = client.split_series(&own(), &mut two, &agreed, tell).await;
            let first = first_of(result.unwrap());
            told(&google, name, 2);
            let end = client.end_series(&own(), &first, &berlin("20261222T130000"), tell).await;
            changed(end.unwrap());
            told(&google, name, 1);
            let event = client.create_event(&own(), &draft(), &id("made0one"), tell).await.unwrap();
            told(&google, name, 1);
            let event = changed(client.change_event(&own(), &event, &titled("Other"), tell).await.unwrap());
            told(&google, name, 1);
            let event = changed(client.move_event(&own(), &event, &team, tell).await.unwrap());
            told(&google, name, 1);
            client.delete_event(&team, &event, tell).await.unwrap();
            told(&google, name, 1);
            let meeting = seen(&client, "second_20270112T120000Z").await;
            client.delete_event(&own(), &meeting, tell).await.unwrap();
            told(&google, name, 1);
            let invitation = json!({"organizer": {"email": "jonas@example.com"}, "attendees": [{"email": ADDRESS, "self": true}]});
            google.put_event(ADDRESS, "theirs", &review(&invitation));
            let theirs = seen(&client, "theirs").await;
            changed(client.answer_event(&own(), &theirs, Answer::Accepted, "", tell).await.unwrap());
            told(&google, name, 1);
        }
    }))
    .await;
}

#[tokio::test]
async fn a_lost_change_of_a_link_alone_is_made_again() {
    limited(async {
        let (google, client) = calendar().await;
        let link = |to: &str| format!("<a href=\"https://{to}.example/\">Join</a>");
        google.put_event(ADDRESS, "e", &review(&json!({"description": link("old")})));
        let event = seen(&client, "e").await;
        let changes = EventChanges {
            description: Some(link("new")),
            ..EventChanges::default()
        };
        google.fail("PATCH", 1, Fault::LostRequest);
        changed(
            client
                .change_event(&own(), &event, &changes, Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            google.event(ADDRESS, "e").unwrap()["description"],
            link("new")
        );
        assert_eq!(count(&google, "PATCH"), 2);
    })
    .await;
}

#[tokio::test]
async fn a_newer_link_of_somebody_else_stays() {
    limited(async {
        let (google, client) = calendar().await;
        let at = |link: &str| json!({"conferenceData": {"entryPoints": [{"entryPointType": "video", "uri": link}]}});
        let offline = EventChanges {
            online: Some(false),
            ..EventChanges::default()
        };
        google.put_event(ADDRESS, "e", &review(&at("https://meet.google.com/abc-defg-hij")));
        let old = seen(&client, "e").await;
        google.put_event(ADDRESS, "e", &at("https://zoom.us/j/1"));
        let now = elsewhere(client.change_event(&own(), &old, &offline, Tell::Nobody).await.unwrap());
        assert_eq!(count(&google, "PATCH"), 0);
        // The title alone is no reason to ask.
        changed(client.change_event(&own(), &old, &titled("Other"), Tell::Nobody).await.unwrap());
        let now = client.change_event(&own(), &now, &offline, Tell::Nobody).await.unwrap();
        let now = elsewhere(now);
        let now = changed(client.change_event(&own(), &now, &offline, Tell::Nobody).await.unwrap());
        assert_eq!(now.online, Online::No);

        // The link that was still to come is the same one.
        let request = |status: &str| json!({"createRequest": {"requestId": "r1", "status": {"statusCode": status}}});
        google.put_event(ADDRESS, "p", &review(&json!({"conferenceData": request("pending")})));
        let pending = seen(&client, "p").await;
        assert_eq!(pending.online, Online::Pending);
        let mut come = at("https://meet.google.com/abc-defg-hij");
        come["conferenceData"]["createRequest"] = request("success")["createRequest"].clone();
        let mut stored: Value = serde_json::from_str(&pending.to_stored()).unwrap();
        stored["event"]["conferenceData"] = come["conferenceData"].clone();
        let there = EventRecord::from_stored(&stored.to_string()).unwrap();
        assert!(!pending.is_held_elsewhere(&there));
        stored["event"]["conferenceData"]["createRequest"]["requestId"] = json!("r2");
        let there = EventRecord::from_stored(&stored.to_string()).unwrap();
        assert!(pending.is_held_elsewhere(&there));
    })
    .await;
}

#[tokio::test]
async fn a_rule_that_cannot_be_changed_whole_is_not_changed() {
    limited(async {
        let (google, client) = calendar().await;
        let moved = Some((berlin("20261215T150000"), berlin("20261215T160000")));
        for (lines, time) in [
            (
                json!([
                    "RRULE:FREQ=WEEKLY;COUNT=3",
                    "RDATE;TZID=Europe/Berlin:20270301T130000"
                ]),
                None,
            ),
            (
                json!([
                    "RRULE:FREQ=WEEKLY;COUNT=3",
                    "RDATE;TZID=Europe/Berlin:20270301T130000"
                ]),
                moved.clone(),
            ),
            (
                json!([
                    "RRULE:FREQ=WEEKLY;COUNT=9",
                    "X-NEW:1",
                    "EXDATE;TZID=Europe/Berlin:20261222T130000"
                ]),
                moved,
            ),
        ] {
            google.put_event(ADDRESS, "s", &review(&json!({"recurrence": lines})));
            let series = seen(&client, "s").await;
            let changes = EventChanges {
                rule: Some(Some(Rule::every(Frequency::Daily))),
                time,
                ..EventChanges::default()
            };
            let error = client
                .change_event(&own(), &series, &changes, Tell::Nobody)
                .await
                .unwrap_err();
            assert!(matches!(error, GoogleError::InvalidInput(_)), "{error}");
            assert_eq!(google.event(ADDRESS, "s").unwrap()["recurrence"], lines);
        }
        assert_eq!(count(&google, "PATCH"), 0);
    })
    .await;
}

#[tokio::test]
async fn an_invited_copy_is_not_a_moved_event() {
    limited(async {
        let (google, client) = calendar().await;
        google.add_calendar("team@example.com", "Team", &json!({}));
        let team = CalendarId::new("team@example.com").unwrap();
        google.put_event(
            ADDRESS,
            "e",
            &review(&json!({"organizer": {"email": ADDRESS, "self": true}})),
        );
        google.put_event(
            "team@example.com",
            "e",
            &review(&json!({"organizer": {"email": ADDRESS, "self": false}})),
        );
        let event = seen(&client, "e").await;
        google.fail("/move", 1, Fault::LostRequest);
        client
            .move_event(&own(), &event, &team, Tell::Nobody)
            .await
            .unwrap_err();
        let settled = client
            .settle_move(&own(), &event.id, &team, ZONE)
            .await
            .unwrap();
        assert_eq!(settled, Settled::NotDone);
    })
    .await;
}

#[tokio::test]
async fn the_second_of_two_equal_hours_stays_the_second() {
    limited(async {
        let (google, client) = calendar().await;
        let at = |time: &str| json!({"dateTime": format!("2026-10-25T{time}"), "timeZone": ZONE});
        google.put_event(
            ADDRESS,
            "e",
            &review(&json!({"start": at("02:30:00+01:00"), "end": at("03:30:00+01:00")})),
        );
        let event = seen(&client, "e").await;
        let until = |end: &str| EventChanges {
            time: Some((event.start.clone(), berlin(end))),
            ..EventChanges::default()
        };
        changed(
            client
                .change_event(&own(), &event, &until("20261025T040000"), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            sent(&google)["start"]["dateTime"],
            "2026-10-25T02:30:00+01:00"
        );
        assert_eq!(sent(&google)["end"]["dateTime"], "2026-10-25T04:00:00");
        // Its end in the same hour is the second one too; one before the start is none.
        let event = seen(&client, "e").await;
        changed(
            client
                .change_event(&own(), &event, &until("20261025T024500"), Tell::Nobody)
                .await
                .unwrap(),
        );
        assert_eq!(
            sent(&google)["end"]["dateTime"],
            "2026-10-25T02:45:00+01:00"
        );
        let event = seen(&client, "e").await;
        assert!(
            client
                .change_event(&own(), &event, &until("20261025T021500"), Tell::Nobody)
                .await
                .is_err()
        );
        // A copy is at the same moment.
        let copy = EventDraft::copy_of(&event, None).unwrap();
        let made = client
            .create_event(&own(), &copy, &id("made0c"), Tell::Nobody)
            .await
            .unwrap();
        assert_eq!(made.moments(), event.moments());
    })
    .await;
}

#[tokio::test]
async fn a_copy_of_a_series_lacks_what_was_called_off() {
    limited(async {
        let (google, client) = calendar().await;
        let two = cut(&google, &client).await;
        let copy = EventDraft::copy_of(&two.series, Some(&two.exceptions)).unwrap();
        let lines = copy.repeats.as_ref().unwrap().lines().join("|");
        assert!(
            lines.contains("COUNT=6") && lines.contains("20270105"),
            "{lines}"
        );
        assert!(copy.check().is_ok());
        let odd = SeriesExceptions {
            unreadable: 1,
            ..SeriesExceptions::default()
        };
        assert!(EventDraft::copy_of(&two.series, Some(&odd)).is_err());
        assert!(EventDraft::copy_of(&two.series, None).is_err());
        let one = seen(&client, "weekly_20270112T120000Z").await;
        assert_eq!(EventDraft::copy_of(&one, None).unwrap().repeats, None);
        google.put_event(ADDRESS, "odd", &review(&json!({"recurrence": ["X-NEW:1"]})));
        let uncounted = seen(&client, "odd").await;
        assert!(EventDraft::copy_of(&uncounted, Some(&SeriesExceptions::default())).is_err());
    })
    .await;
}

#[tokio::test]
async fn of_a_calendar_that_is_not_shared_any_more_nothing_is_known() {
    limited(Box::pin(async {
        let (google, client) = calendar().await;
        google.put_event(
            ADDRESS,
            "e",
            &review(&json!({"attendees": [{"email": ADDRESS, "self": true}]})),
        );
        google.put_event(
            ADDRESS,
            "s",
            &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY"]})),
        );
        let (event, series) = (seen(&client, "e").await, seen(&client, "s").await);
        let other = CalendarId::new("not-shared@example.com").unwrap();
        let day = berlin("20261229T130000");
        let mut two = SeriesCut::new(
            series.clone(),
            SeriesExceptions::default(),
            day.clone(),
            id("second"),
        )
        .unwrap();
        let agreed = two.losses();
        let results = [
            client.event(&other, &event.id, ZONE).await.map(drop),
            client
                .settle_new_event(&other, &event.id, ZONE)
                .await
                .map(drop),
            client
                .settle_move(&other, &id("gone"), &own(), ZONE)
                .await
                .map(drop),
            client
                .change_event(&other, &event, &titled("x"), Tell::Nobody)
                .await
                .map(drop),
            client
                .answer_event(&other, &event, Answer::Accepted, "", Tell::Nobody)
                .await
                .map(drop),
            client
                .delete_event(&other, &event, Tell::Nobody)
                .await
                .map(drop),
            client
                .move_event(&other, &event, &own(), Tell::Nobody)
                .await
                .map(drop),
            client
                .end_series(&other, &series, &day, Tell::Nobody)
                .await
                .map(drop),
            client
                .split_series(&other, &mut two, &agreed, Tell::Nobody)
                .await
                .map(drop),
        ];
        for (at, result) in results.into_iter().enumerate() {
            assert_eq!(result.unwrap_err().kind(), ErrorKind::NotFound, "{at}");
        }
        assert_eq!(
            count(&google, "GET"),
            google.asked().len(),
            "nothing was sent"
        );
        // It is there when it is read and gone when it is deleted: still Gone, once somebody looked.
        google.fail("DELETE", 1, Fault::status(404, "notFound"));
        google.take_asked();
        assert_eq!(
            client
                .delete_event(&own(), &event, Tell::Nobody)
                .await
                .unwrap(),
            ChangeOutcome::Gone
        );
        assert_eq!(count(&google, "DELETE"), 2, "the event was still there");
    }))
    .await;
}

/// A meeting of `weekly` that somebody calls off.
fn called_off(google: &FakeGoogle, day: &str) -> Value {
    let uid = google.event(ADDRESS, "weekly").unwrap()["iCalUID"].clone();
    json!({"status": "cancelled", "recurringEventId": "weekly", "iCalUID": uid,
        "originalStartTime": {"dateTime": format!("{day}T13:00:00+01:00"), "timeZone": ZONE}})
}

#[tokio::test]
async fn what_happens_in_the_last_instant_is_said_and_not_put_right() {
    limited(Box::pin(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "weekly", &review(&json!({
            "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=8"], "attendees": [{"email": "jonas@example.com"}]})));
        for (day, title) in [("20270112", "Known"), ("20270119", "Known too")] {
            let meeting = seen(&client, &format!("weekly_{day}T120000Z")).await;
            changed(client.change_event(&own(), &meeting, &titled(title), Tell::Nobody).await.unwrap());
        }
        let series = seen(&client, "weekly").await;
        let exceptions = client.series_exceptions(&own(), &series).await.unwrap();
        let mut two = SeriesCut::new(series, exceptions, berlin("20261229T130000"), id("second")).unwrap();
        let agreed = two.losses();
        google.take_asked();
        google.meanwhile("PATCH", ADDRESS, "weekly_20270105T120000Z", &called_off(&google, "2027-01-05"));
        google.meanwhile("PATCH", ADDRESS, "weekly_20270112T120000Z", &called_off(&google, "2027-01-12"));
        let declined = json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "declined"}]});
        google.meanwhile("PATCH", ADDRESS, "weekly_20270119T120000Z", &declined);
        let outcome = client.split_series(&own(), &mut two, &agreed, Tell::Everybody).await;
        let since = these(outcome.unwrap());
        assert_eq!(since.called_off, [berlin("20270105T130000")]);
        assert_eq!(since.perhaps_called_off, [berlin("20270112T130000")]);
        assert_eq!(since.changed.len(), 1);
        assert_eq!(since.changed[0].original, berlin("20270119T130000"));
        assert!(since.series.is_empty() && since.may_be_more, "Google may have taken one away");
        // One series made, one ended: nobody heard of anything else.
        assert_eq!((count(&google, "POST"), count(&google, "PATCH"), count(&google, "DELETE")), (1, 1, 0));
        // Asked again it says the same, as whoever asked may have stopped before the answer.
        google.put_event(ADDRESS, "weekly", &json!({"attendees": [{"email": "jonas@example.com", "responseStatus": "accepted"}]}));
        let again = client.split_series(&own(), &mut two, &agreed, Tell::Everybody).await.unwrap();
        let later = these(again);
        assert_eq!(later.answers.len(), 1, "an answer to the first series");
        assert_eq!(SinceAgreed { answers: Vec::new(), ..later }, since);
        assert_eq!(count(&google, "PATCH"), 1);
    }))
    .await;
}

#[tokio::test]
async fn every_attempt_to_end_the_first_series_looks_at_its_meetings_again() {
    limited(Box::pin(async {
        for fault in [Fault::LostRequest, Fault::status(412, "conditionNotMet")] {
            let (google, client) = calendar().await;
            let mut two = cut(&google, &client).await;
            let agreed = two.losses();
            google.fail("PATCH", 1, fault);
            google.meanwhile(
                "PATCH",
                ADDRESS,
                "weekly_20270112T120000Z",
                &called_off(&google, "2027-01-12"),
            );
            let outcome = client
                .split_series(&own(), &mut two, &agreed, Tell::Nobody)
                .await;
            let (_, exceptions) = outdated(outcome.unwrap());
            assert_eq!(exceptions.left_out.len(), 2);
            assert_eq!(count(&google, "PATCH"), 1, "the first series goes on");
        }
        // Changed all the time, or never known: neither is a cut.
        for (fault, is_doubt) in [
            (Fault::LostRequest, true),
            (Fault::status(412, "conditionNotMet"), false),
        ] {
            let (google, client) = calendar().await;
            let mut two = cut(&google, &client).await;
            let agreed = two.losses();
            google.fail("PATCH", 9, fault);
            let outcome = client
                .split_series(&own(), &mut two, &agreed, Tell::Nobody)
                .await;
            if is_doubt {
                assert_eq!(outcome.unwrap_err().kind(), ErrorKind::OutcomeUnknown);
            } else {
                outdated(outcome.unwrap());
            }
        }
    }))
    .await;
}

#[tokio::test]
async fn a_cut_that_cannot_be_looked_at_afterwards_is_asked_for_again() {
    limited(async {
        let (google, client) = calendar().await;
        let mut two = cut(&google, &client).await;
        let agreed = two.losses();
        let odd = json!({"items": [{"id": "weekly_1", "status": "cancelled", "recurringEventId": "weekly"}]});
        // The two looks before go well, the one after does not.
        google.fail("iCalUID", 2, Fault::Slow(std::time::Duration::ZERO));
        google.fail("iCalUID", 1, Fault::status(403, "forbidden"));
        let outcome = client.split_series(&own(), &mut two, &agreed, Tell::Nobody).await;
        outcome.unwrap_err();
        google.fail("iCalUID", 1, Fault::Body(odd.to_string()));
        let again = client.split_series(&own(), &mut two, &agreed, Tell::Nobody).await.unwrap();
        assert!(matches!(again, CutOutcome::Cut { since: Since::CannotTell, .. }), "{again:?}");
        assert_eq!(starts(&client).await, WHOLE);
    })
    .await;
}

#[tokio::test]
async fn an_answer_to_a_changed_meeting_is_noticed() {
    limited(async {
        let (google, client) = calendar().await;
        cut(&google, &client).await;
        let meeting = seen(&client, "weekly_20270112T120000Z").await;
        changed(client.change_event(&own(), &meeting, &titled("With the customer"), Tell::Nobody).await.unwrap());
        let series = seen(&client, "weekly").await;
        let exceptions = client.series_exceptions(&own(), &series).await.unwrap();
        let mut two = SeriesCut::new(series, exceptions, berlin("20261229T130000"), id("second")).unwrap();
        let agreed = two.losses();
        google.take_asked();
        google.put_event(ADDRESS, "weekly_20270112T120000Z", &json!({"attendees": [
            {"email": "jonas@example.com", "responseStatus": "accepted", "comment": "I fly in for this"}]}));
        outdated(client.split_series(&own(), &mut two, &agreed, Tell::Nobody).await.unwrap());
        assert_eq!(count(&google, "POST"), 0);
    })
    .await;
}

/// The second series is there, and the first one not ended.
async fn half_cut(
    google: &FakeGoogle,
    client: &my_mail_google::CalendarClient<my_mail_google::fake::FakeTokens>,
) -> SeriesCut {
    let mut half = cut(google, client).await;
    let agreed = half.losses();
    google.fail("PATCH", 1, Fault::status(403, "forbidden"));
    client
        .split_series(&own(), &mut half, &agreed, Tell::Nobody)
        .await
        .unwrap_err();
    half
}

#[tokio::test]
async fn what_became_of_the_first_series_itself_is_said() {
    limited(Box::pin(async {
        let meet = json!({"conferenceData": {"conferenceSolution": {"key": {"type": "hangoutsMeet"}},
            "entryPoints": [{"entryPointType": "video", "uri": "https://meet.google.com/abc-defg-hij"}]}});
        let people = json!([{"email": "jonas@example.com"}, {"email": "mira@example.com"}]);
        // As it would be ended here: the two meetings before the cut.
        let ended = json!(["RRULE:FREQ=WEEKLY;COUNT=2"]);
        for (change, parts, other) in [
            (meet, &[Part::Online][..], &[][..]),
            (json!({"recurrence": ended, "summary": "New", "attendees": people}), &[Part::Title, Part::People], &[]),
            (json!({"recurrence": ended, "newer": false}), &[Part::Other], &["newer"]),
            (json!({"recurrence": ["RRULE:FREQ=WEEKLY;COUNT=1"]}), &[Part::Rule], &[]),
        ] {
            let (google, client) = calendar().await;
            let mut half = half_cut(&google, &client).await;
            google.put_event(ADDRESS, "weekly", &change);
            let agreed = half.losses();
            let outcome = client.split_series(&own(), &mut half, &agreed, Tell::Nobody).await;
            let since = these(outcome.unwrap());
            assert_eq!((since.series.as_slice(), since.other.as_slice()), (parts, other.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>().as_slice()), "{change}");
            assert!(!since.may_be_more, "the one called off is still listed");
        }
        // Ended by somebody just as it would have been here.
        let (google, client) = calendar().await;
        let mut half = half_cut(&google, &client).await;
        google.put_event(ADDRESS, "weekly", &json!({"recurrence": ended}));
        let agreed = half.losses();
        let outcome = client.split_series(&own(), &mut half, &agreed, Tell::Nobody).await.unwrap();
        assert!(matches!(outcome, CutOutcome::Cut { since: Since::Nothing, .. }), "{outcome:?}");
    }))
    .await;
}

#[tokio::test]
async fn nothing_happened_is_said_only_where_the_look_shows_it() {
    limited(Box::pin(async {
        // One was called off before, and Google still lists it: it would have listed another one.
        let (google, client) = calendar().await;
        let mut two = cut(&google, &client).await;
        let agreed = two.losses();
        let outcome = client
            .split_series(&own(), &mut two, &agreed, Tell::Nobody)
            .await
            .unwrap();
        assert!(
            matches!(
                outcome,
                CutOutcome::Cut {
                    since: Since::Nothing,
                    ..
                }
            ),
            "{outcome:?}"
        );

        // It is listed no more.
        let (google, client) = calendar().await;
        let mut two = cut(&google, &client).await;
        let agreed = two.losses();
        google.fail("iCalUID", 2, Fault::Slow(std::time::Duration::ZERO));
        google.fail("iCalUID", 1, Fault::Body(json!({"items": []}).to_string()));
        let outcome = client
            .split_series(&own(), &mut two, &agreed, Tell::Nobody)
            .await
            .unwrap();
        assert!(
            matches!(
                outcome,
                CutOutcome::Cut {
                    since: Since::CannotTell,
                    ..
                }
            ),
            "{outcome:?}"
        );

        // There never was one: an empty list says nothing.
        let (google, client) = calendar().await;
        google.put_event(
            ADDRESS,
            "weekly",
            &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY;COUNT=6"]})),
        );
        let series = seen(&client, "weekly").await;
        let day = berlin("20261229T130000");
        let mut two =
            SeriesCut::new(series, SeriesExceptions::default(), day, id("second")).unwrap();
        let agreed = two.losses();
        let outcome = client
            .split_series(&own(), &mut two, &agreed, Tell::Nobody)
            .await
            .unwrap();
        assert!(
            matches!(
                outcome,
                CutOutcome::Cut {
                    since: Since::CannotTell,
                    ..
                }
            ),
            "{outcome:?}"
        );
    }))
    .await;
}
