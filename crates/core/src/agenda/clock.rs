//! The time as the agenda needs it: the wall clock, the time zone, and waiting for a moment of the
//! wall clock.
//!
//! "10:00" is a time of the wall clock, and the usual timers do not follow it: they stand still
//! while the computer sleeps and know nothing of a clock that is set. On Linux [`SystemClock`] waits
//! with a timer that does (`clock/timerfd.rs`). Elsewhere, and where that cannot be had, it looks at the clock every
//! 20 seconds: what waits for a moment is then late by that much at most, and only after the computer slept or the clock
//! was set.
//!
//! The time zone has no such notice that works on every desktop and inside Flatpak. It is read again
//! each time the agenda wakes, which is every few minutes for the calendar anyway, and whenever the
//! window becomes active.

#[cfg(any(windows, target_os = "macos"))]
#[path = "clock/none.rs"]
mod alarm;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "clock/timerfd.rs"]
mod alarm;

use std::future::Future;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use my_mail_model::Timestamp;

use self::alarm::Alarm;

/// How much the wall clock may drift from the steady one between two looks before it was set, or
/// the computer slept.
const DRIFT_MILLIS: i64 = 20_000;

/// How often the clock is looked at where a timer that follows it cannot be had.
const FALLBACK: Duration = Duration::from_secs(20);

/// The time on two clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Now {
    /// What the wall clock says.
    pub(crate) wall: Timestamp,
    /// Milliseconds on a clock that is never set and stands still during sleep.
    pub(crate) steady: i64,
}

impl Now {
    /// Whether the wall clock was set, or the computer slept, between `earlier` and this.
    pub(crate) fn jumped_since(self, earlier: Self) -> bool {
        let wall = self
            .wall
            .unix_millis()
            .saturating_sub(earlier.wall.unix_millis());
        wall.saturating_sub(self.steady - earlier.steady).abs() > DRIFT_MILLIS
    }
}

/// Where the agenda has the time from.
pub(crate) trait Clock: Send + Sync + 'static {
    /// Now.
    fn now(&self) -> Now;

    /// The user's time zone, as the system has it at this moment.
    fn zone(&self) -> impl Future<Output = TimeZone> + Send;

    /// Waits until the wall clock shows `time`, or it is set, or the computer wakes. It may also
    /// return for no reason: whoever waits looks at the clock again.
    fn until(&self, time: Timestamp) -> impl Future<Output = ()> + Send;
}

/// The computer's clock.
#[derive(Debug)]
pub(crate) struct SystemClock {
    started: Instant,
    alarm: Option<Alarm>,
}

impl SystemClock {
    pub(crate) fn new() -> Self {
        let alarm = Alarm::new()
            .inspect_err(|error| {
                if error.kind() != ErrorKind::Unsupported {
                    tracing::warn!(%error, "no timer follows the wall clock; looking at it now and then");
                }
            })
            .ok();
        Self {
            started: Instant::now(),
            alarm,
        }
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Now {
        Now {
            wall: Timestamp::now(),
            steady: i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX),
        }
    }

    async fn zone(&self) -> TimeZone {
        let read = || {
            // Otherwise a zone found earlier is good for five more minutes.
            jiff::tz::reset_system_time_zone_cache();
            TimeZone::try_system()
        };
        match tokio::task::spawn_blocking(read).await {
            Ok(Ok(zone)) => zone,
            Ok(Err(error)) => {
                tracing::warn!(%error, "the time zone is not known; times are in UTC");
                TimeZone::UTC
            }
            // The runtime is going.
            Err(_) => TimeZone::UTC,
        }
    }

    async fn until(&self, time: Timestamp) {
        if let Some(alarm) = &self.alarm
            && alarm.until(time).await.is_ok()
        {
            return;
        }
        look(time).await;
    }
}

/// Waits for `time`, but no longer than until the clock is to be looked at again.
async fn look(time: Timestamp) {
    let left = time
        .unix_millis()
        .saturating_sub(Timestamp::now().unix_millis());
    let left = Duration::from_millis(u64::try_from(left).unwrap_or(0));
    tokio::time::sleep(left.min(FALLBACK)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn it_waits_for_a_moment_of_the_wall_clock() {
        let clock = SystemClock::new();
        let start = clock.now();
        for wait in [-5_000, 0, 150] {
            let until = Timestamp::from_unix_millis(clock.now().wall.unix_millis() + wait);
            tokio::time::timeout(Duration::from_secs(10), clock.until(until))
                .await
                .unwrap();
        }
        let end = clock.now();
        assert!(end.steady - start.steady >= 140);
        assert!(!end.jumped_since(start));
        // A wait that is given up leaves nothing behind.
        let later = Timestamp::from_unix_millis(end.wall.unix_millis() + 3_600_000);
        let given_up = tokio::time::timeout(Duration::from_millis(20), clock.until(later)).await;
        assert!(given_up.is_err());
        // The system has some time zone, or UTC.
        let _ = clock.zone().await;
    }

    /// Where no timer follows the clock.
    #[tokio::test(start_paused = true)]
    async fn otherwise_it_looks_at_the_clock_every_20_seconds() {
        let now = Timestamp::now().unix_millis();
        for (from_now, waits) in [(-5_000, 0), (0, 0), (5_000, 5), (3_600_000, 20)] {
            let begun = tokio::time::Instant::now();
            look(Timestamp::from_unix_millis(now + from_now)).await;
            // The wall clock goes on by itself meanwhile.
            let off = begun.elapsed().abs_diff(Duration::from_secs(waits));
            assert!(off < Duration::from_secs(1), "{from_now}: {off:?}");
        }
    }

    #[test]
    fn sleep_and_a_clock_that_is_set_are_jumps() {
        let now = |wall, steady| Now {
            wall: Timestamp::from_unix_millis(wall),
            steady,
        };
        let before = now(1_000_000, 500_000);
        assert!(!now(1_060_000, 560_000).jumped_since(before));
        assert!(!now(1_061_000, 560_000).jumped_since(before));
        assert!(
            now(4_600_000, 501_000).jumped_since(before),
            "slept an hour"
        );
        assert!(now(0, 501_000).jumped_since(before), "set back");
    }
}
