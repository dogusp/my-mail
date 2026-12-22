//! Throttling and transient failures: when to try again, and after how long.
//!
//! Microsoft: "Wait the number of seconds specified in the Retry-After header. Retry the request.
//! If the request fails again with a 429 error code, you're still being throttled. Continue to
//! use the recommended Retry-After delay" and, without the header, "an exponential backoff retry
//! policy" (<https://learn.microsoft.com/graph/throttling>). A request is never sent again sooner
//! than the answer asked, nor sooner than our own back-off (a `Retry-After` of nothing is no leave
//! to ask in a loop): when the wait asked for is longer than [`RetryPolicy::max_delay`], the
//! client stops and reports it ([`GraphError::Throttled`](crate::GraphError::Throttled)), so the
//! caller can come back after it instead of holding a task for minutes.

use std::time::{Duration, SystemTime};

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, RETRY_AFTER};

/// How throttling (`429`, `509`) and transient failures (`500`, `502`, `503`, `504`) are retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// How many times one request is sent again after its first attempt.
    pub max_retries: u32,
    /// The first back-off when the answer has no `Retry-After`; it doubles with each retry.
    pub base_delay: Duration,
    /// The longest wait this client sits through. A longer back-off is cut to it; a longer
    /// `Retry-After` is not cut (that would ask again too early) but ends the request with the
    /// wait reported.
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

    /// `base_delay × 2^retry`, scaled by `fraction` (kept within 0.5 to 1: "equal jitter").
    pub(crate) fn backoff(&self, retry: u32, fraction: f64) -> Duration {
        let factor = 2_u32.saturating_pow(retry);
        self.base_delay
            .saturating_mul(factor)
            .mul_f64(fraction.clamp(0.5, 1.0))
            .min(self.max_delay)
    }
}

impl Default for RetryPolicy {
    /// Four retries, starting at one second, waiting at most a minute at a time.
    fn default() -> Self {
        Self::new(4, Duration::from_secs(1), Duration::from_secs(60))
    }
}

/// Whether an answer with this status is worth sending again: throttling (`429`, and `509`
/// "bandwidth limit exceeded") and the server's transient failures. Microsoft's error table
/// (<https://learn.microsoft.com/graph/errors>) says `503` and `509` may be repeated after a
/// delay; `500`, `502` and `504` are a busy or restarting server more often than a lasting fault.
pub(crate) fn is_retryable(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504 | 509)
}

/// Whether the status means "slow down" rather than "something failed".
pub(crate) fn is_throttling(status: StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 509)
}

/// Whether an answer with this status leaves open whether the request was done: the server gave up
/// waiting (`408`) or failed (any `5xx`), at a point it does not tell. `509` is throttling: the
/// request was turned away.
pub(crate) fn leaves_open(status: StatusCode) -> bool {
    status == StatusCode::REQUEST_TIMEOUT || (status.is_server_error() && !is_throttling(status))
}

/// The longest `Retry-After` taken seriously; anything longer is read as this. A day is far beyond
/// any wait Microsoft asks for, and keeps the arithmetic far from overflowing.
const MAX_RETRY_AFTER: Duration = Duration::from_hours(24);

/// The `Retry-After` header: a number of seconds or an HTTP date (RFC 9110 §10.2.3).
pub(crate) fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    let wait = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // Digits only: a number of seconds, however long.
        value
            .parse::<u64>()
            .map_or(MAX_RETRY_AFTER, Duration::from_secs)
    } else {
        let when = httpdate::parse_http_date(value).ok()?;
        when.duration_since(now).unwrap_or(Duration::ZERO)
    };
    Some(wait.min(MAX_RETRY_AFTER))
}

/// A random fraction between 0.5 and 1. Without random numbers the back-off is simply not spread.
pub(crate) fn jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    match getrandom::fill(&mut bytes) {
        Ok(()) => 0.5 + f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX) / 2.0,
        Err(_) => 1.0,
    }
}

/// `Retry-After` plus a little spread (up to a tenth more, at most a second), so the requests a
/// throttled mailbox held back do not all come back in the same instant.
pub(crate) fn spread(wait: Duration, fraction: f64) -> Duration {
    let extra = wait
        .mul_f64((fraction.clamp(0.5, 1.0) - 0.5) / 5.0)
        .min(Duration::from_secs(1));
    wait.saturating_add(extra)
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        assert_eq!(
            retry_after(&headers("10"), now),
            Some(Duration::from_secs(10))
        );
        assert_eq!(retry_after(&headers(" 0 "), now), Some(Duration::ZERO));
        // 2001-09-09T01:46:50Z is 1_000_000_010.
        assert_eq!(
            retry_after(&headers("Sun, 09 Sep 2001 01:46:50 GMT"), now),
            Some(Duration::from_secs(10))
        );
        assert_eq!(
            retry_after(&headers("Sun, 09 Sep 2001 01:40:00 GMT"), now),
            Some(Duration::ZERO)
        );
        // Absurd waits are capped, never overflow.
        assert_eq!(
            retry_after(&headers("99999999999999999999999"), now),
            Some(MAX_RETRY_AFTER)
        );
        assert_eq!(retry_after(&headers("172800"), now), Some(MAX_RETRY_AFTER));
        for bad in ["-1", "soon", "1.5", "", "+5", "5 s"] {
            assert_eq!(retry_after(&headers(bad), now), None, "{bad:?}");
        }
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
        let mut not_text = HeaderMap::new();
        not_text.insert(RETRY_AFTER, HeaderValue::from_bytes(b"\xff").unwrap());
        assert_eq!(retry_after(&not_text, now), None);
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        let policy = RetryPolicy::new(5, Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(policy.backoff(0, 1.0), Duration::from_secs(1));
        assert_eq!(policy.backoff(1, 1.0), Duration::from_secs(2));
        assert_eq!(policy.backoff(3, 1.0), Duration::from_secs(8));
        assert_eq!(policy.backoff(4, 1.0), Duration::from_secs(10));
        assert_eq!(policy.backoff(1, 0.5), Duration::from_secs(1));
        assert_eq!(policy.backoff(1, 0.0), Duration::from_secs(1));
        assert_eq!(policy.backoff(1, 7.0), Duration::from_secs(2));
        assert_eq!(policy.backoff(1000, 1.0), Duration::from_secs(10));
        assert_eq!(
            RetryPolicy::default(),
            RetryPolicy::new(4, Duration::from_secs(1), Duration::from_secs(60))
        );
    }

    #[test]
    fn jitter_stays_between_half_and_one() {
        for _ in 0..1000 {
            assert!((0.5..=1.0).contains(&jitter()));
        }
    }

    #[test]
    fn the_spread_adds_at_most_a_tenth_and_a_second() {
        assert_eq!(
            spread(Duration::from_secs(10), 0.5),
            Duration::from_secs(10)
        );
        assert_eq!(
            spread(Duration::from_secs(10), 1.0),
            Duration::from_secs(11)
        );
        assert_eq!(
            spread(Duration::from_secs(100), 1.0),
            Duration::from_secs(101)
        );
        assert_eq!(
            spread(Duration::from_secs(2), 1.0),
            Duration::from_millis(2200)
        );
        assert_eq!(spread(Duration::ZERO, 1.0), Duration::ZERO);
        assert_eq!(
            spread(Duration::from_secs(10), 9.0),
            Duration::from_secs(11)
        );
    }

    #[test]
    fn throttling_and_transient_failures_are_retried() {
        for status in [429, 500, 502, 503, 504, 509] {
            assert!(
                is_retryable(StatusCode::from_u16(status).unwrap()),
                "{status}"
            );
        }
        for status in [200, 302, 400, 401, 403, 404, 410, 501, 505, 507] {
            assert!(
                !is_retryable(StatusCode::from_u16(status).unwrap()),
                "{status}"
            );
        }
        assert!(is_throttling(StatusCode::TOO_MANY_REQUESTS));
        assert!(is_throttling(StatusCode::from_u16(509).unwrap()));
        assert!(!is_throttling(StatusCode::SERVICE_UNAVAILABLE));
    }
}
