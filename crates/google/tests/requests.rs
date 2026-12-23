//! What every request has in common, and answers that are wrong on purpose.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use my_mail_google::fake::{ADDRESS, Fault};
use my_mail_google::{
    CalendarClient, ErrorKind, EventDraft, EventId, GoogleError, ServiceConfig, Tell,
};
use serde_json::{Value, json};

#[tokio::test]
async fn throttling_is_waited_out_and_then_said() {
    limited(async {
        let (google, client) = calendar().await;
        for fault in [
            Fault::throttled(0),
            Fault::status(403, "rateLimitExceeded"),
            Fault::status(403, "userRateLimitExceeded"),
            Fault::status(503, "backendError"),
        ] {
            google.fail("calendarList", 3, fault);
            client.calendars().await.unwrap();
        }
        google.fail("calendarList", 9, Fault::throttled(60));
        let error = client.calendars().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Throttled);
        assert!(error.retry_after().unwrap().as_secs() >= 59);
        // An invitation refused for its limit was not sent: it may be tried again later, with the same id.
        let (google, client) = calendar().await;
        let draft = EventDraft::new(
            "x".to_owned(),
            berlin("20261216T110000"),
            berlin("20261216T120000"),
        );
        let new = EventId::random().unwrap();
        google.fail("POST", 1, Fault::status(403, "rateLimitExceeded"));
        let error = client
            .create_event(&own(), &draft, &new, Tell::Everybody)
            .await
            .unwrap_err();
        assert_eq!(
            (error.kind(), google.event_ids(ADDRESS).len()),
            (ErrorKind::Throttled, 0)
        );
        client
            .create_event(&own(), &draft, &new, Tell::Everybody)
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn what_the_organisation_or_the_project_does_not_allow() {
    limited(async {
        let (google, client) = calendar().await;
        for (status, reason, kind) in [
            (401, "authError", ErrorKind::SignInAgain),
            (403, "domainPolicy", ErrorKind::BlockedByAdmin),
            (403, "accessNotConfigured", ErrorKind::ApiDisabled),
            (403, "insufficientPermissions", ErrorKind::PermissionMissing),
            (403, "forbidden", ErrorKind::AccessDenied),
            (404, "notFound", ErrorKind::NotFound),
        ] {
            google.fail("calendarList", 2, Fault::status(status, reason));
            assert_eq!(
                client.calendars().await.unwrap_err().kind(),
                kind,
                "{reason}"
            );
            google.take_asked();
            let _ = client.calendars().await;
        }
    })
    .await;
}

#[tokio::test]
async fn hostile_lists_end_in_an_error_and_never_in_an_empty_list() {
    limited(async {
        let (google, client) = calendar().await;
        let (people_google, people) = contacts().await;
        for body in [
            "[]".to_owned(),
            "7".to_owned(),
            "{\"items\": {}, \"connections\": {}, \"contactGroups\": 1}".to_owned(),
            "{\"nextPageToken\": 7}".to_owned(),
            "{\"nextPageToken\": \"again\"}".to_owned(),
            "[".repeat(5_000),
            String::new(),
        ] {
            let fault = || Fault::Body(body.clone());
            let shown: String = body.chars().take(30).collect();
            google.fail("GET", 4, fault());
            people_google.fail("GET", 4, fault());
            assert!(client.calendars().await.is_err(), "{shown}");
            assert!(
                client.event_round(&own(), None, None).await.is_err(),
                "{shown}"
            );
            assert!(people.contact_round(None).await.is_err(), "{shown}");
            assert!(people.groups().await.is_err(), "{shown}");
            // What is left of them.
            let (from, until) = (at("2026-12-15T00:00:00Z"), at("2026-12-16T00:00:00Z"));
            for _ in 0..4 {
                let _ = client.events_in(&own(), from, until).await;
                let _ = people.groups().await;
            }
        }
        google.fail(
            "GET",
            2,
            Fault::Body("{\"nextPageToken\": \"again\"}".to_owned()),
        );
        assert!(matches!(
            client.calendars().await,
            Err(GoogleError::EndlessList(_))
        ));
        // A round without a place to go on from is none: the next one would begin anywhere.
        google.fail("GET", 1, Fault::Body("{\"items\": []}".to_owned()));
        assert!(matches!(
            client.event_round(&own(), None, None).await,
            Err(GoogleError::UnexpectedAnswer { .. })
        ));
    })
    .await;
}

#[tokio::test]
async fn hostile_events_never_end_the_app() {
    limited(async {
        let (google, client) = calendar().await;
        let odd = |more: Value| review(&more);
        let long = "x".repeat(100_000);
        let deep = (0..100).fold(json!(1), |inner, _| json!([inner]));
        for (at, more) in [
            json!({"summary": 7, "attendees": 7, "organizer": [], "reminders": 1, "conferenceData": 1, "attachments": {}}),
            json!({"conferenceData": {}, "extendedProperties": deep}),
            json!({"summary": long, "attendees": [{"email": long}]}),
            json!({"recurrence": ["RRULE:FREQ=SECONDLY;INTERVAL=0", 7, "RRULE:"]}),
            json!({"start": {"date": "9999-12-31"}, "end": {"date": "9999-12-31"}}),
            json!({"start": {"dateTime": "-9999-01-01T00:00:00Z"}, "end": {"dateTime": "9999-12-31T23:59:59Z"}}),
            json!({"hangoutLink": "javascript:alert(1)", "htmlLink": "file:///etc/passwd", "attachments": [{"fileUrl": "javascript:1"}]}),
            json!({"recurringEventId": "x"}),
            json!({"id": "../../people", "etag": 7}),
        ]
        .into_iter()
        .enumerate()
        {
            let mut event = odd(more);
            if event.get("id").is_none() {
                event["id"] = json!(format!("odd{at}"));
            }
            google.fail("GET", 1, Fault::Body(json!({"items": [event, {"id": "good", "status": "cancelled"}], "nextSyncToken": "x"}).to_string()));
            let round = client.event_round(&own(), None, None).await.unwrap();
            assert_eq!(round.changes.len() + round.unnamed, 2, "{at}");
        }
    })
    .await;
}

#[tokio::test]
async fn an_event_without_a_version_is_not_changed_blindly() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let seen = seen(&client, "single").await;
        let mut bare = google.event(ADDRESS, "single").unwrap();
        bare.as_object_mut().unwrap().remove("etag");
        google.fail("GET", 1, Fault::Body(bare.to_string()));
        assert!(
            client
                .delete_event(&own(), &seen, Tell::Nobody)
                .await
                .is_err()
        );
        assert_eq!(count(&google, "DELETE"), 0);
    })
    .await;
}

#[tokio::test]
async fn only_https_is_spoken_outside_of_tests() {
    limited(async {
        let (google, _) = calendar().await;
        let config = ServiceConfig::calendar().at("http://calendar.example.com/".parse().unwrap());
        assert!(CalendarClient::new(config, google.tokens()).is_err());
    })
    .await;
}
