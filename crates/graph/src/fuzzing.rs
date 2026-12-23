//! The parsers of untrusted input, reachable from the fuzz targets (`fuzz/`) and nothing else.
//! Built only with the `fuzzing` feature; not part of the crate's API.
//!
//! Each function runs one parser on whatever the fuzzer made and checks the promises its result
//! makes: no panic, nothing longer than its limit, no control or bidirectional character in text
//! that reaches the interface, and ids that are visible ASCII.

#![allow(
    clippy::missing_panics_doc,
    clippy::panic,
    reason = "a fuzz target reports a broken promise by panicking"
)]

use std::time::{Duration, SystemTime};

use my_mail_model::{is_bidi_control, is_default_ignorable};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};

use crate::delta::{self, RawNext};
use crate::error::{GraphError, ServiceError};
use crate::folders::{self, FolderChange};
use crate::messages::{self, MessageChange};
use crate::{
    agenda, attachments, bodies, calendar, calendars, contacts, meetings, pages, profile, rules,
    text,
};

fn assert_line(text: &str, max_chars: usize) {
    assert!(text.chars().count() <= max_chars, "longer than {max_chars}");
    assert!(
        !text.chars().any(|c| c.is_control() || is_bidi_control(c)),
        "a control character: {text:?}"
    );
    assert_eq!(text.trim(), text, "white space at an end: {text:?}");
}

fn assert_id(id: &str) {
    assert!(!id.is_empty() && id.len() <= folders::MAX_ID_LEN);
    assert!(id.bytes().all(|byte| byte.is_ascii_graphic()), "{id:?}");
}

/// A delta answer, read as a folder page and as a message page.
pub fn delta_page(body: &[u8]) {
    let Ok(frame) = delta::parse_frame(body) else {
        return;
    };
    // A link is an absolute address; whether the token may follow it is the client's check.
    match &frame.next {
        RawNext::More(url) | RawNext::Done(url) => assert_ne!(url.scheme(), ""),
    }
    for item in &frame.items {
        folder(item);
        message(item);
    }
}

/// One item of a folder delta.
pub fn folder(item: &serde_json::Value) {
    match folders::parse_folder(item) {
        Ok(FolderChange::Upsert(record)) => {
            assert_id(record.id.as_str());
            if let Some(parent) = &record.parent_id {
                assert_id(parent.as_str());
            }
            assert_line(&record.display_name, 512);
            assert!(format!("{record:?}").contains("display_name: \"[redacted]\""));
        }
        Ok(FolderChange::Removed { id, .. }) => assert_id(id.as_str()),
        Err(_) => {}
    }
}

/// The user's profile: its addresses are clean and short enough.
pub fn addresses(user: &serde_json::Value) {
    for address in profile::parse_addresses(user).unwrap_or_default() {
        assert!(!address.is_empty() && address.len() <= 512);
        assert!(
            !address
                .chars()
                .any(|c| c.is_control() || is_bidi_control(c) || is_default_ignorable(c)),
            "an invisible character in an address"
        );
    }
}

/// One item of a message delta.
pub fn message(item: &serde_json::Value) {
    match messages::parse_message(item) {
        Ok(MessageChange::Upsert(record)) => {
            assert_id(record.id.as_str());
            for id in [&record.folder_id]
                .into_iter()
                .flatten()
                .map(crate::folders::FolderId::as_str)
                .chain(
                    record
                        .conversation_id
                        .as_ref()
                        .map(crate::messages::ConversationId::as_str),
                )
            {
                assert_id(id);
            }
            assert_line(&record.subject, 1024);
            assert_line(&record.preview, 1024);
            for category in &record.categories {
                assert_ne!(category, "");
                assert_line(category, 255);
            }
            assert!(record.categories.len() <= 256);
            assert!(record.to.len() <= 1_000 && record.cc.len() <= 1_000);
            for mailbox in record
                .from
                .iter()
                .chain(&record.sender)
                .chain(&record.to)
                .chain(&record.cc)
            {
                assert!(!mailbox.name.is_empty() || !mailbox.address.is_empty());
                assert_line(&mailbox.name, 256);
                assert!(mailbox.address.len() <= 512);
                assert!(
                    !mailbox
                        .address
                        .chars()
                        .any(|c| c.is_control() || is_default_ignorable(c) || is_bidi_control(c)),
                    "an invisible character in an address"
                );
                assert_eq!(mailbox.address.trim(), mailbox.address);
            }
        }
        Ok(MessageChange::Removed { id, .. }) => assert_id(id.as_str()),
        Err(_) => {}
    }
}

/// A mailbox of a message: clean, and naming somebody.
fn mailbox(mailbox: &crate::Mailbox) {
    assert!(!mailbox.name.is_empty() || !mailbox.address.is_empty());
    assert_line(&mailbox.name, 256);
    assert!(mailbox.address.len() <= 512);
}

/// A web address offered to the browser.
fn web_link(link: Option<&url::Url>) {
    if let Some(link) = link {
        assert_eq!(link.scheme(), "https");
        assert!(link.has_host() && link.username().is_empty() && link.password().is_none());
    }
}

/// An event of the calendar.
fn event(event: &crate::CalendarEvent) {
    assert_id(event.id.as_str());
    assert_line(&event.subject, 1024);
    assert_line(&event.location, 512);
    assert_line(&event.time_zone, 256);
    event.organizer.iter().for_each(mailbox);
    web_link(event.join_link.as_ref());
    web_link(event.web_link.as_ref());
    let span = event.time.span(crate::CalendarDate::utc_midnight);
    assert!(span.start() <= span.end());
    if event.takes_time() {
        let events = std::slice::from_ref(event);
        let midnight = crate::CalendarDate::utc_midnight;
        assert_eq!(crate::conflicts(events, span, None, midnight).len(), 1);
        assert_eq!(
            crate::conflicts(events, span, Some(event), midnight).len(),
            0
        );
    }
}

/// An event of the full calendar, as a delta round brings it.
fn record(value: &serde_json::Value) {
    let record = match calendars::parse_change(value) {
        Ok(crate::EventChange::Upsert(record)) => record,
        Ok(crate::EventChange::Removed { id, .. }) => return assert_id(id.as_str()),
        Ok(crate::EventChange::Unreadable { .. }) | Err(_) => return,
    };
    event(&record.event);
    assert!(record.people.len() <= crate::MAX_INVITED && record.places.len() <= 50);
    record
        .people
        .iter()
        .for_each(|person| mailbox(&person.mailbox));
    for place in &record.places {
        assert_line(&place.name, 512);
    }
    if let Some(crate::EventTime::Timed { start, .. }) = record.clock() {
        assert_eq!(start.local().len(), 19);
    }
    if let Some(rule) = &record.rule {
        let days: Vec<_> = rule.dates().take(5).collect();
        assert!(days.windows(2).all(|pair| pair[0] < pair[1]));
    }
    assert!(!record.was_changed_in(&record));
}

/// A contact, as a delta round brings it, and somebody of the directory.
fn people(value: &serde_json::Value) {
    match contacts::parse_change(value) {
        Ok(crate::ContactChange::Upsert(record)) => {
            assert_id(record.id.as_str());
            let card = &record.card;
            assert_line(&card.display_name, 1024);
            assert_line(&card.name_of_parts(), 3 * 1024 + 2);
            card.emails.iter().for_each(mailbox);
            for line in card.home_phones.iter().chain(&card.groups) {
                assert_ne!(line, "");
                assert_line(line, 1024);
            }
            assert!(
                !card
                    .notes
                    .contains(|c: char| c == '\r' || is_bidi_control(c))
            );
            assert_eq!(card.differences(card), []);
        }
        Ok(change) => assert_id(change.id().map_or("", crate::ContactId::as_str)),
        Err(_) => {}
    }
    if let Ok(Some(person)) = contacts::parse_person(value) {
        mailbox(&person.mailbox);
        assert_line(&person.surname, 256);
    }
}

/// A rule: what can be edited can be written again, and says the same then.
fn rule(value: &serde_json::Value) {
    let Ok(rule) = rules::parse_rule(value) else {
        return;
    };
    assert_id(rule.id.as_str());
    assert_line(&rule.name, 1024);
    for part in &rule.unknown {
        assert_line(part, 128);
    }
    assert_eq!(rule.lock().is_none(), crate::RuleWish::of(&rule).is_some());
    assert!(rule.says_the_same_as(&rule));
}

/// Everything read when a message is opened: its body, an attachment, an attached item, a
/// meeting message and an event of the calendar; and a contact and a rule.
pub fn reading(value: &serde_json::Value) {
    if let Ok(opened) = bodies::parse_body(value) {
        web_link(opened.body.web_link.as_ref());
        assert!(opened.body.reply_to.len() <= 1_000 && opened.body.bcc.len() <= 1_000);
        opened
            .body
            .reply_to
            .iter()
            .chain(&opened.body.bcc)
            .for_each(mailbox);
    }
    if let Ok(attachment) = attachments::parse_attachment(value) {
        assert_id(attachment.id.as_str());
        assert_line(&attachment.name, 512);
        assert!(attachment.media_type.is_ascii() && attachment.media_type.len() <= 998);
        assert_ne!(attachment.content_id.as_deref(), Some(""));
        let name = attachment.file_name();
        let mut parts = std::path::Path::new(name.as_str()).components();
        assert!(matches!(
            parts.next(),
            Some(std::path::Component::Normal(_))
        ));
        assert!(parts.next().is_none());
    }
    if let Ok(crate::AttachedItem::Message(message)) = attachments::parse_item(value) {
        assert_line(&message.subject, 1024);
        message
            .from
            .iter()
            .chain(&message.to)
            .chain(&message.cc)
            .for_each(mailbox);
    }
    if let Ok(read) = calendar::parse_event(value) {
        event(&read);
    }
    record(value);
    people(value);
    rule(value);
    if let Some(item) = agenda::parse_item(value) {
        assert_line(&item.preview, 255);
        assert!(item.people.len() <= crate::MAX_INVITED);
        item.people
            .iter()
            .for_each(|person| mailbox(&person.mailbox));
    }
    if let Ok(meeting) = meetings::parse_meeting(value) {
        assert_line(meeting.location(), 512);
        meeting.event.iter().for_each(event);
        if let crate::MeetingState::Open(open) = meeting.state() {
            assert!(!open.is_cancelled && !open.is_organizer);
        }
    }
    if let Ok(page) = pages::parse_list(value.to_string().as_bytes()) {
        page.items.iter().for_each(reading);
    }
}

/// Graph's error answer, for every status the client can see.
pub fn service_error(status: u16, body: &[u8]) {
    let Ok(status) = StatusCode::from_u16(status) else {
        return;
    };
    let error = ServiceError::parse(status, body);
    assert!(error.codes().len() <= 8);
    for code in error.codes() {
        assert!(!code.is_empty() && code.len() <= 64);
        assert!(code.bytes().all(|byte| byte.is_ascii_graphic()));
    }
    for id in [error.request_id(), error.date()].into_iter().flatten() {
        assert_line(id, 64);
        assert_ne!(id, "");
    }
    for delta in [false, true] {
        let graph = GraphError::from_answer(error.clone(), delta, Some(Duration::from_secs(1)));
        let _ = graph.kind();
        assert!(graph.service_error().is_some());
        let _ = graph.to_string();
    }
}

/// Any text as a link Graph handed back: if the client would follow it with the access token,
/// it is Microsoft Graph's own address and nothing else.
pub fn link(text: &str) {
    let Ok(link) = url::Url::parse(text) else {
        return;
    };
    if !crate::GraphEndpoint::microsoft().owns(&link) {
        return;
    }
    assert_eq!(link.scheme(), "https");
    assert_eq!(link.host(), Some(url::Host::Domain("graph.microsoft.com")));
    assert_eq!(link.port_or_known_default(), Some(443));
    assert!(link.path().starts_with("/v1.0/"), "{link}");
    assert!(
        !link
            .path()
            .split('/')
            .any(|segment| segment == ".." || segment == "."),
        "{link}"
    );
    assert_eq!(link.username(), "");
    assert_eq!(link.password(), None);
    assert_eq!(link.fragment(), None);
}

/// Any `Retry-After` header value.
pub fn retry_after(value: &[u8]) {
    let Ok(value) = HeaderValue::from_bytes(value) else {
        return;
    };
    let mut headers = HeaderMap::new();
    headers.insert(RETRY_AFTER, value);
    if let Some(wait) = crate::retry::retry_after(&headers, SystemTime::now()) {
        assert!(wait <= Duration::from_hours(24));
    }
}

/// Any `WWW-Authenticate` header value: a claims challenge read from it is visible ASCII of a
/// bounded length.
pub fn www_authenticate(value: &[u8]) {
    let Ok(value) = HeaderValue::from_bytes(value) else {
        return;
    };
    let mut headers = HeaderMap::new();
    headers.insert(reqwest::header::WWW_AUTHENTICATE, value);
    if let Some(claims) = crate::challenge::claims(&headers) {
        assert!(!claims.is_empty() && claims.len() <= 8 * 1024);
        assert!(
            claims.bytes().all(|byte| byte.is_ascii_graphic()),
            "{claims:?}"
        );
    }
}

/// Any text as a Graph date; a date read is written back the same way.
pub fn timestamp(value: &str) {
    if let Some(time) = text::parse_timestamp(value) {
        let written = text::format_timestamp(time);
        let again = text::parse_timestamp(&written);
        assert!(again.is_some());
        // Whole seconds survive the round trip (the format has no fraction).
        let seconds = |t: my_mail_model::Timestamp| t.unix_millis().div_euclid(1000);
        if (0..=253_402_300_799).contains(&seconds(time)) {
            assert_eq!(again.map(seconds), Some(seconds(time)));
        }
    }
}

/// The answers to what the app changes: a batch's, a saved draft, a category, an instruction for a
/// sender, automatic replies, and an upload's.
pub fn written(body: &[u8]) {
    for (_, answer) in crate::batch::parse_answer(body).unwrap_or_default() {
        assert!((100..1000).contains(&answer.status.as_u16()));
    }
    let _ = crate::uploads::next_range(body);
    if let Ok(text) = std::str::from_utf8(body)
        && let Some(id) = crate::uploads::attachment_in_location(text)
    {
        assert_id(id.as_str());
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return;
    };
    if let Ok(saved) = crate::drafts::parse_saved(&value) {
        assert_id(saved.message.id.as_str());
        if let Some(id) = &saved.internet_message_id {
            assert!(id.len() <= 998 && id.bytes().all(|byte| byte.is_ascii_graphic()));
        }
    }
    if let Ok(category) = crate::organise::parse_category(&value) {
        assert_id(category.id.as_str());
        assert_line(&category.name, 255);
        assert!(category.color.number().is_none_or(|number| number < 25));
    }
    if let Ok(instruction) = crate::organise::parse_override(&value) {
        assert_id(instruction.id.as_str());
    }
    if let Ok(replies) = crate::automatic_replies::parse(&value)
        && let crate::ReplyPeriod::Between { start, .. } = replies.period
    {
        assert_eq!(start.local().len(), 19);
        assert_line(start.zone(), 128);
    }
    let _ = crate::uploads::parse_session(&value);
}
