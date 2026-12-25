//! Many events in one file.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

use jiff::tz::TimeZone;
use my_mail_ical::{Calendar, Gathering, ZoneSource};
use proptest::prelude::*;

/// A zone called `name` that is always so many hours off.
fn zone(name: &str, hours: u8) -> String {
    format!(
        "BEGIN:VTIMEZONE\r\nTZID:{name}\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+{hours:02}00\r\n\
         TZOFFSETTO:+{hours:02}00\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n"
    )
}

fn event(uid: &str, zones: &str, named: &str) -> Calendar {
    let text = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:PUBLISH\r\n{zones}BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART;TZID={named}:20260701T100000\r\n\
         EXDATE;TZID={named}:20260702T100000\r\nSUMMARY:Lunch\\, late\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    Calendar::read(text.as_bytes()).unwrap()
}

fn gathered(name: &str, all: &[Calendar]) -> String {
    let mut gathering = Gathering::new(name);
    let events: Vec<_> = all.iter().map(|one| gathering.add(one)).collect();
    assert_eq!(
        events.iter().map(|(_, count)| count).sum::<usize>(),
        all.len()
    );
    let events: String = events.into_iter().map(|(text, _)| text).collect();
    gathering.head() + &events + Gathering::END
}

/// When each event begins, and how its zone was found.
fn starts(calendar: &Calendar) -> Vec<(String, i64, ZoneSource)> {
    let own = TimeZone::fixed(jiff::tz::offset(-3));
    let starts = calendar.series.iter().map(|series| {
        let start = series.any().unwrap().start().unwrap();
        let moment = series.zones().moment(&start, &own).unwrap();
        let found = match &start {
            my_mail_ical::CalendarTime::Zoned(_, name) => series.zones().find(name, &own).1,
            _ => panic!("it has a zone"),
        };
        (series.uid(), moment.as_second(), found)
    });
    starts.collect()
}

fn all_starts(all: &[Calendar]) -> Vec<(String, i64, ZoneSource)> {
    all.iter().flat_map(starts).collect()
}

#[test]
fn a_zone_is_described_once_and_before_the_events() {
    let mine = zone("Mine", 4);
    let all = [event("a", &mine, "Mine"), event("b", &mine, "Mine")];
    let text = gathered("Work, and more", &all);
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1, "{text}");
    assert!(text.find("END:VTIMEZONE") < text.find("BEGIN:VEVENT"));
    assert_eq!(text.matches("BEGIN:VCALENDAR").count(), 1);
    assert!(!text.contains("METHOD"), "it is no message: {text}");
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(read.name().as_deref(), Some("Work, and more"));
    assert_eq!(read.left_out(), 0);
    assert_eq!(starts(&read), all_starts(&all));
}

#[test]
fn two_zones_of_one_name_stay_two() {
    let all = [
        event("a", &zone("Mine", 4), "Mine"),
        event("b", &zone("Mine", 9), "Mine"),
        // Taken by its own right.
        event("c", &zone("Mine (2)", 1), "\"Mine (2)\""),
        event("d", &zone("Mine", 9), "Mine"),
        // Nobody knows which this is, and it must not become one of the others.
        event("e", "", "Mine"),
    ];
    let text = gathered("", &all);
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 3, "{text}");
    assert!(!text.contains("NAME"), "{text}");
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(starts(&read), all_starts(&all));
    // The days that are left out are on the same clock as the event.
    for series in &read.series {
        let event = &series.any().unwrap().component();
        let zone = |name| event.property(name).unwrap().parameter("TZID");
        assert_eq!(zone("DTSTART"), zone("EXDATE"));
    }
}

#[test]
fn a_known_zone_needs_no_description_and_gets_one() {
    let mut early = event("a", "", "Europe/Berlin").to_text();
    early = early.replace("20260701", "19990701");
    let early = Calendar::read(early.as_bytes()).unwrap();
    let all = [event("b", "", "Europe/Berlin"), early];
    let text = gathered("Work", &all);
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1, "{text}");
    // It reaches back to the first event of all.
    assert!(text.contains("DTSTART:19990101T000000"), "{text}");
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(starts(&read), all_starts(&all));
}

#[test]
fn an_empty_calendar_is_one() {
    let text = gathered("Work", &[]);
    let read = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(read.series, []);
    assert_eq!(read.name().as_deref(), Some("Work"));
}

proptest! {
    /// Whatever the zones are called and however they are described, no event is at another time than it was.
    #[test]
    fn no_event_moves(
        events in proptest::collection::vec(
            (0..4_usize, proptest::option::of(0..12_u8)), 0..20,
        ),
    ) {
        let names = ["Mine", "Mine (2)", "Mine (3)", "Europe/Paris"];
        let all: Vec<_> = events.iter().enumerate().map(|(at, (name, hours))| {
            let name = names[*name];
            let zones = hours.map(|hours| zone(name, hours)).unwrap_or_default();
            event(&format!("e{at}"), &zones, &format!("\"{name}\""))
        }).collect();
        let text = gathered("Any", &all);
        let read = Calendar::read(text.as_bytes()).unwrap();
        prop_assert_eq!(starts(&read), all_starts(&all));
    }
}
