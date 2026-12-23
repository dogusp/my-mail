//! Reading, counting out and writing 10,000 events and 10,000 contacts, and the rules that take longest.
//!
//! `cargo bench -p my-mail-ical --bench large`; the memory is shown on Linux only.

#![expect(clippy::expect_used, reason = "a benchmark, not library code")]

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::time::Instant;

use jiff::tz::TimeZone;
use my_mail_ical::{Calendar, Contact, Window, zone_named};

const MANY: usize = 10_000;

/// The most memory the process has had, in MB; 0 where it is not known.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    number.unwrap_or_default() / 1024
}

fn measure<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let took = start.elapsed().as_secs_f64() * 1000.0;
    let mut out = io::stdout();
    writeln!(out, "{name:<52}{took:>9.1} ms   peak {:>4} MB", peak()).expect("a terminal");
    result
}

/// A calendar of some years: one in four repeats, one in ten has changes and people.
fn events() -> String {
    let mut text = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//EN\r\n");
    for number in 0..MANY {
        let day = format!(
            "20{:02}{:02}{:02}",
            20 + number % 7,
            number % 12 + 1,
            number % 28 + 1
        );
        let start = format!(
            "DTSTART;TZID=Europe/Berlin:{day}T{:02}0000",
            8 + number % 10
        );
        let end = format!("DTEND;TZID=Europe/Berlin:{day}T{:02}4500", 8 + number % 10);
        let _ = write!(
            text,
            "BEGIN:VEVENT\r\nUID:{number}@example.com\r\nDTSTAMP:20260101T000000Z\r\n{start}\r\n{end}\r\nSUMMARY:Meeting {number}\r\n\
             DESCRIPTION:Notes about it\\, on several\\nlines. Join: https://zoom.us/j/{number}\r\nLOCATION:Room 4\r\n"
        );
        if number % 4 == 0 {
            text.push_str(match number % 3 {
                0 => "RRULE:FREQ=WEEKLY;BYDAY=MO,WE\r\n",
                1 => "RRULE:FREQ=MONTHLY;BYDAY=-1FR\r\n",
                _ => "RRULE:FREQ=YEARLY\r\n",
            });
        }
        if number % 10 == 0 {
            text.push_str("ORGANIZER;CN=Mara:mailto:mara@example.com\r\nATTENDEE;CN=Jonas;PARTSTAT=ACCEPTED:mailto:jonas@example.com\r\n");
        }
        text.push_str(
            "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n",
        );
    }
    text.push_str("END:VCALENDAR\r\n");
    text
}

fn contacts() -> String {
    (0..MANY).fold(String::new(), |mut text, number| {
        let _ = write!(
            text,
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{number}\r\nN:Stone;Sam {number};;;\r\nFN:Sam {number} Stone\r\n\
             EMAIL;type=WORK:{number}@example.com\r\nitem1.TEL:+1 {number}\r\nitem1.X-ABLabel:Boat\r\nBDAY:1985-04-12\r\nEND:VCARD\r\n"
        );
        text
    })
}

fn window(from: &str, until: &str, zone: &TimeZone, most: usize) -> Window {
    Window {
        from: from.parse().expect("a time"),
        until: until.parse().expect("a time"),
        zone: zone.clone(),
        most,
    }
}

fn main() {
    let zone = zone_named("Europe/Berlin").expect("a zone");
    let text = events();
    let calendar = measure("read 10,000 events", || {
        Calendar::read(text.as_bytes()).expect("a calendar")
    });
    let expand = |window: &Window| -> usize {
        calendar
            .series
            .iter()
            .map(|series| series.expand(window).instances.len())
            .sum()
    };
    let week = window("2026-12-14T00:00:00Z", "2026-12-21T00:00:00Z", &zone, 1000);
    let year = window("2026-01-01T00:00:00Z", "2027-01-01T00:00:00Z", &zone, 1000);
    let shown = measure("one week of all of them", || expand(&week));
    let all = measure("a year of all of them", || expand(&year));
    measure("name, place, people and links of all", || {
        let events = calendar.series.iter().filter_map(|series| series.master());
        events
            .map(|event| {
                event.summary().len()
                    + event.location().len()
                    + event.attendees().len()
                    + event.meeting_links().len()
            })
            .sum::<usize>()
    });
    measure("write them into one file", || calendar.to_text().len());
    measure("write each for itself, with its zone", || {
        calendar
            .series
            .iter()
            .map(|series| series.to_calendar().to_text().len())
            .sum::<usize>()
    });
    let text = contacts();
    let cards = measure("read 10,000 contacts", || {
        Contact::read_all(text.as_bytes()).expect("cards")
    });
    measure("everything in them", || {
        cards
            .iter()
            .map(|card| card.display_name().len() + card.emails().len() + card.phones().len())
            .sum::<usize>()
    });

    for rule in [
        "FREQ=SECONDLY",
        "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=DAILY;BYHOUR=1,2,3;BYSETPOS=-1",
        "FREQ=DAILY;COUNT=1000000",
    ] {
        let text = format!(
            "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nDTSTART:19700101T000000Z\nRRULE:{rule}\nEND:VEVENT\nEND:VCALENDAR"
        );
        let calendar = Calendar::read(text.as_bytes()).expect("a calendar");
        measure(&format!("a week of {rule}"), || {
            calendar.series[0].expand(&week).instances.len()
        });
    }
    let mut out = io::stdout();
    writeln!(out, "{shown} in the week, {all} in the year").expect("a terminal");
}
