//! What is counted here against what others count: `python-dateutil` for rules and Python's `zoneinfo` for time zones
//! (`tests/oracle/make.py` wrote the files; they share no code with this crate).
//!
//! `MY_MAIL_ICAL_ORACLE=<folder>` compares with larger files of the same kind, made by hand.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_ical::{Calendar, CalendarTime, InstanceTime, Window, Zones};

fn read(name: &str) -> String {
    let folder = std::env::var_os("MY_MAIL_ICAL_ORACLE").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/oracle"),
        PathBuf::from,
    );
    std::fs::read_to_string(folder.join(name)).unwrap()
}

fn utc(text: &str) -> Timestamp {
    let time = CalendarTime::parse(&format!("{text}Z"), None).unwrap();
    Zones::default().moment(&time, &TimeZone::UTC).unwrap()
}

#[test]
fn rules_are_counted_as_dateutil_counts_them() {
    let (mut checked, mut different) = (0, Vec::new());
    for line in read("rules.txt").lines() {
        let mut parts = line.split('|');
        let mut next = || parts.next().unwrap();
        let (start, rule, end, is_whole, times) = (next(), next(), next(), next() == "1", next());
        let text = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT\nEND:VCALENDAR"
        );
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        // `dateutil` was asked for what comes after the start; here the start is always the first.
        let expected: Vec<Timestamp> = std::iter::once(start)
            .chain(times.split(',').filter(|time| !time.is_empty()))
            .map(utc)
            .collect();
        let until = if is_whole {
            utc(end)
        } else {
            *expected.last().unwrap()
        };
        let window = Window {
            from: utc(start),
            until: until + jiff::SignedDuration::from_secs(1),
            zone: TimeZone::UTC,
            most: 1000,
        };
        let expansion = calendar.series[0].expand(&window);
        let found: Vec<Timestamp> = expansion
            .instances
            .iter()
            .map(|instance| match instance.time {
                InstanceTime::Timed { start, .. } => start,
                InstanceTime::AllDay { .. } => panic!("a time"),
            })
            .collect();
        if found != expected {
            different.push(format!("{line}\n    {found:?}"));
            continue;
        }
        assert!(!expansion.is_cut, "{line}");

        // The same from the middle: what is passed over must not change what follows.
        let middle = expected[expected.len() / 2];
        let window = Window {
            from: middle,
            ..window
        };
        let later = calendar.series[0].expand(&window);
        assert_eq!(
            later.instances.len(),
            expected.len() - expected.len() / 2,
            "{line}"
        );
        checked += 1;
    }
    assert!(
        different.is_empty(),
        "{} differ:\n{}",
        different.len(),
        different.join("\n")
    );
    assert!(checked >= 600);
}

#[test]
fn clocks_are_read_as_zoneinfo_reads_them() {
    let zones = Zones::default();
    let mut checked = 0;
    for line in read("zones.txt").lines() {
        let mut parts = line.split('|');
        let mut next = || parts.next().unwrap();
        let (name, shown, moment) = (next(), next(), next());
        let time = CalendarTime::parse(shown, Some(name)).unwrap();
        let found = zones.moment(&time, &TimeZone::UTC).unwrap();
        assert_eq!(found, utc(moment.trim_end_matches('Z')), "{line}");
        checked += 1;
    }
    assert!(checked >= 600);
}

#[test]
fn charsets_are_read_as_python_reads_them() {
    let mut compared = 0;
    for line in read("charsets.txt").lines() {
        let mut words = line.split(' ');
        let page = words.next().unwrap();
        for (byte, expected) in (0x80..=0xFF_u32).zip(words) {
            if expected == "-" {
                continue;
            }
            let expected = u32::from_str_radix(expected, 16).unwrap();
            let expected = char::from_u32(expected).unwrap();
            let card = format!(
                "BEGIN:VCARD\nVERSION:2.1\nFN;CHARSET={page};ENCODING=QUOTED-PRINTABLE:a={byte:02X}b\nEND:VCARD"
            );
            let name = my_mail_ical::Contact::read_all(card.as_bytes()).unwrap()[0].full_name();
            assert_eq!(name, format!("a{expected}b"), "{page} {byte:02X}");
            compared += 1;
        }
    }
    assert!(compared > 2_500, "{compared}");
}
