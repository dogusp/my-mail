//! When to try again, and after how long.
//!
//! A request is never sent again sooner than the answer asked. Without a `Retry-After` the wait doubles with every retry and is
//! spread by chance, so that many clients held back together do not come back together.

use std::time::{Duration, SystemTime};

/// How throttling and transient failures are retried. Each client has its own defaults, after what its service recommends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetryPolicy {
    /// How many times one request is sent again after its first attempt.
    pub max_retries: u32,
    /// The first back-off when the answer names no time; it doubles with each retry.
    pub base_delay: Duration,
    /// The longest wait a client sits through. A longer back-off is cut to it; what becomes of a longer `Retry-After` the
    /// client says.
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

    /// The wait before retry number `retry` (0 for the first): `base_delay × 2^retry`, spread by `jitter`, and at most
    /// [`max_delay`](Self::max_delay).
    #[must_use]
    pub fn backoff(&self, retry: u32, jitter: Jitter) -> Duration {
        self.scaled(retry, jitter.factor())
    }

    fn scaled(&self, retry: u32, factor: f64) -> Duration {
        let whole = self.base_delay.saturating_mul(2_u32.saturating_pow(retry));
        Duration::try_from_secs_f64(whole.as_secs_f64() * factor)
            .unwrap_or(self.max_delay)
            .min(self.max_delay)
    }
}

/// Which way chance moves a back-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jitter {
    /// To between half and all of it ("equal jitter").
    Shorter,
    /// To up to half as much again: for a service that names the shortest wait, which chance must not cut.
    Longer,
}

impl Jitter {
    /// A new random factor. Without random numbers a back-off is simply not spread.
    #[must_use]
    pub fn factor(self) -> f64 {
        let mut bytes = [0_u8; 4];
        let chance = getrandom::fill(&mut bytes)
            .is_ok()
            .then(|| f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX));
        self.of(chance)
    }

    /// The factor for a number from 0 to 1.
    fn of(self, chance: Option<f64>) -> f64 {
        match (self, chance) {
            (_, None) => 1.0,
            (Self::Shorter, Some(chance)) => 0.5 + chance / 2.0,
            (Self::Longer, Some(chance)) => 1.0 + chance / 2.0,
        }
    }
}

/// The value of a `Retry-After`: a number of seconds or an HTTP date (RFC 9110 §10.2.3). More than `longest` is read as
/// that, which keeps the arithmetic far from overflowing. `None` when it is neither.
#[must_use]
pub fn retry_after(value: &str, now: SystemTime, longest: Duration) -> Option<Duration> {
    let value = value.trim();
    let wait = if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // Digits only: a number of seconds, however long.
        value.parse().map_or(longest, Duration::from_secs)
    } else {
        let when = httpdate::parse_http_date(value).ok()?;
        when.duration_since(now).unwrap_or(Duration::ZERO)
    };
    Some(wait.min(longest))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_hours(24);

    #[test]
    fn retry_after_is_seconds_or_a_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        for (value, wait) in [
            ("10", Some(10)),
            (" 0 ", Some(0)),
            // 2001-09-09T01:46:50Z is 1_000_000_010.
            ("Sun, 09 Sep 2001 01:46:50 GMT", Some(10)),
            ("Sun, 09 Sep 2001 01:40:00 GMT", Some(0)),
            // Absurd waits are capped, never overflow.
            ("99999999999999999999999", Some(86_400)),
            ("172800", Some(86_400)),
            ("Fri, 09 Sep 2101 01:46:50 GMT", Some(86_400)),
            ("-1", None),
            ("soon", None),
            ("1.5", None),
            ("", None),
            ("+5", None),
            ("5 s", None),
        ] {
            assert_eq!(
                retry_after(value, now, DAY),
                wait.map(Duration::from_secs),
                "{value:?}"
            );
        }
    }

    #[test]
    fn the_back_off_doubles_and_is_capped() {
        let policy = RetryPolicy::new(5, Duration::from_secs(1), Duration::from_secs(10));
        for (retry, factor, millis) in [
            (0, 1.0, 1000),
            (0, 1.5, 1500),
            (1, 0.5, 1000),
            (1, 1.0, 2000),
            (2, 1.0, 4000),
            (3, 1.0, 8000),
            (3, 1.5, 10_000),
            // Cut after it was spread, not before.
            (4, 0.5, 8000),
            (4, 1.0, 10_000),
            (1000, 1.0, 10_000),
        ] {
            let wait = policy.scaled(retry, factor);
            assert_eq!(wait, Duration::from_millis(millis), "{retry} × {factor}");
        }
        let endless = RetryPolicy::new(1, Duration::MAX, Duration::MAX);
        assert_eq!(endless.scaled(9, 1.5), Duration::MAX);
        assert_eq!(
            RetryPolicy::new(1, Duration::ZERO, Duration::ZERO).scaled(3, 1.0),
            Duration::ZERO
        );
    }

    #[test]
    fn chance_moves_a_wait_only_the_way_it_may() {
        assert_eq!(
            [Some(0.0), Some(1.0), None].map(|chance| Jitter::Shorter.of(chance)),
            [0.5, 1.0, 1.0]
        );
        assert_eq!(
            [Some(0.0), Some(1.0), None].map(|chance| Jitter::Longer.of(chance)),
            [1.0, 1.5, 1.0]
        );
        let policy = RetryPolicy::new(5, Duration::from_secs(1), Duration::from_secs(10));
        for _ in 0..1000 {
            assert!((0.5..=1.0).contains(&Jitter::Shorter.factor()));
            assert!((1.0..=1.5).contains(&Jitter::Longer.factor()));
            assert!(policy.backoff(0, Jitter::Longer) >= policy.base_delay);
            assert!(policy.backoff(0, Jitter::Shorter) <= policy.base_delay);
        }
    }
}
