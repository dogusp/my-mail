//! Live tests of reading and meetings against the real Microsoft Graph with the test accounts
//! (the `testing` skill). `#[ignore]`d, and run only with `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_reading -- --ignored
//! ```
//!
//! Each makes what it needs (a draft with attachments, events of its own calendar, an invitation
//! from the work account to the personal one), all named `my-mail live test …`, and deletes it
//! again; leftovers of a crashed run are deleted first.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod live_support;

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use live_support::{Live, PREFIX, Raw, client, live, session, unique};
use my_mail_auth::LiveTestSlot;
use my_mail_graph::{
    AttachedItem, AttachmentKind, BodyContent, CalendarDate, CalendarEvent, DownloadError,
    ErrorKind, EventKind, GraphClient, GraphError, MeetingAnswer, MeetingMessageKind, MeetingReply,
    MeetingState, MeetingTime, MessageId, ResponseState, TimeSpan, conflicts,
};
use my_mail_model::Timestamp;
use serde_json::{Value, json};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;
/// "The attachment's text.\n", and a PNG of one pixel.
const TEXT_BASE64: &str = "VGhlIGF0dGFjaG1lbnQncyB0ZXh0Lgo=";
const PIXEL_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn span(start: i64, end: i64) -> TimeSpan {
    TimeSpan::new(at(start), at(end)).unwrap()
}

/// Midnight UTC, `days` from today.
fn midnight_in(days: i64) -> i64 {
    (Timestamp::now().unix_millis().div_euclid(DAY) + days) * DAY
}

/// A `dateTimeTimeZone` in UTC.
fn moment(millis: i64) -> Value {
    let (year, month, day) = date(millis);
    let minutes = millis.rem_euclid(DAY) / 60_000;
    json!({
        "dateTime": format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:00", minutes / 60, minutes % 60),
        "timeZone": "UTC"
    })
}

/// The date of a moment in UTC (Howard Hinnant's `civil_from_days`).
fn date(millis: i64) -> (i64, i64, i64) {
    let days = millis.div_euclid(DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let index = (5 * of_year + 2) / 153;
    let month = if index < 10 { index + 3 } else { index - 9 };
    (
        year + era * 400 + i64::from(month <= 2),
        month,
        of_year - (153 * index + 2) / 5 + 1,
    )
}

/// Deletes the test events a crashed run left.
async fn delete_leftover_events(raw: &Raw) {
    let events = raw
        .get(&format!(
            "/me/events?$filter=startswith(subject,'{}')&$select=id&$top=100",
            PREFIX.replace(' ', "%20")
        ))
        .await;
    for event in events["value"].as_array().unwrap() {
        raw.delete(&format!("/me/events/{}", event["id"].as_str().unwrap()))
            .await;
    }
}

/// Makes a draft with a file, an inline picture and an attached message.
async fn make_draft(raw: &Raw) -> MessageId {
    let subject = unique();
    let draft = raw
        .post(
            "/me/messages",
            json!({
                "subject": subject,
                "body": {"contentType": "html", "content": "<p>Hello</p><img src=\"cid:pixel@example\">"},
                "bccRecipients": [{"emailAddress": {"address": "nobody@example.com"}}],
                "replyTo": [{"emailAddress": {"address": "answers@example.com"}}],
                "attachments": [
                    {
                        "@odata.type": "#microsoft.graph.fileAttachment",
                        "name": "../notes.txt",
                        "contentType": "text/plain",
                        "contentBytes": TEXT_BASE64
                    },
                    {
                        "@odata.type": "#microsoft.graph.fileAttachment",
                        "name": "pixel.png",
                        "contentType": "image/png",
                        "contentBytes": PIXEL_BASE64,
                        "isInline": true,
                        "contentId": "pixel@example"
                    }
                ]
            }),
        )
        .await;
    let id = MessageId::from_stored(draft["id"].as_str().unwrap()).unwrap();
    raw.post(
        &format!("/me/messages/{}/attachments", id.as_str()),
        json!({
            "@odata.type": "#microsoft.graph.itemAttachment",
            "name": "Attached",
            "item": {
                "@odata.type": "#microsoft.graph.message",
                "subject": "Attached",
                "body": {"contentType": "text", "content": "Inside"}
            }
        }),
    )
    .await;
    id
}

/// That draft read: its body, the list with the content id, the attached message, the contents.
async fn reading(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(Arc::clone(&tokens));
    raw.delete_leftover_drafts().await;
    let graph = client(&tokens, 100);
    let id = make_draft(&raw).await;

    let body = graph.message_body(&id).await.unwrap().unwrap();
    assert!(
        matches!(&body.content, BodyContent::Html(html) if html.contains("cid:pixel@example")),
        "{slot}: {body:?}"
    );
    assert!(body.has_attachments, "{slot}");
    assert_eq!(body.bcc[0].address, "nobody@example.com");
    assert_eq!(body.reply_to[0].address, "answers@example.com");
    assert!(body.web_link.is_some() && body.modified_at.is_some());

    attached_to(slot, &graph, &id).await;

    raw.post(
        &format!("/me/messages/{}/permanentDelete", id.as_str()),
        json!({}),
    )
    .await;
    assert_eq!(graph.message_body(&id).await.unwrap(), None, "{slot}");
    let error = graph.attachments(&id).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound, "{slot}");
}

/// The draft's attachments, listed and downloaded.
async fn attached_to(slot: LiveTestSlot, graph: &GraphClient<Live>, id: &MessageId) {
    let attachments = graph.attachments(id).await.unwrap();
    assert_eq!(attachments.len(), 3, "{slot}: {attachments:?}");
    let named = |name: &str| attachments.iter().find(|a| a.name.ends_with(name)).unwrap();
    let pixel = named("pixel.png");
    assert!(pixel.is_inline);
    assert_eq!(
        pixel.content_id.as_deref(),
        Some("pixel@example"),
        "{slot}: the content id comes through its type"
    );
    let notes = named("notes.txt");
    assert_eq!(notes.kind, AttachmentKind::File);
    let mut content = Vec::new();
    graph
        .download_attachment(id, &notes.id, &mut content, 1024, |_| {})
        .await
        .unwrap();
    assert_eq!(content, b"The attachment's text.\n", "{slot}");
    let error = graph
        .download_attachment(id, &notes.id, &mut Vec::new(), 5, |_| {})
        .await
        .unwrap_err();
    assert!(matches!(error, DownloadError::TooLarge { limit: 5 }));

    let attached = named("Attached");
    assert_eq!(attached.kind, AttachmentKind::Item);
    let item = graph.attached_item(id, &attached.id).await.unwrap();
    let Some(AttachedItem::Message(message)) = item else {
        panic!("{slot}: not a message")
    };
    assert_eq!(message.subject, "Attached");
    for whole in [true, false] {
        let mut mime = Vec::new();
        if whole {
            graph
                .download_message(id, &mut mime, 1 << 20, |_| {})
                .await
                .unwrap();
        } else {
            graph
                .download_attachment(id, &attached.id, &mut mime, 1 << 20, |_| {})
                .await
                .unwrap();
        }
        let mime = String::from_utf8_lossy(&mime).to_ascii_lowercase();
        assert!(mime.contains("mime-version: 1.0"), "{slot}: whole: {whole}");
    }
}

/// Events of the account's own calendar: a meeting, a whole day and a series, seen through the
/// calendar view, each with its time, and removed.
async fn calendar(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(Arc::clone(&tokens));
    delete_leftover_events(&raw).await;
    let graph = client(&tokens, 100);
    let subject = unique();
    let day = midnight_in(40);
    let make = |start: i64, end: i64, more: Value| {
        let mut event = json!({
            "subject": subject, "start": moment(start), "end": moment(end), "showAs": "busy"
        });
        event
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        event
    };
    let (year, month, of_month) = date(day);
    for event in [
        make(day + 9 * HOUR, day + 10 * HOUR, json!({})),
        make(day, day + DAY, json!({"isAllDay": true, "showAs": "oof"})),
        make(
            day + 12 * HOUR,
            day + 13 * HOUR,
            json!({"recurrence": {
                "pattern": {"type": "daily", "interval": 1},
                "range": {
                    "type": "numbered",
                    "startDate": format!("{year:04}-{month:02}-{of_month:02}"),
                    "numberOfOccurrences": 3
                }
            }}),
        ),
    ] {
        raw.post("/me/events", event).await;
    }

    let events: Vec<CalendarEvent> = graph
        .calendar_view(span(day, day + DAY))
        .await
        .unwrap()
        .into_iter()
        .filter(|event| event.subject == subject)
        .collect();
    assert_eq!(events.len(), 3, "{slot}: {events:?}");
    let all_day = events
        .iter()
        .find(|event| matches!(event.time, MeetingTime::AllDay { .. }))
        .expect("a whole day comes as dates");
    let MeetingTime::AllDay { first, until } = all_day.time else {
        unreachable!()
    };
    assert_eq!(first.year_month_day(), (year, month, of_month), "{slot}");
    assert_eq!(until.utc_midnight(), at(day + DAY), "{slot}");
    let occurrence = events
        .iter()
        .find(|event| event.kind == EventKind::Occurrence)
        .unwrap();
    let series = graph
        .event(occurrence.series_id.as_ref().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(series.kind, EventKind::Series);
    assert!(series.recurrence.is_some() && occurrence.belongs_to(&series));
    let busy = conflicts(
        &events,
        span(day + 9 * HOUR, day + 9 * HOUR + 1),
        Some(all_day),
        CalendarDate::utc_midnight,
    );
    assert_eq!(busy.len(), 1, "{slot}");
    assert_eq!(busy[0].response, ResponseState::Organizer, "{slot}");

    let own = busy[0].clone();
    let refused = graph.remove_event(&own).await.unwrap_err();
    assert!(matches!(refused, GraphError::InvalidInput(_)), "{slot}");
    let single = own.id;
    for id in [&single, &all_day.id, &series.id] {
        // The user's own, which the client refuses to remove.
        raw.delete(&format!("/me/events/{}", id.as_str())).await;
    }
    assert_eq!(graph.event(&single).await.unwrap(), None, "{slot}");
}

/// Asks until it is there: mail between two mailboxes takes its time.
async fn eventually<R, F: Future<Output = Option<R>>>(what: &str, ask: impl Fn() -> F) -> R {
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        if let Some(found) = ask().await {
            return found;
        }
        assert!(Instant::now() < deadline, "never came: {what}");
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// The newest message about the meeting called `subject` that is in a state `wanted` accepts.
async fn meeting_mail(
    raw: &Raw,
    graph: &GraphClient<Live>,
    subject: &str,
    wanted: impl Fn(MeetingState<'_>) -> bool,
) -> Option<MessageId> {
    let mail = raw
        .get("/me/messages?$select=id,subject&$orderby=receivedDateTime%20desc&$top=25")
        .await;
    for message in mail["value"].as_array().unwrap() {
        if message["subject"]
            .as_str()
            .unwrap_or_default()
            .contains(subject)
        {
            let id = MessageId::from_stored(message["id"].as_str().unwrap()).unwrap();
            let read = graph.meeting_message(&id).await.unwrap();
            if read.is_some_and(|read| wanted(read.state())) {
                return Some(id);
            }
        }
    }
    None
}

/// The work account invites the personal one, which reads the invitation, says maybe with another
/// time, gets the cancellation and takes the meeting out of its calendar.
async fn invitation() {
    let organizer = session(LiveTestSlot::Work).await;
    let invited = session(LiveTestSlot::Personal).await;
    let (organizer_raw, invited_raw) = (
        Raw::new(Arc::clone(&organizer)),
        Raw::new(Arc::clone(&invited)),
    );
    delete_leftover_events(&organizer_raw).await;
    delete_leftover_events(&invited_raw).await;
    let organizer = client(&organizer, 100);
    let graph = client(&invited, 100);
    let subject = unique();
    let start = midnight_in(41) + 13 * HOUR;
    let address = graph.mailbox_addresses().await.unwrap().remove(0);
    let meeting = organizer_raw
        .post("/me/events", invited_to(&subject, start, &address))
        .await;

    let id = eventually("the invitation", || {
        meeting_mail(&invited_raw, &graph, &subject, |state| {
            matches!(state, MeetingState::Open(_))
        })
    })
    .await;
    let read = graph.meeting_message(&id).await.unwrap().unwrap();
    let when = span(start, start + HOUR);
    assert_eq!(read.said_time, Some(MeetingTime::Timed(when)));
    assert_eq!(read.time(), read.said_time);
    assert_eq!(read.location(), "Room 4");
    let event = read.event.unwrap();
    assert!(event.asks.allows_proposals);
    assert_eq!(event.response, ResponseState::None);
    let around = graph.calendar_view(when).await.unwrap();
    assert!(
        conflicts(&around, when, Some(&event), CalendarDate::utc_midnight)
            .iter()
            .all(|other| other.subject != subject),
        "the meeting conflicts with itself"
    );

    let answer = MeetingAnswer {
        reply: MeetingReply::Tentative {
            propose: Some(span(start + DAY, start + DAY + HOUR)),
        },
        comment: "Another day?".into(),
        tell_organizer: true,
    };
    graph.answer_meeting(&event.id, &answer).await.unwrap();
    eventually("the answer in the calendar", || async {
        let event = graph.event(&event.id).await.unwrap()?;
        (event.response == ResponseState::Tentative).then_some(())
    })
    .await;
    let notice = eventually("the answer at the organiser", || {
        meeting_mail(&organizer_raw, &organizer, &subject, |state| {
            state == MeetingState::Notice
        })
    })
    .await;
    let notice = organizer.meeting_message(&notice).await.unwrap().unwrap();
    assert_eq!(
        notice.proposed_time,
        Some(MeetingTime::Timed(span(start + DAY, start + DAY + HOUR)))
    );

    // Deleting it as its organiser cancels it.
    organizer_raw
        .delete(&format!("/me/events/{}", meeting["id"].as_str().unwrap()))
        .await;
    eventually("the cancellation", || {
        meeting_mail(&invited_raw, &graph, &subject, |state| {
            matches!(state, MeetingState::Cancelled(_))
        })
    })
    .await;
    graph.remove_event(&event).await.unwrap();
    // What is gone is removed.
    graph.remove_event(&event).await.unwrap();
    assert_eq!(graph.event(&event.id).await.unwrap(), None);
    for raw in [&organizer_raw, &invited_raw] {
        delete_mail_about(raw, &subject).await;
    }
    decline_with_another_time(&organizer_raw, &invited_raw, &organizer, &graph).await;
}

/// A meeting that takes proposals, with `address` invited.
fn invited_to(subject: &str, start: i64, address: &str) -> Value {
    json!({
        "subject": subject,
        "start": moment(start),
        "end": moment(start + HOUR),
        "location": {"displayName": "Room 4"},
        "allowNewTimeProposals": true,
        "attendees": [{"type": "required", "emailAddress": {"address": address}}]
    })
}

/// Another time can go with a no too.
async fn decline_with_another_time(
    organizer_raw: &Raw,
    invited_raw: &Raw,
    organizer: &GraphClient<Live>,
    graph: &GraphClient<Live>,
) {
    let subject = unique();
    let start = midnight_in(42) + 13 * HOUR;
    let address = graph.mailbox_addresses().await.unwrap().remove(0);
    let meeting = organizer_raw
        .post("/me/events", invited_to(&subject, start, &address))
        .await;
    let id = eventually("the second invitation", || {
        meeting_mail(invited_raw, graph, &subject, |state| {
            matches!(state, MeetingState::Open(_))
        })
    })
    .await;
    let read = graph.meeting_message(&id).await.unwrap().unwrap();
    let other = span(start + DAY, start + DAY + HOUR);
    let answer = MeetingAnswer {
        reply: MeetingReply::Decline {
            propose: Some(other),
        },
        comment: String::new(),
        tell_organizer: true,
    };
    let event = read.event.unwrap();
    graph.answer_meeting(&event.id, &answer).await.unwrap();
    let notice = eventually("the no at the organiser", || {
        meeting_mail(organizer_raw, organizer, &subject, |state| {
            state == MeetingState::Notice
        })
    })
    .await;
    let notice = organizer.meeting_message(&notice).await.unwrap().unwrap();
    assert_eq!(notice.kind, MeetingMessageKind::Declined);
    assert_eq!(notice.proposed_time, Some(MeetingTime::Timed(other)));
    organizer_raw
        .delete(&format!("/me/events/{}", meeting["id"].as_str().unwrap()))
        .await;
    for raw in [organizer_raw, invited_raw] {
        delete_mail_about(raw, &subject).await;
    }
}

/// Deletes every message about the test meeting for good.
async fn delete_mail_about(raw: &Raw, subject: &str) {
    let mail = raw.get("/me/messages?$select=id,subject&$top=100").await;
    for message in mail["value"].as_array().unwrap() {
        if message["subject"]
            .as_str()
            .unwrap_or_default()
            .contains(subject)
        {
            let id = message["id"].as_str().unwrap();
            raw.post(&format!("/me/messages/{id}/permanentDelete"), json!({}))
                .await;
        }
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_reading_work() {
    if live() {
        reading(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_reading_personal() {
    if live() {
        reading(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_calendar_work() {
    if live() {
        calendar(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_calendar_personal() {
    if live() {
        calendar(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and both test accounts (live-sign-in work and personal)"]
async fn live_invitation_from_work_to_personal() {
    if live() {
        invitation().await;
    }
}
