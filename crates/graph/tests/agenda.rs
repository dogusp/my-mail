//! The agenda's reading of the calendar, against a fake Microsoft Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{base, client};
use my_mail_graph::{ErrorKind, TimeSpan};
use my_mail_model::Timestamp;
use serde_json::json;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn week() -> TimeSpan {
    TimeSpan::new(
        Timestamp::from_unix_millis(1_797_465_600_000),
        Timestamp::from_unix_millis(1_798_070_400_000),
    )
    .unwrap()
}

fn event(id: &str, start: &str) -> serde_json::Value {
    json!({
        "id": id,
        "subject": "Stand-up",
        "start": {"dateTime": start, "timeZone": "UTC"},
        "end": {"dateTime": "2026-12-20T13:00:00", "timeZone": "UTC"},
        "attendees": [{"type": "required", "emailAddress": {"address": "a@example.com"}}]
    })
}

#[tokio::test]
async fn every_page_is_read_and_an_odd_event_hides_no_other() {
    let server = MockServer::start().await;
    let next = format!("{}/me/calendarView?$skip=50", base(&server));
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView"))
        .and(query_param("$skip", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [event("e3", "2026-12-18T10:00:00")]
        })))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView"))
        .and(query_param("$top", "50"))
        .and(query_param("startDateTime", "2026-12-17T00:00:00Z"))
        .and(query_param("endDateTime", "2026-12-24T00:00:00Z"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "value": [event("e1", "2026-12-17T10:00:00"), event("e2", "tomorrow")],
            "@odata.nextLink": next
        })))
        .expect(1)
        .mount(&server)
        .await;
    let items = client(&server).agenda(week()).await.unwrap();
    let ids: Vec<&str> = items.iter().map(|item| item.event.id.as_str()).collect();
    assert_eq!(ids, ["e1", "e3"]);
    assert_eq!(items[0].people.len(), 1);

    let asked = server.received_requests().await.unwrap();
    let select = asked[0]
        .url
        .query_pairs()
        .find(|(name, _)| name == "$select")
        .unwrap()
        .1
        .into_owned();
    for property in ["attendees", "bodyPreview", "sensitivity", "onlineMeeting"] {
        assert!(select.split(',').any(|asked| asked == property), "{select}");
    }
}

#[tokio::test]
async fn an_account_that_may_not_read_its_calendar_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "error": {"code": "ErrorAccessDenied", "message": "A made-up message."}
        })))
        .mount(&server)
        .await;
    let error = client(&server).agenda(week()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
}
