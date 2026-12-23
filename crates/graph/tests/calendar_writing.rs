//! Events created, changed, cancelled and handed on, against a fake Microsoft Graph: nobody is told anything
//! twice, and nobody's change is written over.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::io::Cursor;

use common::{client, fixture, json, preferences};
use my_mail_graph::{
    AttachmentUpload, AttendeeKind, BodyContent, CalendarDate, CalendarPlace, ChangeOutcome,
    ErrorKind, EventChanges, EventDeletion, EventDraft, EventId, EventProblem, EventRecord,
    EventTime, GraphClient, GraphError, Invitee, Mailbox, NewAttachment, Place, PlaceDetails,
    Recurrence, RecurrenceEnd, RecurrencePattern, SeriesCut, SeriesRule, Settled, TransactionId,
    WallTime, Weekday,
};
use serde_json::{Value, json as value};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const EVENT: &str = "/me/events/AAkALgAAFAKEevent0101AAA=";
const SERIES: &str = "/me/events/AAkALgAAFAKEseries0100AAA=";
const EVENTS: &str = "/me/calendar/events";
const VIEW: &str = "/me/calendar/calendarView";
const MAIN: CalendarPlace = CalendarPlace::Main;

async fn answers(server: &MockServer, verb: &str, at: &str, status: u16, body: String) {
    Mock::given(method(verb))
        .and(path(format!("/v1.0{at}")))
        .respond_with(json(status, body))
        .mount(server)
        .await;
}

async fn once(server: &MockServer, verb: &str, at: &str, status: u16, body: String) {
    Mock::given(method(verb))
        .and(path(format!("/v1.0{at}")))
        .respond_with(json(status, body))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

/// The fixture with some properties changed.
fn changed(server: &MockServer, name: &str, changes: &Value) -> String {
    let mut event: Value = serde_json::from_str(&fixture(name, server)).unwrap();
    for (name, value) in changes.as_object().unwrap() {
        event[name] = value.clone();
    }
    event.to_string()
}

fn missing(server: &MockServer) -> String {
    fixture("error-item-not-found.json", server)
}

/// The requests of a kind, with their bodies.
async fn sent(server: &MockServer, verb: &str) -> Vec<Value> {
    let requests = server.received_requests().await.unwrap();
    let of_kind = |request: &&Request| request.method.as_str() == verb;
    requests
        .iter()
        .filter(of_kind)
        .map(|request| request.body_json().unwrap_or(Value::Null))
        .collect()
}

fn wall(day: u8, hour: u8) -> WallTime {
    WallTime::new((2026, 12, day), (hour, 0, 0), "Europe/Berlin").unwrap()
}

fn time(day: u8, hour: u8) -> EventTime {
    EventTime::Timed {
        start: wall(day, hour),
        end: wall(day, hour + 1),
    }
}

fn person(name: &str) -> Mailbox {
    Mailbox {
        name: name.to_owned(),
        address: format!("{name}@example.com"),
    }
}

fn invitation() -> EventDraft {
    let mut draft = EventDraft::new("Design review".to_owned(), time(15, 13));
    draft.people = vec![Invitee {
        mailbox: person("jonas"),
        kind: AttendeeKind::Required,
    }];
    draft
}

fn transaction() -> TransactionId {
    TransactionId::from_stored("FAKE-transaction-1").unwrap()
}

/// The event of a fixture, as the user saw it.
async fn known<T: my_mail_graph::AccessTokens>(client: &GraphClient<T>, at: &str) -> EventRecord {
    let id = at.rsplit('/').next().unwrap();
    client
        .whole_event(&MAIN, &EventId::from_stored(id).unwrap())
        .await
        .unwrap()
        .unwrap()
}

fn other_title() -> EventChanges {
    EventChanges {
        subject: Some("Design review, part 2".to_owned()),
        ..EventChanges::default()
    }
}

#[tokio::test]
async fn an_invitation_is_created_once_under_its_own_name() {
    let server = MockServer::start().await;
    answers(
        &server,
        "POST",
        EVENTS,
        201,
        fixture("calendar-event.json", &server),
    )
    .await;
    let record = client(&server)
        .create_event(&MAIN, &invitation(), &transaction())
        .await
        .unwrap();
    assert_eq!(record.event.subject, "Design review");
    let request = &server.received_requests().await.unwrap()[0];
    assert_eq!(
        preferences(request),
        ["IdType=\"ImmutableId\"", "outlook.timezone=\"UTC\""]
    );
    let body: Value = request.body_json().unwrap();
    assert_eq!(body["transactionId"], "FAKE-transaction-1");
    assert_eq!(body["start"]["timeZone"], "W. Europe Standard Time");
    assert_eq!(
        body["attendees"][0]["emailAddress"]["address"],
        "jonas@example.com"
    );
}

#[tokio::test]
async fn an_event_is_created_in_another_calendar_or_a_colleagues() {
    let server = MockServer::start().await;
    answers(
        &server,
        "POST",
        "/me/calendars/FAKE-c/events",
        201,
        fixture("calendar-event.json", &server),
    )
    .await;
    let theirs = "/users/priya@example.com/calendar/events";
    answers(
        &server,
        "POST",
        theirs,
        403,
        fixture("error-access-denied.json", &server),
    )
    .await;
    let client = client(&server);
    let mine = CalendarPlace::One(my_mail_graph::CalendarId::from_stored("FAKE-c").unwrap());
    client
        .create_event(&mine, &invitation(), &transaction())
        .await
        .unwrap();
    let colleague = CalendarPlace::Colleague("priya@example.com".parse().unwrap());
    let error = client
        .create_event(&colleague, &invitation(), &transaction())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}

#[tokio::test]
async fn an_invitation_is_never_sent_twice_when_its_answer_is_lost() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(json(
            503,
            fixture("error-service-unavailable.json", &server),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .create_event(&MAIN, &invitation(), &transaction())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
}

#[tokio::test]
async fn an_event_that_makes_no_sense_is_not_sent_and_a_refused_one_says_so() {
    let server = MockServer::start().await;
    answers(
        &server,
        "POST",
        EVENTS,
        400,
        fixture("error-bad-request.json", &server),
    )
    .await;
    let client = client(&server);
    let mut bad = invitation();
    bad.time = EventTime::Timed {
        start: wall(15, 13),
        end: wall(15, 12),
    };
    let error = client
        .create_event(&MAIN, &bad, &transaction())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
    assert!(server.received_requests().await.unwrap().is_empty());
    let error = client
        .create_event(&MAIN, &invitation(), &transaction())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::Rejected(_)), "{error:?}");
}

fn view(events: &[Value]) -> String {
    value!({ "value": events }).to_string()
}

fn fixture_event(server: &MockServer, name: &str, changes: &Value) -> Value {
    serde_json::from_str(&changed(server, name, changes)).unwrap()
}

#[tokio::test]
async fn a_lost_invitation_is_found_by_its_name() {
    let server = MockServer::start().await;
    let ours = value!({"transactionId": "FAKE-transaction-1"});
    let other = fixture_event(
        &server,
        "calendar-event.json",
        &value!({"id": "FAKE-other"}),
    );
    let it = fixture_event(&server, "calendar-event.json", &ours);
    once(&server, "GET", VIEW, 200, view(&[other.clone(), it])).await;
    once(
        &server,
        "GET",
        VIEW,
        200,
        view(std::slice::from_ref(&other)),
    )
    .await;
    // With an entry nobody can read, nobody can say that it is not there.
    answers(
        &server,
        "GET",
        VIEW,
        200,
        view(&[other, value!({"id": "FAKE-x"})]),
    )
    .await;
    let client = client(&server);
    let settle = || async {
        client
            .settle_new_event(&MAIN, &invitation(), &transaction())
            .await
    };
    let found = settle().await.unwrap().unwrap();
    assert_eq!(found.event.id.as_str(), "AAkALgAAFAKEevent0101AAA=");
    assert_eq!(settle().await.unwrap(), None);
    assert!(settle().await.is_err());
    let mut timeless = invitation();
    timeless.time = EventTime::Timed {
        start: wall(15, 13),
        end: wall(15, 12),
    };
    let error = client
        .settle_new_event(&MAIN, &timeless, &transaction())
        .await;
    assert!(matches!(error, Err(GraphError::InvalidInput(_))));
}

fn weekly() -> SeriesRule {
    let recurrence = Recurrence {
        pattern: RecurrencePattern::Weekly {
            days: vec![Weekday::Monday, Weekday::Wednesday],
        },
        interval: 1,
        starts: CalendarDate::new(2026, 12, 7).unwrap(),
        ends: RecurrenceEnd::After(12),
    };
    SeriesRule::new(recurrence, Weekday::Monday)
}

#[tokio::test]
async fn a_lost_series_is_found_through_one_of_its_meetings() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        VIEW,
        200,
        fixture("calendar-events-1.json", &server).replace("\"@odata.nextLink\"", "\"ignored\""),
    )
    .await;
    let ours = value!({"transactionId": "FAKE-transaction-1"});
    once(
        &server,
        "GET",
        SERIES,
        200,
        changed(&server, "calendar-series.json", &ours),
    )
    .await;
    answers(
        &server,
        "GET",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    let mut draft = EventDraft::new("Stand-up".to_owned(), time(7, 9));
    draft.rule = Some(weekly());
    let client = client(&server);
    let found = client
        .settle_new_event(&MAIN, &draft, &transaction())
        .await
        .unwrap();
    assert_eq!(
        found.unwrap().transaction.as_deref(),
        Some("FAKE-transaction-1")
    );
    let found = client
        .settle_new_event(&MAIN, &draft, &transaction())
        .await
        .unwrap();
    assert_eq!(found, None);
}

#[tokio::test]
async fn a_change_is_sent_when_only_answers_came_in_meanwhile() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let answered = value!({
        "changeKey": "FAKEnewer==",
        "attendees": [
            {"type": "required", "status": {"response": "declined"}, "emailAddress": {"name": "Jonas Weber", "address": "jonas@example.com"}},
            {"type": "optional", "status": {"response": "accepted"}, "emailAddress": {"name": "Lena Fuchs", "address": "lena@example.com"}}
        ]
    });
    answers(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &answered),
    )
    .await;
    let renamed = value!({"subject": "Design review, part 2"});
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &renamed),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let outcome = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap();
    let ChangeOutcome::Changed(now) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(now.event.subject, "Design review, part 2");
    assert_eq!(
        sent(&server, "PATCH").await,
        [value!({"subject": "Design review, part 2"})]
    );
}

#[tokio::test]
async fn what_somebody_else_changed_is_not_written_over() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let theirs = value!({"subject": "Design review, moved", "changeKey": "FAKEnewer=="});
    answers(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &theirs),
    )
    .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let outcome = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap();
    let ChangeOutcome::ChangedElsewhere(now) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(now.event.subject, "Design review, moved");
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
    // "Keep mine".
    let outcome = client
        .change_event(&MAIN, &now, &other_title())
        .await
        .unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
}

#[tokio::test]
async fn an_event_that_is_gone_is_not_changed() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(&server, "GET", EVENT, 404, missing(&server)).await;
    answers(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    answers(&server, "PATCH", EVENT, 404, missing(&server)).await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    for _ in 0..2 {
        let outcome = client
            .change_event(&MAIN, &before, &other_title())
            .await
            .unwrap();
        assert_eq!(outcome, ChangeOutcome::Gone);
    }
    assert_eq!(sent(&server, "PATCH").await.len(), 1);
}

#[tokio::test]
async fn a_change_whose_answer_is_lost_is_asked_about_and_not_repeated() {
    let server = MockServer::start().await;
    let renamed = value!({"subject": "Design review, part 2"});
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &renamed),
    )
    .await;
    answers(&server, "GET", EVENT, 404, missing(&server)).await;
    answers(
        &server,
        "PATCH",
        EVENT,
        503,
        fixture("error-service-unavailable.json", &server),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let error = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(sent(&server, "PATCH").await.len(), 1);
    let settle = || async {
        client
            .settle_change(&MAIN, &before.event.id, &other_title())
            .await
            .unwrap()
    };
    assert!(matches!(settle().await, Settled::NotDone(_)));
    assert!(matches!(settle().await, Settled::Done(_)));
    assert_eq!(settle().await, Settled::Gone);
}

#[tokio::test]
async fn a_throttled_change_was_not_made_and_can_be_asked_for_again() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    Mock::given(method("PATCH"))
        .respond_with(
            json(429, fixture("error-throttled.json", &server)).insert_header("Retry-After", "1"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let error = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Throttled);
    let paused = std::time::Instant::now();
    let outcome = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
    assert!(paused.elapsed() >= std::time::Duration::from_millis(900));
}

/// Refuses the token of the first `times` changes.
async fn refusing(times: u64) -> MockServer {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    Mock::given(method("PATCH"))
        .respond_with(json(401, fixture("error-invalid-token.json", &server)))
        .up_to_n_times(times)
        .mount(&server)
        .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    server
}

#[tokio::test]
async fn a_change_that_could_not_leave_looks_again() {
    let server = refusing(1).await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let outcome = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
    assert_eq!(sent(&server, "GET").await.len(), 3);
}

#[tokio::test]
async fn a_change_that_never_leaves_says_so() {
    let server = refusing(9).await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let error = client
        .change_event(&MAIN, &before, &other_title())
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::CheckAgain), "{error:?}");
    assert_eq!(sent(&server, "PATCH").await.len(), 3);
}

#[tokio::test]
async fn outlooks_reasons_have_a_name() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "PATCH",
        EVENT,
        400,
        fixture("error-occurrence-crossing.json", &server),
    )
    .await;
    once(
        &server,
        "PATCH",
        EVENT,
        412,
        value!({"error": {"code": "ErrorIrresolvableConflict"}}).to_string(),
    )
    .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        400,
        fixture("error-bad-request.json", &server),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let mut problems = Vec::new();
    for _ in 0..3 {
        let error = client
            .change_event(&MAIN, &before, &other_title())
            .await
            .unwrap_err();
        problems.push(error.event_problem());
    }
    assert_eq!(
        problems,
        [
            Some(EventProblem::MeetsNeighbour),
            Some(EventProblem::ChangedMeanwhile),
            None
        ]
    );
    assert_eq!(GraphError::Cancelled.event_problem(), None);
}

#[tokio::test]
async fn new_words_keep_the_way_to_join() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let bare = value!({"body": {"contentType": "html", "content": "<p>No rule here</p>"}, "bodyPreview": "No rule here"});
    answers(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &bare),
    )
    .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let client = client(&server);
    let before = known(&client, EVENT).await;
    let words = |html: &str| EventChanges {
        body: Some(BodyContent::Html(html.to_owned())),
        ..EventChanges::default()
    };
    client
        .change_event(&MAIN, &before, &words("<p>New words</p>"))
        .await
        .unwrap();
    let body = sent(&server, "PATCH").await[0]["body"]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        body.starts_with("<p>New words</p>") && !body.contains("drawings"),
        "{body}"
    );
    assert!(body.contains("https://teams.example.com/l/meetup-join/FAKE3"));
    // Nothing says where Teams' part begins: rather no change than a meeting nobody can join.
    let now = known(&client, EVENT).await;
    let error = client
        .change_event(&MAIN, &now, &words("<p>New words</p>"))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
    // Unless the new words bring it themselves.
    let whole = words("<a href=\"https://teams.example.com/l/meetup-join/FAKE3\">Join</a>");
    client.change_event(&MAIN, &now, &whole).await.unwrap();
    assert_eq!(sent(&server, "PATCH").await.len(), 2);
}

#[tokio::test]
async fn of_somebody_elses_meeting_only_ones_own_part_changes() {
    let server = MockServer::start().await;
    let theirs = value!({"isOrganizer": false, "responseStatus": {"response": "accepted"}});
    answers(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &theirs),
    )
    .await;
    answers(
        &server,
        "PATCH",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &theirs),
    )
    .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let meeting = known(&client, EVENT).await;
    let refused =
        |error: GraphError| assert!(matches!(error, GraphError::InvalidInput(_)), "{error:?}");
    refused(
        client
            .change_event(&MAIN, &meeting, &other_title())
            .await
            .unwrap_err(),
    );
    refused(
        client
            .change_event(&MAIN, &meeting, &EventChanges::default())
            .await
            .unwrap_err(),
    );
    refused(client.cancel_event(&MAIN, &meeting, "").await.unwrap_err());
    let own = EventChanges {
        reminder: Some(Some(5)),
        ..EventChanges::default()
    };
    client.change_event(&MAIN, &meeting, &own).await.unwrap();
    assert_eq!(
        sent(&server, "PATCH").await,
        [value!({"isReminderOn": true, "reminderMinutesBeforeStart": 5})]
    );
    let id = &meeting.event.id;
    let deleted = client.delete_event(&MAIN, id).await.unwrap();
    assert_eq!(deleted, EventDeletion::Deleted);
}

#[tokio::test]
async fn a_change_that_contradicts_the_series_is_not_sent() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    let client = client(&server);
    let series = known(&client, SERIES).await;
    let mut later = weekly();
    later.recurrence.starts = CalendarDate::new(2026, 12, 9).unwrap();
    let mut one = series.clone();
    one.event.kind = my_mail_graph::EventKind::Occurrence;
    let mut bare = series.clone();
    bare.is_bare = true;
    for (record, changes) in [
        // Other days, the old rule.
        (
            &series,
            EventChanges {
                time: Some(time(8, 9)),
                ..EventChanges::default()
            },
        ),
        // Another rule, the old day.
        (
            &series,
            EventChanges {
                rule: Some(Some(later)),
                ..EventChanges::default()
            },
        ),
        (
            &one,
            EventChanges {
                rule: Some(None),
                ..EventChanges::default()
            },
        ),
        (&bare, other_title()),
    ] {
        let error = client
            .change_event(&MAIN, record, &changes)
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::InvalidInput(_)));
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_meeting_with_people_is_cancelled_and_not_deleted() {
    let server = MockServer::start().await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    once(
        &server,
        "GET",
        EVENT,
        200,
        fixture("calendar-event.json", &server),
    )
    .await;
    let cancelled = value!({"isCancelled": true});
    once(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &cancelled),
    )
    .await;
    answers(&server, "GET", EVENT, 404, missing(&server)).await;
    let cancel = format!("{EVENT}/cancel");
    Mock::given(method("POST"))
        .and(path(format!("/v1.0{cancel}")))
        .respond_with(ResponseTemplate::new(202))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answers(&server, "POST", &cancel, 504, String::new()).await;
    let client = client(&server);
    let meeting = known(&client, EVENT).await;
    let kept = client.delete_event(&MAIN, &meeting.event.id).await.unwrap();
    let EventDeletion::HasPeople(meetings) = kept else {
        panic!("{kept:?}")
    };
    assert_eq!(meetings[0].event.id, meeting.event.id);
    assert_eq!(sent(&server, "DELETE").await.len(), 0);
    client
        .cancel_event(&MAIN, &meeting, "Sorry, all.")
        .await
        .unwrap();
    let error = client.cancel_event(&MAIN, &meeting, "").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(
        sent(&server, "POST").await,
        [value!({"Comment": "Sorry, all."}), value!({"Comment": ""})]
    );
    let settle = || async {
        client
            .settle_cancellation(&MAIN, &meeting.event.id)
            .await
            .unwrap()
    };
    assert!(matches!(settle().await, Settled::NotDone(_)));
    assert!(matches!(settle().await, Settled::Done(_)));
    assert_eq!(settle().await, Settled::Gone);
}

#[tokio::test]
async fn an_event_of_ones_own_is_deleted_and_may_be_gone_already() {
    let server = MockServer::start().await;
    let alone = value!({"attendees": []});
    answers(
        &server,
        "GET",
        EVENT,
        200,
        changed(&server, "calendar-event.json", &alone),
    )
    .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answers(&server, "DELETE", EVENT, 404, missing(&server)).await;
    let client = client(&server);
    let event = known(&client, EVENT).await;
    for _ in 0..2 {
        let deleted = client.delete_event(&MAIN, &event.event.id).await.unwrap();
        assert_eq!(deleted, EventDeletion::Deleted);
    }
}

#[tokio::test]
async fn an_invitation_is_handed_on() {
    let server = MockServer::start().await;
    let forward = format!("{EVENT}/forward");
    Mock::given(method("POST"))
        .and(path(format!("/v1.0{forward}")))
        .respond_with(ResponseTemplate::new(202))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answers(&server, "POST", &forward, 503, String::new()).await;
    let client = client(&server);
    let id = EventId::from_stored("AAkALgAAFAKEevent0101AAA=").unwrap();
    client
        .forward_event(&MAIN, &id, &[person("mara")], "For you")
        .await
        .unwrap();
    assert_eq!(
        sent(&server, "POST").await,
        [value!({
            "ToRecipients": [{"EmailAddress": {"address": "mara@example.com", "name": "mara"}}],
            "Comment": "For you"
        })]
    );
    let error = client
        .forward_event(&MAIN, &id, &[person("mara")], "")
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    for nobody in [
        vec![],
        vec![Mailbox {
            name: String::new(),
            address: "jonas\u{200b}@example.com".to_owned(),
        }],
    ] {
        let error = client
            .forward_event(&MAIN, &id, &nobody, "")
            .await
            .unwrap_err();
        assert!(matches!(error, GraphError::InvalidInput(_)));
    }
    assert_eq!(sent(&server, "POST").await.len(), 2);
}

fn cut_day() -> CalendarDate {
    CalendarDate::new(2026, 12, 21).unwrap()
}

#[tokio::test]
async fn a_series_is_cut_by_beginning_another_and_ending_it() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    answers(
        &server,
        "POST",
        EVENTS,
        201,
        fixture("calendar-series.json", &server),
    )
    .await;
    answers(
        &server,
        "PATCH",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    let client = client(&server);
    let series = known(&client, SERIES).await;
    let mut cut = SeriesCut::new(series, cut_day(), transaction()).unwrap();
    cut.following.subject = "Stand-up, new time".to_owned();
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
    assert!(cut.created.is_some() && !cut.in_doubt);
    let created = &sent(&server, "POST").await[0];
    assert_eq!(created["subject"], "Stand-up, new time");
    assert_eq!(created["start"]["dateTime"], "2026-12-21T09:30:00");
    assert_eq!(created["recurrence"]["range"]["numberOfOccurrences"], 8);
    assert_eq!(created["attendees"].as_array().unwrap().len(), 1);
    let ended = &sent(&server, "PATCH").await[0];
    assert_eq!(ended.as_object().unwrap().len(), 1);
    assert_eq!(ended["recurrence"]["range"]["endDate"], "2026-12-16");
    let order: Vec<_> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|request| request.method.to_string())
        .collect();
    // The first series is looked at, and again right before it is changed.
    assert_eq!(order, ["GET", "POST", "GET", "GET", "PATCH"]);
}

#[tokio::test]
async fn a_cut_that_was_interrupted_goes_on_where_it_stopped() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    once(
        &server,
        "POST",
        EVENTS,
        503,
        fixture("error-service-unavailable.json", &server),
    )
    .await;
    once(
        &server,
        "POST",
        EVENTS,
        503,
        fixture("error-service-unavailable.json", &server),
    )
    .await;
    // Not there after the first attempt; there after the second.
    once(&server, "GET", VIEW, 200, view(&[])).await;
    let ours = value!({"transactionId": "FAKE-transaction-1", "id": "FAKE-second", "type": "singleInstance"});
    answers(
        &server,
        "GET",
        VIEW,
        200,
        view(&[fixture_event(&server, "calendar-series.json", &ours)]),
    )
    .await;
    once(
        &server,
        "PATCH",
        SERIES,
        400,
        fixture("error-bad-request.json", &server),
    )
    .await;
    answers(
        &server,
        "PATCH",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    let client = client(&server);
    let mut cut = SeriesCut::new(known(&client, SERIES).await, cut_day(), transaction()).unwrap();
    for _ in 0..2 {
        let error = client.split_series(&MAIN, &mut cut).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert!(cut.in_doubt && cut.created.is_none());
    }
    // Found; ending the first one is refused, and tried again without a third series.
    assert!(client.split_series(&MAIN, &mut cut).await.is_err());
    assert_eq!(
        cut.created.as_ref().unwrap().event.id.as_str(),
        "FAKE-second"
    );
    let outcome = client.split_series(&MAIN, &mut cut).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)));
    let created = sent(&server, "POST").await;
    assert_eq!(created.len(), 2);
    assert_eq!(created[0]["transactionId"], created[1]["transactionId"]);
}

#[tokio::test]
async fn a_cut_that_is_refused_is_not_in_doubt() {
    let server = MockServer::start().await;
    answers(
        &server,
        "GET",
        SERIES,
        200,
        fixture("calendar-series.json", &server),
    )
    .await;
    answers(
        &server,
        "POST",
        EVENTS,
        400,
        fixture("error-bad-request.json", &server),
    )
    .await;
    let client = client(&server);
    let series = known(&client, SERIES).await;
    let mut cut = SeriesCut::new(series, cut_day(), transaction()).unwrap();
    assert!(client.split_series(&MAIN, &mut cut).await.is_err());
    assert!(!cut.in_doubt && cut.created.is_none());
    // A newer one that begins at the cut: nothing would be left of it.
    let mut late = cut.clone();
    late.series.rule.as_mut().unwrap().recurrence.starts = cut_day();
    let refused = client.split_series(&MAIN, &mut late).await;
    assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    cut.series.event.is_organizer = false;
    cut.series.event.response = my_mail_graph::ResponseState::Accepted;
    assert!(client.split_series(&MAIN, &mut cut).await.is_err());
    assert_eq!(sent(&server, "POST").await.len(), 1);
}

fn file(size: usize) -> NewAttachment {
    NewAttachment {
        name: "plan.pdf".to_owned(),
        media_type: Some("application/pdf".to_owned()),
        size: size as u64,
        content_id: None,
    }
}

#[tokio::test]
async fn a_small_file_is_attached_to_an_event_in_one_request() {
    let server = MockServer::start().await;
    let at = format!("{EVENT}/attachments");
    Mock::given(method("POST"))
        .and(path(format!("/v1.0{at}")))
        .and(body_partial_json(value!({
            "@odata.type": "#microsoft.graph.fileAttachment", "name": "plan.pdf", "contentBytes": "aGVsbG8="
        })))
        .respond_with(json(201, value!({"id": "FAKE-file"}).to_string()))
        .expect(1)
        .mount(&server)
        .await;
    let id = EventId::from_stored("AAkALgAAFAKEevent0101AAA=").unwrap();
    let mut upload = AttachmentUpload::for_event(id, file(5)).unwrap();
    let mut source = Cursor::new(b"hello".to_vec());
    let attached = client(&server)
        .attach(&mut upload, &mut source, |_| {}, std::future::pending())
        .await
        .unwrap();
    assert_eq!(attached.unwrap().as_str(), "FAKE-file");
    // Nobody asked whether it is a draft.
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_large_file_is_attached_to_an_event_in_ranges_without_the_token() {
    let server = MockServer::start().await;
    let session = fixture("upload-session.json", &server)
        .replace("{{upload}}", &format!("{}/upload/event", server.uri()));
    let at = format!("{EVENT}/attachments/createUploadSession");
    answers(&server, "POST", &at, 201, session).await;
    Mock::given(method("PUT"))
        .and(path("/upload/event"))
        .respond_with(json(
            200,
            value!({"nextExpectedRanges": ["2097152"]}).to_string(),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/event"))
        .respond_with(ResponseTemplate::new(201))
        .mount(&server)
        .await;
    let size = 4 * 1024 * 1024 - 7;
    let id = EventId::from_stored("AAkALgAAFAKEevent0101AAA=").unwrap();
    let mut upload = AttachmentUpload::for_event(id, file(size)).unwrap();
    let mut source = Cursor::new(vec![7_u8; size]);
    let attached = client(&server)
        .attach(&mut upload, &mut source, |_| {}, std::future::pending())
        .await
        .unwrap();
    assert_eq!(attached, None);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    for range in requests
        .iter()
        .filter(|request| request.method.as_str() == "PUT")
    {
        assert!(!range.headers.contains_key("authorization"));
    }
}

#[tokio::test]
async fn an_attachment_made_while_it_was_cancelled_is_taken_off_the_event() {
    let server = MockServer::start().await;
    let at = format!("{EVENT}/attachments");
    Mock::given(method("POST"))
        .and(path(format!("/v1.0{at}")))
        .respond_with(
            json(201, value!({"id": "FAKE-file"}).to_string())
                .set_delay(std::time::Duration::from_millis(300)),
        )
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v1.0{at}/FAKE-file")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let id = EventId::from_stored("AAkALgAAFAKEevent0101AAA=").unwrap();
    let mut upload = AttachmentUpload::for_event(id, file(5)).unwrap();
    let mut source = Cursor::new(b"hello".to_vec());
    let soon = tokio::time::sleep(std::time::Duration::from_millis(80));
    let error = client(&server)
        .attach(&mut upload, &mut source, |_| {}, soon)
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::Cancelled), "{error:?}");
}

#[tokio::test]
async fn the_files_of_an_event_are_listed_read_and_removed() {
    let server = MockServer::start().await;
    let at = format!("{EVENT}/attachments");
    let list = fixture("attachments-2.json", &server);
    answers(&server, "GET", &at, 200, list).await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{at}/FAKE-file/$value")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"hello".to_vec()))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v1.0{at}/FAKE-file")))
        .respond_with(ResponseTemplate::new(204))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    answers(
        &server,
        "DELETE",
        &format!("{at}/FAKE-file"),
        404,
        missing(&server),
    )
    .await;
    let client = client(&server);
    let id = EventId::from_stored("AAkALgAAFAKEevent0101AAA=").unwrap();
    let files = client.event_attachments(&MAIN, &id).await.unwrap();
    assert_eq!(files.len(), 2);
    let attachment = my_mail_graph::AttachmentId::from_stored("FAKE-file").unwrap();
    let mut content = Vec::new();
    let length = client
        .download_event_attachment(&MAIN, &id, &attachment, &mut content, 100, |_| {})
        .await
        .unwrap();
    assert_eq!((length, &content[..]), (5, &b"hello"[..]));
    client
        .remove_event_attachment(&id, &attachment)
        .await
        .unwrap();
    client
        .remove_event_attachment(&id, &attachment)
        .await
        .unwrap();
}

/// The event with these changes, for ever, and every change to it accepted.
async fn there(changes: &Value) -> (MockServer, String) {
    let server = MockServer::start().await;
    let event = changed(&server, "calendar-event.json", changes);
    answers(&server, "GET", EVENT, 200, event.clone()).await;
    answers(&server, "PATCH", EVENT, 200, event.clone()).await;
    (server, event)
}

fn places(places: Vec<Place>) -> EventChanges {
    EventChanges {
        places: Some(places),
        ..EventChanges::default()
    }
}

#[tokio::test]
async fn a_place_keeps_its_address_and_where_it_is() {
    let office = value!({"displayName": "Office", "locationType": "businessAddress", "uniqueId": "u",
        "locationUri": "https://example.com/office", "address": {"street": "Example Street 4"},
        "coordinates": {"latitude": 1.5, "longitude": 2.5}});
    let (server, _) = there(&value!({"locations": [office]})).await;
    let client = client(&server);
    let meeting = known(&client, EVENT).await;
    assert!(!format!("{meeting:?}").contains("Example Street"));
    let online = Place {
        name: "Online".to_owned(),
        address: None,
        is_room: false,
        details: PlaceDetails::default(),
    };
    let both = vec![meeting.places[0].clone(), online.clone()];
    client
        .change_event(&MAIN, &meeting, &places(both))
        .await
        .unwrap();
    // A place that is called something else is another place.
    let mut renamed = meeting.places[0].clone();
    renamed.name = "Workshop".to_owned();
    client
        .change_event(&MAIN, &meeting, &places(vec![renamed]))
        .await
        .unwrap();
    let copy = EventDraft::copy_of(&meeting).unwrap();
    answers(&server, "POST", EVENTS, 201, there(&value!({})).await.1).await;
    client
        .create_event(&MAIN, &copy, &transaction())
        .await
        .unwrap();
    let sent = [sent(&server, "PATCH").await, sent(&server, "POST").await].concat();
    for (body, count) in [(&sent[0], 2), (&sent[2], 1)] {
        // One place is written as "the" place.
        let one = [body["location"].clone()];
        let written = body["locations"].as_array().map_or(&one[..], Vec::as_slice);
        assert_eq!(written.len(), count);
        for name in ["displayName", "address", "coordinates", "locationUri"] {
            assert_eq!(written[0][name], office[name], "{name}");
        }
        // Read-only, and "for internal use only".
        assert!(written[0].get("locationType").is_none() && written[0].get("uniqueId").is_none());
    }
    let renamed = &sent[1]["location"];
    assert_eq!(renamed["displayName"], "Workshop");
    assert!(renamed.get("address").is_none() && renamed.get("coordinates").is_none());
}

#[tokio::test]
async fn a_place_that_cannot_be_read_is_not_lost() {
    let nameless = value!([{"displayName": "Office"}, {"displayName": "", "address": {"city": "Berlin"}},
        {"displayName": "", "locationType": "default", "address": {}, "coordinates": {}}]);
    let (server, _) = there(&value!({ "locations": nameless })).await;
    let client = client(&server);
    let meeting = known(&client, EVENT).await;
    assert_eq!((meeting.places.len(), meeting.unread_places), (1, 1));
    let refused = client.change_event(&MAIN, &meeting, &places(vec![])).await;
    assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    client
        .change_event(&MAIN, &meeting, &other_title())
        .await
        .unwrap();
    assert_eq!(sent(&server, "PATCH").await.len(), 1);
}

#[tokio::test]
async fn nobody_is_uninvited_because_they_could_not_be_read() {
    let (server, _) = there(&value!({"attendees": [
        {"type": "required", "emailAddress": {"address": "jonas@example.com"}},
        {"type": "required", "emailAddress": {"address": "le\u{200b}na@example.com"}},
        {"type": "required"}
    ]}))
    .await;
    let client = client(&server);
    let meeting = known(&client, EVENT).await;
    assert_eq!((meeting.people.len(), meeting.unread_people), (1, 2));
    let people = EventChanges {
        people: Some(invitation().people),
        ..EventChanges::default()
    };
    let refused = client.change_event(&MAIN, &meeting, &people).await;
    assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
    // Everything else can be changed, and says nothing of the people.
    client
        .change_event(&MAIN, &meeting, &other_title())
        .await
        .unwrap();
    assert!(sent(&server, "PATCH").await[0].get("attendees").is_none());
    // Only people nobody can read are people too: they would get a cancellation.
    let mut nobody = meeting.clone();
    nobody.people.clear();
    assert!(nobody.has_people());
}

#[tokio::test]
async fn a_series_with_somebody_unreadable_is_not_cut() {
    let server = MockServer::start().await;
    let odd = value!({"attendees": [{"type": "required"}]});
    let series = changed(&server, "calendar-series.json", &odd);
    answers(&server, "GET", SERIES, 200, series).await;
    let series = known(&client(&server), SERIES).await;
    assert!(SeriesCut::new(series, cut_day(), transaction()).is_none());
}

#[tokio::test]
async fn who_sees_the_people_is_the_same_after_a_cut() {
    let server = MockServer::start().await;
    let hidden = value!({"hideAttendees": true});
    let series = changed(&server, "calendar-series.json", &hidden);
    answers(&server, "GET", SERIES, 200, series.clone()).await;
    answers(&server, "POST", EVENTS, 201, series.clone()).await;
    answers(&server, "PATCH", SERIES, 200, series).await;
    let client = client(&server);
    let series = known(&client, SERIES).await;
    let mut cut = SeriesCut::new(series, cut_day(), transaction()).unwrap();
    client.split_series(&MAIN, &mut cut).await.unwrap();
    assert_eq!(sent(&server, "POST").await[0]["hideAttendees"], true);
}

#[tokio::test]
async fn a_description_that_was_never_read_is_not_written_over() {
    let (server, _) = there(&value!({})).await;
    let client = client(&server);
    let mut listed = known(&client, EVENT).await;
    let seen = listed.clone();
    listed.body = None;
    let words = EventChanges {
        body: Some(BodyContent::Text("Mine".to_owned())),
        ..EventChanges::default()
    };
    let refused = client.change_event(&MAIN, &listed, &words).await;
    assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    assert_eq!(sent(&server, "PATCH").await.len(), 0);
    assert!(EventDraft::copy_of(&listed).is_none());
    // The look before the change must bring it too.
    let silent = MockServer::start().await;
    let mut event: Value = serde_json::from_str(&fixture("calendar-event.json", &silent)).unwrap();
    event.as_object_mut().unwrap().remove("body");
    // One held online is refused for another reason.
    event["isOnlineMeeting"] = false.into();
    let mut seen = seen;
    seen.is_online = false;
    // Changed since, with another key and nothing else to see.
    event["changeKey"] = "FAKEother==".into();
    answers(&silent, "GET", EVENT, 200, event.to_string()).await;
    answers(&silent, "PATCH", EVENT, 200, event.to_string()).await;
    let refused = common::client(&silent)
        .change_event(&MAIN, &seen, &words)
        .await;
    assert!(refused.is_err());
    assert_eq!(sent(&silent, "PATCH").await.len(), 0);
    client
        .change_event(&MAIN, &listed, &other_title())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_description_whose_answer_was_lost_is_found_by_its_words() {
    let html = |text: &str| value!({"body": {"contentType": "html", "content": text}});
    let wish = EventChanges {
        body: Some(BodyContent::Text("Bring <the>\nplans & pens".to_owned())),
        ..EventChanges::default()
    };
    let there_is = "<html><head><style>p { x: y }</style></head><body><!-- <b>no</b> --><p>Bring \
                    &lt;the&gt;<br>plans&nbsp;&amp; pens</p></body></html>";
    for (now, is_done) in [
        (there_is, true),
        ("<p>What it said before</p>", false),
        ("", false),
    ] {
        let (server, _) = there(&html(now)).await;
        let client = client(&server);
        let id = known(&client, EVENT).await.event.id;
        let settled = client.settle_change(&MAIN, &id, &wish).await.unwrap();
        assert_eq!(matches!(settled, Settled::Done(_)), is_done, "{now}");
    }
}

#[tokio::test]
async fn a_meeting_of_which_little_is_said_is_not_deleted() {
    let server = MockServer::start().await;
    let bare = value!({"id": "FAKE", "type": "occurrence", "seriesMasterId": "FAKE-series",
        "start": {"dateTime": "2026-12-15T12:00:00", "timeZone": "UTC"},
        "end": {"dateTime": "2026-12-15T13:00:00", "timeZone": "UTC"}});
    answers(&server, "GET", EVENT, 200, bare.to_string()).await;
    let id = EventId::from_stored(EVENT.rsplit('/').next().unwrap()).unwrap();
    let refused = client(&server).delete_event(&MAIN, &id).await;
    assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    assert_eq!(sent(&server, "DELETE").await.len(), 0);
}

#[tokio::test]
async fn a_deletion_whose_answer_is_lost_says_so_and_can_be_asked_for_again() {
    for (status, kind) in [
        (503, ErrorKind::OutcomeUnknown),
        (429, ErrorKind::Throttled),
        (403, ErrorKind::AccessDenied),
    ] {
        let (server, _) = there(&value!({"attendees": []})).await;
        answers(&server, "DELETE", EVENT, status, String::new()).await;
        let client = client(&server);
        let id = known(&client, EVENT).await.event.id;
        let error = client.delete_event(&MAIN, &id).await.unwrap_err();
        assert_eq!(error.kind(), kind);
        assert_eq!(sent(&server, "DELETE").await.len(), 1);
    }
}

/// A series of one's own without people, whose answer leaves out which meetings differ, and its meetings.
async fn silent_series(rule: Option<Value>, meetings: &[Value]) -> MockServer {
    let server = MockServer::start().await;
    let mut alone = value!({"attendees": []});
    if let Some(rule) = rule {
        alone["recurrence"] = rule;
    }
    let series = changed(&server, "calendar-series.json", &alone);
    assert!(!series.contains("exceptionOccurrences"));
    answers(&server, "GET", SERIES, 200, series).await;
    let at = format!("{SERIES}/instances");
    let list = value!({ "value": meetings }).to_string();
    answers(&server, "GET", &at, 200, list).await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;
    server
}

fn one_of_the_series(changes: &Value) -> Value {
    let mut meeting = value!({"id": "FAKE-one", "type": "exception", "subject": "Stand-up",
        "isOrganizer": true, "attendees": [],
        "start": {"dateTime": "2026-12-14T08:30:00", "timeZone": "UTC"},
        "end": {"dateTime": "2026-12-14T08:45:00", "timeZone": "UTC"}});
    for (name, value) in changes.as_object().unwrap() {
        meeting[name] = value.clone();
    }
    meeting
}

fn series_id() -> EventId {
    EventId::from_stored(SERIES.rsplit('/').next().unwrap()).unwrap()
}

#[tokio::test]
async fn a_series_that_does_not_say_what_differs_is_deleted_when_nobody_is_in_it() {
    let endless = value!({
        "pattern": {"type": "daily", "interval": 1},
        "range": {"type": "noEnd", "startDate": "2026-12-07"}
    });
    let odd_time = value!({"id": "FAKE-odd", "end": null});
    let usual = value!({"id": "FAKE-usual", "type": "occurrence", "attendees": null});
    let meetings = [
        one_of_the_series(&value!({})),
        one_of_the_series(&odd_time),
        one_of_the_series(&usual),
    ];
    let long = value!({
        "pattern": {"type": "absoluteYearly", "interval": 1, "month": 12, "dayOfMonth": 7},
        "range": {"type": "numbered", "startDate": "2026-12-07", "numberOfOccurrences": 40}
    });
    for (rule, most) in [(None, 4), (Some(endless), 14), (Some(long), 14)] {
        let is_endless = rule.is_some();
        let server = silent_series(rule, &meetings).await;
        let client = client(&server);
        if is_endless {
            // Somebody may be in a meeting further ahead than was read.
            let unknown = client.delete_event(&MAIN, &series_id()).await.unwrap();
            assert_eq!(unknown, EventDeletion::NotKnown);
            assert_eq!(sent(&server, "DELETE").await.len(), 0);
        }
        let before = server.received_requests().await.unwrap().len();
        let id = series_id();
        let deleted = if is_endless {
            client.delete_series_anyway(&MAIN, &id).await
        } else {
            client.delete_event(&MAIN, &id).await
        };
        assert_eq!(deleted.unwrap(), EventDeletion::Deleted);
        assert_eq!(sent(&server, "DELETE").await.len(), 1);
        let requests = server.received_requests().await.unwrap().split_off(before);
        let asked: Vec<_> = requests
            .iter()
            .filter(|request| request.url.path().ends_with("/instances"))
            .collect();
        assert!(asked.len() <= most && (asked.len() > 10) == is_endless);
        // Read once; the series is looked at again right before it goes.
        let [.., look, _, last] = &requests[..] else {
            panic!("too few requests")
        };
        assert!(look.url.path().ends_with(SERIES) && last.method.as_str() == "DELETE");
    }
}

#[tokio::test]
async fn a_series_that_does_not_say_what_differs_is_kept_when_somebody_is_in_it() {
    let jonas = value!([{"type": "required", "emailAddress": {"address": "jonas@example.com"}}]);
    let invited = one_of_the_series(&value!({ "attendees": jonas }));
    let server = silent_series(None, &[invited]).await;
    let kept = client(&server).delete_event(&MAIN, &series_id()).await;
    // Every part of the span brings it here; it is named once.
    assert!(matches!(kept, Ok(EventDeletion::HasPeople(meetings)) if meetings.len() == 1));
    let anyway = client(&server)
        .delete_series_anyway(&MAIN, &series_id())
        .await;
    assert!(matches!(anyway, Ok(EventDeletion::HasPeople(_))));
    assert_eq!(sent(&server, "DELETE").await.len(), 0);

    // Nobody can say whether anybody would be told.
    for odd in [
        value!({ "attendees": null }),
        value!({"attendees": jonas, "end": null}),
    ] {
        let server = silent_series(None, &[one_of_the_series(&odd)]).await;
        let refused = client(&server).delete_event(&MAIN, &series_id()).await;
        assert!(refused.is_err(), "{odd}");
        assert_eq!(sent(&server, "DELETE").await.len(), 0);
    }
}

#[tokio::test]
async fn a_series_that_changes_while_it_is_read_through_is_not_deleted_unseen() {
    let server = MockServer::start().await;
    let times = std::sync::atomic::AtomicUsize::new(0);
    let series = changed(&server, "calendar-series.json", &value!({"attendees": []}));
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{SERIES}")))
        .respond_with(move |_: &Request| {
            let time = times.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut series: Value = serde_json::from_str(&series).unwrap();
            series["changeKey"] = format!("FAKE-{time}").into();
            json(200, series.to_string())
        })
        .mount(&server)
        .await;
    let at = format!("{SERIES}/instances");
    answers(&server, "GET", &at, 200, view(&[])).await;
    let refused = client(&server).delete_event(&MAIN, &series_id()).await;
    assert!(matches!(refused, Err(GraphError::CheckAgain)));
    assert_eq!(sent(&server, "DELETE").await.len(), 0);

    // Gone while it was read.
    let server = MockServer::start().await;
    let series = changed(&server, "calendar-series.json", &value!({"attendees": []}));
    answers(&server, "GET", SERIES, 200, series).await;
    answers(&server, "GET", &at, 404, missing(&server)).await;
    let gone = client(&server).delete_event(&MAIN, &series_id()).await;
    assert_eq!(gone.unwrap(), EventDeletion::Deleted);
}
