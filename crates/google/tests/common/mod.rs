//! What the tests of this crate share.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::time::Duration;

use my_mail_gmail::RetryPolicy;
use my_mail_google::fake::{ADDRESS, FakeGoogle, FakeTokens};
use my_mail_google::{
    CalendarClient, CalendarId, ContactsClient, EventId, EventRecord, ServiceConfig,
};
use my_mail_ical::{Address, Attendee, CalendarTime};
use my_mail_model::Timestamp;
use serde_json::{Value, json};

pub(crate) const ZONE: &str = "Europe/Berlin";

/// No test may hang.
pub(crate) async fn limited(test: impl Future<Output = ()>) {
    tokio::time::timeout(Duration::from_secs(30), test)
        .await
        .expect("the test took too long");
}

/// Retries that a test does not have to wait for.
pub(crate) fn quick(config: ServiceConfig) -> ServiceConfig {
    config
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
        .with_retry(RetryPolicy::new(
            3,
            Duration::from_millis(1),
            Duration::from_secs(2),
        ))
}

pub(crate) async fn calendar() -> (FakeGoogle, CalendarClient<FakeTokens>) {
    let google = FakeGoogle::start().await;
    let client = CalendarClient::new(quick(google.calendar_config()), google.tokens()).unwrap();
    (google, client)
}

pub(crate) async fn contacts() -> (FakeGoogle, ContactsClient<FakeTokens>) {
    let google = FakeGoogle::start().await;
    let client = ContactsClient::new(quick(google.contacts_config()), google.tokens()).unwrap();
    (google, client)
}

pub(crate) fn own() -> CalendarId {
    CalendarId::new(ADDRESS).unwrap()
}

pub(crate) fn id(text: &str) -> EventId {
    EventId::new(text).unwrap()
}

pub(crate) fn berlin(text: &str) -> CalendarTime {
    CalendarTime::parse(text, Some(ZONE)).unwrap()
}

pub(crate) fn at(text: &str) -> Timestamp {
    let at: jiff::Timestamp = text.parse().unwrap();
    Timestamp::from_unix_millis(at.as_millisecond())
}

pub(crate) fn person(address: &str) -> Attendee {
    Attendee::new(Address::mailbox(address), "")
}

/// How often something was asked whose line contains `what`.
pub(crate) fn count(google: &FakeGoogle, what: &str) -> usize {
    google
        .asked()
        .iter()
        .filter(|asked| asked.line.contains(what))
        .count()
}

/// The design review of 15 December 2026, 13 to 14 in Berlin.
pub(crate) fn review(more: &Value) -> Value {
    let mut event = json!({
        "summary": "Design review", "description": "Bring the drawings", "location": "Room 4, Hafenplatz 4",
        "start": {"dateTime": "2026-12-15T13:00:00+01:00", "timeZone": ZONE},
        "end": {"dateTime": "2026-12-15T14:00:00+01:00", "timeZone": ZONE},
    });
    for (name, value) in more.as_object().unwrap() {
        event[name] = value.clone();
    }
    event
}

pub(crate) async fn seen(client: &CalendarClient<FakeTokens>, name: &str) -> EventRecord {
    client
        .event(&own(), &id(name), ZONE)
        .await
        .unwrap()
        .unwrap()
}
