//! Times: units of 100 ns since 1601, in UTC ([MS-DTYP] 2.3.3).

use jiff::SignedDuration;
use jiff::civil::DateTime;
use my_mail_model::Timestamp;

/// 1601 to 1970, in milliseconds.
const TO_1970: i64 = 11_644_473_600_000;
/// Midnight of 1 January 4501, which stands for "no date", and everything after it.
const NEVER: u64 = 0x0cb3_4557_a3dd_4000;

/// The time `ticks` says; `None` for no date and one before there was mail.
pub(crate) fn timestamp(ticks: u64) -> Option<Timestamp> {
    if ticks >= NEVER {
        return None;
    }
    let millis = i64::try_from(ticks / 10_000).ok()? - TO_1970;
    (millis > 0).then(|| Timestamp::from_unix_millis(millis))
}

/// What a clock in UTC showed at `ticks`, to the second, also before 1970: people were born then. `None` for no date.
pub(crate) fn clock(ticks: u64) -> Option<DateTime> {
    if ticks == 0 || ticks >= NEVER {
        return None;
    }
    let seconds = i64::try_from(ticks / 10_000_000).ok()?;
    let start = DateTime::constant(1601, 1, 1, 0, 0, 0, 0);
    start.checked_add(SignedDuration::from_secs(seconds)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        let shown = |ticks| clock(ticks).map(|at| at.to_string());
        assert_eq!(
            shown(130_383_151_200_000_000).as_deref(),
            Some("2014-03-03T10:12:00")
        );
        // 30 January 1961.
        assert_eq!(
            shown(113_629_824_000_000_000).as_deref(),
            Some("1961-01-30T00:00:00")
        );
        assert_eq!(shown(NEVER - 1).as_deref(), Some("4500-12-31T23:59:59"));
        for ticks in [0, NEVER, u64::MAX] {
            assert_eq!(shown(ticks), None);
        }
    }

    #[test]
    fn times() {
        let millis = |ticks| timestamp(ticks).map(Timestamp::unix_millis);
        // 3 March 2014, 10:12 UTC.
        assert_eq!(millis(130_383_151_200_000_000), Some(1_393_841_520_000));
        assert_eq!(millis(0), None);
        assert_eq!(millis(116_444_736_000_000_000), None);
        assert_eq!(millis(116_444_736_000_010_000), Some(1));
        assert_eq!(millis(NEVER), None);
        assert!(millis(NEVER - 1).is_some());
        assert_eq!(millis(u64::MAX), None);
    }
}
