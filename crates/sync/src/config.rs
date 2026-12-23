//! How often the engine asks the server, and how it waits when something is wrong. The values and
//! their reasons are in `docs/ARCHITECTURE.md` §5, "The sync engine".

use std::time::Duration;

/// The engine's timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SyncConfig {
    /// How often the open folder and the Inbox are checked.
    pub watched_every: Duration,
    /// How often the folder list is checked. Its answer carries every changed folder's counts, so
    /// a folder whose counts moved is checked right after, without waiting for its own turn.
    pub folders_every: Duration,
    /// How often every other folder is checked.
    pub others_every: Duration,
    /// How often the account's own addresses are asked for.
    pub addresses_every: Duration,
    /// How often the mailbox's list of categories is asked for.
    pub categories_every: Duration,
    /// Opening a folder checks it at once unless it was checked this recently.
    pub fresh_for: Duration,
    /// A folder something was just written to is looked at once, and again this long after the last
    /// write: the server's list of changes can lag behind the write.
    pub after_write: [Duration; 2],
    /// How often a folder is looked at because of writes at most, however many there are.
    pub writes_every: Duration,
    /// How long the server has to be slow (throttling, or failing for a moment) before the status
    /// says so.
    pub slow_after: Duration,
    /// The waits after a failure.
    pub backoff: Backoff,
    /// The waits before asking again for a single message the server failed to give.
    pub message_backoff: Backoff,
    /// The waits while Microsoft cannot be reached and no portal says when the network is back.
    pub offline_backoff: Backoff,
}

impl Default for SyncConfig {
    /// The open folder and the Inbox every 30 seconds, the folder list every minute, every other
    /// folder every 15 minutes, the addresses once a day, the categories once an hour; "slow" after two minutes (DESIGN §3.1);
    /// after a failure 30 seconds to 15 minutes, for a single message 5 minutes to a day, offline 5 seconds to 5 minutes.
    fn default() -> Self {
        Self {
            watched_every: Duration::from_secs(30),
            folders_every: Duration::from_mins(1),
            others_every: Duration::from_mins(15),
            addresses_every: Duration::from_hours(24),
            categories_every: Duration::from_hours(1),
            fresh_for: Duration::from_secs(5),
            after_write: [Duration::from_secs(5), Duration::from_secs(20)],
            writes_every: Duration::from_secs(3),
            slow_after: Duration::from_mins(2),
            backoff: Backoff {
                first: Duration::from_secs(30),
                longest: Duration::from_mins(15),
            },
            message_backoff: Backoff {
                first: Duration::from_mins(5),
                longest: Duration::from_hours(24),
            },
            offline_backoff: Backoff {
                first: Duration::from_secs(5),
                longest: Duration::from_mins(5),
            },
        }
    }
}

/// A wait that doubles with each failure in a row, spread at random between half of itself and
/// all of it, so that clients that failed together do not all come back together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    /// The wait after the first failure.
    pub first: Duration,
    /// The longest wait.
    pub longest: Duration,
}

impl Backoff {
    /// The wait after `failures` failures in a row (1 for the first), at `fraction` (0.5 to 1) of
    /// its full length.
    pub(crate) fn wait(self, failures: u32, fraction: f64) -> Duration {
        let factor = 2_u32.saturating_pow(failures.saturating_sub(1));
        self.first
            .saturating_mul(factor)
            .min(self.longest)
            .mul_f64(fraction.clamp(0.5, 1.0))
    }
}

/// A random fraction between 0.5 and 1. Without random numbers the back-off is simply not spread.
pub(crate) fn jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    match getrandom::fill(&mut bytes) {
        Ok(()) => 0.5 + f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX) / 2.0,
        Err(_) => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_up_to_the_longest() {
        let backoff = Backoff {
            first: Duration::from_secs(10),
            longest: Duration::from_secs(60),
        };
        let waits: Vec<u64> = (0..6).map(|n| backoff.wait(n, 1.0).as_secs()).collect();
        assert_eq!(waits, [10, 10, 20, 40, 60, 60]);
        assert_eq!(backoff.wait(u32::MAX, 1.0), Duration::from_secs(60));
        assert_eq!(backoff.wait(1, 0.0), Duration::from_secs(5));
        assert_eq!(backoff.wait(1, 9.0), Duration::from_secs(10));
    }

    #[test]
    fn the_jitter_stays_between_half_and_all() {
        for _ in 0..1000 {
            assert!((0.5..=1.0).contains(&jitter()));
        }
    }

    #[test]
    fn the_default_stays_far_below_outlooks_limit() {
        // Outlook allows 10 000 requests per mailbox in 10 minutes. With 500 folders and three
        // of them watched, idle checks are a small part of it.
        let config = SyncConfig::default();
        let window = Duration::from_mins(10).as_secs_f64();
        let requests = 3.0 * window / config.watched_every.as_secs_f64()
            + window / config.folders_every.as_secs_f64()
            + 500.0 * window / config.others_every.as_secs_f64();
        assert!(requests < 1_000.0, "{requests}");
    }
}
