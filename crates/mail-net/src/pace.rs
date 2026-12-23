//! The lowest speed of an upload.

use std::time::Duration;

/// Bytes a second, on average. Slower than any line that is of use, faster than a server that only
/// keeps a connection busy.
const LOWEST: u64 = 1024;
/// What an upload may lag behind that: a slow start, a gap.
const SLACK: Duration = Duration::from_mins(10);

/// Tells an upload that crawls from one that is only slow: less than 1 KB a second on average, with ten
/// minutes of slack. A server that takes a few bytes now and then would otherwise keep a connection
/// busy for hours, though none of its silences is long.
///
/// To try again would not be any faster, so this is an error of its own in both clients, and never
/// one after which something is repeated by itself. A connection on which nothing moves at all is
/// found out by the time limit of each piece, as an ordinary failure.
///
/// Only the time spent on sending counts, not the reading of what is sent.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pace {
    sent: u64,
    spent: Duration,
}

impl Pace {
    /// Counts a piece that was sent.
    pub fn count(&mut self, bytes: usize, took: Duration) {
        self.sent = self.sent.saturating_add(bytes as u64);
        self.spent = self.spent.saturating_add(took);
    }

    /// Whether it is no use to go on.
    #[must_use]
    pub fn is_too_slow(&self) -> bool {
        self.spent > SLACK + Duration::from_millis(self.sent.saturating_mul(1000) / LOWEST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_upload_uses_up_its_time() {
        let mut pace = Pace::default();
        assert!(!pace.is_too_slow());
        // Just fast enough, for as long as it takes.
        for _ in 0..100_000 {
            pace.count(1024, Duration::from_secs(1));
        }
        assert!(!pace.is_too_slow());
        pace.count(0, SLACK);
        assert!(!pace.is_too_slow());
        pace.count(0, Duration::from_millis(1));
        assert!(pace.is_too_slow());
    }
}
