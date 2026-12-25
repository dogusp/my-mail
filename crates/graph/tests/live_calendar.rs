//! Live tests of the full calendar against the real Microsoft Graph with the test accounts (the `testing`
//! skill). `#[ignore]`d, and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_calendar -- --ignored --test-threads=1 --nocapture
//! ```
//!
//! Everything happens in a calendar of its own, named `my-mail live test …`, and one event of the main calendar;
//! both are deleted at the end, and what a crashed run left is deleted first. **Nobody is invited.** What
//! Microsoft's pages leave open is printed (yes or no, never what is in the mailbox); what my-mail relies on is
//! asserted.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod live_support;

use std::future::pending;
use std::io::Cursor;

use live_support::{Live, PREFIX, Raw, client, live, session, unique};
use my_mail_auth::LiveTestSlot;
use my_mail_graph::{
    AttachmentUpload, CalendarColor, CalendarDate, CalendarId, CalendarPlace, ChangeOutcome,
    ErrorKind, EventChange, EventChanges, EventDeletion, EventDelta, EventDraft, EventKind,
    EventRecord, EventTime, GraphClient, NewAttachment, Recurrence, RecurrenceEnd,
    RecurrencePattern, SeriesCut, SeriesRule, TimeSpan, TransactionId, Weekday, Zone,
};
use my_mail_model::{EmailAddress, Timestamp};
use serde_json::json;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn day(month: u8, day: u8) -> CalendarDate {
    CalendarDate::new(2027, month, day).unwrap()
}

fn span(start: i64, end: i64) -> TimeSpan {
    TimeSpan::new(
        Timestamp::from_unix_millis(start),
        Timestamp::from_unix_millis(end),
    )
    .unwrap()
}

/// Nine o'clock in Berlin, for half an hour.
fn nine(on: CalendarDate, zone: &Zone) -> TimeSpan {
    let start = zone.midnight(on).unix_millis() + 9 * HOUR;
    span(start, start + HOUR / 2)
}

fn spring() -> TimeSpan {
    let start = day(3, 1).utc_midnight().unix_millis();
    span(start, start + 90 * DAY)
}

fn draft(subject: &str, zone: &Zone) -> EventDraft {
    let time = EventTime::timed(nine(day(3, 15), zone), zone).unwrap();
    EventDraft::new(subject.to_owned(), time)
}

async fn whole(
    graph: &GraphClient<Live>,
    place: &CalendarPlace,
    event: &EventRecord,
) -> EventRecord {
    graph
        .whole_event(place, &event.event.id)
        .await
        .unwrap()
        .expect("the event exists")
}

fn renamed(subject: &str) -> EventChanges {
    EventChanges {
        subject: Some(subject.to_owned()),
        ..EventChanges::default()
    }
}

/// Deletes the calendars a crashed run left.
async fn clean(graph: &GraphClient<Live>) {
    for calendar in graph.calendars().await.unwrap() {
        if calendar.name.starts_with(PREFIX) {
            graph.delete_calendar(&calendar.id).await.unwrap();
        }
    }
}

async fn one_event(
    slot: LiveTestSlot,
    raw: &Raw,
    graph: &GraphClient<Live>,
    place: &CalendarPlace,
) {
    let zone = Zone::named("Europe/Berlin").unwrap();
    let transaction = TransactionId::random().unwrap();
    let draft = draft(&unique(), &zone);
    let event = graph
        .create_event(place, &draft, &transaction)
        .await
        .unwrap();
    assert_eq!(event.clock().unwrap(), draft.time, "{slot}: its own clock");
    assert_eq!(
        event.transaction.as_deref(),
        Some(transaction.as_str()),
        "{slot}"
    );
    let settled = graph
        .settle_new_event(place, &draft, &transaction)
        .await
        .unwrap();
    assert_eq!(settled.unwrap().event.id, event.event.id, "{slot}");
    match graph.create_event(place, &draft, &transaction).await {
        Ok(again) => eprintln!(
            "{slot}: a repeated transactionId answers with the same event: {}",
            again.event.id == event.event.id
        ),
        Err(error) => eprintln!(
            "{slot}: a repeated transactionId is refused: {:?}",
            error.kind()
        ),
    }
    let there = graph.events_in(place, spring()).await.unwrap();
    assert_eq!(there.events.len(), 1, "{slot}: created once");

    // Changed elsewhere: seen, and not written over.
    let path = format!("/me/events/{}", event.event.id.as_str());
    raw.patch(&path, json!({"location": {"displayName": "Elsewhere"}}))
        .await;
    let outcome = graph
        .change_event(place, &event, &renamed(&draft.subject))
        .await
        .unwrap();
    let ChangeOutcome::ChangedElsewhere(now) = outcome else {
        panic!("{slot}: not seen as changed")
    };
    let mine = EventChanges {
        reminder: Some(Some(15)),
        ..EventChanges::default()
    };
    let outcome = graph.change_event(place, &now, &mine).await.unwrap();
    assert!(
        matches!(&outcome, ChangeOutcome::Changed(now) if now.reminder == Some(15)),
        "{slot}"
    );

    for size in [1_000_usize, 3_300_000] {
        let file = NewAttachment {
            name: format!("{size}.bin"),
            media_type: Some("application/octet-stream".to_owned()),
            size: size as u64,
            content_id: None,
        };
        let mut upload = AttachmentUpload::for_event(event.event.id.clone(), file).unwrap();
        graph
            .attach(
                &mut upload,
                &mut Cursor::new(vec![7_u8; size]),
                |_| {},
                pending(),
            )
            .await
            .unwrap();
    }
    let files = graph
        .event_attachments(place, &event.event.id)
        .await
        .unwrap();
    assert_eq!(files.len(), 2, "{slot}");
    let known = whole(graph, place, &event).await;
    let deleted = graph.delete_event(place, &known.event.id).await.unwrap();
    assert_eq!(deleted, EventDeletion::Deleted, "{slot}");
    let after = graph.whole_event(place, &event.event.id).await.unwrap();
    eprintln!(
        "{slot}: a deleted event is still found by its immutable id: {}",
        after.is_some()
    );
}

async fn a_series(slot: LiveTestSlot, graph: &GraphClient<Live>, place: &CalendarPlace) {
    let zone = Zone::named("Europe/Berlin").unwrap();
    let mut draft = draft(&unique(), &zone);
    let recurrence = Recurrence {
        pattern: RecurrencePattern::Weekly {
            days: vec![Weekday::Monday, Weekday::Wednesday],
        },
        interval: 1,
        starts: day(3, 15),
        ends: RecurrenceEnd::After(8),
    };
    draft.rule = Some(SeriesRule::new(recurrence, Weekday::Monday));
    let series = graph
        .create_event(place, &draft, &TransactionId::random().unwrap())
        .await
        .unwrap();
    let meetings = graph
        .meetings_of_series(place, &series.event.id, spring())
        .await
        .unwrap();
    let days: Vec<_> = draft.rule.as_ref().unwrap().dates().collect();
    let expected: Vec<_> = days.iter().map(|day| nine(*day, &zone)).collect();
    let found: Vec<_> = meetings
        .events
        .iter()
        .map(|meeting| meeting.event.time.span(CalendarDate::utc_midnight))
        .collect();
    assert_eq!(found, expected, "{slot}: over the change to summer time");

    // One is moved, one is cancelled, and the series says so.
    let moved = EventChanges::moved(&meetings.events[1], nine(day(3, 18), &zone)).unwrap();
    let outcome = graph
        .change_event(place, &meetings.events[1], &moved)
        .await
        .unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)), "{slot}");
    let deleted = graph
        .delete_event(place, &meetings.events[2].event.id)
        .await
        .unwrap();
    assert_eq!(deleted, EventDeletion::Deleted, "{slot}");
    let apart = graph
        .series_exceptions(place, &series.event.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(apart.cancelled, [days[2]], "{slot}");
    assert_eq!(apart.changed.len(), 1, "{slot}");
    assert_eq!(apart.changed[0].day_in(&series), Some(days[1]), "{slot}");

    let series = whole(graph, place, &series).await;
    let mut cut = SeriesCut::new(series, days[4], TransactionId::random().unwrap()).unwrap();
    let outcome = graph.split_series(place, &mut cut).await.unwrap();
    assert!(matches!(outcome, ChangeOutcome::Changed(_)), "{slot}");
    let later = cut.created.unwrap();
    let after = graph
        .meetings_of_series(place, &later.event.id, spring())
        .await
        .unwrap();
    assert_eq!(after.events.len(), 4, "{slot}");
}

/// Whether Microsoft follows the changes of a calendar that is not the main one, and how meetings come.
async fn changes(slot: LiveTestSlot, graph: &GraphClient<Live>, place: &CalendarPlace) {
    let start = EventDelta::Start {
        calendar: place,
        span: spring(),
    };
    let page = match graph.event_delta(start).await {
        Ok(page) => page,
        Err(error) => {
            eprintln!("{slot}: no changes of other calendars: {:?}", error.kind());
            return;
        }
    };
    let bare = page
        .changes
        .iter()
        .filter(|change| matches!(change, EventChange::Upsert(record) if record.is_bare));
    eprintln!(
        "{slot}: changes of other calendars: yes; bare meetings: {}",
        bare.count()
    );
    let round = graph.event_round(place, start).await.unwrap();
    let plain = graph.events_in(place, spring()).await.unwrap();
    let meetings = round
        .changes
        .iter()
        .filter(|change| {
            matches!(change, EventChange::Upsert(record) if record.event.kind != EventKind::Series)
        })
        .count();
    assert_eq!(meetings, plain.events.len(), "{slot}: both say the same");
}

async fn round_trip(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(tokens.clone());
    let graph = client(&tokens, 50);
    clean(&graph).await;
    let calendar = graph
        .create_calendar(None, &unique(), CalendarColor::Teal)
        .await
        .unwrap();
    let main = graph.calendar(&CalendarPlace::Main).await.unwrap().unwrap();
    eprintln!(
        "{slot}: the main calendar says that it is: {}; online meetings: {:?}",
        main.is_main, main.online_meetings
    );
    let place = CalendarPlace::One(CalendarId::from_stored(calendar.id.as_str()).unwrap());
    one_event(slot, &raw, &graph, &place).await;
    a_series(slot, &graph, &place).await;
    changes(slot, &graph, &place).await;
    match graph.working_hours().await {
        Ok(hours) => eprintln!("{slot}: working hours can be read: {}", hours.is_some()),
        Err(error) => eprintln!("{slot}: working hours are refused: {:?}", error.kind()),
    }
    // Reminders are those of the main calendar.
    let zone = Zone::named("Europe/Berlin").unwrap();
    let mut reminded = draft(&unique(), &zone);
    reminded.reminder = Some(10);
    let event = graph
        .create_event(
            &CalendarPlace::Main,
            &reminded,
            &TransactionId::random().unwrap(),
        )
        .await
        .unwrap();
    let around = nine(day(3, 15), &zone);
    let found = graph.reminders(around).await.unwrap();
    let found = found
        .reminders
        .iter()
        .find(|reminder| reminder.event == event.event.id);
    eprintln!("{slot}: reminders have immutable ids: {}", found.is_some());
    let later = Timestamp::from_unix_millis(around.start().unix_millis() - 60_000);
    graph.snooze_reminder(&event.event.id, later).await.unwrap();
    graph.dismiss_reminder(&event.event.id).await.unwrap();
    graph
        .delete_event(&CalendarPlace::Main, &event.event.id)
        .await
        .unwrap();
    graph.delete_calendar(&calendar.id).await.unwrap();
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and a signed-in personal test account"]
async fn calendar_personal() {
    if live() {
        round_trip(LiveTestSlot::Personal).await;
        // "Not supported": how it says so.
        let graph = client(&session(LiveTestSlot::Personal).await, 50);
        let me = graph.mailbox_addresses().await.unwrap();
        let me = me.first().and_then(|address| address.parse().ok());
        let answer = graph
            .free_busy(&[me.expect("an address")], spring_week())
            .await;
        eprintln!(
            "personal: free times: {:?}",
            answer.map(|_| ()).map_err(|error| error.kind())
        );
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and a signed-in work or school test account"]
async fn calendar_work() {
    if live() {
        round_trip(LiveTestSlot::Work).await;
        let graph = client(&session(LiveTestSlot::Work).await, 50);
        let me = graph.mailbox_addresses().await.unwrap();
        let me: EmailAddress = me[0].parse().unwrap();
        let known = graph
            .free_busy(std::slice::from_ref(&me), spring_week())
            .await
            .unwrap();
        assert!(known[0].busy.is_some(), "work: the user's own free times");
        // The way to a colleague's calendar, with the one address that shares everything with this account: its own.
        let by_address = CalendarPlace::Colleague(me);
        let found = graph.calendar(&by_address).await.unwrap();
        assert!(found.is_some(), "work: a calendar by its address");
        graph.events_in(&by_address, spring_week()).await.unwrap();
        let nobody: CalendarPlace = CalendarPlace::Colleague("nobody@example.com".parse().unwrap());
        let refused = graph.calendar(&nobody).await.map(|found| found.is_some());
        let refused = refused.map_err(|error| error.kind());
        assert!(
            matches!(refused, Ok(false) | Err(ErrorKind::AccessDenied)),
            "{refused:?}"
        );
    }
}

fn spring_week() -> TimeSpan {
    let start = day(3, 15).utc_midnight().unix_millis();
    span(start, start + 7 * DAY)
}
