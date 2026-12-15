//! Points in time, as my-mail stores them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A point in time: whole milliseconds since the Unix epoch (1970-01-01 00:00:00 UTC), negative
/// before it. Milliseconds are as precise as anything mail carries, and an integer sorts and
/// stores without loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

impl Timestamp {
    /// The point `millis` milliseconds after the Unix epoch.
    #[must_use]
    pub const fn from_unix_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// Milliseconds since the Unix epoch.
    #[must_use]
    pub const fn unix_millis(self) -> i64 {
        self.0
    }

    /// The current time of the system clock.
    #[must_use]
    pub fn now() -> Self {
        Self::from(SystemTime::now())
    }

    /// The same point as a [`SystemTime`].
    #[must_use]
    pub fn to_system_time(self) -> SystemTime {
        let offset = Duration::from_millis(self.0.unsigned_abs());
        // Every i64 of milliseconds fits in Linux's SystemTime (an i64 of seconds), so neither
        // checked operation fails there; the epoch is only a fallback that keeps this total.
        if self.0 >= 0 {
            UNIX_EPOCH.checked_add(offset)
        } else {
            UNIX_EPOCH.checked_sub(offset)
        }
        .unwrap_or(UNIX_EPOCH)
    }
}

impl From<SystemTime> for Timestamp {
    /// Truncates to whole milliseconds (towards the past); a time beyond the ±292 million years an
    /// `i64` of milliseconds covers is clamped to the nearest end.
    fn from(time: SystemTime) -> Self {
        match time.duration_since(UNIX_EPOCH) {
            Ok(after) => Self(i64::try_from(after.as_millis()).unwrap_or(i64::MAX)),
            Err(before) => {
                let before = before.duration();
                // Round away from the epoch, so the result never lies after `time`.
                let millis =
                    before.as_millis() + u128::from(before.subsec_nanos() % 1_000_000 != 0);
                Self(i64::try_from(millis).map_or(i64::MIN, |millis| -millis))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_epoch_is_zero() {
        assert_eq!(Timestamp::from(UNIX_EPOCH).unix_millis(), 0);
        assert_eq!(Timestamp::from_unix_millis(0).to_system_time(), UNIX_EPOCH);
    }

    #[test]
    fn times_after_the_epoch_truncate_to_milliseconds() {
        let time = UNIX_EPOCH + Duration::new(1_765_800_000, 123_999_999);
        assert_eq!(Timestamp::from(time).unix_millis(), 1_765_800_000_123);
    }

    #[test]
    fn times_before_the_epoch_round_towards_the_past() {
        let time = UNIX_EPOCH - Duration::new(1, 500_000);
        assert_eq!(Timestamp::from(time).unix_millis(), -1_001);
        let exact = UNIX_EPOCH - Duration::from_millis(1_000);
        assert_eq!(Timestamp::from(exact).unix_millis(), -1_000);
    }

    #[test]
    fn times_out_of_range_are_clamped() {
        let far_future = UNIX_EPOCH + Duration::from_secs(u64::MAX >> 1);
        assert_eq!(Timestamp::from(far_future).unix_millis(), i64::MAX);
        let far_past = UNIX_EPOCH - Duration::from_secs(u64::MAX >> 1);
        assert_eq!(Timestamp::from(far_past).unix_millis(), i64::MIN);
    }

    #[test]
    fn the_extremes_convert_back() {
        let max = Timestamp::from_unix_millis(i64::MAX).to_system_time();
        assert_eq!(Timestamp::from(max).unix_millis(), i64::MAX);
        let min = Timestamp::from_unix_millis(i64::MIN).to_system_time();
        assert_eq!(Timestamp::from(min).unix_millis(), i64::MIN);
    }

    #[test]
    fn now_is_the_system_clock() {
        let before = Timestamp::from(SystemTime::now());
        let now = Timestamp::now();
        let after = Timestamp::from(SystemTime::now());
        assert!(before <= now && now <= after);
    }

    proptest! {
        #[test]
        fn milliseconds_round_trip(millis in any::<i64>()) {
            let stamp = Timestamp::from_unix_millis(millis);
            prop_assert_eq!(Timestamp::from(stamp.to_system_time()), stamp);
        }
    }
}
