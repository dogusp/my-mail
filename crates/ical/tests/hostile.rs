//! What an attacker sends: it is refused, cut or understood, always soon, and never with a panic.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use common::{berlin, series, window};
use my_mail_ical::{
    Address, Calendar, Contact, Ignored, Message, Parties, ReadError, Rule, Verdict, Window,
};

/// A test build is some ten times slower than a real one, and other work runs beside it.
const SOON: Duration = Duration::from_secs(10);
/// No computer is so slow: GitHub's Macs with Intel, the slowest it ran on, took 20 seconds for the longest (2026-12-25).
const NEVER: Duration = Duration::from_mins(1);

/// Only one is measured at a time: the tests beside it would be measured too.
static ALONE: Mutex<()> = Mutex::new(());

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let _alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let start = Instant::now();
    let result = work();
    (result, start.elapsed())
}

/// For what may cost only so much, however large it is.
fn soon<T>(what: &str, work: impl FnOnce() -> T) -> T {
    let (result, took) = timed(work);
    assert!(took < SOON, "{what}: {took:?}");
    result
}

/// For what costs more the larger it is. Where it takes longer than [`SOON`], a quarter of the input says whether the computer is
/// slow or the work: four times the input takes four times as long, and sixteen times when everything is compared with everything.
fn soon_for_its_size<I, T>(
    what: &str,
    size: usize,
    input: impl Fn(usize) -> I,
    work: impl Fn(&I) -> T,
) -> T {
    let all = input(size);
    let (result, took) = timed(|| work(&all));
    if took >= SOON {
        let quarter = input(size / 4);
        let (_, part) = timed(|| work(&quarter));
        assert!(
            took < part * 8 && took < NEVER,
            "{what}: {took:?}, and a quarter of it {part:?}"
        );
    }
    result
}

#[test]
fn too_much_is_refused() {
    let deep = "BEGIN:VCALENDAR\n".repeat(100_000);
    assert_eq!(
        soon("deep", || Calendar::read(deep.as_bytes())),
        Err(ReadError::TooDeep)
    );
    let large = vec![b'a'; 64 * 1024 * 1024 + 1];
    assert_eq!(
        soon("large", || Calendar::read(&large)),
        Err(ReadError::TooLarge)
    );
    let refused = |text: &String| Calendar::read(text.as_bytes()).err();
    let lines = |count| format!("BEGIN:VCALENDAR\n{}", "A:\n".repeat(count));
    assert_eq!(
        soon_for_its_size("pieces", 3_000_001, lines, refused),
        Some(ReadError::TooManyPieces)
    );
    let parameters = |count| format!("BEGIN:VCALENDAR\nX{}:1\n", ";A=1".repeat(count));
    assert_eq!(
        soon_for_its_size("parameters", 3_000_001, parameters, refused),
        Some(ReadError::TooManyPieces)
    );
}

#[test]
fn long_lines_and_open_quotes() {
    let around = |line: String| {
        format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\n{line}\nEND:VEVENT\nEND:VCALENDAR")
    };
    #[allow(clippy::type_complexity, reason = "a table of cases")]
    let lines: [(usize, fn(usize) -> String); 16] = [
        (1_000_001, |count| {
            format!("ATTENDEE;CN={}:mailto:a@example.com", "\"".repeat(count))
        }),
        // Each looks for the quote that closes it, and none does.
        (300_000, |count| {
            let values = "\"x,".repeat(count);
            format!("ATTENDEE;RSVP={values}\"x:mailto:a@example.com")
        }),
        (300_000, |count| {
            format!("ATTENDEE;CN=\"{}", "a:\"b;".repeat(count))
        }),
        (2_000_001, |count| format!("SUMMARY:{}", "\\".repeat(count))),
        (1_000_000, |count| {
            format!("SUMMARY:{}", "x\n ".repeat(count))
        }),
        (3_000_000, |count| format!("SUMMARY:{}", "\n".repeat(count))),
        (500_000, |count| {
            format!("CATEGORIES:{}", "a,".repeat(count))
        }),
        (200_000, |count| {
            format!("DESCRIPTION:{}", "https://zoom.us/j/1 ".repeat(count))
        }),
        (500_000, |count| {
            format!("DESCRIPTION:{}", "https:".repeat(count))
        }),
        (500_000, |count| {
            format!("DESCRIPTION:{}", "<https://".repeat(count))
        }),
        (100_000, |count| {
            let links = "<a href=\"https://zoom.us/j/1?a=".repeat(count);
            format!("X-ALT-DESC;FMTTYPE=text/html:{links}")
        }),
        (1_000_000, |count| {
            format!("RRULE:FREQ=DAILY;BYHOUR={}", "1,".repeat(count))
        }),
        (200_000, |count| {
            format!("RDATE:{}", "20261201T000000Z,".repeat(count))
        }),
        (1_000_000, |count| {
            format!("DURATION:P{}D", "9".repeat(count))
        }),
        (100_000, |count| {
            "ATTENDEE:mailto:a@example.com\n".repeat(count)
        }),
        (100_000, |count| {
            "BEGIN:VALARM\nTRIGGER:-PT5M\nEND:VALARM\n".repeat(count)
        }),
    ];
    for (size, line) in lines {
        let what: String = line(10).chars().take(40).collect();
        let input = |count| around(line(count));
        soon_for_its_size(&what, size, input, |text| {
            let mut calendar = Calendar::read(text.as_bytes()).unwrap();
            let one = &mut calendar.series[0];
            let _ = one.expand(&window("2026-12-01", "2027-01-01"));
            let event = one.master_mut().unwrap();
            let _ = (
                event.meeting_links(),
                event.alarms(),
                event.summary(),
                event.categories(),
                event.end(),
            );
            let people = event.attendees();
            event.set_attendees(&people);
            event.set_reminders(&[]);
            calendar.to_text()
        });
    }
}

#[test]
fn rules_that_never_meet_or_never_end() {
    for rule in [
        "FREQ=SECONDLY",
        "FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=SECONDLY;INTERVAL=4294967295",
        "FREQ=MINUTELY;BYSECOND=59;BYHOUR=3;BYMONTH=2;BYMONTHDAY=31",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30",
        "FREQ=YEARLY;INTERVAL=4294967295",
        "FREQ=YEARLY;COUNT=4294967295",
        "FREQ=HOURLY;INTERVAL=2;BYHOUR=1",
        "FREQ=MONTHLY;BYSETPOS=366;BYDAY=MO",
        "FREQ=WEEKLY;INTERVAL=4294967295;WKST=SU",
        "FREQ=DAILY;UNTIL=99991231T235959Z",
        "FREQ=DAILY;UNTIL=00010101T000000Z",
    ] {
        for start in [
            "20261201T100000Z",
            "00010101T000000",
            "99991231T235959",
            "19000101",
        ] {
            let series = series(&format!("DTSTART:{start}\nRRULE:{rule}"));
            soon(rule, || {
                let expansion = series.expand(&window("2026-12-01", "2027-02-01"));
                assert!(expansion.instances.len() <= 1000);
                let _ = series.bounds(&berlin());
            });
        }
    }
    let all: Vec<String> = (0..60).map(|number| number.to_string()).collect();
    let (hours, all) = (all[..24].join(","), all.join(","));
    let full = format!(
        "FREQ=YEARLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR={hours};BYMINUTE={all};BYSECOND={all};BYSETPOS=-1,1,366"
    );
    let series = series(&format!("DTSTART:20261201T100000Z\nRRULE:{full}"));
    soon("every second by position", || {
        series.expand(&window("2026-12-01", "2036-12-01"))
    });
}

#[test]
fn many_rules_and_many_changes_in_one_event() {
    let mut lines = String::from("DTSTART:20200101T100000Z\n");
    lines.push_str(&"RRULE:FREQ=MINUTELY;BYMONTH=2;BYMONTHDAY=30\n".repeat(20_000));
    soon("rules", || {
        series(&lines).expand(&window("2026-12-01", "2027-01-01"))
    });

    let mut text = String::from(
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nDTSTART:20200101T100000Z\nRRULE:FREQ=HOURLY\nEND:VEVENT\n",
    );
    for number in 0..30_000 {
        let at = format!(
            "2026{:02}{:02}T{:02}0000Z",
            number / 672 % 12 + 1,
            number / 24 % 28 + 1,
            number % 24
        );
        let _ = write!(
            text,
            "BEGIN:VEVENT\nUID:1\nRECURRENCE-ID;RANGE=THISANDFUTURE:{at}\nDTSTART:{at}\nEND:VEVENT\n"
        );
    }
    text.push_str("END:VCALENDAR");
    soon("changes", || {
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        calendar.series[0].expand(&window("2026-12-01", "2027-01-01"))
    });
}

#[test]
fn zones_that_change_all_the_time() {
    let mut text = String::from("BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:Mad\n");
    for number in 0..2_000 {
        let _ = write!(
            text,
            "BEGIN:STANDARD\nDTSTART:18000101T0000{:02}\nTZOFFSETFROM:+{:02}00\nTZOFFSETTO:-{:02}00\nRRULE:FREQ=SECONDLY\nEND:STANDARD\n",
            number % 60,
            number % 24,
            number % 24
        );
    }
    text.push_str("END:VTIMEZONE\nBEGIN:VEVENT\nUID:1\nDTSTART;TZID=Mad:20261215T100000\nRRULE:FREQ=DAILY\nEND:VEVENT\nEND:VCALENDAR");
    soon("zone", || {
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        let _ = calendar.series[0].expand(&window("2026-12-01", "2027-01-01"));
        calendar.to_text()
    });
    let many = |count: usize| {
        let mut text = String::from("BEGIN:VCALENDAR\n");
        for number in 0..count {
            let _ = write!(
                text,
                "BEGIN:VTIMEZONE\nTZID:Z{number}\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0100\nEND:STANDARD\nEND:VTIMEZONE\n\
                 BEGIN:VEVENT\nUID:{number}\nDTSTART;TZID=Z{number}:20261215T100000\nEND:VEVENT\n"
            );
        }
        text + "END:VCALENDAR"
    };
    soon_for_its_size("many zones", 50_000, many, |text| {
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        calendar.to_text()
    });
}

#[test]
fn text_from_outside_cannot_add_lines() {
    let evil = "a\r\nBEGIN:VALARM\rX\n:;,\\\"\u{0}\u{7f}\u{85}\u{2028}^n^'";
    let mut series = series("DTSTART:20261201T100000Z");
    let event = series.master_mut().unwrap();
    event.set_summary(evil);
    event.set_categories(&[evil, "b"]);
    let mut person =
        my_mail_ical::Attendee::new(my_mail_ical::Address::mailbox("a@example.com\r\nX:1"), evil);
    person.comment = evil.to_owned();
    event.set_attendees(&[person]);
    let text = series.to_calendar().to_text();
    assert_eq!(text.matches("\r\nBEGIN:").count(), 1);
    assert!(!text.contains("\r\nX"));
    assert!(
        !text
            .replace("\r\n", "")
            .contains(|letter: char| letter.is_ascii_control())
    );

    let mut card = Contact::new("a\r\nX:1", my_mail_ical::CardVersion::V4);
    card.set_emails(&[my_mail_ical::Email {
        address: evil.to_owned(),
        label: my_mail_ical::Label::Custom(evil.to_owned()),
        is_preferred: true,
    }]);
    card.set_pages(&[my_mail_ical::Page {
        address: evil.to_owned(),
        label: my_mail_ical::Label::Home,
    }]);
    let text = card.to_text();
    assert!(!text.contains("\r\nBEGIN:"));
    assert!(!text.contains("\r\nX:1"));
}

#[test]
fn cards_with_thousands_of_everything() {
    let mut text = String::from("BEGIN:VCARD\nVERSION:3.0\n");
    for number in 0..100_000 {
        let _ = write!(
            text,
            "item{number}.EMAIL:{number}@example.com\nitem{number}.X-ABLabel:{number}\nMEMBER:{number}\n"
        );
    }
    text.push_str("END:VCARD");
    soon("card", || {
        let mut card = Contact::read_all(text.as_bytes()).unwrap().remove(0);
        let mut emails = card.emails();
        assert_eq!(emails.len(), 200, "the rest stays in the card");
        emails.reverse();
        emails[0].address = "new@example.com".to_owned();
        card.set_emails(&emails);
        assert_eq!(card.emails(), emails);
        let mut members = card.members();
        members.reverse();
        card.set_members(&members);
        card.to_text()
    });
}

#[test]
fn nothing_at_the_ends_of_time_breaks() {
    let zone = berlin();
    for start in ["00010101T000000", "99991231T235959", "00010101", "99991231"] {
        for more in [
            "",
            "DURATION:P9999999W",
            "DURATION:-P9999999W",
            "DTEND:99991231T235959Z",
            "RRULE:FREQ=DAILY;COUNT=5",
        ] {
            let mut series = series(&format!("DTSTART:{start}\n{more}"));
            let everything = Window {
                from: jiff::Timestamp::MIN,
                until: jiff::Timestamp::MAX,
                zone: zone.clone(),
                most: 10,
            };
            let expansion = series.expand(&everything);
            for one in &expansion.instances {
                let _ = one.time.moments(&zone);
                let _ = series.split_at(one.id, "two", jiff::Timestamp::MAX, &zone);
                let _ = series.change(one.id, &zone);
            }
            let end = my_mail_ical::CalendarTime::parse("99991231T235959Z", None).unwrap();
            series.move_to(&end, &end, &zone);
            let _ = series.to_calendar().to_text();
        }
    }
    assert!(Rule::parse(&"X=1;".repeat(1_000_000)).is_err());
}

/// A rule can name every weekday of every week of a year, and is then asked about for every day.
#[test]
fn a_rule_that_names_hundreds_of_weekdays() {
    let days = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let all = (1..=53).flat_map(|which| days.map(|day| format!("{which}{day},-{which}{day}")));
    let all = all.collect::<Vec<_>>().join(",");
    let part = |rules: usize| {
        let rule = format!("RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=31;BYDAY={all}\n");
        format!(
            "BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:x\nBEGIN:STANDARD\nDTSTART:19700101T000000\n\
             TZOFFSETFROM:+0100\nTZOFFSETTO:+0200\n{}END:STANDARD\nEND:VTIMEZONE\n\
             BEGIN:VEVENT\nUID:1\nDTSTART;TZID=x:20261215T100000\n{rule}END:VEVENT\nEND:VCALENDAR",
            rule.repeat(rules)
        )
    };
    let read = soon_for_its_size("weekdays", 400, part, |text| {
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        calendar.series.len()
    });
    assert_eq!(read, 1);
    // They still count as before.
    let rule = Rule::parse("FREQ=YEARLY;COUNT=3;BYDAY=53TH,-53TH,1MO").unwrap();
    assert_eq!(rule.weekdays.len(), 3);
}

#[test]
fn a_message_about_thousands_of_occurrences() {
    let message = |method: &str, summary: &str, count: usize| {
        let mut text = format!("BEGIN:VCALENDAR\nMETHOD:{method}\n");
        for number in 0..count {
            let _ = write!(
                text,
                "BEGIN:VEVENT\nUID:1\nSEQUENCE:2\nDTSTAMP:20261201T000000Z\nORGANIZER:mailto:mara@example.com\nATTENDEE:mailto:jonas@example.com\n\
                 RECURRENCE-ID:20{:02}{:02}{:02}T{:02}0000Z\nDTSTART:20261215T100000Z\nSUMMARY:{summary}\nEND:VEVENT\n",
                20 + number / 8064,
                number / 672 % 12 + 1,
                number / 24 % 28 + 1,
                number % 24
            );
        }
        text.push_str("END:VCALENDAR");
        Message::read(text.as_bytes()).unwrap().unwrap()
    };
    let (mara, jonas) = (
        Address::mailbox("mara@example.com"),
        [Address::mailbox("jonas@example.com")],
    );
    let parties = Parties {
        me: &jonas,
        from: &mara,
        zone: &berlin(),
    };
    for method in ["REQUEST", "CANCEL", "REPLY", "ADD"] {
        // As many are in the calendar.
        let input = |count| {
            let held = message("REQUEST", "a", count).calendar.series.remove(0);
            (held, message(method, "b", count))
        };
        let verdicts = soon_for_its_size(method, 20_000, input, |(held, message)| {
            message
                .judge(parties, |_| Some(held.clone()))
                .collect::<Vec<_>>()
        });
        assert_eq!(verdicts.len(), 1);
        assert!(matches!(
            verdicts[0],
            Verdict::Ignore(Ignored::Known | Ignored::TooMany)
        ));
    }
}
