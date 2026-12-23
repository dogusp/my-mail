//! Times: units of 100 ns since 1601, in UTC ([MS-DTYP] 2.3.3).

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

#[cfg(test)]
mod tests {
    use super::*;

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
