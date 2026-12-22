//! Meetings against a fake Microsoft Graph: invitations, answers, and the calendar.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{client, fixture, json, preferences, query};
use my_mail_graph::{
    CalendarDate, CalendarEvent, ErrorKind, EventId, EventKind, GraphError, MeetingAnswer,
    MeetingMessageKind, MeetingReply, MeetingState, MeetingTime, MessageId, RecurrenceEnd,
    RecurrencePattern, ResponseState, ShowAs, TimeSpan, Weekday, conflicts,
};
use my_mail_model::Timestamp;
use serde_json::Value;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MESSAGE: &str = "AAkALgAAFAKEmessage0001AAA=";
const EVENT: &str = "AAkALgAAFAKEevent0001AAA=";
/// 2026-12-17T00:00:00Z.
const DAY: i64 = 1_797_465_600_000;
const HOUR: i64 = 3_600_000;

fn message() -> MessageId {
    MessageId::from_stored(MESSAGE).unwrap()
}

fn event() -> EventId {
    EventId::from_stored(EVENT).unwrap()
}

fn span(start: i64, end: i64) -> TimeSpan {
    TimeSpan::new(
        Timestamp::from_unix_millis(start),
        Timestamp::from_unix_millis(end),
    )
    .unwrap()
}

fn answer(reply: MeetingReply, comment: &str, tell_organizer: bool) -> MeetingAnswer {
    MeetingAnswer {
        reply,
        comment: comment.into(),
        tell_organizer,
    }
}

#[tokio::test]
async fn an_invitation_opens_with_its_meeting() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/messages/{MESSAGE}")))
        .respond_with(json(200, fixture("meeting-request.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let invitation = client(&server)
        .meeting_message(&message())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(invitation.kind, MeetingMessageKind::Request);
    assert_eq!(invitation.event_kind, EventKind::Series);
    let two_o_clock = MeetingTime::Timed(span(DAY + 13 * HOUR, DAY + 14 * HOUR));
    assert_eq!(invitation.time(), Some(two_o_clock));
    assert_eq!(
        invitation.previous_time,
        Some(MeetingTime::Timed(span(DAY + 9 * HOUR, DAY + 10 * HOUR)))
    );
    assert_eq!(invitation.previous_location.as_deref(), Some("Room 2"));
    assert_eq!(invitation.location(), "Room 4 and online");
    assert_eq!(invitation.proposed_time, None);
    let repeats = invitation.recurrence.as_ref().unwrap();
    assert_eq!(
        repeats.pattern,
        RecurrencePattern::Weekly {
            days: vec![Weekday::Thursday]
        }
    );
    assert_eq!(repeats.interval, 2);
    assert!(
        matches!(repeats.ends, RecurrenceEnd::On(day) if day.year_month_day() == (2027, 3, 25))
    );
    let MeetingState::Open(meeting) = invitation.state() else {
        panic!("{:?}", invitation.state())
    };
    assert_eq!(meeting.id, event());
    assert_eq!(meeting.subject, "Q1 planning");
    assert_eq!(meeting.time_zone, "W. Europe Standard Time");
    assert_eq!(meeting.organizer.as_ref().unwrap().name, "Priya Raman");
    assert_eq!(meeting.response, ResponseState::None);
    assert_eq!(meeting.show_as, ShowAs::Tentative);
    assert!(meeting.asks.response_requested && meeting.asks.allows_proposals);
    assert_eq!(meeting.recurrence, invitation.recurrence);
    assert_eq!(
        meeting.join_link.as_ref().map(url::Url::as_str),
        Some("https://teams.example.com/l/meetup-join/FAKE")
    );

    let request = &server.received_requests().await.unwrap()[0];
    // As Microsoft documents it: the expansion alone.
    assert_eq!(
        query(request),
        [(
            "$expand".to_owned(),
            "microsoft.graph.eventMessage/event".to_owned()
        )]
    );
    assert_eq!(
        preferences(request),
        ["IdType=\"ImmutableId\"", "outlook.timezone=\"UTC\""]
    );
}

#[tokio::test]
async fn a_cancellation_and_a_proposal_are_told_apart() {
    for name in ["meeting-cancelled.json", "meeting-response.json"] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(200, fixture(name, &server)))
            .mount(&server)
            .await;
        let read = client(&server)
            .meeting_message(&message())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read.location().split(' ').next(), Some("Room"));
        assert!(read.time().is_some());
        if name == "meeting-cancelled.json" {
            assert_eq!(read.state(), MeetingState::Cancelled(None));
        } else {
            assert_eq!(read.kind, MeetingMessageKind::Tentative);
            assert_eq!(read.state(), MeetingState::Notice);
            assert_eq!(
                read.proposed_time,
                Some(MeetingTime::Timed(span(DAY + 37 * HOUR, DAY + 38 * HOUR)))
            );
        }
    }
}

#[tokio::test]
async fn an_event_that_is_gone_does_not_hide_its_message() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(query_param("$expand", "microsoft.graph.eventMessage/event"))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .expect(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/messages/{MESSAGE}")))
        .respond_with(json(200, fixture("meeting-cancelled.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let read = graph.meeting_message(&message()).await.unwrap().unwrap();
    assert_eq!(read.event, None);

    server.reset().await;
    Mock::given(method("GET"))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .expect(2)
        .mount(&server)
        .await;
    assert_eq!(graph.meeting_message(&message()).await.unwrap(), None);
}

#[tokio::test]
async fn an_answer_goes_to_its_event() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(202))
        .expect(3)
        .mount(&server)
        .await;
    let graph = client(&server);
    let propose = Some(span(DAY + 37 * HOUR, DAY + 38 * HOUR));
    for given in [
        answer(MeetingReply::Accept, "", true),
        answer(MeetingReply::Tentative { propose: None }, "", false),
        answer(MeetingReply::Decline { propose }, "How about Friday?", true),
    ] {
        graph.answer_meeting(&event(), &given).await.unwrap();
    }
    let requests = server.received_requests().await.unwrap();
    let sent: Vec<(String, Value)> = requests
        .iter()
        .map(|request| {
            assert_eq!(preferences(request), ["IdType=\"ImmutableId\""]);
            assert_eq!(
                common::header_values(request, "content-type"),
                ["application/json"]
            );
            (
                request.url.path().to_owned(),
                serde_json::from_slice(&request.body).unwrap(),
            )
        })
        .collect();
    let place = |action: &str| format!("/v1.0/me/events/{EVENT}/{action}");
    assert_eq!(
        sent,
        [
            (place("accept"), serde_json::json!({"sendResponse": true})),
            (
                place("tentativelyAccept"),
                serde_json::json!({"sendResponse": false})
            ),
            (
                place("decline"),
                serde_json::json!({
                    "comment": "How about Friday?",
                    "sendResponse": true,
                    "proposedNewTime": {
                        "start": {"dateTime": "2026-12-18T13:00:00", "timeZone": "UTC"},
                        "end": {"dateTime": "2026-12-18T14:00:00", "timeZone": "UTC"}
                    }
                })
            ),
        ]
    );
}

#[tokio::test]
async fn an_answer_the_organiser_gets_is_never_sent_twice_on_a_doubt() {
    // The server failed at a point it does not tell. With a mail in it, once; without, again.
    for (tell_organizer, requests) in [(true, 1), (false, 4)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(
                503,
                fixture("error-service-unavailable.json", &server),
            ))
            .expect(requests)
            .mount(&server)
            .await;
        let error = client(&server)
            .answer_meeting(&event(), &answer(MeetingReply::Accept, "", tell_organizer))
            .await
            .unwrap_err();
        assert_eq!(
            matches!(error, GraphError::OutcomeUnknown(_)),
            tell_organizer,
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn an_answer_that_is_refused_says_why() {
    for (status, body, kind) in [
        (400, "error-bad-request.json", ErrorKind::Other),
        (404, "error-item-not-found.json", ErrorKind::NotFound),
        (403, "error-access-denied.json", ErrorKind::AccessDenied),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(json(status, fixture(body, &server)))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .answer_meeting(&event(), &answer(MeetingReply::Accept, "secret", true))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), kind);
        assert!(!format!("{error} {error:?}").contains("secret"));
    }
}

/// The calendar of the fixtures: a stand-up in the middle of the invitation's hour, and a day
/// everybody is free.
async fn day_of_the_meeting(server: &MockServer) -> Vec<CalendarEvent> {
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView"))
        .and(query_param("$skip", "100"))
        .respond_with(json(200, fixture("calendar-view-2.json", server)))
        .expect(1)
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView"))
        .respond_with(json(200, fixture("calendar-view-1.json", server)))
        .expect(1)
        .mount(server)
        .await;
    client(server)
        // The end is not cut to the second before it.
        .calendar_view(span(DAY + 999, DAY + 24 * HOUR - 1))
        .await
        .unwrap()
}

#[tokio::test]
async fn the_calendar_is_read_to_the_last_page_in_order() {
    let server = MockServer::start().await;
    let events = day_of_the_meeting(&server).await;
    let titles: Vec<&str> = events.iter().map(|event| event.subject.as_str()).collect();
    assert_eq!(titles, ["Company day", "Platform stand-up"]);
    assert!(
        matches!(events[0].time, MeetingTime::AllDay { first, .. } if first.year_month_day() == (2026, 12, 17))
    );
    assert_eq!(events[0].web_link, None);
    assert_eq!(events[1].kind, EventKind::Occurrence);
    assert_eq!(events[1].response, ResponseState::Accepted);

    let requests = server.received_requests().await.unwrap();
    let asked = query(&requests[0]);
    assert_eq!(
        asked[..2],
        [
            (
                "startDateTime".to_owned(),
                "2026-12-17T00:00:00Z".to_owned()
            ),
            ("endDateTime".to_owned(), "2026-12-18T00:00:00Z".to_owned()),
        ]
    );
    assert_eq!(asked[3], ("$top".to_owned(), "100".to_owned()));
    // Microsoft: these two "don't support `$select`" here.
    assert!(!asked[2].1.contains("createdDateTime"));
    assert!(!asked[2].1.contains("lastModifiedDateTime"));
    for request in &requests {
        assert_eq!(
            preferences(request),
            ["IdType=\"ImmutableId\"", "outlook.timezone=\"UTC\""]
        );
    }
}

#[tokio::test]
async fn an_invitation_is_checked_against_the_calendar() {
    let server = MockServer::start().await;
    let events = day_of_the_meeting(&server).await;
    let hour = span(DAY + 13 * HOUR, DAY + 14 * HOUR);
    let found = conflicts(&events, hour, None, CalendarDate::utc_midnight);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject, "Platform stand-up");
    let later = span(DAY + 14 * HOUR, DAY + 15 * HOUR);
    let free = conflicts(&events, later, None, CalendarDate::utc_midnight);
    assert_eq!(free, [] as [&CalendarEvent; 0]);
}

#[tokio::test]
async fn an_event_that_cannot_be_read_never_makes_the_user_free() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(
            200,
            r#"{"value":[{"id":"e","showAs":"busy"}]}"#.into(),
        ))
        .mount(&server)
        .await;
    let error = client(&server)
        .calendar_view(span(DAY, DAY))
        .await
        .unwrap_err();
    assert!(
        matches!(error, GraphError::UnexpectedResponse { .. }),
        "{error:?}"
    );
    // A moment is asked for as a second: Graph needs an end after the start.
    let request = &server.received_requests().await.unwrap()[0];
    assert_eq!(query(request)[1].1, "2026-12-17T00:00:01Z");
}

#[tokio::test]
async fn one_event_is_read_by_its_id_and_removed() {
    let server = MockServer::start().await;
    let place = format!("/v1.0/me/events/{EVENT}");
    let mut meeting: Value =
        serde_json::from_str(&fixture("meeting-request.json", &server)).unwrap();
    let meeting = meeting["event"].take();
    Mock::given(method("GET"))
        .and(path(place.clone()))
        .respond_with(json(200, meeting.to_string()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(place))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let graph = client(&server);
    let read = graph.event(&event()).await.unwrap().unwrap();
    assert_eq!(read.id, event());
    graph.remove_event(&read).await.unwrap();
    let own = [
        CalendarEvent {
            is_organizer: true,
            ..read.clone()
        },
        CalendarEvent {
            response: ResponseState::Organizer,
            ..read.clone()
        },
    ];
    for own in &own {
        assert!(matches!(
            graph.remove_event(own).await,
            Err(GraphError::InvalidInput(_))
        ));
    }

    server.reset().await;
    Mock::given(path(format!("/v1.0/me/events/{EVENT}")))
        .respond_with(json(404, fixture("error-item-not-found.json", &server)))
        .mount(&server)
        .await;
    assert_eq!(graph.event(&event()).await.unwrap(), None);
    graph
        .remove_event(&read)
        .await
        .expect("what is gone is removed");

    server.reset().await;
    Mock::given(path(format!("/v1.0/me/events/{EVENT}")))
        .respond_with(json(403, fixture("error-access-denied.json", &server)))
        .mount(&server)
        .await;
    let error = graph.remove_event(&read).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}
