//! Calendars and events read from a fake Microsoft Graph.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{client, fixture, json, preferences, query};
use my_mail_graph::{
    AttendeeKind, BodyContent, CalendarChanges, CalendarColor, CalendarDate, CalendarGroupId,
    CalendarId, CalendarPlace, ErrorKind, EventChange, EventDelta, EventId, EventKind, GraphError,
    MeetingTime, OnlineMeetingProvider, PageNext, RemovalReason, ResponseState, Sensitivity,
    ShowAs, TimeSpan,
};
use my_mail_model::Timestamp;
use serde_json::{Value, json as value};
use wiremock::matchers::{body_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const EVENT: &str = "AAkALgAAFAKEevent0101AAA=";
const SERIES: &str = "AAkALgAAFAKEseries0100AAA=";
const TEAM: &str = "AAMkAGFAKEcalendar02AAA=";
const GROUP: &str = "AAMkAGFAKEgroup02AAA=";
/// 2026-12-14T00:00:00Z.
const MONDAY: i64 = 1_797_206_400_000;
const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;

fn span(start: i64, end: i64) -> TimeSpan {
    TimeSpan::new(
        Timestamp::from_unix_millis(start),
        Timestamp::from_unix_millis(end),
    )
    .unwrap()
}

fn week() -> TimeSpan {
    span(MONDAY, MONDAY + 14 * DAY)
}

fn event(id: &str) -> EventId {
    EventId::from_stored(id).unwrap()
}

fn team() -> CalendarPlace {
    CalendarPlace::One(CalendarId::from_stored(TEAM).unwrap())
}

fn colleague() -> CalendarPlace {
    CalendarPlace::Colleague("priya@example.com".parse().unwrap())
}

async fn serve(server: &MockServer, verb: &str, at: &str, status: u16, name: &str) {
    Mock::given(method(verb))
        .and(path(format!("/v1.0{at}")))
        .respond_with(json(status, fixture(name, server)))
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.unwrap()
}

#[tokio::test]
async fn the_list_of_calendars_says_what_each_can_do() {
    let server = MockServer::start().await;
    serve(&server, "GET", "/me/calendars", 200, "calendar-list.json").await;
    let calendars = client(&server).calendars().await.unwrap();
    assert_eq!(calendars.len(), 3);
    let [main, team, shared] = &calendars[..] else {
        panic!("three calendars")
    };
    assert!(main.is_main && !main.rights.remove && main.rights.edit);
    assert_eq!(
        (team.color, team.exact_color),
        (CalendarColor::Teal, Some([15, 108, 189]))
    );
    assert_eq!(team.online_meeting(), Some(OnlineMeetingProvider::Teams));
    assert!(shared.is_shared && !shared.rights.edit && shared.online_meeting().is_none());
    assert_eq!(shared.owner.as_ref().unwrap().address, "priya@example.com");
}

#[tokio::test]
async fn one_calendar_is_asked_for_where_it_is() {
    let server = MockServer::start().await;
    for at in ["/me/calendar", "/users/priya@example.com/calendar"] {
        serve(&server, "GET", at, 200, "calendar-one.json").await;
    }
    let gone = format!("/me/calendars/{TEAM}");
    serve(&server, "GET", &gone, 404, "error-item-not-found.json").await;
    let client = client(&server);
    assert_eq!(
        client
            .calendar(&CalendarPlace::Main)
            .await
            .unwrap()
            .unwrap()
            .name,
        "Team events"
    );
    assert!(client.calendar(&colleague()).await.unwrap().is_some());
    assert_eq!(client.calendar(&team()).await.unwrap(), None);
}

#[tokio::test]
async fn a_calendar_that_is_not_shared_is_access_denied() {
    let server = MockServer::start().await;
    let at = "/users/priya@example.com/calendar";
    serve(&server, "GET", at, 403, "error-access-denied.json").await;
    let error = client(&server).calendar(&colleague()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    assert_eq!(colleague().permission(), Some("Calendars.ReadWrite.Shared"));
    assert_eq!(team().permission(), None);
}

#[tokio::test]
async fn an_answer_that_makes_no_sense_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(json(200, "{}".to_owned()))
        .mount(&server)
        .await;
    let client = client(&server);
    let odd = |error: GraphError| {
        assert!(
            matches!(error, GraphError::UnexpectedResponse { .. }),
            "{error:?}"
        );
    };
    odd(client.calendars().await.unwrap_err());
    odd(client.calendar(&team()).await.unwrap_err());
    odd(client.calendar_groups().await.unwrap_err());
    odd(client.events_in(&team(), week()).await.unwrap_err());
    odd(client
        .whole_event(&team(), &event(EVENT))
        .await
        .unwrap_err());
    odd(client
        .series_exceptions(&team(), &event(EVENT))
        .await
        .unwrap_err());
}

#[tokio::test]
async fn calendars_are_created_changed_and_deleted() {
    let server = MockServer::start().await;
    let one = format!("/me/calendars/{TEAM}");
    serve(&server, "POST", "/me/calendars", 201, "calendar-one.json").await;
    let grouped = format!("/me/calendarGroups/{GROUP}/calendars");
    serve(&server, "POST", &grouped, 201, "calendar-one.json").await;
    serve(&server, "PATCH", &one, 200, "calendar-one.json").await;
    let client = client(&server);
    let group = CalendarGroupId::from_stored(GROUP).unwrap();
    let id = CalendarId::from_stored(TEAM).unwrap();
    client
        .create_calendar(None, " Team events ", CalendarColor::Teal)
        .await
        .unwrap();
    client
        .create_calendar(Some(&group), "Team events", CalendarColor::Auto)
        .await
        .unwrap();
    let changes = CalendarChanges {
        name: Some("Team".to_owned()),
        color: Some(CalendarColor::Auto),
    };
    assert!(!format!("{changes:?}").contains("Team"));
    client.change_calendar(&id, &changes).await.unwrap();
    client.make_main_calendar(&id).await.unwrap();
    assert!(
        client
            .create_calendar(None, " ", CalendarColor::Auto)
            .await
            .is_err()
    );
    let bodies: Vec<Value> = requests(&server)
        .await
        .iter()
        .filter(|request| !request.body.is_empty())
        .map(|request| request.body_json().unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            value!({"name": "Team events", "color": "lightTeal"}),
            value!({"name": "Team events"}),
            value!({"name": "Team", "color": "auto"}),
            value!({"isDefaultCalendar": true}),
        ]
    );
}

#[tokio::test]
async fn a_new_calendar_whose_answer_is_lost_is_not_created_again() {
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
        .create_calendar(None, "Team", CalendarColor::Auto)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
}

#[tokio::test]
async fn groups_are_listed_named_and_deleted_when_empty() {
    let server = MockServer::start().await;
    let one = format!("/me/calendarGroups/{GROUP}");
    serve(
        &server,
        "GET",
        "/me/calendarGroups",
        200,
        "calendar-groups.json",
    )
    .await;
    serve(
        &server,
        "POST",
        "/me/calendarGroups",
        201,
        "calendar-group.json",
    )
    .await;
    serve(&server, "PATCH", &one, 200, "calendar-group.json").await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{one}/calendars")))
        .respond_with(json(200, fixture("calendar-list.json", &server)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{one}/calendars")))
        .respond_with(json(200, r#"{"value": []}"#.to_owned()))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    serve(
        &server,
        "GET",
        &format!("{one}/calendars"),
        404,
        "error-item-not-found.json",
    )
    .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v1.0{one}")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let groups = client.calendar_groups().await.unwrap();
    assert_eq!(groups[1].name, "Other Calendars");
    assert!(!format!("{groups:?}").contains("Other"));
    assert_eq!(
        client.create_calendar_group("Projects").await.unwrap().name,
        "Projects"
    );
    let group = &groups[1].id;
    client
        .rename_calendar_group(group, "Projects")
        .await
        .unwrap();
    assert!(matches!(
        client.delete_calendar_group(group).await,
        Err(GraphError::InvalidInput(_))
    ));
    client.delete_calendar_group(group).await.unwrap();
    // Gone already.
    client.delete_calendar_group(group).await.unwrap();
}

#[tokio::test]
async fn a_span_is_read_to_its_end_in_the_order_of_time() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendar/calendarView"))
        .and(query_param_is_missing("$skip"))
        .respond_with(json(200, fixture("calendar-events-1.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendar/calendarView"))
        .and(query_param("$skip", "2"))
        .respond_with(json(200, fixture("calendar-events-2.json", &server)))
        .expect(1)
        .mount(&server)
        .await;
    let found = client(&server)
        .events_in(&CalendarPlace::Main, week())
        .await
        .unwrap();
    // One has no time: it is missing, and that is said.
    assert_eq!(found.unreadable, 1);
    let subjects: Vec<_> = found
        .events
        .iter()
        .map(|record| record.event.subject.as_str())
        .collect();
    assert_eq!(subjects, ["Design review", "Stand-up", "Leave"]);
    let [review, standup, leave] = &found.events[..] else {
        panic!("three events")
    };
    assert_eq!(review.people[1].kind, AttendeeKind::Optional);
    assert_eq!(review.people[0].answer, ResponseState::Accepted);
    assert_eq!(review.preview, "Please bring the drawings.");
    assert_eq!(
        (review.reminder, review.online),
        (Some(15), Some(OnlineMeetingProvider::Teams))
    );
    assert!(review.has_people() && review.is_own() && review.places[0].is_room);
    assert_eq!(standup.event.kind, EventKind::Occurrence);
    assert_eq!(
        (leave.event.show_as, leave.sensitivity),
        (ShowAs::OutOfOffice, Sensitivity::Private)
    );
    assert!(matches!(leave.event.time, MeetingTime::AllDay { .. }));

    let requests = requests(&server).await;
    let first = query(&requests[0]);
    assert_eq!(first[0].0, "startDateTime");
    let select = &first.iter().find(|(name, _)| name == "$select").unwrap().1;
    // `$select` of these is refused or documented nowhere.
    for never in [
        "createdDateTime",
        "lastModifiedDateTime",
        "occurrenceId",
        "body",
    ] {
        assert!(!select.split(',').any(|name| name == never), "{never}");
    }
    assert_eq!(
        preferences(&requests[0]),
        ["IdType=\"ImmutableId\"", "outlook.timezone=\"UTC\""]
    );
}

#[tokio::test]
async fn a_year_is_read_in_pieces_and_nothing_twice() {
    let server = MockServer::start().await;
    let events = fixture("calendar-events-2.json", &server);
    Mock::given(method("GET"))
        .and(path(format!("/v1.0/me/calendars/{TEAM}/calendarView")))
        .respond_with(json(200, events))
        .expect(12)
        .mount(&server)
        .await;
    let year = span(MONDAY, MONDAY + 365 * DAY);
    let found = client(&server).events_in(&team(), year).await.unwrap();
    assert_eq!(found.events.len(), 1);
    let requests = requests(&server).await;
    let edge = |request: &Request, name: &str| {
        query(request)
            .into_iter()
            .find(|(known, _)| known == name)
            .unwrap()
            .1
    };
    for pair in requests.windows(2) {
        assert_eq!(
            edge(&pair[0], "endDateTime"),
            edge(&pair[1], "startDateTime")
        );
    }
}

#[tokio::test]
async fn meetings_of_a_series_and_a_colleagues_events_have_their_own_addresses() {
    let server = MockServer::start().await;
    let last_page = "calendar-events-2.json";
    let instances = format!("/users/priya@example.com/calendar/events/{SERIES}/instances");
    serve(&server, "GET", &instances, 200, last_page).await;
    serve(
        &server,
        "GET",
        "/users/priya@example.com/calendar/calendarView",
        200,
        last_page,
    )
    .await;
    let client = client(&server);
    client
        .meetings_of_series(&colleague(), &event(SERIES), week())
        .await
        .unwrap();
    client.events_in(&colleague(), week()).await.unwrap();
    assert_eq!(requests(&server).await.len(), 2);
    let gone = client
        .meetings_of_series(&team(), &event(SERIES), week())
        .await
        .unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn a_throttled_calendar_is_asked_again_after_the_wait() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            json(429, fixture("error-throttled.json", &server)).insert_header("Retry-After", "1"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    serve(&server, "GET", "/me/calendars", 200, "calendar-list.json").await;
    let before = std::time::Instant::now();
    assert_eq!(client(&server).calendars().await.unwrap().len(), 3);
    assert!(before.elapsed() >= std::time::Duration::from_millis(950));
}

#[tokio::test]
async fn a_round_of_changes_fills_bare_meetings_from_their_series() {
    let server = MockServer::start().await;
    let at = "/v1.0/me/calendarView/delta";
    for (token, name) in [
        (None, "calendar-delta-1.json"),
        (Some(("$skiptoken", "FAKEskip1")), "calendar-delta-2.json"),
        (
            Some(("$deltatoken", "FAKEdelta1")),
            "calendar-delta-changes.json",
        ),
    ] {
        let mock = Mock::given(method("GET")).and(path(at));
        let mock = match token {
            None => mock.and(query_param("startDateTime", "2026-12-14T00:00:00Z")),
            Some((name, value)) => mock.and(query_param(name, value)),
        };
        mock.respond_with(json(200, fixture(name, &server)))
            .expect(1)
            .mount(&server)
            .await;
    }
    // The later round does not bring the series.
    serve(
        &server,
        "GET",
        &format!("/me/events/{SERIES}"),
        200,
        "calendar-series.json",
    )
    .await;
    let client = client(&server);
    let calendar = CalendarPlace::Main;
    let start = EventDelta::Start {
        calendar: &calendar,
        span: week(),
    };
    let round = client.event_round(&calendar, start).await.unwrap();
    assert_eq!(round.changes.len(), 4);
    let records: Vec<_> = round
        .changes
        .iter()
        .map(|change| match change {
            EventChange::Upsert(record) => record,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(records.iter().all(|record| !record.is_bare));
    assert_eq!(records[0].event.subject, "Stand-up");
    assert_eq!(
        (records[0].event.kind, records[0].people.len()),
        (EventKind::Occurrence, 1)
    );
    assert!(matches!(records[1].body, Some(BodyContent::Html(_))));
    assert_eq!(records[2].event.kind, EventKind::Series);
    assert_ne!(records[0].event.time, records[3].event.time);

    let again = client
        .event_round(&calendar, EventDelta::Resume(&round.delta_link))
        .await
        .unwrap();
    let [
        EventChange::Removed { id, reason },
        EventChange::Upsert(filled),
    ] = &again.changes[..]
    else {
        panic!("{:?}", again.changes)
    };
    assert_eq!((id.as_str(), *reason), (EVENT, RemovalReason::Deleted));
    assert_eq!(filled.event.subject, "Stand-up");
    // Nothing of what the reference forbids.
    let first = &requests(&server).await[0];
    assert!(query(first).iter().all(|(name, _)| !name.starts_with('$')));
}

#[tokio::test]
async fn a_bare_meeting_without_its_series_is_asked_for_itself_or_left_out() {
    let server = MockServer::start().await;
    serve(
        &server,
        "GET",
        "/me/calendarView/delta",
        200,
        "calendar-delta-changes.json",
    )
    .await;
    let alone = "/me/events/AAkALgAAFAKEevent0106AAA=";
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{alone}")))
        .respond_with(json(200, fixture("calendar-event.json", &server)))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    for gone in [alone.to_owned(), format!("/me/events/{SERIES}")] {
        serve(&server, "GET", &gone, 404, "error-item-not-found.json").await;
    }
    let client = client(&server);
    let calendar = CalendarPlace::Main;
    let start = EventDelta::Start {
        calendar: &calendar,
        span: week(),
    };
    assert_eq!(
        client
            .event_round(&calendar, start)
            .await
            .unwrap()
            .changes
            .len(),
        2
    );
    assert_eq!(
        client
            .event_round(&calendar, start)
            .await
            .unwrap()
            .changes
            .len(),
        1
    );
}

#[tokio::test]
async fn delta_has_an_address_for_every_calendar_and_expires() {
    let server = MockServer::start().await;
    let own = format!("/me/calendars/{TEAM}/calendarView/delta");
    let theirs = "/users/priya@example.com/calendarView/delta";
    serve(&server, "GET", &own, 410, "error-sync-state-not-found.json").await;
    serve(&server, "GET", theirs, 200, "calendar-delta-1.json").await;
    let client = client(&server);
    let team = team();
    let start = EventDelta::Start {
        calendar: &team,
        span: week(),
    };
    let error = client.event_delta(start).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::DeltaExpired);
    let colleague = colleague();
    let start = EventDelta::Start {
        calendar: &colleague,
        span: week(),
    };
    let page = client.event_delta(start).await.unwrap();
    assert!(matches!(page.next, PageNext::More(_)));
}

#[tokio::test]
async fn a_round_that_goes_in_circles_ends() {
    let server = MockServer::start().await;
    serve(
        &server,
        "GET",
        "/me/calendarView/delta",
        200,
        "calendar-delta-1.json",
    )
    .await;
    let calendar = CalendarPlace::Main;
    let start = EventDelta::Start {
        calendar: &calendar,
        span: week(),
    };
    let client = client(&server);
    let round = client.event_round(&calendar, start);
    let error = common::in_time(round).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound));
    assert_eq!(requests(&server).await.len(), 2);
}

#[tokio::test]
async fn one_event_comes_whole() {
    let server = MockServer::start().await;
    serve(
        &server,
        "GET",
        &format!("/me/events/{EVENT}"),
        200,
        "calendar-event.json",
    )
    .await;
    let client = client(&server);
    let whole = client
        .whole_event(&CalendarPlace::Main, &event(EVENT))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(&whole.body, Some(BodyContent::Html(html)) if html.contains("drawings")));
    assert!(whole.created_at < whole.modified_at && whole.created_at.is_some());
    assert_eq!(
        whole.event.time,
        MeetingTime::Timed(span(MONDAY + DAY + 12 * HOUR, MONDAY + DAY + 13 * HOUR))
    );
    let request = &requests(&server).await[0];
    assert!(query(request)[0].1.split(',').any(|name| name == "body"));
}

#[tokio::test]
async fn a_series_says_which_of_its_meetings_differ() {
    let server = MockServer::start().await;
    let at = format!("/me/events/{SERIES}");
    Mock::given(method("GET"))
        .and(path(format!("/v1.0{at}")))
        .and(query_param("$expand", "exceptionOccurrences"))
        .respond_with(json(
            200,
            fixture("calendar-series-exceptions.json", &server),
        ))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    serve(&server, "GET", &at, 404, "error-item-not-found.json").await;
    let client = client(&server);
    let read = client
        .series_exceptions(&CalendarPlace::Main, &event(SERIES))
        .await
        .unwrap()
        .unwrap();
    let day = |day| CalendarDate::new(2026, 12, day).unwrap();
    assert_eq!(read.cancelled, [day(14), day(23)]);
    assert_eq!(read.changed[0].event.subject, "Stand-up, later");
    assert_eq!(read.changed[0].event.kind, EventKind::Exception);
    let gone = client
        .series_exceptions(&CalendarPlace::Main, &event(SERIES))
        .await;
    assert_eq!(gone.unwrap(), None);
}

#[tokio::test]
async fn reminders_are_listed_snoozed_and_dismissed() {
    let server = MockServer::start().await;
    let view =
        "/me/reminderView(startDateTime='2026-12-14T00:00:00',endDateTime='2026-12-28T00:00:00')";
    serve(&server, "GET", view, 200, "calendar-reminders.json").await;
    Mock::given(method("POST"))
        .and(path(format!("/v1.0/me/events/{EVENT}/snoozeReminder")))
        .and(body_json(value!({
            "newReminderTime": {"dateTime": "2026-12-14T00:05:00", "timeZone": "UTC"}
        })))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1.0/me/events/{EVENT}/dismissReminder")))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let found = client.reminders(week()).await.unwrap();
    assert_eq!(found.unreadable, 0);
    let subjects: Vec<_> = found
        .reminders
        .iter()
        .map(|reminder| reminder.subject.as_str())
        .collect();
    assert_eq!(subjects, ["Stand-up", "Design review"]);
    let later = Timestamp::from_unix_millis(MONDAY + 5 * 60_000);
    client.snooze_reminder(&event(EVENT), later).await.unwrap();
    client.dismiss_reminder(&event(EVENT)).await.unwrap();
    let gone = client.dismiss_reminder(&event(SERIES)).await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn working_hours_are_read_or_none() {
    let server = MockServer::start().await;
    let at = "/me/mailboxSettings/workingHours";
    for (count, body) in [
        (1, fixture("calendar-working-hours.json", &server)),
        (1, "{}".to_owned()),
        (9, "[]".to_owned()),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v1.0{at}")))
            .respond_with(json(200, body))
            .up_to_n_times(count)
            .mount(&server)
            .await;
    }
    let client = client(&server);
    let hours = client.working_hours().await.unwrap().unwrap();
    assert_eq!(
        (hours.from, hours.until, hours.days.len()),
        ((8, 0), (17, 0), 5)
    );
    assert_eq!(hours.zone.iana(), Some("Europe/Istanbul"));
    assert_eq!(client.working_hours().await.unwrap(), None);
    assert!(client.working_hours().await.is_err());
}

#[tokio::test]
async fn a_calendar_is_looked_at_before_it_is_deleted() {
    let server = MockServer::start().await;
    let one = format!("/me/calendars/{TEAM}");
    let with = |changes: &Value| {
        let mut calendar: Value =
            serde_json::from_str(&fixture("calendar-one.json", &server)).unwrap();
        for (name, value) in changes.as_object().unwrap() {
            calendar[name] = value.clone();
        }
        json(200, calendar.to_string())
    };
    for changes in [
        // Made the main one on another device.
        value!({"isDefaultCalendar": true}),
        value!({"isRemovable": false}),
        value!({}),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v1.0{one}")))
            .respond_with(with(&changes))
            .up_to_n_times(1)
            .mount(&server)
            .await;
    }
    serve(&server, "GET", &one, 404, "error-item-not-found.json").await;
    Mock::given(method("DELETE"))
        .and(path(format!("/v1.0{one}")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let id = CalendarId::from_stored(TEAM).unwrap();
    for _ in 0..2 {
        let refused = client.delete_calendar(&id).await;
        assert!(matches!(refused, Err(GraphError::InvalidInput(_))));
    }
    client.delete_calendar(&id).await.unwrap();
    // Gone already.
    client.delete_calendar(&id).await.unwrap();
}

fn plain_event(id: &str, changes: &Value) -> Value {
    let mut event = value!({"id": id, "subject": "Review", "type": "singleInstance", "attendees": [],
        "start": {"dateTime": "2026-12-15T09:00:00", "timeZone": "UTC"},
        "end": {"dateTime": "2026-12-15T10:00:00", "timeZone": "UTC"}});
    for (name, value) in changes.as_object().unwrap() {
        event[name] = value.clone();
    }
    event
}

fn last_page(server: &MockServer, events: &[Value]) -> ResponseTemplate {
    let link = format!(
        "{}/me/calendarView/delta?$deltatoken=FAKE",
        common::base(server)
    );
    json(
        200,
        value!({"value": events, "@odata.deltaLink": link}).to_string(),
    )
}

async fn round(server: &MockServer) -> Result<Vec<EventChange>, GraphError> {
    let calendar = CalendarPlace::Main;
    let start = EventDelta::Start {
        calendar: &calendar,
        span: week(),
    };
    let round = client(server).event_round(&calendar, start).await?;
    Ok(round.changes)
}

#[tokio::test]
async fn an_event_that_makes_no_sense_does_not_stop_the_others() {
    let server = MockServer::start().await;
    let early = value!({"end": {"dateTime": "2026-12-15T08:00:00", "timeZone": "UTC"}});
    // A series that cannot be read, and a meeting of which nothing else is known.
    let bare = |id: &str, of: &str| {
        let mut meeting = plain_event(id, &value!({"type": "occurrence", "seriesMasterId": of}));
        meeting.as_object_mut().unwrap().remove("subject");
        meeting
    };
    let events = [
        plain_event("good", &value!({})),
        plain_event("early", &early),
        plain_event(
            "rtf",
            &value!({"body": {"contentType": "rtf", "content": ""}}),
        ),
        plain_event("never", &value!({"start": null})),
        bare("alone", "odd-series"),
        bare("odd-too", "odd-series"),
        value!({"subject": "Nameless"}),
    ];
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView/delta"))
        .respond_with(last_page(&server, &events))
        .mount(&server)
        .await;
    for (id, answer) in [
        ("odd-series", value!({"id": "odd-series", "subject": 3})),
        ("alone", plain_event("alone", &value!({}))),
        ("odd-too", plain_event("odd-too", &early)),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/v1.0/me/events/{id}")))
            .respond_with(json(200, answer.to_string()))
            .mount(&server)
            .await;
    }
    let changes = round(&server).await.unwrap();
    let mut read = Vec::new();
    let mut unread = Vec::new();
    for change in &changes {
        match change {
            EventChange::Upsert(record) => read.push(record.event.id.as_str()),
            EventChange::Unreadable { id } => unread.push(id.as_ref().map(EventId::as_str)),
            EventChange::Removed { .. } => panic!("nothing was removed"),
        }
    }
    read.sort_unstable();
    unread.sort_unstable();
    assert_eq!(read, ["alone", "good"]);
    let named = ["early", "never", "odd-too", "rtf"].map(Some);
    assert_eq!(unread, [&[None][..], &named[..]].concat());
}

/// As many of 30 events with 1.2 MB of description each as are asked for.
#[tokio::test]
async fn a_page_too_large_to_read_is_asked_for_in_smaller_ones() {
    let server = MockServer::start().await;
    let at = common::base(&server);
    let words = "x".repeat(1_200_000);
    Mock::given(method("GET"))
        .and(path("/v1.0/me/calendarView/delta"))
        .respond_with(move |request: &Request| {
            let from = query(request)
                .iter()
                .find(|(name, _)| name == "$skiptoken")
                .map_or(0, |(_, value)| value.parse::<usize>().unwrap());
            let asked = preferences(request)
                .iter()
                .find_map(|prefer| prefer.strip_prefix("odata.maxpagesize="))
                .map(|size| size.parse::<usize>().unwrap())
                .unwrap();
            let to = (from + asked).min(30);
            let body = value!({"body": {"contentType": "text", "content": words}});
            let events: Vec<_> = (from..to)
                .map(|n| plain_event(&format!("event-{n}"), &body))
                .collect();
            let (name, link) = if to < 30 {
                (
                    "@odata.nextLink",
                    format!("{at}/me/calendarView/delta?$skiptoken={to}"),
                )
            } else {
                (
                    "@odata.deltaLink",
                    format!("{at}/me/calendarView/delta?$deltatoken=FAKE"),
                )
            };
            json(200, value!({"value": events, name: link}).to_string())
        })
        .mount(&server)
        .await;
    assert_eq!(round(&server).await.unwrap().len(), 30);
    // 100 and 25 at a time are asked for; 25 fit, and the later pages are asked for like that at once.
    let sizes: Vec<_> = requests(&server)
        .await
        .iter()
        .map(|request| preferences(request)[0].clone())
        .collect();
    assert_eq!(
        sizes[..2],
        ["odata.maxpagesize=100", "odata.maxpagesize=25"]
    );
    assert!(sizes[2..].iter().all(|size| size == "odata.maxpagesize=25"));
}

#[tokio::test]
async fn one_event_too_large_for_any_answer_is_named_and_the_others_are_read() {
    let server = MockServer::start().await;
    let at = common::base(&server);
    let many =
        value!({"body": {"contentType": "text", "content": "x\\\"".repeat(11 * 1024 * 1024)}});
    let events = [
        plain_event("before", &value!({})),
        plain_event("huge", &many),
        plain_event("after", &value!({})),
    ];
    Mock::given(method("GET"))
        .respond_with(move |request: &Request| {
            let from = query(request)
                .iter()
                .find(|(name, _)| name == "$skiptoken")
                .map_or(0, |(_, value)| value.parse::<usize>().unwrap());
            let alone = preferences(request).contains(&"odata.maxpagesize=1".to_owned());
            let to = if alone { from + 1 } else { 3 };
            let (name, link) = if to < 3 {
                (
                    "@odata.nextLink",
                    format!("{at}/me/calendarView/delta?$skiptoken={to}"),
                )
            } else {
                (
                    "@odata.deltaLink",
                    format!("{at}/me/calendarView/delta?$deltatoken=FAKE"),
                )
            };
            // The link comes behind the event, as Graph is free to write it.
            let events = serde_json::to_string(&events[from..to]).unwrap();
            json(200, format!(r#"{{"value":{events},"{name}":"{link}"}}"#))
        })
        .mount(&server)
        .await;
    let changes = round(&server).await.unwrap();
    let ids: Vec<_> = changes
        .iter()
        .map(|change| match change {
            EventChange::Upsert(record) => (record.event.id.as_str(), true),
            EventChange::Unreadable { id } => (id.as_ref().unwrap().as_str(), false),
            EventChange::Removed { .. } => panic!("nothing was removed"),
        })
        .collect();
    assert_eq!(ids, [("before", true), ("huge", false), ("after", true)]);
    // 100, 25, 6 and 1 at a time; the large one twice; the last.
    assert_eq!(requests(&server).await.len(), 7);
}

/// One large event does not make the rest of a calendar one of single events.
#[tokio::test]
async fn pages_are_large_again_after_a_large_event() {
    let server = MockServer::start().await;
    let at = common::base(&server);
    let huge = plain_event(
        "huge",
        &value!({"body": {"contentType": "text", "content": "x".repeat(33 * 1024 * 1024)}}),
    );
    Mock::given(method("GET"))
        .respond_with(move |request: &Request| {
            let page = query(request)
                .iter()
                .find(|(name, _)| name == "$skiptoken")
                .map_or(0, |(_, value)| value.parse::<usize>().unwrap());
            let link = format!("{at}/me/calendarView/delta?$skiptoken={}", page + 1);
            let end = format!("{at}/me/calendarView/delta?$deltatoken=FAKE");
            let small = plain_event(&format!("small{page}"), &value!({}));
            let event = if page == 0 { &huge } else { &small };
            json(
                200,
                if page < 17 {
                    format!(r#"{{"value":[{event}],"@odata.nextLink":"{link}"}}"#)
                } else {
                    format!(r#"{{"value":[{event}],"@odata.deltaLink":"{end}"}}"#)
                },
            )
        })
        .mount(&server)
        .await;
    assert_eq!(round(&server).await.unwrap().len(), 18);
    let sizes: Vec<u32> = requests(&server)
        .await
        .iter()
        .flat_map(preferences)
        .filter_map(|prefer| prefer.strip_prefix("odata.maxpagesize=")?.parse().ok())
        .collect();
    let mut expected = vec![100, 25, 6, 1];
    expected.extend([1; 8]);
    expected.extend([4; 8]);
    expected.extend([16; 2]);
    assert_eq!(sizes, expected);
}

/// Texts that are left out are no way around what an answer may hold.
#[tokio::test]
async fn an_event_that_is_large_in_many_places_is_still_refused() {
    let server = MockServer::start().await;
    let names = vec!["x".repeat(3 * 1024 * 1024); 11];
    Mock::given(method("GET"))
        .respond_with(last_page(
            &server,
            &[plain_event("huge", &value!({ "categories": names }))],
        ))
        .mount(&server)
        .await;
    let error = round(&server).await.unwrap_err();
    assert!(matches!(error, GraphError::UnexpectedResponse { .. }));
    assert_eq!(requests(&server).await.len(), 5);
}

#[tokio::test]
async fn exceptions_that_are_left_out_or_go_on_elsewhere_are_not_said_to_be_none() {
    let day = |day| CalendarDate::new(2026, 12, day).unwrap();
    let series = |lists: Value| plain_event(SERIES, &lists);
    let server = MockServer::start().await;
    let at = common::base(&server);
    let whole = series(value!({
        "type": "seriesMaster", "exceptionOccurrences": [plain_event("one", &value!({"type": "exception"}))],
        "exceptionOccurrences@odata.nextLink": format!("{at}/me/more-changed"),
        "cancelledOccurrences": ["OID.FAKE.2026-12-23"],
        "cancelledOccurrences@odata.nextLink": format!("{at}/me/more-cancelled"),
    }));
    let changed = value!({"value": [plain_event("two", &value!({"type": "exception"}))]});
    let cancelled = value!({"value": ["OID.FAKE.2026-12-14"]});
    for (at, body) in [
        (format!("/v1.0/me/events/{SERIES}"), whole),
        ("/v1.0/me/more-changed".to_owned(), changed),
        ("/v1.0/me/more-cancelled".to_owned(), cancelled),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(json(200, body.to_string()))
            .mount(&server)
            .await;
    }
    let read = client(&server)
        .series_exceptions(&CalendarPlace::Main, &event(SERIES))
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<_> = read
        .changed
        .iter()
        .map(|one| one.event.id.as_str())
        .collect();
    assert_eq!(ids, ["one", "two"]);
    assert_eq!(read.cancelled, [day(14), day(23)]);

    let none = || value!([]);
    for lists in [
        value!({}),
        value!({"exceptionOccurrences": none()}),
        value!({"cancelledOccurrences": none()}),
        value!({"exceptionOccurrences": null, "cancelledOccurrences": none()}),
        value!({"exceptionOccurrences": [{}], "cancelledOccurrences": none()}),
        value!({"exceptionOccurrences": none(), "cancelledOccurrences": [3]}),
        value!({"exceptionOccurrences": none(), "cancelledOccurrences": none(),
            "exceptionOccurrences@odata.nextLink": "https://elsewhere.example.com/x"}),
        value!({"exceptionOccurrences": none(), "cancelledOccurrences": none(),
            "exceptionOccurrences@odata.nextLink": 3}),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(json(200, series(lists.clone()).to_string()))
            .mount(&server)
            .await;
        let read = client(&server)
            .series_exceptions(&CalendarPlace::Main, &event(SERIES))
            .await;
        assert!(read.is_err(), "{lists}");
    }
}

#[tokio::test]
async fn a_reminder_that_makes_no_sense_is_counted() {
    let server = MockServer::start().await;
    let mut list: Value =
        serde_json::from_str(&fixture("calendar-reminders.json", &server)).unwrap();
    list["value"]
        .as_array_mut()
        .unwrap()
        .push(value!({"eventId": 3}));
    Mock::given(method("GET"))
        .respond_with(json(200, list.to_string()))
        .mount(&server)
        .await;
    let found = client(&server).reminders(week()).await.unwrap();
    assert_eq!((found.reminders.len(), found.unreadable), (2, 1));
}

#[tokio::test]
async fn a_list_whose_pages_go_in_circles_ends() {
    let server = MockServer::start().await;
    let next = format!("{}/me/calendars?$skip=10", common::base(&server));
    Mock::given(method("GET"))
        .respond_with(json(
            200,
            value!({"value": [], "@odata.nextLink": next}).to_string(),
        ))
        .mount(&server)
        .await;
    let client = client(&server);
    let error = common::in_time(client.calendars()).await.unwrap_err();
    assert!(matches!(error, GraphError::EndlessRound));
    assert_eq!(requests(&server).await.len(), 2);
}

#[tokio::test]
async fn an_event_is_found_by_the_name_everybody_has_for_it() {
    let server = MockServer::start().await;
    let at = format!("/v1.0/me/calendars/{TEAM}/events");
    let mut event: Value = serde_json::from_str(&fixture("calendar-event.json", &server)).unwrap();
    event["iCalUId"] = value!("it's FAKE");
    let page = value!({
        "value": [event],
        "@odata.nextLink": format!("{}{at}?$skip=2", server.uri()),
    });
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("$filter", "iCalUId eq 'it''s FAKE'"))
        .respond_with(json(200, page.to_string()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("$skip", "2"))
        .respond_with(json(200, value!({"value": []}).to_string()))
        .expect(1)
        .mount(&server)
        .await;
    let client = client(&server);
    let found = client.events_with_uid(&team(), "it's FAKE").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].event.id.as_str(), EVENT);
    assert!(found[0].body.is_some());
    for request in requests(&server).await {
        let preferences = preferences(&request);
        assert!(preferences.iter().any(|one| one.contains("ImmutableId")));
        assert!(preferences.iter().any(|one| one.contains("UTC")));
    }
    // One that nothing can be made of is not the same as none.
    let odd = value!({"value": [{"id": "AAkALgAAFAKEodd0001AAA=", "iCalUId": "odd", "type": 7}]});
    Mock::given(method("GET"))
        .and(path(&at))
        .and(query_param("$filter", "iCalUId eq 'odd'"))
        .respond_with(json(200, odd.to_string()))
        .mount(&server)
        .await;
    let error = client.events_with_uid(&team(), "odd").await.unwrap_err();
    assert!(matches!(error, GraphError::UnexpectedResponse { .. }));
    // Nor is an answer that is about others: the question was not understood. Beside the right one they are left out.
    let mut other = event.clone();
    other["iCalUId"] = value!("somebody else's");
    for (name, all) in [
        ("theirs", value!([other])),
        ("it's FAKE", value!([other, event])),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(&at))
            .respond_with(json(200, value!({"value": all}).to_string()))
            .mount(&server)
            .await;
        match crate::client(&server).events_with_uid(&team(), name).await {
            Ok(found) => {
                assert_eq!(name, "it's FAKE");
                assert_eq!(found.len(), 1);
            }
            Err(error) => {
                assert_eq!(name, "theirs");
                assert!(matches!(error, GraphError::UnexpectedResponse { .. }));
            }
        }
    }
    // A calendar that is gone is not one without such an event.
    let gone = CalendarPlace::One(CalendarId::from_stored("AAMkAGFAKEgone").unwrap());
    let error = client.events_with_uid(&gone, "x").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

/// Page after page, by the server's own links; what makes no sense is named by its id, and the ids alone come many at a time.
#[tokio::test]
async fn everything_in_a_calendar_is_read_page_after_page() {
    let server = MockServer::start().await;
    let at = format!("/v1.0/me/calendars/{TEAM}/events");
    let whole: Value = serde_json::from_str(&fixture("calendar-event.json", &server)).unwrap();
    let id = whole["id"].as_str().unwrap().to_owned();
    let next = format!("{}{at}?$skiptoken=two", server.uri());
    let pages = [
        (value!({ "value": [whole], "@odata.nextLink": next }), true),
        (value!({ "value": [{ "id": "broken" }, 7] }), false),
    ];
    for (page, is_first) in pages {
        let own = Mock::given(method("GET")).and(path(at.clone()));
        let own = if is_first {
            own.and(query_param_is_missing("$skiptoken"))
        } else {
            own.and(query_param("$skiptoken", "two"))
        };
        own.respond_with(ResponseTemplate::new(200).set_body_json(page))
            .mount(&server)
            .await;
    }
    let client = client(&server);
    let first = client.every_event(&team(), None).await.unwrap();
    assert_eq!(first.events.len(), 1);
    assert_eq!(
        first.unreadable,
        [] as [std::option::Option<my_mail_graph::EventId>; 0]
    );
    let second = client
        .every_event(&team(), first.next.as_ref())
        .await
        .unwrap();
    assert!(second.events.is_empty() && second.next.is_none());
    assert_eq!(second.unreadable, [Some(event("broken")), None]);

    let first = client.every_event_id(&team(), None).await.unwrap();
    assert_eq!(first.ids, [event(&id)]);
    let second = client
        .every_event_id(&team(), first.next.as_ref())
        .await
        .unwrap();
    assert_eq!(second.ids, [event("broken")]);
    assert!(second.next.is_none());

    let asked = query(&requests(&server).await[2]);
    for (name, value) in [("$select", "id"), ("$top", "1000")] {
        assert!(
            asked.contains(&(name.to_owned(), value.to_owned())),
            "{asked:?}"
        );
    }
}

#[tokio::test]
async fn a_calendar_that_is_gone_is_not_an_empty_one() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let client = client(&server);
    let gone = client.every_event(&team(), None).await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
    let gone = client.every_event_id(&team(), None).await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::NotFound);
}
