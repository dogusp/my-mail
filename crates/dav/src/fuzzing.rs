//! The readers of what a server says, for the fuzz targets (`fuzz/`) and nobody else. Each checks what has to be true of
//! whatever comes.

use reqwest::header::{HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use url::Url;

use crate::answer::{Multi, Reasons, problem};
use crate::collections::Collection;
use crate::error::DavError;
use crate::http::Answer;
use crate::service::{Kind, Service};
use crate::{digest, free_busy};

/// The first question's place.
const BASE: &str = "https://dav.example.org/dav/";

/// A `207`, as a list of calendars, of address books and of events. No address in it leads to a host that was not confirmed.
///
/// # Panics
/// When something is not as it has to be.
pub fn listing(body: &[u8]) {
    let Ok(multi) = Multi::parse(body) else {
        return;
    };
    let Ok(base) = Url::parse(BASE) else {
        return;
    };
    for kind in [Kind::Calendars, Kind::Contacts] {
        let Ok(service) = Service::of_account(kind, BASE, true, Vec::new()) else {
            return;
        };
        for reply in &multi.replies {
            assert_ne!(reply.href, "");
            let Ok(url) = base.join(&reply.href) else {
                continue;
            };
            if let Ok((url, host)) = service.check(url) {
                assert_eq!((url.scheme(), host.as_str()), ("https", "dav.example.org"));
                let href = crate::Href::new(url);
                assert!(!format!("{href:?}").contains("example"));
                if let Some(one) = Collection::read(kind, href, reply) {
                    assert!(!one.name.chars().any(char::is_control));
                }
            }
        }
    }
    // An answer that ends early is never a shorter one.
    if let Some(end) = body.iter().rposition(|byte| *byte == b'<') {
        assert!(Multi::parse(&body[..end]).is_err());
    }
}

/// The reasons of a refusal.
///
/// # Panics
/// When something is not as it has to be.
pub fn refusal(status: u16, body: &[u8]) {
    let Ok(url) = Url::parse(BASE) else {
        return;
    };
    let answer = Answer {
        status,
        headers: HeaderMap::new(),
        body: body.to_vec(),
        url,
    };
    let _ = Reasons::read(&answer);
    if let DavError::Refused { conditions, .. } = problem(&answer) {
        assert!(
            conditions
                .iter()
                .all(|word| !word.chars().any(char::is_control))
        );
    }
}

/// Who is busy when. Everybody who was asked about is in the answer once, and nobody else.
///
/// # Panics
/// When something is not as it has to be.
pub fn busy(body: &[u8]) {
    let people = ["ann@example.org", "ben@example.com"].map(my_mail_ical::Address::mailbox);
    if let Ok(found) = free_busy::read(body, people.to_vec()) {
        assert!(found.iter().map(|one| &one.who).eq(&people));
    }
}

/// The ways to sign in that a `401` names.
pub fn ways_to_sign_in(value: &[u8]) {
    if let Ok(value) = HeaderValue::from_bytes(value) {
        let mut headers = HeaderMap::new();
        headers.append(WWW_AUTHENTICATE, value);
        let _ = digest::offer(&headers);
    }
}
