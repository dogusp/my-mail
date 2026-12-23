//! Time zones: Microsoft's names against IANA's, and what a clock shows where.
//!
//! Microsoft names zones as Windows does (`Turkey Standard Time`) and takes some IANA names too: the page of
//! `dateTimeTimeZone` lists about a hundred (<https://learn.microsoft.com/graph/api/resources/datetimetimezone>,
//! read 2026-12-23) and warns that creating and updating "might not support all" of them. So a zone is always
//! **sent** by its Windows name where it has one, and read by either.
//!
//! **An event keeps the clock, not the moment**: it is written as the clock shows it, with its zone, and the
//! server moves the later meetings of a series with daylight saving time. What the clocks skip in spring is as
//! much later as they skip; what they repeat in autumn is the first of the two.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use my_mail_model::Timestamp;
use serde_json::Value;

use super::windows_zones::{IANA_OF_WINDOWS, WINDOWS_OF_IANA};
use crate::pages::string;
use crate::recurrence::{CalendarDate, Weekday};
use crate::wall_time::WallTime;

/// Names of UTC, by Windows, by IANA and by Outlook.
const UTC_NAMES: &[&str] = &[
    "UTC",
    "Etc/UTC",
    "Etc/GMT",
    "GMT",
    "Z",
    "tzone://Microsoft/Utc",
    "Coordinated Universal Time",
];

fn find(table: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    let at = table.binary_search_by(|(known, _)| (*known).cmp(name));
    at.ok().map(|at| table[at].1)
}

/// The IANA zone Windows calls `name`; `None` when `name` is no Windows name.
#[must_use]
pub fn iana_zone(name: &str) -> Option<&'static str> {
    find(IANA_OF_WINDOWS, name)
}

/// What Windows calls the IANA zone `name` (old names of zones are known too); `None` when it has no name for
/// it.
#[must_use]
pub fn windows_zone(name: &str) -> Option<&'static str> {
    find(WINDOWS_OF_IANA, name)
}

/// A time zone whose clock is known.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// Its IANA name; empty for one that somebody made in Outlook.
    name: String,
    rules: TimeZone,
}

impl Zone {
    /// UTC.
    #[must_use]
    pub fn utc() -> Self {
        Self {
            name: "UTC".to_owned(),
            rules: TimeZone::UTC,
        }
    }

    /// The zone Windows or IANA calls `name`. `None` for a name nobody knows, such as Outlook's
    /// `tzone://Microsoft/Custom` ("a legacy custom time zone").
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let name = name.trim();
        if UTC_NAMES.iter().any(|utc| utc.eq_ignore_ascii_case(name)) {
            return Some(Self::utc());
        }
        let name = iana_zone(name).unwrap_or(name);
        let rules = TimeZone::get(name).ok()?;
        Some(Self {
            name: rules.iana_name().unwrap_or(name).to_owned(),
            rules,
        })
    }

    /// Its IANA name; `None` for one made in Outlook.
    #[must_use]
    pub fn iana(&self) -> Option<&str> {
        (!self.name.is_empty()).then_some(self.name.as_str())
    }

    /// The name to send to Microsoft: Windows' where it has one. `None` for one made in Outlook.
    #[must_use]
    pub fn microsoft(&self) -> Option<&str> {
        self.iana().map(|name| windows_zone(name).unwrap_or(name))
    }

    /// The moment the clock shows `date` and the time of day there.
    fn at(&self, there: DateTime) -> Option<Timestamp> {
        let moment = there.to_zoned_datetime(self.rules.clone()).ok()?;
        Some(Timestamp::from_unix_millis(
            moment.timestamp().as_millisecond(),
        ))
    }

    /// The moment `time` is, read on this zone's clock whatever zone it names.
    #[must_use]
    pub fn moment(&self, time: &WallTime) -> Option<Timestamp> {
        self.at(time.local().parse().ok()?)
    }

    /// When `date` begins there: midnight, or the first moment after it where the clocks skip that.
    #[must_use]
    pub fn midnight(&self, date: CalendarDate) -> Timestamp {
        let (year, month, day) = date.year_month_day();
        let civil = i16::try_from(year)
            .ok()
            .zip(i8::try_from(month).ok())
            .zip(i8::try_from(day).ok())
            .and_then(|((year, month), day)| jiff::civil::Date::new(year, month, day).ok());
        civil
            .and_then(|civil| civil.to_zoned_datetime(self.rules.clone()).ok())
            .and_then(|midnight| midnight.start_of_day().ok())
            .map_or_else(
                || date.utc_midnight(),
                |start| Timestamp::from_unix_millis(start.timestamp().as_millisecond()),
            )
    }

    fn civil(&self, at: Timestamp) -> Option<DateTime> {
        let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
        Some(self.rules.to_datetime(at))
    }

    /// What the clock shows at a moment (to the second), under the name Microsoft knows the zone by, or as
    /// UTC for one made in Outlook.
    #[must_use]
    pub fn wall_time(&self, at: Timestamp) -> Option<WallTime> {
        let Some(name) = self.microsoft() else {
            return Some(WallTime::utc(at));
        };
        let there = self.civil(at)?;
        let part = |value: i8| u8::try_from(value).ok();
        WallTime::new(
            (
                u16::try_from(there.year()).ok()?,
                part(there.month())?,
                part(there.day())?,
            ),
            (
                part(there.hour())?,
                part(there.minute())?,
                part(there.second())?,
            ),
            name,
        )
    }

    /// Which day it is there.
    #[must_use]
    pub fn date(&self, at: Timestamp) -> Option<CalendarDate> {
        let there = self.civil(at)?;
        CalendarDate::new(
            u16::try_from(there.year()).ok()?,
            u8::try_from(there.month()).ok()?,
            u8::try_from(there.day()).ok()?,
        )
    }

    /// How many minutes its clock is ahead of UTC at a moment, for the second column of hours.
    #[must_use]
    pub fn minutes_ahead(&self, at: Timestamp) -> Option<i32> {
        let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
        Some(self.rules.to_offset(at).seconds() / 60)
    }

    /// Reads a `timeZoneBase`: a name, or a `customTimeZone` with its own rules.
    ///
    /// The page of `customTimeZone` says that zones ahead of UTC have a positive `bias`; its example
    /// (`getSchedule`: `480` for Seattle, `-60` for its daylight saving time) and the type it comes from
    /// (Windows' `TIME_ZONE_INFORMATION`) have it the other way round: UTC = local time + bias. The example is
    /// followed.
    pub(crate) fn parse(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if let Some(known) = string(object, "name").and_then(Self::named) {
            return Some(known);
        }
        let whole = |value: &Value, name: &str| value.get(name).and_then(Value::as_i64);
        let bias = whole(value, "bias").filter(|bias| bias.abs() < 24 * 60)?;
        let standard = posix_offset(bias);
        let rules = match (value.get("standardOffset"), value.get("daylightOffset")) {
            (Some(winter), Some(summer)) if whole(winter, "month").is_some_and(|m| m != 0) => {
                // A change on one date of one year is no rule.
                if [winter, summer]
                    .iter()
                    .any(|change| whole(change, "year").unwrap_or(0) != 0)
                {
                    return None;
                }
                let saving = whole(summer, "daylightBias").filter(|bias| bias.abs() <= 180)?;
                format!(
                    "<STD>{standard}<DST>{},{},{}",
                    posix_offset(bias + saving),
                    posix_change(summer)?,
                    posix_change(winter)?
                )
            }
            _ => format!("<STD>{standard}"),
        };
        Some(Self {
            name: String::new(),
            rules: TimeZone::posix(&rules).ok()?,
        })
    }
}

/// Minutes west of Greenwich, as POSIX writes them.
fn posix_offset(minutes: i64) -> String {
    let sign = if minutes < 0 { "-" } else { "" };
    let minutes = minutes.abs();
    format!("{sign}{}:{:02}", minutes / 60, minutes % 60)
}

/// "The second Sunday of March at 2:00", as POSIX writes it; the fifth is the last on both sides.
fn posix_change(change: &Value) -> Option<String> {
    let whole = |name: &str, most: i64| {
        change
            .get(name)
            .and_then(Value::as_i64)
            .filter(|value| (1..=most).contains(value))
    };
    let day = Weekday::parse(change.get("dayOfWeek")?)?;
    let day = Weekday::ALL.iter().position(|known| *known == day)?;
    let (hour, minute) = clock(change.get("time")?.as_str()?)?;
    Some(format!(
        "M{}.{}.{day}/{hour}:{minute:02}",
        whole("month", 12)?,
        whole("dayOccurrence", 5)?
    ))
}

/// `08:30:00.0000000`: the hour and the minute.
pub(super) fn clock(time: &str) -> Option<(u8, u8)> {
    let mut parts = time.split(':');
    let mut part = |most: u8| {
        parts
            .next()
            .filter(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|part| part.parse::<u8>().ok())
            .filter(|value| *value <= most)
    };
    Some((part(23)?, part(59)?))
}

#[cfg(test)]
mod tests {
    use my_mail_model::Timestamp;
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn at(text: &str) -> Timestamp {
        crate::text::parse_timestamp(text).unwrap()
    }

    fn wall(text: &str, zone: &str) -> WallTime {
        WallTime::from_json(&json!({"dateTime": text, "timeZone": zone})).unwrap()
    }

    #[test]
    fn both_tables_are_sorted_and_lead_to_zones_that_exist() {
        for table in [IANA_OF_WINDOWS, WINDOWS_OF_IANA] {
            assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0));
        }
        for (windows, iana) in IANA_OF_WINDOWS {
            assert!(TimeZone::get(iana).is_ok(), "{iana}");
            // Two Windows zones may share an IANA zone; the way back is then to one with the same clock.
            let back = windows_zone(iana).unwrap_or("UTC");
            let same = iana_zone(back).unwrap_or("UTC");
            assert_eq!(same, *iana, "{windows}");
        }
        for (iana, windows) in WINDOWS_OF_IANA {
            assert!(iana_zone(windows).is_some() || *windows == "UTC", "{iana}");
        }
    }

    #[test]
    fn a_zone_is_known_by_every_name_and_sent_by_windows_own() {
        for (name, iana, microsoft) in [
            (
                "Turkey Standard Time",
                "Europe/Istanbul",
                "Turkey Standard Time",
            ),
            ("Europe/Istanbul", "Europe/Istanbul", "Turkey Standard Time"),
            (" Europe/Paris ", "Europe/Paris", "Romance Standard Time"),
            ("Asia/Kolkata", "Asia/Kolkata", "India Standard Time"),
            ("Asia/Kathmandu", "Asia/Kathmandu", "Nepal Standard Time"),
            ("Europe/Kyiv", "Europe/Kyiv", "FLE Standard Time"),
            ("UTC", "UTC", "UTC"),
            ("tzone://Microsoft/Utc", "UTC", "UTC"),
            ("etc/gmt", "UTC", "UTC"),
        ] {
            let zone = Zone::named(name).unwrap();
            assert_eq!(zone.iana(), Some(iana), "{name}");
            assert_eq!(zone.microsoft(), Some(microsoft), "{name}");
        }
        for nobody in [
            "",
            "tzone://Microsoft/Custom",
            "Mars/Olympus",
            "../../etc/passwd",
        ] {
            assert_eq!(Zone::named(nobody), None, "{nobody}");
        }
        assert_eq!(windows_zone("Nowhere/Atall"), None);
        assert_eq!(iana_zone("Europe/Berlin"), None);
    }

    #[test]
    fn a_clock_keeps_its_time_over_daylight_saving() {
        let berlin = Zone::named("W. Europe Standard Time").unwrap();
        // The Sunday the clocks go forward (28 March 2027) and back (31 October 2027).
        for (local, moment) in [
            ("2027-03-27T09:00:00", "2027-03-27T08:00:00Z"),
            ("2027-03-28T09:00:00", "2027-03-28T07:00:00Z"),
            // Skipped: 2:30 is 3:30.
            ("2027-03-28T02:30:00", "2027-03-28T01:30:00Z"),
            // Twice: the first.
            ("2027-10-31T02:30:00", "2027-10-31T00:30:00Z"),
            ("2027-10-31T09:00:00", "2027-10-31T08:00:00Z"),
        ] {
            assert_eq!(
                berlin.moment(&wall(local, "UTC")),
                Some(at(moment)),
                "{local}"
            );
        }
        let shown = berlin.wall_time(at("2027-07-01T07:00:00Z")).unwrap();
        assert_eq!(
            (shown.local(), shown.zone()),
            ("2027-07-01T09:00:00", "W. Europe Standard Time")
        );
        assert_eq!(berlin.minutes_ahead(at("2027-07-01T07:00:00Z")), Some(120));
        assert_eq!(berlin.minutes_ahead(at("2027-01-01T07:00:00Z")), Some(60));
        assert_eq!(
            Zone::named("Asia/Kathmandu")
                .unwrap()
                .minutes_ahead(at("2027-01-01T00:00:00Z")),
            Some(345)
        );
    }

    #[test]
    fn a_day_begins_where_it_is() {
        let date = CalendarDate::new(2027, 3, 28).unwrap();
        for (zone, begins) in [
            ("UTC", "2027-03-28T00:00:00Z"),
            ("Europe/Istanbul", "2027-03-27T21:00:00Z"),
            ("America/New_York", "2027-03-28T04:00:00Z"),
        ] {
            let zone = Zone::named(zone).unwrap();
            assert_eq!(zone.midnight(date), at(begins));
            assert_eq!(zone.date(at(begins)), Some(date));
        }
        // Beirut's clocks go forward at midnight: that day begins at one.
        let beirut = Zone::named("Asia/Beirut").unwrap();
        assert_eq!(beirut.midnight(date), at("2027-03-27T22:00:00Z"));
    }

    fn seattles() -> Value {
        json!({
            "@odata.type": "#microsoft.graph.customTimeZone",
            "bias": 480,
            "name": "Customized Time Zone",
            "standardOffset": {"time": "02:00:00.0000000", "dayOccurrence": 1, "dayOfWeek": "sunday", "month": 11, "year": 0},
            "daylightOffset": {"daylightBias": -60, "time": "02:00:00.0000000", "dayOccurrence": 2, "dayOfWeek": "sunday", "month": 3, "year": 0}
        })
    }

    #[test]
    fn a_zone_made_in_outlook_has_its_own_rules() {
        let custom = Zone::parse(&seattles()).unwrap();
        assert_eq!((custom.iana(), custom.microsoft()), (None, None));
        let real = Zone::named("America/Los_Angeles").unwrap();
        for day in 0..400 {
            let moment = Timestamp::from_unix_millis(
                at("2027-01-01T00:30:00Z").unix_millis() + day * 86_400_000,
            );
            assert_eq!(custom.minutes_ahead(moment), real.minutes_ahead(moment));
            // Nobody else knows its name: its times are written in UTC.
            assert_eq!(custom.wall_time(moment), Some(WallTime::utc(moment)));
        }
        let fixed = Zone::parse(&json!({"bias": -345, "name": "Mine"})).unwrap();
        assert_eq!(fixed.minutes_ahead(at("2027-07-01T00:00:00Z")), Some(345));
        let no_saving =
            json!({"bias": 60, "standardOffset": {"month": 0}, "daylightOffset": {"month": 0}});
        let no_saving = Zone::parse(&no_saving).unwrap();
        assert_eq!(
            no_saving.minutes_ahead(at("2027-07-01T00:00:00Z")),
            Some(-60)
        );
        assert_eq!(
            Zone::parse(&json!({"name": "Pacific Standard Time"}))
                .unwrap()
                .iana(),
            Some("America/Los_Angeles")
        );
    }

    #[test]
    fn a_zone_whose_rules_make_no_sense_is_none() {
        let with = |part: &str, name: &str, value: Value| {
            let mut zone = seattles();
            zone[part][name] = value;
            zone
        };
        for bad in [
            json!(null),
            json!({}),
            json!({"name": "Mine"}),
            json!({"bias": 1440}),
            json!({"bias": "480"}),
            with("standardOffset", "year", json!(2026)),
            with("standardOffset", "month", json!(13)),
            with("standardOffset", "dayOccurrence", json!(6)),
            with("standardOffset", "dayOfWeek", json!("someday")),
            with("standardOffset", "time", json!("2:00")),
            with("standardOffset", "time", json!("25:00:00")),
            with("daylightOffset", "daylightBias", json!(-900)),
            with("daylightOffset", "daylightBias", json!(null)),
        ] {
            assert_eq!(Zone::parse(&bad), None, "{bad}");
        }
    }

    proptest! {
        /// What a clock shows, read back, is the same moment, unless the clocks repeat that hour.
        #[test]
        fn a_moment_goes_to_a_clock_and_back(
            index in 0..WINDOWS_OF_IANA.len(),
            seconds in 1_700_000_000_i64..2_100_000_000,
        ) {
            let Some(zone) = Zone::named(WINDOWS_OF_IANA[index].0) else {
                // A name this computer's database has dropped.
                return Ok(());
            };
            let moment = Timestamp::from_unix_millis(seconds * 1000);
            let shown = zone.wall_time(moment).unwrap();
            let back = zone.moment(&shown).unwrap();
            let apart = moment.unix_millis() - back.unix_millis();
            if apart != 0 {
                // The second time that hour comes: the offset changed in between.
                prop_assert!(apart > 0 && apart <= 3 * 3_600_000, "{} ms", apart);
                prop_assert_ne!(zone.minutes_ahead(moment), zone.minutes_ahead(back));
            }
            // Against a calculation of its own: the moment moved by the offset, read as if it were UTC.
            let ahead = i64::from(zone.minutes_ahead(moment).unwrap()) * 60_000;
            let moved = Timestamp::from_unix_millis(moment.unix_millis() + ahead);
            let expected = WallTime::utc(moved);
            prop_assert_eq!(shown.local(), expected.local());
        }

        #[test]
        fn any_custom_zone_is_read_or_refused(
            bias in -2000_i64..2000, month in -1_i64..14, week in -1_i64..7, saving in -200_i64..200,
            time in "\\PC{0,12}"
        ) {
            let mut zone = seattles();
            zone["bias"] = json!(bias);
            zone["standardOffset"]["month"] = json!(month);
            zone["daylightOffset"]["dayOccurrence"] = json!(week);
            zone["daylightOffset"]["daylightBias"] = json!(saving);
            zone["daylightOffset"]["time"] = json!(time);
            let _ = Zone::parse(&zone);
        }
    }
}
