//! Days on the calendar, as the server keeps them.
//!
//! A flag is due on a day; Graph keeps moments. The start of the day here is sent, on the clock of
//! UTC, which every mailbox knows (not every one knows every zone's name). Read back, a moment is the
//! day it falls on twelve hours later: that is the same day for the midnight sent from here and
//! for the UTC midnights some of Microsoft's own clients write, in every zone within twelve hours
//! of UTC.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp as Instant};
use my_mail_graph::WallTime;
use my_mail_model::{Day, FlagDates, Timestamp};

/// The start of `day` in `zone`, for the server.
pub(super) fn to_server(day: Day, zone: &TimeZone) -> Option<WallTime> {
    let (year, month, day) = day.date();
    let date = Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()?;
    let start = date.to_zoned_datetime(zone.clone()).ok()?.timestamp();
    Some(WallTime::utc(Timestamp::from_unix_millis(
        start.as_millisecond(),
    )))
}

/// The day the server means by `time`, for somebody in `zone`.
pub(super) fn from_server(time: &WallTime, zone: &TimeZone) -> Option<Day> {
    let date = match time.moment() {
        Some(moment) => Instant::from_millisecond(moment.unix_millis())
            .ok()?
            .checked_add(SignedDuration::from_hours(12))
            .ok()?
            .to_zoned_datetime(zone.clone())
            .date(),
        // In a zone of its own: the day it says there.
        None => time.local().get(..10)?.parse().ok()?,
    };
    Day::new(
        u16::try_from(date.year()).ok()?,
        u8::try_from(date.month()).ok()?,
        u8::try_from(date.day()).ok()?,
    )
}

/// Both days of a flag.
pub(super) fn dates(times: &(WallTime, WallTime), zone: &TimeZone) -> Option<FlagDates> {
    Some(FlagDates {
        start: from_server(&times.0, zone)?,
        due: from_server(&times.1, zone)?,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    #[test]
    fn the_start_of_the_day_here_is_sent_on_the_clock_of_utc() {
        let day = Day::new(2026, 12, 24).unwrap();
        let sent = to_server(day, &zone("Europe/Istanbul")).unwrap();
        assert_eq!((sent.local(), sent.zone()), ("2026-12-23T21:00:00", "UTC"));
        let sent = to_server(day, &zone("America/New_York")).unwrap();
        assert_eq!(sent.local(), "2026-12-24T05:00:00");
    }

    #[test]
    fn a_utc_midnight_is_that_day_everywhere() {
        let time = WallTime::midnight((2026, 12, 24), "UTC").unwrap();
        for name in [
            "Europe/Istanbul",
            "America/Los_Angeles",
            "Asia/Tokyo",
            "UTC",
        ] {
            assert_eq!(
                from_server(&time, &zone(name)),
                Day::new(2026, 12, 24),
                "{name}"
            );
        }
    }

    #[test]
    fn a_time_in_another_zone_is_the_day_it_says() {
        let time = WallTime::midnight((2026, 12, 24), "Pacific Standard Time").unwrap();
        assert_eq!(
            from_server(&time, &zone("Asia/Tokyo")),
            Day::new(2026, 12, 24)
        );
    }

    proptest! {
        #[test]
        fn a_day_comes_back_as_itself(
            days in 0_i64..40_000,
            name in prop::sample::select(vec![
                "Europe/Istanbul", "America/Los_Angeles", "Asia/Tokyo", "UTC",
                "America/Sao_Paulo", "Africa/Cairo", "Pacific/Pago_Pago",
            ]),
        ) {
            let (day, zone) = (Day::from_epoch_days(days).unwrap(), zone(name));
            let sent = to_server(day, &zone).unwrap();
            prop_assert_eq!(from_server(&sent, &zone), Some(day));
        }
    }
}
