//! Time zones: by every name programs give them, by the rules in a file, and written for others.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, berlin, series};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use my_mail_ical::{
    Calendar, CalendarTime, Event, Series, ZoneSource, Zones, iana_zone, windows_zone, zone_named,
};

fn name(text: &str) -> Option<String> {
    zone_named(text).map(|zone| match zone.iana_name() {
        Some(name) => name.to_owned(),
        None => zone.to_offset(at("2026-01-01T00:00:00Z")).to_string(),
    })
}

#[test]
fn names_of_all_kinds() {
    for (text, expected) in [
        ("Europe/Berlin", "Europe/Berlin"),
        ("europe/berlin", "Europe/Berlin"),
        ("\"Europe/Berlin\"", "Europe/Berlin"),
        ("W. Europe Standard Time", "Europe/Berlin"),
        (
            "/freeassociation.sourceforge.net/Europe/Berlin",
            "Europe/Berlin",
        ),
        (
            "/mozilla.org/20050126_1/America/Argentina/Buenos_Aires",
            "America/Argentina/Buenos_Aires",
        ),
        ("Z", "UTC"),
        ("tzone://Microsoft/Utc", "UTC"),
        ("GMT+0100", "+01"),
        ("UTC-05:30", "-05:30"),
        ("+0200", "+02"),
    ] {
        assert_eq!(name(text).as_deref(), Some(expected), "{text}");
    }
    for text in [
        "",
        " ",
        "Customized Time Zone",
        "Etc/Unknown",
        "../../etc/passwd",
        "/etc/passwd",
        "+9900",
        "+1",
        "é",
        "Europe/Berlin/",
        "Mars/Olympus",
    ] {
        assert_eq!(name(text), None, "{text}");
    }
    assert_eq!(iana_zone("Romance Standard Time"), Some("Europe/Paris"));
    assert_eq!(
        windows_zone("Europe/Berlin"),
        Some("W. Europe Standard Time")
    );
    assert_eq!(windows_zone("Mars/Olympus"), None);
}

/// What is written for others is read as the same clock, in every zone there is, for the years a calendar is about.
#[test]
fn every_zone_is_described_as_it_is() {
    let start = CalendarTime::parse("20250110T100000", None).unwrap();
    let mut checked = 0;
    for name in jiff::tz::db().available() {
        let name = name.as_str();
        let Some(zone) = zone_named(name) else {
            continue;
        };
        if zone.iana_name() == Some("UTC") || zone.iana_name().is_none() {
            continue;
        }
        let start = CalendarTime::parse(&start.value(), Some(name)).unwrap();
        let event = Event::new("1", &start, &start, at("2026-01-01T00:00:00Z"));
        let text = Series::new(event).to_calendar().to_text();
        assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1, "{name}");
        let text = text.replace("\r\n ", "").replace(name, "Somewhere");
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        let (read, source) = calendar.zones().find("Somewhere", &TimeZone::UTC);
        assert_eq!(source, ZoneSource::File, "{name}");
        // Every 9 hours meets each change within half a day, and also its other side.
        let mut moment: Timestamp = zone.to_timestamp(start.clock()).unwrap();
        while moment < at("2040-01-01T00:00:00Z") {
            assert_eq!(
                read.to_offset(moment),
                zone.to_offset(moment),
                "{name} {moment}\n{text}"
            );
            moment += SignedDuration::from_hours(9);
        }
        checked += 1;
    }
    assert!(checked > 300, "{checked}");
}

#[test]
fn rules_in_a_file() {
    let zone = |lines: &str| {
        let text = format!(
            "BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:Own\n{lines}\nEND:VTIMEZONE\nEND:VCALENDAR"
        );
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        let (zone, source) = calendar.zones().find("Own", &berlin());
        (source == ZoneSource::File).then_some(zone)
    };
    let part = |kind: &str, start: &str, from: &str, to: &str, more: &str| {
        format!(
            "BEGIN:{kind}\nDTSTART:{start}\nTZOFFSETFROM:{from}\nTZOFFSETTO:{to}\n{more}\nEND:{kind}\n"
        )
    };
    let hours = |zone: &TimeZone, moment: &str| zone.to_offset(at(moment)).seconds() / 3600;
    // New York as RFC 5545 has it, with a rule that ends and one that goes on.
    let york = [
        part(
            "DAYLIGHT",
            "19870405T020000",
            "-0500",
            "-0400",
            "RRULE:FREQ=YEARLY;BYMONTH=4;BYDAY=1SU;UNTIL=20060402T070000Z",
        ),
        part(
            "STANDARD",
            "19671029T020000",
            "-0400",
            "-0500",
            "RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU;UNTIL=20061029T060000Z",
        ),
        part(
            "DAYLIGHT",
            "20070311T020000",
            "-0500",
            "-0400",
            "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU",
        ),
        part(
            "STANDARD",
            "20071104T020000",
            "-0400",
            "-0500",
            "RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU",
        ),
    ];
    let york = zone(&york.concat()).unwrap();
    let real = zone_named("America/New_York").unwrap();
    let mut moment = at("1990-01-01T00:00:00Z");
    while moment < at("2060-01-01T00:00:00Z") {
        assert_eq!(york.to_offset(moment), real.to_offset(moment), "{moment}");
        moment += SignedDuration::from_hours(13);
    }
    assert_eq!(
        hours(
            &zone(&part("STANDARD", "19700101T000000", "+0300", "+0300", "")).unwrap(),
            "2026-01-01T00:00:00Z"
        ),
        3
    );
    let dates = zone(
        &(part("STANDARD", "20260101T000000", "+0100", "+0100", "")
            + &part(
                "DAYLIGHT",
                "20260501T000000",
                "+0100",
                "+0200",
                "RDATE:20260501T000000",
            )),
    )
    .unwrap();
    assert_eq!(
        (
            hours(&dates, "2026-04-30T22:59:59Z"),
            hours(&dates, "2026-04-30T23:00:00Z")
        ),
        (1, 2)
    );
    // Nothing to go by: the user's own zone.
    for broken in [
        "",
        "BEGIN:STANDARD\nEND:STANDARD",
        "BEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETTO:rubbish\nEND:STANDARD",
    ] {
        assert!(zone(broken).is_none(), "{broken}");
    }
}

#[test]
fn a_zone_nobody_knows_is_the_users() {
    let series = series("DTSTART;TZID=Mars/Olympus:20261215T100000");
    let start = series.master().unwrap().start().unwrap();
    assert_eq!(start.zone(), Some("Mars/Olympus"));
    let zones = Zones::default();
    assert_eq!(
        zones.moment(&start, &berlin()),
        Some(at("2026-12-15T09:00:00Z"))
    );
    // It is written back with the name it had; there is nothing to describe it with.
    assert!(
        series
            .to_calendar()
            .to_text()
            .contains("DTSTART;TZID=Mars/Olympus:20261215T100000")
    );
}

#[test]
fn the_first_and_the_last_day_of_a_zone_without_midnight() {
    // Beirut's clocks go from 24:00 to 01:00: the day begins at one.
    let beirut = zone_named("Asia/Beirut").unwrap();
    let day = CalendarTime::parse("20260329", None).unwrap();
    let begins = Zones::default().moment(&day, &beirut).unwrap();
    assert_eq!(
        beirut.to_datetime(begins).to_string(),
        "2026-03-29T01:00:00"
    );
}
