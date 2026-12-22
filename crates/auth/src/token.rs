//! The token endpoint: redeeming the authorisation code and refreshing, with Microsoft's
//! throttling answers obeyed.

use std::time::{Duration, SystemTime};

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, HeaderMap, RETRY_AFTER};
use secrecy::zeroize::Zeroizing;
use serde::Deserialize;

use crate::error::{Endpoint, RawServerError, ServerError, Stage};
use crate::ids::SignInRegistration;
use crate::platform::IdentityPlatform;
use crate::secret::{AccessToken, RefreshToken};
use crate::{AuthConfig, AuthError};

/// The largest answer read. A token answer is a few kilobytes (three tokens); anything far larger
/// is not one.
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// The longest an access token may be valid for. Microsoft issues 60 to 90 minutes, and up to
/// 28 hours with continuous access evaluation; a week means the answer is wrong.
const MAX_LIFETIME: Duration = Duration::from_hours(7 * 24);

/// How the token endpoint's throttling and transient failures are retried: `429`, `500`, `502`,
/// `503` and `504` are tried again after the `Retry-After` the answer gives (seconds or an HTTP
/// date) or, without one, after an exponential back-off with jitter; never longer than
/// `max_delay`. Network failures are not retried: they are reported at once, so the interface can
/// say the computer is offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// How many times a request is retried after the first attempt.
    pub max_retries: u32,
    /// The first back-off when the answer has no `Retry-After`; it doubles each retry.
    pub base_delay: Duration,
    /// The longest wait before a retry, whatever the answer asks for.
    pub max_delay: Duration,
}

impl RetryPolicy {
    /// A policy with these limits.
    #[must_use]
    pub const fn new(max_retries: u32, base_delay: Duration, max_delay: Duration) -> Self {
        Self {
            max_retries,
            base_delay,
            max_delay,
        }
    }

    /// The wait before retry number `retry` (0 for the first), given the answer's headers.
    fn delay(&self, retry: u32, headers: &HeaderMap) -> Duration {
        retry_after(headers, SystemTime::now())
            .unwrap_or_else(|| self.backoff(retry, jitter()))
            .min(self.max_delay)
    }

    /// `base_delay × 2^retry`, scaled by `fraction` (0.5 to 1: "equal jitter").
    fn backoff(&self, retry: u32, fraction: f64) -> Duration {
        let factor = 2_u32.saturating_pow(retry);
        self.base_delay
            .saturating_mul(factor)
            .mul_f64(fraction.clamp(0.5, 1.0))
    }
}

impl Default for RetryPolicy {
    /// Two retries, starting at one second, waiting at most a minute.
    fn default() -> Self {
        Self::new(2, Duration::from_secs(1), Duration::from_secs(60))
    }
}

/// A random fraction between 0.5 and 1. Without randomness the back-off is simply not spread.
fn jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    match getrandom::fill(&mut bytes) {
        Ok(()) => 0.5 + f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX) / 2.0,
        Err(_) => 1.0,
    }
}

/// The `Retry-After` header: a number of seconds or an HTTP date (RFC 9110 §10.2.3).
pub(crate) fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let when = httpdate::parse_http_date(value).ok()?;
    Some(when.duration_since(now).unwrap_or(Duration::ZERO))
}

fn is_retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504)
}

/// A successful token answer.
pub(crate) struct TokenResponse {
    pub(crate) access: AccessToken,
    pub(crate) refresh: Option<RefreshToken>,
    pub(crate) id_token: Option<String>,
    pub(crate) scopes: Vec<String>,
}

/// `expires_in` is a number; older endpoints sent it as a string.
#[derive(Deserialize)]
#[serde(untagged)]
enum Seconds {
    Number(u64),
    Text(String),
}

#[derive(Deserialize)]
struct SuccessBody {
    access_token: String,
    token_type: String,
    expires_in: Seconds,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
}

/// The token endpoint of one identity platform.
pub(crate) struct TokenEndpoint {
    http: reqwest::Client,
    platform: IdentityPlatform,
    retry: RetryPolicy,
}

impl TokenEndpoint {
    pub(crate) fn new(config: &AuthConfig) -> Result<Self, AuthError> {
        let platform = config.platform.clone();
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("my-mail/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(config.connect_timeout)
            .timeout(config.request_timeout)
            // The token endpoint never redirects; an answer that does is not Microsoft's.
            .redirect(reqwest::redirect::Policy::none());
        if platform.is_loopback() {
            // A local test server: no proxy in between.
            builder = builder.no_proxy();
        } else {
            builder = builder.https_only(true);
        }
        let http = builder.build().map_err(AuthError::HttpClient)?;
        Ok(Self {
            http,
            platform,
            retry: config.retry,
        })
    }

    pub(crate) fn platform(&self) -> &IdentityPlatform {
        &self.platform
    }

    /// Posts `form` to the registration's token endpoint and reads the answer.
    pub(crate) async fn request(
        &self,
        registration: &SignInRegistration,
        form: &[(&str, &str)],
        stage: Stage,
    ) -> Result<TokenResponse, AuthError> {
        let url = self.platform.token_endpoint(registration.tenant())?;
        let mut retry = 0;
        loop {
            let sent_at = SystemTime::now();
            #[cfg(feature = "test-endpoints")]
            crate::guard::local_only(&url);
            let response = self
                .http
                .post(url.clone())
                .header(ACCEPT, "application/json")
                .form(form)
                .send()
                .await
                .map_err(transport_error)?;
            let status = response.status();
            if is_retryable(status) && retry < self.retry.max_retries {
                let delay = self.retry.delay(retry, response.headers());
                tracing::debug!(
                    status = status.as_u16(),
                    delay_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                    "the token endpoint asked to retry later"
                );
                drop(response);
                tokio::time::sleep(delay).await;
                retry += 1;
                continue;
            }
            let body = read_body(response, status).await?;
            return if status.is_success() {
                parse_success(&body, sent_at, status)
            } else {
                Err(parse_error(&body, status, stage, registration))
            };
        }
    }
}

/// A request that got no answer: offline when no connection could be made at all (the name did
/// not resolve, the connection was refused or timed out, TLS could not start).
fn transport_error(error: reqwest::Error) -> AuthError {
    if error.is_connect() {
        AuthError::Offline(error)
    } else {
        AuthError::Network(error)
    }
}

/// The answer's body, at most [`MAX_BODY_BYTES`], wiped from memory when dropped (it holds
/// tokens).
async fn read_body(
    mut response: reqwest::Response,
    status: StatusCode,
) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(AuthError::Network)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(AuthError::UnexpectedResponse {
                status: status.as_u16(),
                problem: "the answer is too large",
            });
        }
        // Grow by hand so no copy of the tokens is left behind in a freed buffer.
        if body.capacity() < body.len() + chunk.len() {
            let mut larger = Zeroizing::new(Vec::with_capacity(
                (body.len() + chunk.len()).max(body.capacity() * 2),
            ));
            larger.extend_from_slice(&body);
            body = larger;
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(crate) fn parse_success(
    body: &[u8],
    sent_at: SystemTime,
    status: StatusCode,
) -> Result<TokenResponse, AuthError> {
    let unexpected = |problem| AuthError::UnexpectedResponse {
        status: status.as_u16(),
        problem,
    };
    let parsed: SuccessBody = serde_json::from_slice(body)
        .map_err(|_| unexpected("the token answer is not the expected JSON"))?;
    if !parsed.token_type.eq_ignore_ascii_case("bearer") {
        return Err(unexpected("the token type is not Bearer"));
    }
    if parsed.access_token.is_empty() {
        return Err(unexpected("the access token is empty"));
    }
    let seconds = match parsed.expires_in {
        Seconds::Number(seconds) => Some(seconds),
        Seconds::Text(text) => text.trim().parse().ok(),
    }
    .filter(|seconds| *seconds > 0)
    .map(Duration::from_secs)
    .filter(|lifetime| *lifetime <= MAX_LIFETIME)
    .ok_or_else(|| unexpected("the token lifetime is missing or not believable"))?;
    // The lifetime counts from when the request left, so a slow answer only shortens it. The
    // moment is on the wall clock, like `expires_on` in Microsoft's own libraries: the computer
    // may sleep while the token waits, and the monotonic clock stops during a suspend.
    let expires_at = sent_at
        .checked_add(seconds)
        .ok_or_else(|| unexpected("the token lifetime is missing or not believable"))?;
    let refresh = match parsed.refresh_token {
        Some(token) if token.is_empty() => return Err(unexpected("the refresh token is empty")),
        Some(token) => Some(RefreshToken::new(token)),
        None => None,
    };
    Ok(TokenResponse {
        access: AccessToken::new(parsed.access_token, expires_at),
        refresh,
        id_token: parsed.id_token.filter(|token| !token.is_empty()),
        scopes: parsed
            .scope
            .map(|scope| scope.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    })
}

pub(crate) fn parse_error(
    body: &[u8],
    status: StatusCode,
    stage: Stage,
    registration: &SignInRegistration,
) -> AuthError {
    let value: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    let error = value
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(serde_json::Value::as_str);
    let (Some(value), Some(error)) = (value.as_ref(), error) else {
        return AuthError::UnexpectedResponse {
            status: status.as_u16(),
            problem: if is_retryable(status) {
                "the service is busy or failing"
            } else {
                "the answer is not an OAuth error"
            },
        };
    };
    let text = |name: &str| {
        value
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let codes = value
        .get("error_codes")
        .and_then(serde_json::Value::as_array)
        .map(|codes| {
            codes
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .filter_map(|code| u32::try_from(code).ok())
                .collect()
        })
        .unwrap_or_default();
    let details = ServerError::new(
        Endpoint::Token,
        Some(status.as_u16()),
        RawServerError {
            error: error.to_owned(),
            description: text("error_description"),
            codes,
            trace_id: text("trace_id"),
            correlation_id: text("correlation_id"),
            timestamp: text("timestamp"),
            suberror: text("suberror"),
        },
    );
    AuthError::from_server(details, stage, registration.client_id())
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;
    use crate::AuthErrorKind;
    use my_mail_model::ClientId;

    use crate::ids::Tenant;

    fn registration() -> SignInRegistration {
        SignInRegistration::organisation(
            ClientId::from_hyphenated("00001111-aaaa-2222-bbbb-3333cccc4444").unwrap(),
            Tenant::Common,
        )
    }

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        assert_eq!(
            retry_after(&headers("7"), now),
            Some(Duration::from_secs(7))
        );
        assert_eq!(retry_after(&headers(" 0 "), now), Some(Duration::ZERO));
        // 2001-09-09T01:46:50Z is 1_000_000_010.
        assert_eq!(
            retry_after(&headers("Sun, 09 Sep 2001 01:46:50 GMT"), now),
            Some(Duration::from_secs(10))
        );
        // A date in the past means now.
        assert_eq!(
            retry_after(&headers("Sun, 09 Sep 2001 01:40:00 GMT"), now),
            Some(Duration::ZERO)
        );
        for bad in ["-1", "soon", "1.5", ""] {
            assert_eq!(retry_after(&headers(bad), now), None, "{bad:?}");
        }
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        let policy = RetryPolicy::new(5, Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(policy.backoff(0, 1.0), Duration::from_secs(1));
        assert_eq!(policy.backoff(1, 1.0), Duration::from_secs(2));
        assert_eq!(policy.backoff(3, 1.0), Duration::from_secs(8));
        assert_eq!(policy.backoff(1, 0.5), Duration::from_secs(1));
        // The fraction never leaves 0.5..=1.
        assert_eq!(policy.backoff(1, 0.0), Duration::from_secs(1));
        assert_eq!(policy.backoff(1, 7.0), Duration::from_secs(2));
        // Huge retry numbers saturate instead of overflowing.
        assert!(policy.backoff(1000, 1.0) >= Duration::from_secs(1));
        // The answer's Retry-After wins and the cap applies to both.
        assert_eq!(policy.delay(0, &headers("3")), Duration::from_secs(3));
        assert_eq!(policy.delay(0, &headers("3600")), Duration::from_secs(10));
        assert_eq!(policy.delay(10, &HeaderMap::new()), Duration::from_secs(10));
        let first = policy.delay(0, &HeaderMap::new());
        assert!(
            first >= Duration::from_millis(500) && first <= Duration::from_secs(1),
            "{first:?}"
        );
        assert_eq!(
            RetryPolicy::default(),
            RetryPolicy::new(2, Duration::from_secs(1), Duration::from_secs(60))
        );
    }

    #[test]
    fn jitter_stays_between_half_and_one() {
        for _ in 0..1000 {
            let fraction = jitter();
            assert!((0.5..=1.0).contains(&fraction), "{fraction}");
        }
    }

    #[test]
    fn only_throttling_and_transient_failures_are_retried() {
        for status in [429, 500, 502, 503, 504] {
            assert!(
                is_retryable(StatusCode::from_u16(status).unwrap()),
                "{status}"
            );
        }
        for status in [200, 302, 400, 401, 403, 404, 501, 505] {
            assert!(
                !is_retryable(StatusCode::from_u16(status).unwrap()),
                "{status}"
            );
        }
    }

    #[test]
    fn a_success_answer_becomes_tokens() {
        let sent_at = SystemTime::now();
        let body = br#"{"token_type":"Bearer","scope":"Mail.ReadWrite  User.Read","expires_in":3599,"ext_expires_in":3599,"access_token":"at","refresh_token":"rt","id_token":"it"}"#;
        let tokens = parse_success(body, sent_at, StatusCode::OK).unwrap();
        assert_eq!(tokens.access.expose_secret(), "at");
        assert_eq!(
            tokens.access.expires_at(),
            sent_at + Duration::from_secs(3599)
        );
        assert_eq!(tokens.refresh.unwrap().expose_secret(), "rt");
        assert_eq!(tokens.id_token.as_deref(), Some("it"));
        assert_eq!(tokens.scopes, ["Mail.ReadWrite", "User.Read"]);
    }

    #[test]
    fn optional_fields_may_be_missing_and_the_lifetime_may_be_text() {
        let body =
            br#"{"token_type":"bearer","expires_in":"3600","access_token":"at","id_token":""}"#;
        let tokens = parse_success(body, SystemTime::now(), StatusCode::OK).unwrap();
        assert!(tokens.refresh.is_none());
        assert!(tokens.id_token.is_none());
        assert_eq!(tokens.scopes, Vec::<String>::new());
    }

    #[test]
    fn an_unusable_success_answer_is_refused_without_its_body() {
        let cases: [(&[u8], &str); 9] = [
            (b"not json", "the token answer is not the expected JSON"),
            (br#"{"token_type":"Bearer","expires_in":3600}"#, "the token answer is not the expected JSON"),
            (br#"{"token_type":"pop","expires_in":3600,"access_token":"secret-at"}"#, "the token type is not Bearer"),
            (br#"{"token_type":"Bearer","expires_in":3600,"access_token":""}"#, "the access token is empty"),
            (br#"{"token_type":"Bearer","expires_in":0,"access_token":"secret-at"}"#, "the token lifetime is missing or not believable"),
            (br#"{"token_type":"Bearer","expires_in":"soon","access_token":"secret-at"}"#, "the token lifetime is missing or not believable"),
            (br#"{"token_type":"Bearer","expires_in":604801,"access_token":"secret-at"}"#, "the token lifetime is missing or not believable"),
            (br#"{"token_type":"Bearer","expires_in":-5,"access_token":"secret-at"}"#, "the token answer is not the expected JSON"),
            (br#"{"token_type":"Bearer","expires_in":3600,"access_token":"secret-at","refresh_token":""}"#, "the refresh token is empty"),
        ];
        for (body, problem) in cases {
            let error = parse_success(body, SystemTime::now(), StatusCode::OK)
                .err()
                .unwrap();
            assert!(
                matches!(error, AuthError::UnexpectedResponse { status: 200, problem: p } if p == problem),
                "{error:?} for {}",
                String::from_utf8_lossy(body)
            );
            assert!(!error.technical_details().contains("secret-at"));
        }
    }

    #[test]
    fn an_expiry_beyond_the_clocks_range_is_refused() {
        // The last second the wall clock can hold: one more hour does not fit.
        let end_of_time = SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(i64::MAX.cast_unsigned()))
            .unwrap();
        let body = br#"{"token_type":"Bearer","expires_in":3600,"access_token":"at"}"#;
        assert!(matches!(
            parse_success(body, end_of_time, StatusCode::OK),
            Err(AuthError::UnexpectedResponse {
                problem: "the token lifetime is missing or not believable",
                ..
            })
        ));
    }

    #[test]
    fn an_error_answer_is_read_and_classified() {
        let body = br#"{"error":"invalid_grant","error_description":"AADSTS70008: The provided authorization code or refresh token has expired due to inactivity.\r\nTrace ID: t\r\nCorrelation ID: c\r\nTimestamp: 2026-12-15 10:00:00Z","error_codes":[70008],"timestamp":"2026-12-15 10:00:00Z","trace_id":"t","correlation_id":"c","error_uri":"https://login.microsoftonline.com/error?code=70008","suberror":"bad_token"}"#;
        let error = parse_error(
            body,
            StatusCode::BAD_REQUEST,
            Stage::Refresh,
            &registration(),
        );
        assert_eq!(error.kind(), AuthErrorKind::SignInAgain);
        let details = error.server_error().unwrap();
        assert_eq!(details.http_status(), Some(400));
        assert_eq!(details.codes(), &[70008]);
        assert_eq!(details.trace_id(), Some("t"));
        assert_eq!(details.correlation_id(), Some("c"));
        assert_eq!(details.timestamp(), Some("2026-12-15 10:00:00Z"));
        assert_eq!(details.suberror(), Some("bad_token"));
    }

    #[test]
    fn odd_error_codes_are_skipped() {
        let body = br#"{"error":"invalid_request","error_codes":["x",-1,99999999999,50011,null]}"#;
        let error = parse_error(
            body,
            StatusCode::BAD_REQUEST,
            Stage::Redeem,
            &registration(),
        );
        assert!(matches!(
            error,
            AuthError::RegistrationMisconfigured { code: 50011, .. }
        ));
    }

    #[test]
    fn an_answer_that_is_not_an_oauth_error_says_so() {
        for (body, status, problem) in [
            (
                &b"<html>proxy</html>"[..],
                403,
                "the answer is not an OAuth error",
            ),
            (
                br#"{"message":"x"}"#,
                400,
                "the answer is not an OAuth error",
            ),
            (br#"{"error":42}"#, 400, "the answer is not an OAuth error"),
            (b"", 503, "the service is busy or failing"),
            (b"", 429, "the service is busy or failing"),
        ] {
            let error = parse_error(
                body,
                StatusCode::from_u16(status).unwrap(),
                Stage::Redeem,
                &registration(),
            );
            assert!(
                matches!(error, AuthError::UnexpectedResponse { status: s, problem: p } if s == status && p == problem),
                "{error:?}"
            );
        }
    }
}
