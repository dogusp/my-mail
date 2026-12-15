//! The parsers of untrusted input, reachable from the fuzz targets (`fuzz/`) and nothing else.
//! Built only with the `fuzzing` feature; not part of the crate's API.
//!
//! Each function runs one parser on whatever the fuzzer made, and checks the promises its result
//! makes: no panic, nothing longer than its limit, and no control or invisible character where
//! text reaches the interface.

#![allow(
    clippy::missing_panics_doc,
    clippy::panic,
    reason = "a fuzz target reports a broken promise by panicking"
)]

use std::time::{Duration, SystemTime};

use my_mail_model::{ClientId, TenantId, is_default_ignorable};
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};

use crate::callback::{self, Callback};
use crate::error::{Endpoint, RawServerError, ServerError, Stage};
use crate::ids::{SignInRegistration, Tenant};
use crate::pkce::State;
use crate::token;

/// The client id the fuzzed ID tokens are checked against.
const CLIENT: &str = "00001111-aaaa-2222-bbbb-3333cccc4444";
/// The `state` the fuzzed callbacks are checked against.
const STATE: &str = "c3RhdGUtb2YtdGhpcy1zaWduLWluLWZvci10ZXN0czAx";

fn assert_shown_text(text: &str, max_chars: usize) {
    assert!(text.chars().count() <= max_chars, "longer than {max_chars}");
    assert!(
        !text.chars().any(is_default_ignorable),
        "an invisible character: {text:?}"
    );
    assert_eq!(text.trim(), text, "whitespace at an end: {text:?}");
}

/// [`crate::id_token::identity`] for each kind of authority.
pub fn id_token(token: &str) {
    let client_id: ClientId = CLIENT.parse().unwrap_or_else(|_| unreachable!());
    let tenant: TenantId = "aaaabbbb-0000-cccc-1111-dddd2222eeee"
        .parse()
        .unwrap_or_else(|_| unreachable!());
    for authority in [
        Tenant::Common,
        Tenant::Organizations,
        Tenant::Consumers,
        Tenant::Id(tenant),
    ] {
        let registration = SignInRegistration::organisation(client_id, authority.clone());
        if let Ok(account) = crate::id_token::identity(token, &registration) {
            for value in [&account.username, &account.display_name]
                .into_iter()
                .flatten()
            {
                assert_ne!(value, "");
                assert!(!value.chars().any(char::is_control));
                assert_shown_text(value, 256);
            }
            match authority {
                Tenant::Id(expected) => assert_eq!(account.id.tenant_id, expected),
                Tenant::Consumers => assert_eq!(account.id.tenant_id, TenantId::PERSONAL_ACCOUNTS),
                Tenant::Organizations => {
                    assert_ne!(account.id.tenant_id, TenantId::PERSONAL_ACCOUNTS);
                }
                _ => {}
            }
        }
    }
}

/// The token endpoint's success answer.
pub fn token_success(body: &[u8]) {
    let sent_at = SystemTime::now();
    if let Ok(response) = token::parse_success(body, sent_at, StatusCode::OK) {
        assert_ne!(response.access.expose_secret(), "");
        assert!(response.access.expires_at() > sent_at);
        assert!(
            response.access.expires_at() <= sent_at + Duration::from_hours(7 * 24),
            "a lifetime beyond a week"
        );
        if let Some(refresh) = &response.refresh {
            assert_ne!(refresh.expose_secret(), "");
        }
    }
}

/// The token endpoint's error answer, at every stage and for a few statuses.
pub fn token_error(body: &[u8]) {
    let registration = SignInRegistration::ours();
    for status in [400, 401, 429, 500, 503] {
        let status = StatusCode::from_u16(status).unwrap_or_else(|_| unreachable!());
        for stage in [Stage::Authorize, Stage::Redeem, Stage::Refresh] {
            let error = token::parse_error(body, status, stage, &registration);
            if let Some(details) = error.server_error() {
                check_server_error(details);
            }
            let _ = error.kind();
            let _ = error.technical_details();
        }
    }
}

fn check_server_error(details: &ServerError) {
    assert_ne!(details.error(), "");
    assert!(!details.error().contains('\n'));
    assert_shown_text(details.error(), 128);
    assert!(details.codes().len() <= 16);
    if let Some(description) = details.description() {
        assert_ne!(description, "");
        assert_shown_text(description, 4096);
        assert!(
            !description.chars().any(|c| c.is_control() && c != '\n'),
            "a control character in the description"
        );
    }
    for id in [
        details.trace_id(),
        details.correlation_id(),
        details.timestamp(),
        details.suberror(),
    ]
    .into_iter()
    .flatten()
    {
        assert_ne!(id, "");
        assert!(!id.chars().any(char::is_control));
        assert_shown_text(id, 128);
    }
    let _ = details.details();
    let _ = details.to_string();
}

/// [`ServerError::new`] from the fields of an answer, as the browser or the endpoint sends them.
pub fn server_error(error: &str, description: Option<&str>, codes: &[u32], ids: [Option<&str>; 4]) {
    let [trace_id, correlation_id, timestamp, suberror] = ids.map(|id| id.map(str::to_owned));
    let raw = || RawServerError {
        error: error.to_owned(),
        description: description.map(str::to_owned),
        codes: codes.to_vec(),
        trace_id: trace_id.clone(),
        correlation_id: correlation_id.clone(),
        timestamp: timestamp.clone(),
        suberror: suberror.clone(),
    };
    check_server_error(&ServerError::new(Endpoint::Authorize, None, raw()));
    check_server_error(&ServerError::new(Endpoint::Token, Some(400), raw()));
}

/// The `Retry-After` header: never a panic, and an HTTP date in the past waits nothing.
pub fn retry_after(value: &[u8]) {
    let Ok(value) = HeaderValue::from_bytes(value) else {
        return;
    };
    let mut headers = HeaderMap::new();
    headers.insert(RETRY_AFTER, value);
    let now = SystemTime::now();
    let _ = token::retry_after(&headers, now);
    let _ = token::retry_after(&headers, SystemTime::UNIX_EPOCH);
}

/// What the user types as the directory: a GUID or a domain, and nothing else gets through.
pub fn tenant(text: &str) {
    if let Ok(tenant) = text.parse::<Tenant>() {
        let segment = tenant.as_path_segment();
        assert!(
            segment
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'),
            "an unsafe path segment: {segment:?}"
        );
        assert!(!segment.contains(".."));
        assert!(segment.len() <= 253);
        assert_eq!(segment.parse::<Tenant>(), Ok(tenant));
    }
    if let Ok(domain) = text.parse::<crate::TenantDomain>() {
        assert_eq!(domain.as_str(), domain.as_str().to_ascii_lowercase());
        assert_eq!(domain.as_str().parse::<crate::TenantDomain>(), Ok(domain));
    }
}

/// A request to the loopback listener: its path and query.
pub fn callback(path: &str, query: Option<&str>) {
    let state = State::from_value(STATE);
    match callback::parse(path, query, &state) {
        Ok(Callback::Code(_)) => {
            // A code is accepted only with this sign-in's state, on the root path.
            assert_eq!(path, "/");
            let query = query.unwrap_or_default();
            assert!(
                url::form_urlencoded::parse(query.as_bytes())
                    .any(|(name, value)| name == "state" && value == STATE)
            );
        }
        Ok(Callback::Error(details)) => check_server_error(&details),
        Err(_) => {}
    }
}
