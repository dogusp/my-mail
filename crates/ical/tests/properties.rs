//! What holds for anything: written and read again it is the same, what is not known stays, and nothing breaks out
//! of the field it is put in.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::berlin;
use jiff::ToSpan as _;
use jiff::civil::{DateTime, date};
use my_mail_ical::{
    Address, Answer, Attendee, Calendar, CalendarTime, CardVersion, Contact, Email, Event, Label,
    Name, Phone, PostalAddress, Rule, Series, Window,
};
use proptest::prelude::*;

/// Text with what is special in these files in it more often than chance has it.
fn text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        3 => "[a-zA-Z0-9 ]{0,12}",
        2 => "[\\\\,;:\"^'=\n\t.<>-]{1,4}",
        1 => "\\PC{0,8}",
        1 => Just("\r\nEND:VEVENT".to_owned()),
        1 => Just("é日本🎄".repeat(12)),
    ];
    prop::collection::vec(piece, 0..8).prop_map(|pieces| pieces.concat())
}

/// As it is kept: line ends are one, and there are no control characters.
fn kept(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.chars()
        .filter(|letter| *letter == '\n' || *letter == '\t' || !letter.is_control())
        .collect()
}

fn rule() -> impl Strategy<Value = String> {
    let part = prop_oneof![
        Just(String::new()),
        prop::sample::subsequence(vec!["MO", "TU", "WE", "TH", "FR", "SA", "SU"], 1..4)
            .prop_map(|days| format!(";BYDAY={}", days.join(","))),
        (1..=28_i32).prop_map(|day| format!(";BYMONTHDAY={day}")),
    ];
    let kind = prop::sample::select(vec!["DAILY", "WEEKLY", "MONTHLY"]);
    let end = prop_oneof![
        (3..12_u32).prop_map(|count| format!(";COUNT={count}")),
        (5..60_i32).prop_map(|days| format!(
            ";UNTIL={}T235959Z",
            date(2026, 6, 1)
                .checked_add(days.days())
                .unwrap()
                .strftime("%Y%m%d")
        )),
        Just(String::new()),
    ];
    (kind, 1..4_u32, part, end).prop_map(|(kind, interval, part, end)| {
        format!("FREQ={kind};INTERVAL={interval}{part}{end}")
    })
}

fn clock(at: DateTime) -> CalendarTime {
    CalendarTime::Zoned(at, "Europe/Berlin".to_owned())
}

/// A series with some left out and some changed.
fn made() -> impl Strategy<Value = Series> {
    (
        rule(),
        0..40_i32,
        0..24_i8,
        prop::collection::vec((0..8_usize, 0..3_u8), 0..4),
    )
        .prop_map(|(rule, day, hour, changes)| {
            let start = date(2026, 5, 1)
                .at(hour, 30, 0, 0)
                .checked_add(day.days())
                .unwrap();
            let mut event = Event::new(
                "one",
                &clock(start),
                &clock(start.checked_add(1.hour()).unwrap()),
                common::at("2026-01-01T00:00:00Z"),
            );
            event.set_rule(Some(&Rule::parse(&rule).unwrap()));
            let mut series = Series::new(event);
            for (which, what) in changes {
                let instances = series.expand(&window()).instances;
                let Some(instance) = instances.get(which) else {
                    continue;
                };
                match what {
                    0 => {
                        series.leave_out(instance.id, &berlin());
                    }
                    1 => series
                        .change(instance.id, &berlin())
                        .unwrap()
                        .set_summary("changed"),
                    _ => {
                        let moved = instance.start.clock().checked_add(3.hours()).unwrap();
                        let event = series.change(instance.id, &berlin()).unwrap();
                        event
                            .set_time(&clock(moved), &clock(moved.checked_add(2.hours()).unwrap()));
                    }
                }
            }
            series
        })
}

fn window() -> Window {
    common::window("2026-04-01", "2027-04-01")
}

fn again(series: &Series) -> Series {
    Calendar::read(series.to_calendar().to_text().as_bytes())
        .unwrap()
        .series
        .remove(0)
}

fn times(series: &Series) -> Vec<String> {
    common::shown(&series.expand(&window()).instances)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn any_bytes_are_read(bytes in prop::collection::vec(any::<u8>(), 0..400)) {
        let _ = Calendar::read(&bytes);
        let _ = Contact::read_all(&bytes);
    }

    #[test]
    fn any_lines_stay(name in "X-[A-Z0-9-]{1,10}", parameter in "[A-Z-]{1,8}", inside in "[^\"^\\pC]{0,100}", value in "[^\r\n\\pC]{0,200}") {
        let source = format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\n{name};{parameter}=\"{inside}\":{value}\r\nBEGIN:X-INNER\r\nX-A:1\r\nEND:X-INNER\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let mut calendar = Calendar::read(source.as_bytes()).unwrap();
        calendar.series[0].master_mut().unwrap().set_summary("changed");
        let read = Calendar::read(calendar.to_text().as_bytes()).unwrap();
        let component = read.series[0].master().unwrap().component();
        let found = component.property(&name).unwrap();
        prop_assert_eq!(found.value(), value);
        prop_assert_eq!(found.parameter(&parameter), Some(inside));
        prop_assert_eq!(component.components().len(), 1);
    }

    #[test]
    fn an_event_comes_back(summary in text(), description in text(), location in text(), names in prop::collection::vec(text(), 0..4), person in text()) {
        let time = clock(date(2026, 6, 1).at(10, 0, 0, 0));
        let mut event = Event::new("1", &time, &time, common::at("2026-01-01T00:00:00Z"));
        event.set_summary(&summary);
        event.set_description(&description);
        event.set_location(&location);
        event.set_categories(&names.iter().map(String::as_str).collect::<Vec<_>>());
        event.set_attendees(&[Attendee::new(Address::mailbox("a@example.com"), &person)]);
        let read = again(&Series::new(event));
        let event = read.master().unwrap();
        prop_assert_eq!(event.summary(), kept(&summary));
        prop_assert_eq!(event.description(), kept(&description));
        prop_assert_eq!(event.location(), kept(&location));
        prop_assert_eq!(event.attendees().len(), 1);
        let people = event.attendees();
        let expected = kept(&person);
        let expected = expected.trim();
        // A pair of quotes round a name is Outlook's; and `\,` is a comma to some.
        let is_plain = !(expected.starts_with('\'') || expected.contains("\\,"));
        prop_assert!(!is_plain || people[0].name == expected);
        prop_assert_eq!(event.attendees()[0].answer, Answer::NeedsAction);
        let mut expected: Vec<String> = Vec::new();
        for name in names.iter().map(|name| kept(name).trim().to_owned()).filter(|name| !name.is_empty()) {
            if !expected.contains(&name) {
                expected.push(name);
            }
        }
        prop_assert_eq!(event.categories(), expected);
    }

    #[test]
    fn a_contact_comes_back(parts in prop::array::uniform6(text()), label in text(), is_new in any::<bool>()) {
        let version = if is_new { CardVersion::V4 } else { CardVersion::V3 };
        let parts = parts.map(|part| kept(&part).trim().to_owned());
        let label = kept(&label).trim().to_owned();
        let label = if label.is_empty() || label.starts_with("_$!<") { Label::Work } else { Label::Custom(label) };
        let [given, family, street, city, address, number] = parts;
        let mut card = Contact::new("1", version);
        let name = Name { given, family, ..Name::default() };
        card.set_name(&name);
        let has_scheme = |text: &str| text.to_lowercase().starts_with("mailto:") || text.to_lowercase().starts_with("tel:");
        prop_assume!(!has_scheme(&address) && !has_scheme(&number));
        let emails: Vec<Email> = (!address.is_empty()).then(|| Email { address, label: label.clone(), is_preferred: true }).into_iter().collect();
        let phones: Vec<Phone> = (!number.is_empty()).then(|| Phone { number, label: label.clone(), is_preferred: false }).into_iter().collect();
        let postal = PostalAddress { street, city, label, ..PostalAddress::default() };
        let has_postal = !(postal.street.is_empty() && postal.city.is_empty());
        let postal: Vec<_> = has_postal.then_some(postal).into_iter().collect();
        card.set_emails(&emails);
        card.set_phones(&phones);
        card.set_addresses(&postal);
        let read = Contact::read_all(card.to_text().as_bytes()).unwrap();
        prop_assert_eq!(read.len(), 1);
        for card in [&read[0], &read[0].to_version(CardVersion::V3), &read[0].to_version(CardVersion::V4)] {
            prop_assert_eq!(&card.name(), &name);
            prop_assert_eq!(&card.emails(), &emails);
            prop_assert_eq!(&card.phones(), &phones);
            prop_assert_eq!(&card.addresses(), &postal);
        }
    }

    #[test]
    fn a_series_comes_back(series in made()) {
        prop_assert_eq!(times(&again(&series)), times(&series));
    }

    #[test]
    fn a_window_shows_what_all_of_it_shows(series in made(), from in 0..300_i64, length in 1..60_i64) {
        let whole = series.expand(&window()).instances;
        let mut part = window();
        part.from += jiff::SignedDuration::from_hours(24 * from);
        part.until = part.from + jiff::SignedDuration::from_hours(24 * length);
        let expected: Vec<_> = whole.into_iter().filter(|one| {
            let (start, end) = one.time.moments(&berlin()).unwrap();
            start < part.until && end > part.from
        }).collect();
        prop_assert_eq!(series.expand(&part).instances, expected);
    }

    #[test]
    fn two_halves_are_the_whole(series in made(), which in 1..6_usize) {
        let all = series.expand(&window()).instances;
        prop_assume!(all.len() > which);
        // By which one it is: a changed one can be moved past the cut.
        let mut ids: Vec<_> = all.iter().map(|one| one.id).collect();
        ids.sort_unstable();
        let Some((before, after)) = series.split_at(ids[which], "two", common::at("2026-01-02T00:00:00Z"), &berlin()) else {
            return Err(TestCaseError::fail("not cut"));
        };
        let (before, after) = (again(&before), again(&after));
        let mut halves = [before.expand(&window()).instances, after.expand(&window()).instances].concat();
        halves.sort_by_key(|one| (one.time.moments(&berlin()), one.id));
        let mut whole = all;
        whole.sort_by_key(|one| (one.time.moments(&berlin()), one.id));
        prop_assert_eq!(common::shown(&halves), common::shown(&whole));
        prop_assert!(before.expand(&window()).instances.iter().all(|one| one.id < ids[which]));
        prop_assert!(after.expand(&window()).instances.iter().all(|one| one.id >= ids[which]));
    }

    #[test]
    fn a_series_moved_away_and_back_is_the_same(series in made(), hours in 1..10_i64) {
        let mut moved = series.clone();
        let start = series.master().unwrap().start().unwrap().clock();
        let one = |at: DateTime| (clock(at), clock(at.checked_add(1.hour()).unwrap()));
        let (there, until) = one(start.checked_add(hours.hours()).unwrap());
        moved.move_to(&there, &until, &berlin());
        let counts = |series: &Series| series.expand(&window()).instances.len();
        if there.date() == start.date() {
            prop_assert_eq!(counts(&moved), counts(&series));
            let (start, end) = one(start);
            moved.move_to(&start, &end, &berlin());
            prop_assert_eq!(times(&moved), times(&series));
        }
        let _ = again(&moved);
    }
}
