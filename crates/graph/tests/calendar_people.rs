//! Others' free times and suggested times from a fake Microsoft Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{client, fixture, json, preferences};
use my_mail_graph::{
    AttendeeKind, ErrorKind, EventProblem, GraphError, Invitee, Mailbox, MeetingWish, ShowAs,
    TimeSpan,
};
use my_mail_model::{EmailAddress, Timestamp};
use serde_json::{Value, json as value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// 2026-12-15T00:00:00Z.
const DAY_START: i64 = 1_797_292_800_000;
const HOUR: i64 = 3_600_000;

fn span(start: i64, end: i64) -> TimeSpan {
    let at = |hours: i64| Timestamp::from_unix_millis(DAY_START + hours * HOUR);
    TimeSpan::new(at(start), at(end)).unwrap()
}

fn address(text: &str) -> EmailAddress {
    text.parse().unwrap()
}

async fn schedules(answer: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1.0/me/calendar/getSchedule"))
        .respond_with(answer)
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn free_times_come_for_everybody_asked_about_in_their_order() {
    let probe = MockServer::start().await;
    let server = schedules(json(200, fixture("calendar-schedules.json", &probe))).await;
    let people = [
        address("nobody@example.com"),
        address("Jonas@example.com"),
        address("silent@example.com"),
        address("jonas@example.com"),
    ];
    let known = client(&server)
        .free_busy(&people, span(8, 17))
        .await
        .unwrap();
    assert_eq!(known.len(), 4);
    assert!(
        known
            .iter()
            .zip(&people)
            .all(|(known, asked)| known.address == *asked)
    );
    // Not found, and not answered at all: not known, which is not free.
    assert_eq!((&known[0].busy, &known[2].busy), (&None, &None));
    let busy = known[1].busy.as_ref().unwrap();
    assert_eq!(busy.len(), 1);
    assert_eq!(
        (busy[0].show_as, busy[0].time),
        (
            ShowAs::Busy,
            TimeSpan::new(
                Timestamp::from_unix_millis(DAY_START + 12 * HOUR),
                Timestamp::from_unix_millis(DAY_START + 13 * HOUR + HOUR / 2)
            )
            .unwrap()
        )
    );
    assert_eq!(known[3].busy, known[1].busy);
    let hours = known[1].hours.as_ref().unwrap();
    // UTC+1 in winter, as Microsoft's own example is to be read.
    let day = my_mail_graph::CalendarDate::new(2026, 12, 15).unwrap();
    assert_eq!(hours.on(day), Some(span(7, 16)));

    let request = &server.received_requests().await.unwrap()[0];
    assert_eq!(preferences(request), ["outlook.timezone=\"UTC\""]);
    let body: Value = request.body_json().unwrap();
    assert_eq!(
        body["schedules"],
        value!([
            "nobody@example.com",
            "Jonas@example.com",
            "silent@example.com"
        ])
    );
    assert_eq!(body["availabilityViewInterval"], 15);
}

#[tokio::test]
async fn one_address_written_in_two_ways_is_asked_about_once() {
    let busy = value!({"value": [{
        "scheduleId": "jonas@xn--mnchen-3ya.example", "availabilityView": "2",
        "scheduleItems": []
    }]});
    let server = schedules(json(200, busy.to_string())).await;
    let people = [
        address("Jonas@m\u{fc}nchen.example"),
        address("jonas@xn--mnchen-3ya.example"),
        address("jonas@munchen.example"),
    ];
    let known = client(&server)
        .free_busy(&people, span(8, 9))
        .await
        .unwrap();
    let is_known: Vec<_> = known.iter().map(|known| known.busy.is_some()).collect();
    assert_eq!(is_known, [true, true, false]);
    let request = &server.received_requests().await.unwrap()[0];
    let body: Value = request.body_json().unwrap();
    assert_eq!(
        body["schedules"],
        value!(["Jonas@m\u{fc}nchen.example", "jonas@munchen.example"])
    );
}

#[tokio::test]
async fn more_than_twenty_people_are_asked_about_in_parts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(|request: &Request| {
            let body: Value = request.body_json().unwrap();
            let schedules = body["schedules"].as_array().unwrap();
            assert!(schedules.len() <= 20);
            let answers: Vec<_> = schedules
                .iter()
                .map(|who| value!({"scheduleId": who, "availabilityView": "2"}))
                .collect();
            json(200, value!({ "value": answers }).to_string())
        })
        .expect(3)
        .mount(&server)
        .await;
    let people: Vec<_> = (0..45)
        .map(|n| address(&format!("p{n}@example.com")))
        .collect();
    let known = client(&server)
        .free_busy(&people, span(8, 9))
        .await
        .unwrap();
    assert!(
        known
            .iter()
            .all(|known| known.busy.as_ref().unwrap().len() == 1)
    );
}

#[tokio::test]
async fn what_cannot_be_asked_is_not_and_refusals_are_told_apart() {
    let too_many = value!({"error": {"code": "5006", "message": "The result set contains too many calendar entries."}});
    let server = schedules(json(400, too_many.to_string())).await;
    let client = client(&server);
    let people = [address("jonas@example.com")];
    let error = client
        .free_busy(&people, span(0, 62 * 24))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
    assert_eq!(client.free_busy(&[], span(0, 1)).await.unwrap().len(), 0);
    assert!(server.received_requests().await.unwrap().is_empty());
    let error = client
        .free_busy(&people, span(0, 61 * 24))
        .await
        .unwrap_err();
    assert_eq!(error.event_problem(), Some(EventProblem::TooManyEntries));

    let server = schedules(json(200, "{}".to_owned())).await;
    let error = common::client(&server)
        .free_busy(&people, span(0, 1))
        .await
        .unwrap_err();
    assert!(matches!(error, GraphError::UnexpectedResponse { .. }));
}

fn wish() -> MeetingWish {
    let person = |name: &str, kind| Invitee {
        mailbox: Mailbox {
            name: name.to_owned(),
            address: format!("{name}@example.com"),
        },
        kind,
    };
    MeetingWish {
        people: vec![
            person("jonas", AttendeeKind::Optional),
            person("room4", AttendeeKind::Resource),
        ],
        minutes: 45,
        within: vec![span(8, 17)],
        any_hour: false,
        without_me: false,
        most: 5,
    }
}

#[tokio::test]
async fn times_are_suggested_with_the_permission_for_it() {
    let server = MockServer::start().await;
    let at = "/v1.0/me/findMeetingTimes";
    Mock::given(method("POST"))
        .and(path(at))
        .respond_with(json(200, fixture("calendar-suggestions.json", &server)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(at))
        .respond_with(json(403, fixture("error-access-denied.json", &server)))
        .mount(&server)
        .await;
    let client = client(&server);
    let found = client.suggested_times(&wish()).await.unwrap();
    assert_eq!((found.times.len(), found.none_because), (1, None));
    assert_eq!(found.times[0].others[0].1, ShowAs::Free);
    let body: Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert_eq!(body["meetingDuration"], "PT45M");
    assert_eq!(body["timeConstraint"]["activityDomain"], "work");
    let kinds: Vec<_> = body["attendees"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["type"].clone())
        .collect();
    assert_eq!(kinds, ["required", "resource"]);
    let error = client.suggested_times(&wish()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let mut nothing = wish();
    nothing.minutes = 0;
    let error = client.suggested_times(&nothing).await.unwrap_err();
    assert!(matches!(error, GraphError::InvalidInput(_)));
}
