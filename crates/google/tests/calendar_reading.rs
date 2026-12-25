//! Calendars, events in a span, rounds, free times and settings, against the fake.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use my_mail_google::fake::{ADDRESS, Fault};
use my_mail_google::{
    CalendarColour, CalendarId, Cursor, ErrorKind, EventChange, EventKind, Feature, FreeBusy,
    GoogleError, Online, Role, SeriesCut,
};
use my_mail_ical::MeetingService;
use my_mail_model::EmailAddress;
use serde_json::{Value, json};

fn names(changes: &[EventChange]) -> Vec<String> {
    changes
        .iter()
        .map(|change| match change {
            EventChange::Upsert(event) => format!("+{}", event.id.as_str()),
            EventChange::Removed { id } => format!("-{}", id.as_str()),
            EventChange::LeftOut { id, .. } => format!("o{}", id.as_str()),
            EventChange::Unreadable { id } => format!("?{}", id.as_str()),
        })
        .collect()
}

#[tokio::test]
async fn calendars_come_whole_from_every_page() {
    limited(async {
        let (google, client) = calendar().await;
        google.add_calendar(
            "team@example.com",
            "Team",
            &json!({"accessRole": "reader", "dataOwner": "jonas@example.com"}),
        );
        google.add_calendar("odd@example.com", "Odd", &json!({"accessRole": 7}));
        google.pages_of(1);
        google.begin_with_empty_pages();
        let found = client.calendars().await.unwrap();
        assert_eq!((found.all.len(), found.unreadable), (2, 1));
        assert!(
            found
                .all
                .iter()
                .any(|calendar| calendar.is_primary && calendar.role == Role::Owns)
        );
        assert_eq!(count(&google, "GET users/me/calendarList"), 4);
    })
    .await;
}

#[tokio::test]
async fn the_list_is_changed_for_the_user_alone() {
    limited(async {
        let (google, client) = calendar().await;
        google.share_calendar("jonas@example.com", "Jonas");
        let jonas = CalendarId::new("jonas@example.com").unwrap();
        assert_eq!(client.calendar(&jonas).await.unwrap(), None);
        let added = client.add_calendar(&jonas).await.unwrap().unwrap();
        assert_eq!(added.role, Role::Reads);
        let nobody = CalendarId::new("nobody@example.com").unwrap();
        assert_eq!(client.add_calendar(&nobody).await.unwrap(), None);
        let colour = CalendarColour {
            ground: 0x12_3456,
            words: 0xff_ffff,
        };
        let shown = client
            .show_calendar(&jonas, Some(false), Some(colour))
            .await
            .unwrap()
            .unwrap();
        assert!(!shown.is_shown && shown.colour == Some(colour));
        assert!(
            client
                .rename_calendar(&jonas, " My\ncolleague ")
                .await
                .unwrap()
        );
        assert_eq!(
            client.calendar(&jonas).await.unwrap().unwrap().name,
            "My colleague"
        );
        assert_eq!(
            count(&google, "PATCH calendars/"),
            0,
            "his own name for it stays"
        );
        assert!(client.rename_calendar(&own(), "Me").await.unwrap());
        assert_eq!(count(&google, "PATCH calendars/"), 1);
        assert!(!client.rename_calendar(&nobody, "x").await.unwrap());
        assert!(client.rename_calendar(&jonas, " ").await.is_err());
        client.leave_calendar(&jonas).await.unwrap();
        assert_eq!(client.calendar(&jonas).await.unwrap(), None);
        client.leave_calendar(&jonas).await.unwrap();
        assert!(matches!(
            client.leave_calendar(&own()).await,
            Err(GoogleError::InvalidInput(_))
        ));
        assert_eq!(
            client
                .show_calendar(&nobody, Some(true), None)
                .await
                .unwrap(),
            None
        );
    })
    .await;
}

#[tokio::test]
async fn the_main_calendar_is_never_deleted() {
    limited(async {
        let (google, client) = calendar().await;
        let made = client.create_calendar("Holidays", ZONE).await.unwrap();
        google.add_calendar(
            "theirs@example.com",
            "Theirs",
            &json!({"dataOwner": "jonas@example.com"}),
        );
        google.add_calendar("read@example.com", "Read", &json!({"accessRole": "reader"}));
        for refused in [
            "primary",
            ADDRESS,
            "ADA@example.com",
            "theirs@example.com",
            "read@example.com",
        ] {
            let refused = CalendarId::new(refused).unwrap();
            assert!(
                matches!(
                    client.delete_calendar(&refused).await,
                    Err(GoogleError::InvalidInput(_))
                ),
                "{refused:?}"
            );
        }
        // Which one is the main one cannot be told: nothing is deleted.
        for odd in ["{}", r#"{"id": "x@example.com", "accessRole": "owner"}"#] {
            google.fail("calendarList/primary", 1, Fault::Body(odd.to_owned()));
            assert!(client.delete_calendar(&made).await.is_err());
        }
        google.fail("calendarList/primary", 1, Fault::status(404, "notFound"));
        assert!(client.delete_calendar(&made).await.is_err());
        // An answer about another calendar than the one asked for.
        let other = r#"{"id": "ada@example.com", "accessRole": "owner"}"#;
        google.fail("calendarList/made", 1, Fault::Body(other.to_owned()));
        assert!(client.delete_calendar(&made).await.is_err());
        assert_eq!(count(&google, "DELETE"), 0);
        assert!(client.delete_calendar(&made).await.unwrap());
        assert!(!client.delete_calendar(&made).await.unwrap());
        assert_eq!(count(&google, "clear"), 0);
        assert_eq!(google.calendar_ids().len(), 3);

        google.fail("POST calendars", 1, Fault::LostAnswer);
        let error = client.create_calendar("Twice", ZONE).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert_eq!(count(&google, "POST calendars"), 2);
        assert!(client.create_calendar("x", "Nowhere/Land").await.is_err());
    })
    .await;
}

#[tokio::test]
async fn a_span_has_every_meeting_that_touches_it() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        google.put_event(ADDRESS, "weekly", &review(&json!({"summary": "Standup", "recurrence": ["RRULE:FREQ=WEEKLY"]})));
        google.put_event(ADDRESS, "days0", &json!({"summary": "Fair", "start": {"date": "2026-12-14"}, "end": {"date": "2026-12-17"}}));
        google.put_event(ADDRESS, "broken", &json!({"start": {"dateTime": "soon"}, "end": {"dateTime": "later"}}));
        google.pages_of(1);
        google.begin_with_empty_pages();
        let (from, until) = (at("2026-12-15T00:00:00Z"), at("2026-12-23T00:00:00Z"));
        let found = client.events_in(&own(), from, until).await.unwrap();
        assert_eq!((found.events.len(), found.unreadable), (4, 1), "an unreadable one does not spoil the others");
        let meeting = found.events.iter().find(|event| matches!(event.kind, EventKind::Occurrence { .. })).unwrap();
        assert_eq!(meeting.kind, EventKind::Occurrence { series: id("weekly"), original: berlin("20261215T130000") });
        assert!(found.events.iter().any(|event| event.start.is_day() && event.end == berlin("20261217")));
        let words = client.find_events(&own(), "drawings", from, until).await.unwrap();
        assert_eq!(words.events.len(), 3);
        assert!(client.find_events(&own(), " ", from, until).await.is_err());
        assert_eq!(client.events_in(&own(), until, from).await.unwrap().events.len(), 0);
        let gone = CalendarId::new("gone@example.com").unwrap();
        assert_eq!(client.events_in(&gone, from, until).await.unwrap_err().kind(), ErrorKind::NotFound);
    })
    .await;
}

#[tokio::test]
async fn rounds_say_what_changed_and_only_that() {
    limited(async {
        let (google, client) = calendar().await;
        for name in ["single", "other"] {
            google.put_event(ADDRESS, name, &review(&json!({})));
        }
        google.put_event(
            ADDRESS,
            "weekly",
            &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY"]})),
        );
        google.put_event(
            ADDRESS,
            "old00",
            &json!({"start": {"date": "2020-01-01"}, "end": {"date": "2020-01-02"}}),
        );
        google.begin_with_empty_pages();
        google.pages_of(2);
        let first = client
            .event_round(&own(), None, Some(at("2026-01-01T00:00:00Z")))
            .await
            .unwrap();
        assert!(first.is_full && first.zone == ZONE && first.reminders.len() == 1);
        assert_eq!(names(&first.changes), ["+other", "+single", "+weekly"]);
        // The span must not stand beside the token.
        let next = client
            .event_round(
                &own(),
                Some(&first.cursor),
                Some(at("2026-01-01T00:00:00Z")),
            )
            .await
            .unwrap();
        assert!(!next.is_full && next.changes.is_empty());

        google.delete_event(ADDRESS, "single");
        let meeting = client
            .event(&own(), &id("weekly_20261222T120000Z"), ZONE)
            .await
            .unwrap()
            .unwrap();
        client
            .delete_event(&own(), &meeting, my_mail_google::Tell::Nobody)
            .await
            .unwrap();
        google.put_event(ADDRESS, "other", &json!({"start": {"dateTime": "soon"}}));
        let round = client
            .event_round(&own(), Some(&next.cursor), None)
            .await
            .unwrap();
        assert_eq!(
            names(&round.changes),
            ["?other", "-single", "oweekly_20261222T120000Z"]
        );
        let EventChange::LeftOut {
            series, original, ..
        } = &round.changes[2]
        else {
            panic!("a meeting that was called off");
        };
        assert_eq!(
            (series, original),
            (&id("weekly"), &berlin("20261222T130000"))
        );
        // The round goes on: one that cannot be read does not fail every one after it.
        let quiet = client
            .event_round(&own(), Some(&round.cursor), None)
            .await
            .unwrap();
        assert_eq!(quiet.changes, []);
    })
    .await;
}

#[tokio::test]
async fn an_old_cursor_asks_for_a_full_round_and_a_fault_does_not() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let first = client.event_round(&own(), None, None).await.unwrap();
        google.fail("GET calendars", 9, Fault::status(503, "backendError"));
        let error = client
            .event_round(&own(), Some(&first.cursor), None)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
        let (google, client) = calendar().await;
        let first = client.event_round(&own(), None, None).await.unwrap();
        google.expire_cursors();
        for cursor in [&first.cursor, &Cursor::new("made-up").unwrap()] {
            let error = client
                .event_round(&own(), Some(cursor), None)
                .await
                .unwrap_err();
            assert!(
                matches!(error, GoogleError::CursorExpired { .. }),
                "{error:?}"
            );
            assert_eq!(error.kind(), ErrorKind::HistoryExpired);
        }
        assert!(
            client
                .event_round(&own(), None, None)
                .await
                .unwrap()
                .is_full
        );
        // Without a cursor the same answer is another trouble.
        google.fail("GET calendars", 1, Fault::status(400, "invalid"));
        assert_eq!(
            client
                .event_round(&own(), None, None)
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::Other
        );
    })
    .await;
}

#[tokio::test]
async fn free_times_are_known_or_not() {
    limited(async {
        let (google, client) = calendar().await;
        google.share_calendar("jonas@example.com", "Jonas");
        google.put_event("jonas@example.com", "single", &review(&json!({})));
        google.put_event(
            "jonas@example.com",
            "free0",
            &review(&json!({"transparency": "transparent"})),
        );
        let mut people: Vec<EmailAddress> = (0..60)
            .map(|at| format!("p{at}@example.com").parse().unwrap())
            .collect();
        people.push("JONAS@example.com".parse().unwrap());
        people.push("jonas@example.com".parse().unwrap());
        let (from, until) = (at("2026-12-15T00:00:00Z"), at("2026-12-16T00:00:00Z"));
        let found = client.free_busy(&people, from, until).await.unwrap();
        assert_eq!(found.len(), 62);
        assert!(
            found[..61]
                .iter()
                .all(|person| *person == FreeBusy::NotKnown)
        );
        let FreeBusy::Known(busy) = &found[61] else {
            panic!("shared");
        };
        assert_eq!((busy.len(), busy[0].start), (1, at("2026-12-15T12:00:00Z")));
        assert_eq!(count(&google, "POST freeBusy"), 2);
        assert!(client.free_busy(&people, until, from).await.is_err());
        // Google may write the address its own way.
        let answer = json!({"calendars": {"jonas@xn--mnchen-3ya.example": {"busy": []}}});
        google.fail("POST freeBusy", 1, Fault::Body(answer.to_string()));
        let people = ["Jonas@m\u{fc}nchen.example", "jonas@munchen.example"];
        let people = people.map(|one| one.parse::<EmailAddress>().unwrap());
        assert_eq!(
            client.free_busy(&people, from, until).await.unwrap(),
            [FreeBusy::Known(vec![]), FreeBusy::NotKnown]
        );
        assert_eq!(client.free_busy(&[], from, until).await.unwrap(), []);
    })
    .await;
}

#[tokio::test]
async fn settings_are_read() {
    limited(async {
        let (google, client) = calendar().await;
        let settings = client.settings().await.unwrap();
        assert_eq!(settings.zone.as_deref(), Some(ZONE));
        assert_eq!(settings.week_start, Some(jiff::civil::Weekday::Monday));
        assert_eq!((settings.event_minutes, settings.working_hours), (Some(30), None));
        google.describe_calendar(ADDRESS, &json!({"workingHours": {"workingHoursEnabled": true, "availableTimes": [
            {"dayOfWeek": "monday", "periodStart": 540, "periodEnd": 1020}, {"dayOfWeek": "someday"},
            {"dayOfWeek": "friday", "periodStart": 900, "periodEnd": 800}
        ]}}));
        let hours = client.settings().await.unwrap().working_hours.unwrap();
        assert_eq!((hours.len(), hours[0].from, hours[0].until), (1, 540, 1_020));
    })
    .await;
}

#[tokio::test]
async fn every_feature_works_with_its_own_permissions_and_not_without() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        let (from, until) = (at("2026-12-15T00:00:00Z"), at("2026-12-16T00:00:00Z"));
        let grant = |feature: Feature| {
            let scopes: Vec<&str> = feature
                .scopes()
                .iter()
                .map(my_mail_gmail::sign_in::scope::Scope::as_str)
                .collect();
            google.grant(&scopes);
        };
        grant(Feature::Calendar);
        client.calendars().await.unwrap();
        client.event_round(&own(), None, None).await.unwrap();
        client.events_in(&own(), from, until).await.unwrap();
        let missing = client
            .free_busy(&[ADDRESS.parse().unwrap()], from, until)
            .await
            .unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::PermissionMissing);
        assert_eq!(
            missing.to_string().split(" (").next(),
            Some("the sign-in did not include the permission for Google Calendar")
        );
        assert_eq!(
            client.settings().await.unwrap_err().kind(),
            ErrorKind::PermissionMissing
        );
        assert_eq!(
            client.add_calendar(&own()).await.unwrap_err().kind(),
            ErrorKind::PermissionMissing
        );
        assert_eq!(
            client.create_calendar("x", ZONE).await.unwrap_err().kind(),
            ErrorKind::PermissionMissing
        );
        grant(Feature::FreeTimes);
        client
            .free_busy(&[ADDRESS.parse().unwrap()], from, until)
            .await
            .unwrap();
        grant(Feature::CalendarSettings);
        client.settings().await.unwrap();
        grant(Feature::CalendarList);
        client
            .show_calendar(&own(), Some(true), None)
            .await
            .unwrap();
        grant(Feature::OwnCalendars);
        client.create_calendar("x", ZONE).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn what_cannot_be_read_is_counted_and_never_taken_for_nothing() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "weekly", &review(&json!({"recurrence": ["RRULE:FREQ=WEEKLY"]})));
        let series = seen(&client, "weekly").await;
        let off = |id: &str, of: &str, original: Value| json!({"id": id, "status": "cancelled", "recurringEventId": of, "originalStartTime": original});
        let odd = json!({"dateTime": "odd"});
        let items = json!([
            7, {"summary": "no id"},
            off("weekly_1", "weekly", odd.clone()),
            {"id": "weekly_2", "status": "cancelled", "recurringEventId": "weekly"},
            {"id": "weekly_3", "recurringEventId": "weekly", "start": odd, "end": odd},
            off("weekly_4", "weekly", json!({"dateTime": "2026-12-22T13:00:00+01:00", "timeZone": ZONE})),
            {"id": "other", "status": "cancelled"}
        ]);
        let page = json!({"items": items, "nextSyncToken": "x", "timeZone": ZONE}).to_string();
        google.fail("GET", 1, Fault::Body(page.clone()));
        let round = client.event_round(&own(), None, None).await.unwrap();
        assert_eq!(round.unnamed, 2);
        assert_eq!(names(&round.changes), ["?weekly_1", "?weekly_2", "?weekly_3", "oweekly_4", "-other"]);
        google.fail("iCalUID", 1, Fault::Body(page));
        let exceptions = client.series_exceptions(&own(), &series).await.unwrap();
        assert_eq!((exceptions.unreadable, exceptions.left_out.len()), (5, 1));
        assert_eq!(SeriesCut::new(series, exceptions, berlin("20261229T130000"), id("second")), None);
    })
    .await;
}

#[tokio::test]
async fn links_are_what_they_seem_or_none() {
    limited(async {
        let (google, client) = calendar().await;
        for (link, expected) in [
            ("https://meet.google.com/abc-defg-hij", Some(Some(MeetingService::GoogleMeet))),
            ("https://us02web.zoom.us/j/123", Some(Some(MeetingService::Zoom))),
            // Somebody's own server, or somebody who calls it "Google Meet".
            ("https://meet.google.com.evil.example/abc-defg-hij", Some(None)),
            ("https://meet.google.com/linkredirect?dest=https://evil.example", Some(None)),
            ("https://meet.google.com@evil.example/x", None),
            ("https://user:pw@evil.example/", None),
            ("https://127.0.0.1/", None),
            ("https://[::1]/", None),
            ("https://localhost/", None),
            ("https://evil.example:8443/", None),
            ("http://meet.google.com/abc-defg-hij", None),
            ("javascript:alert(1)", None),
        ] {
            google.put_event(ADDRESS, "e", &review(&json!({
                "attachments": [{"fileUrl": link, "title": "Plan"}],
                "htmlLink": link,
                "conferenceData": {"conferenceSolution": {"name": "Google Meet"}, "entryPoints": [{"entryPointType": "video", "uri": link}]}
            })));
            let event = seen(&client, "e").await;
            let found = match &event.online {
                Online::Link { service, .. } => Some(*service),
                Online::Failed => None,
                other => panic!("{link}: {other:?}"),
            };
            assert_eq!(found, expected, "{link}");
            assert_eq!((event.files.len(), event.files[0].url.is_some()), (1, expected.is_some()), "{link}");
            assert_eq!(event.page, None, "{link}");
        }
        for page in ["https://www.google.com/calendar/event?eid=1", "https://calendar.google.com/calendar/event?eid=1"] {
            google.put_event(ADDRESS, "e", &json!({"htmlLink": page}));
            assert_eq!(seen(&client, "e").await.page.as_deref(), Some(page));
        }
        // One of a service known here goes before any other.
        let points = json!([{"entryPointType": "video", "uri": "https://own.example/1"}, {"entryPointType": "video", "uri": "https://zoom.us/j/1"}]);
        google.put_event(ADDRESS, "e", &json!({"conferenceData": {"entryPoints": points}}));
        let Online::Link { url, .. } = seen(&client, "e").await.online else {
            panic!("a link");
        };
        assert_eq!(url, "https://zoom.us/j/1");
    })
    .await;
}

#[tokio::test]
async fn an_event_is_found_by_the_name_everybody_has_for_it() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        google.put_event(ADDRESS, "other", &review(&json!({})));
        google.pages_of(1);
        google.begin_with_empty_pages();
        let found = client.events_with_uid(&own(), "single@google.com").await;
        assert_eq!(names(&found.unwrap()), ["+single"]);
        let found = client.events_with_uid(&own(), "nobody@google.com").await;
        assert_eq!(found.unwrap(), []);

        // Others are left out. A meeting that does not take place says at least whose it is.
        let start = json!({"dateTime": "2027-03-16T09:00:00Z"});
        let own_one = json!({"id": "one", "iCalUID": "one", "status": "confirmed", "start": start,
            "end": {"dateTime": "2027-03-16T10:00:00Z"}});
        let mut other = own_one.clone();
        other["id"] = json!("other");
        other["iCalUID"] = json!("one-more");
        let cancelled = |id: &str, of: &str| {
            json!({"id": id, "recurringEventId": of, "originalStartTime": start, "status": "cancelled"})
        };
        let ask = async |items: Value| {
            let body = json!({"kind": "calendar#events", "timeZone": "UTC", "items": items});
            google.fail("iCalUID=", 1, Fault::Body(body.to_string()));
            client.events_with_uid(&own(), "one").await
        };
        let all = json!([cancelled("one_1", "one"), other, own_one, cancelled("other_1", "other")]);
        assert_eq!(names(&ask(all).await.unwrap()), ["+one", "oone_1"]);
        // When that is all there is, the question was not understood, and nothing is known.
        for others in [json!([other]), json!([cancelled("other_1", "other")])] {
            let error = ask(others).await.unwrap_err();
            assert!(matches!(error, GoogleError::UnexpectedAnswer { .. }));
        }
    })
    .await;
}

#[tokio::test]
async fn one_event_is_said_as_a_round_says_it() {
    limited(async {
        let (google, client) = calendar().await;
        google.put_event(ADDRESS, "single", &review(&json!({})));
        google.put_event(ADDRESS, "odd", &json!({"start": {"dateTime": "soon"}}));
        let mut said = Vec::new();
        for name in ["single", "odd", "nobody"] {
            said.push(client.event_now(&own(), &id(name), ZONE).await.unwrap());
        }
        assert_eq!(names(&said), ["+single", "?odd", "-nobody"]);
        google.delete_event(ADDRESS, "single");
        let gone = client.event_now(&own(), &id("single"), ZONE).await;
        assert_eq!(names(&[gone.unwrap()]), ["-single"]);
        // About the calendar, not about the event.
        let nowhere = CalendarId::new("gone@example.com").unwrap();
        let error = client.event_now(&nowhere, &id("single"), ZONE).await;
        assert_eq!(error.unwrap_err().kind(), ErrorKind::NotFound);
    })
    .await;
}
