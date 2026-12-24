//! The parsers of untrusted input for the fuzz targets (`fuzz/`). Not for the app.

use std::time::SystemTime;

use reqwest::StatusCode;
use serde_json::Value;

use crate::error::ServiceError;
use crate::history::{HistoryPage, Summary};
use crate::large_field::LargeField;
use crate::messages::{FullMessage, Message};
use crate::{multipart, retry, sign_in};

/// The answer to a batch of ten.
pub fn batch(content_type: &str, body: &[u8]) {
    let boundary = multipart::boundary(content_type).unwrap_or_else(|| "b".to_owned());
    if let Ok(answers) = multipart::read(body, &boundary, 10, SystemTime::UNIX_EPOCH) {
        assert_eq!(answers.len(), 10);
        for answer in answers.into_iter().flatten() {
            let _ = ServiceError::parse(answer.status, &answer.body);
        }
    }
}

/// A file inside JSON, in pieces of `piece` bytes: however it is cut, the result is the same, and
/// what is accepted is what serde and base64 read.
pub fn large_field(body: &[u8], piece: usize) {
    let read = |piece: usize| {
        let mut field = LargeField::new("data");
        let mut out = Vec::new();
        for bytes in body.chunks(piece) {
            field.read(bytes, &mut out)?;
        }
        field.finish().map(|(rest, found)| (rest, found, out))
    };
    let whole = read(body.len().max(1));
    assert_eq!(whole.is_ok(), read(piece.max(1)).is_ok());
    if let Ok((_, true, out)) = whole
        && let Ok(value) = serde_json::from_slice::<Value>(body)
        && let Some(data) = value["data"].as_str()
    {
        assert_eq!(out.len(), data.trim_end_matches('=').len() * 3 / 4);
    }
}

/// Any JSON as a message, its content, and a page of the history.
pub fn answers(value: &Value) {
    if let Ok(message) = Message::parse(value) {
        let _ = message.headers.to_message_header();
    }
    if let Ok(full) = FullMessage::parse(value)
        && let Some(content) = full.content
    {
        let _ = content.all().count();
    }
    if let Ok(page) = HistoryPage::parse(value) {
        let mut summary = Summary::default();
        let now = page.now;
        for record in page.records {
            summary.add(record);
        }
        let _ = summary.finish(now);
    }
}

/// An error answer, a `Retry-After`, the browser's answer and a client's file.
pub fn words(text: &str) {
    let error = ServiceError::parse(StatusCode::TOO_MANY_REQUESTS, text.as_bytes());
    let _ = error.wait_in_message(my_mail_model::Timestamp::from_unix_millis(0));
    let _ = retry::parse_retry_after(text, SystemTime::UNIX_EPOCH);
    let _ = sign_in::GoogleClient::from_json(text.as_bytes());
    let _ = my_mail_web::fuzzing::answer("/", Some(text), "state");
}
