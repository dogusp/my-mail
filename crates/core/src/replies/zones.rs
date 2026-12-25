//! Time zones: finding one by its city, and the times of the form on their clocks.

use jiff::tz::{TimeZone, TimeZoneDatabase};
use my_mail_graph::WallTime;
use my_mail_model::{Timestamp, iana_zone};

use super::view::{LocalMinute, Zone};

/// How many zones are offered at a time.
const MOST: usize = 20;

/// The parts of the world zones are named by. The database has other names too (`US/Pacific`,
/// `SystemV/…`, `Etc/GMT+3`, whose sign is the wrong way round for most readers).
const AREAS: &[&str] = &[
    "Africa",
    "America",
    "Antarctica",
    "Arctic",
    "Asia",
    "Atlantic",
    "Australia",
    "Europe",
    "Indian",
    "Pacific",
];

/// The zone called `name`, by IANA or by Windows, and its IANA name.
pub(crate) fn known(name: &str) -> Option<(String, TimeZone)> {
    let name = iana_zone(name).unwrap_or(match name {
        "UTC" => "Etc/UTC",
        "tzone://Microsoft/Utc" => "UTC",
        name => name,
    });
    let zone = TimeZone::get(name).ok()?;
    let name = zone.iana_name().unwrap_or(name).to_owned();
    Some((name, zone))
}

/// The moment a wall time of the server means; `None` when nobody knows its zone.
pub(super) fn moment(time: &WallTime) -> Option<Timestamp> {
    time.moment().or_else(|| {
        let (_, zone) = known(time.zone())?;
        let there: jiff::civil::DateTime = time.local().parse().ok()?;
        let moment = there.to_zoned_datetime(zone).ok()?.timestamp();
        Some(Timestamp::from_unix_millis(moment.as_millisecond()))
    })
}

/// `at` on the clock of `zone`.
pub(super) fn on_clock(at: Timestamp, zone: &TimeZone) -> Option<LocalMinute> {
    let (day, hour, minute) = crate::times::local(at, zone)?;
    let (year, month, day) = day.date();
    Some(LocalMinute {
        year,
        month,
        day,
        hour,
        minute,
    })
}

/// The moment it is `minute` in `zone`; `None` when there is no such day or time. One the clocks skip
/// is as much later as they skip, one they repeat is the first.
pub(super) fn of_clock(minute: LocalMinute, zone: &TimeZone) -> Option<Timestamp> {
    let there = jiff::civil::DateTime::new(
        i16::try_from(minute.year).ok()?,
        i8::try_from(minute.month).ok()?,
        i8::try_from(minute.day).ok()?,
        i8::try_from(minute.hour).ok()?,
        i8::try_from(minute.minute).ok()?,
        0,
        0,
    );
    let moment = there.ok()?.to_zoned_datetime(zone.clone()).ok()?;
    Some(Timestamp::from_unix_millis(
        moment.timestamp().as_millisecond(),
    ))
}

/// What the clocks of the zone `to` say when those of `from` say `minute`.
pub(super) fn moved(minute: LocalMinute, from: &str, to: &str) -> Option<LocalMinute> {
    if from == to {
        return Some(minute);
    }
    let ((_, from), (_, to)) = (known(from)?, known(to)?);
    on_clock(of_clock(minute, &from)?, &to)
}

/// The zone with this IANA name, as it is offered; `None` when `database` has none.
pub(crate) fn named(
    database: &TimeZoneDatabase,
    id: &str,
    at: Timestamp,
    computers: Option<&str>,
    mailboxes: Option<&str>,
) -> Option<Zone> {
    let found = database.get(id).ok()?;
    let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
    Some(Zone {
        city: city(id),
        offset_minutes: found.to_offset(at).seconds() / 60,
        is_computers: computers == Some(id),
        is_mailboxes: mailboxes == Some(id),
        id: id.to_owned(),
    })
}

/// Finds zones for `text` in `database`: those whose city starts with it first, then those with a word
/// that does, then those of an area or a longer name. `computers` and `mailboxes` always come, first.
pub(crate) fn find(
    database: &TimeZoneDatabase,
    text: &str,
    at: Timestamp,
    computers: Option<&str>,
    mailboxes: Option<&str>,
) -> Vec<Zone> {
    let mut ids: Vec<String> = Vec::new();
    for own in [computers, mailboxes].into_iter().flatten() {
        if !ids.iter().any(|id| id == own) {
            ids.push(own.to_owned());
        }
    }
    let text = plain(text);
    if !text.is_empty() {
        let mut matching: Vec<(u8, String, String)> = database
            .available()
            .filter_map(|name| {
                let id = name.as_str();
                let (area, _) = id.split_once('/').unwrap_or(("", id));
                if id != "UTC" && !AREAS.contains(&area) {
                    return None;
                }
                let city = plain(&city(id));
                let whole = plain(id);
                let rank = if city.starts_with(&text) {
                    0
                } else if city.split(' ').any(|word| word.starts_with(&text)) {
                    1
                } else if whole.contains(&text) {
                    2
                } else {
                    return None;
                };
                Some((rank, city, id.to_owned()))
            })
            .collect();
        matching.sort();
        let found = matching.into_iter().map(|(_, _, id)| id);
        let found: Vec<String> = found.filter(|id| !ids.contains(id)).collect();
        ids.extend(found);
    }
    let zone = |id: &String| named(database, id, at, computers, mailboxes);
    ids.iter().filter_map(zone).take(MOST).collect()
}

/// The city in a zone's name.
/// The city of the zone `name`, and how far it is ahead of UTC when its clocks show `minute`.
pub(super) fn clock(name: &str, minute: LocalMinute) -> Option<(String, i32)> {
    let (id, zone) = known(name)?;
    let at = of_clock(minute, &zone)?;
    let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
    Some((city(&id), zone.to_offset(at).seconds() / 60))
}

fn city(id: &str) -> String {
    let last = id.rsplit('/').next().unwrap_or(id);
    last.replace('_', " ")
}

/// Letters as they are compared: lower case, and what separates words is a space.
fn plain(text: &str) -> String {
    let text = text.trim().to_lowercase();
    text.replace(['_', '/', '-', '\u{307}'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment_of(text: &str) -> Timestamp {
        let at: jiff::Timestamp = text.parse().unwrap();
        Timestamp::from_unix_millis(at.as_millisecond())
    }

    fn ids(text: &str) -> Vec<String> {
        let at = moment_of("2026-12-22T12:00:00Z");
        let home = Some("Europe/Istanbul");
        let found = find(jiff::tz::db(), text, at, home, Some("Europe/London"));
        found.into_iter().map(|zone| zone.id).collect()
    }

    #[test]
    fn a_zone_is_found_by_its_city() {
        assert_eq!(ids(" "), ["Europe/Istanbul", "Europe/London"]);
        let found = ids("new y");
        assert_eq!(
            found[..3],
            ["Europe/Istanbul", "Europe/London", "America/New_York"]
        );
        assert!(ids("york").contains(&"America/New_York".to_owned()));
        assert!(ids("pacific/au").contains(&"Pacific/Auckland".to_owned()));
        assert_eq!(
            ids("istanbul")
                .iter()
                .filter(|id| *id == "Europe/Istanbul")
                .count(),
            1
        );
        assert_eq!(ids("a").len(), MOST);
        assert!(!ids("gmt").iter().any(|id| id.starts_with("Etc")));
    }

    #[test]
    fn a_zone_has_the_offset_of_the_day_asked_about() {
        let of = |at: &str| {
            let at = moment_of(at);
            find(jiff::tz::db(), "", at, None, Some("Europe/London"))[0].clone()
        };
        let winter = of("2026-12-22T12:00:00Z");
        assert_eq!((winter.offset_minutes, winter.city.as_str()), (0, "London"));
        assert!(winter.is_mailboxes && !winter.is_computers);
        assert_eq!(of("2026-07-01T12:00:00Z").offset_minutes, 60);
    }

    #[test]
    fn a_clock_has_its_city_and_the_offset_of_that_day() {
        let at = |month| LocalMinute {
            year: 2027,
            month,
            day: 4,
            hour: 8,
            minute: 0,
        };
        let berlin = |month| clock("Europe/Berlin", at(month));
        assert_eq!(berlin(1), Some(("Berlin".to_owned(), 60)));
        assert_eq!(berlin(7), Some(("Berlin".to_owned(), 120)));
        assert_eq!(clock("Nowhere/Atall", at(1)), None);
        assert_eq!(berlin(13), None);
    }

    #[test]
    fn times_go_to_a_clock_and_back() {
        let (_, zone) = known("W. Europe Standard Time").unwrap();
        let at = moment_of("2027-01-04T07:00:00Z");
        let there = on_clock(at, &zone).unwrap();
        assert_eq!((there.day, there.hour), (4, 8));
        assert_eq!(of_clock(there, &zone), Some(at));
        // The hour that is skipped on the last Sunday of March.
        let skipped = LocalMinute {
            year: 2027,
            month: 3,
            day: 28,
            hour: 2,
            minute: 30,
        };
        assert_eq!(
            of_clock(skipped, &zone),
            Some(moment_of("2027-03-28T01:30:00Z"))
        );
        for wrong in [
            LocalMinute { month: 13, ..there },
            LocalMinute { day: 32, ..there },
            LocalMinute { hour: 24, ..there },
            LocalMinute {
                minute: 255,
                ..there
            },
        ] {
            assert_eq!(of_clock(wrong, &zone), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_time_of_the_server_is_a_moment_in_any_zone_it_names() {
        let at = |zone: &str| moment(&WallTime::new((2027, 1, 4), (9, 0, 0), zone).unwrap());
        let nine = moment_of("2027-01-04T09:00:00Z").unix_millis();
        for (zone, hours) in [
            ("UTC", 0),
            ("tzone://Microsoft/Utc", 0),
            ("Turkey Standard Time", 3),
            ("America/New_York", -5),
        ] {
            let expected = nine - hours * 3_600_000;
            assert_eq!(at(zone).unwrap().unix_millis(), expected, "{zone}");
        }
        assert_eq!(at("Customized Time Zone"), None);
    }
}
