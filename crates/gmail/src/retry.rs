//! When to try again, and after how long.
//!
//! Google: "Start retry periods at least one second after the error" and double them
//! (<https://developers.google.com/workspace/gmail/api/guides/handle-errors>), with "a random
//! number of milliseconds" on top (the uploads guide). A request is never sent again sooner than an
//! answer asked; when that is longer than [`RetryPolicy::max_delay`] the client stops and reports
//! it.

use std::time::{Duration, SystemTime};

use reqwest::header::{HeaderMap, RETRY_AFTER};

/// How throttling and transient failures are retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// How many times one request is sent again after its first attempt.
    pub max_retries: u32,
    /// The first back-off when the answer names no time; it doubles with each retry.
    pub base_delay: Duration,
    /// The longest wait the client sits through.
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

    /// `base_delay × 2^retry`, and up to half as much again by `fraction` (0 to 1).
    pub(crate) fn backoff(&self, retry: u32, fraction: f64) -> Duration {
        self.base_delay
            .saturating_mul(2_u32.saturating_pow(retry))
            .min(self.max_delay)
            .mul_f64(1.0 + fraction.clamp(0.0, 1.0) / 2.0)
            .min(self.max_delay)
    }
}

impl Default for RetryPolicy {
    /// Five retries, starting at one second, waiting at most a minute at a time: together a little
    /// over half a minute, half of the minute Google counts in.
    fn default() -> Self {
        Self::new(5, Duration::from_secs(1), Duration::from_mins(1))
    }
}

/// The longest `Retry-After` taken seriously; anything longer is read as this.
const MAX_RETRY_AFTER: Duration = Duration::from_hours(48);

/// A `Retry-After`: a number of seconds or an HTTP date (RFC 9110 §10.2.3).
pub(crate) fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    let wait = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().map_or(MAX_RETRY_AFTER, Duration::from_secs)
    } else {
        let when = httpdate::parse_http_date(value).ok()?;
        when.duration_since(now).unwrap_or(Duration::ZERO)
    };
    Some(wait.min(MAX_RETRY_AFTER))
}

pub(crate) fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    parse_retry_after(headers.get(RETRY_AFTER)?.to_str().ok()?, now)
}

/// A random fraction between 0 and 1. Without random numbers the back-off is simply not spread.
pub(crate) fn jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    match getrandom::fill(&mut bytes) {
        Ok(()) => f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX),
        Err(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        for (value, wait) in [
            ("10", Some(10)),
            (" 0 ", Some(0)),
            ("Sun, 09 Sep 2001 01:46:50 GMT", Some(10)),
            ("Sun, 09 Sep 2001 01:40:00 GMT", Some(0)),
            ("99999999999999999999999", Some(172_800)),
            ("-1", None),
            ("1.5", None),
            ("", None),
        ] {
            assert_eq!(
                parse_retry_after(value, now),
                wait.map(Duration::from_secs),
                "{value:?}"
            );
        }
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }

    #[test]
    fn the_back_off_doubles_is_never_shorter_and_is_capped() {
        let policy = RetryPolicy::new(5, Duration::from_secs(1), Duration::from_secs(10));
        assert_eq!(policy.backoff(0, 0.0), Duration::from_secs(1));
        assert_eq!(policy.backoff(0, 1.0), Duration::from_millis(1500));
        assert_eq!(policy.backoff(2, 0.0), Duration::from_secs(4));
        assert_eq!(policy.backoff(3, 1.0), Duration::from_secs(10));
        assert_eq!(policy.backoff(1000, 9.0), Duration::from_secs(10));
        for _ in 0..1000 {
            assert!((0.0..=1.0).contains(&jitter()));
        }
    }
}
