//! When to try again, and after how long, at Google.
//!
//! Google: "Start retry periods at least one second after the error" and double them
//! (<https://developers.google.com/workspace/gmail/api/guides/handle-errors>), with "a random
//! number of milliseconds" on top (the uploads guide): [`Jitter::Longer`](my_mail_web::Jitter::Longer). A request is never
//! sent again sooner than an answer asked; when that is longer than [`RetryPolicy::max_delay`] the client stops and reports
//! it.

use std::time::{Duration, SystemTime};

use my_mail_web::RetryPolicy;
use reqwest::header::{HeaderMap, RETRY_AFTER};

/// Five retries, starting at one second, waiting at most a minute at a time: together a little over
/// half a minute, half of the minute Google counts in.
pub(crate) const POLICY: RetryPolicy =
    RetryPolicy::new(5, Duration::from_secs(1), Duration::from_mins(1));

/// The longest `Retry-After` taken seriously; anything longer is read as this.
const MAX_RETRY_AFTER: Duration = Duration::from_hours(48);

/// A `Retry-After`: a number of seconds or an HTTP date.
pub(crate) fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    my_mail_web::retry_after(value, now, MAX_RETRY_AFTER)
}

pub(crate) fn retry_after(headers: &HeaderMap, now: SystemTime) -> Option<Duration> {
    parse_retry_after(headers.get(RETRY_AFTER)?.to_str().ok()?, now)
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    #[test]
    fn two_days_are_the_longest_wait() {
        let now = SystemTime::UNIX_EPOCH;
        let wait = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, HeaderValue::from_str(value).unwrap());
            retry_after(&headers, now)
        };
        assert_eq!(wait("10"), Some(Duration::from_secs(10)));
        assert_eq!(wait("172801"), Some(Duration::from_hours(48)));
        assert_eq!(wait("soon"), None);
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }
}
