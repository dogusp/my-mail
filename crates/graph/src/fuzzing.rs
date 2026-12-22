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
use crate::{profile, text};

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
