//! What the tests share.
#![allow(dead_code, reason = "not every test uses all of it")]

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_ical::{Calendar, Instance, InstanceTime, Series, Window, zone_named};

/// Every file of a folder of the corpus, by name.
pub(crate) fn files(folder: &str) -> Vec<(String, Vec<u8>)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/corpus")
        .join(folder);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert_ne!(paths.len(), 0);
    let read = |path: PathBuf| {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        (name, std::fs::read(path).unwrap())
    };
    paths.into_iter().map(read).collect()
}

pub(crate) fn file(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/corpus")
            .join(name),
    )
    .unwrap()
}

pub(crate) fn calendar(name: &str) -> Calendar {
    Calendar::read(&file(name)).unwrap()
}

/// An event with these lines, and nothing else around it.
pub(crate) fn series(lines: &str) -> Series {
    let text =
        format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:one\n{lines}\nEND:VEVENT\nEND:VCALENDAR");
    let mut calendar = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(calendar.series.len(), 1);
    calendar.series.remove(0)
}

pub(crate) fn berlin() -> TimeZone {
    zone_named("Europe/Berlin").unwrap()
}

pub(crate) fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// From the beginning of one day to the beginning of another, in Berlin.
pub(crate) fn window(from: &str, until: &str) -> Window {
    let day = |text: &str| {
        let day: jiff::civil::Date = text.parse().unwrap();
        day.to_zoned_datetime(berlin()).unwrap().timestamp()
    };
    Window {
        from: day(from),
        until: day(until),
        zone: berlin(),
        most: 1000,
    }
}

/// When occurrences begin and end, in words: `12-15 13:00-14:00`, `12-24..12-26` for whole days.
pub(crate) fn shown(instances: &[Instance]) -> Vec<String> {
    instances
        .iter()
        .map(|instance| match instance.time {
            InstanceTime::AllDay { first, until } => {
                format!(
                    "{}..{}",
                    first.strftime("%m-%d"),
                    until.yesterday().unwrap().strftime("%m-%d")
                )
            }
            InstanceTime::Timed { start, end } => {
                let clock = |at: Timestamp| berlin().to_datetime(at);
                format!(
                    "{}-{}",
                    clock(start).strftime("%m-%d %H:%M"),
                    clock(end).strftime("%H:%M")
                )
            }
        })
        .collect()
}

pub(crate) fn times(series: &Series, from: &str, until: &str) -> Vec<String> {
    let expansion = series.expand(&window(from, until));
    assert!(!expansion.is_cut);
    shown(&expansion.instances)
}
