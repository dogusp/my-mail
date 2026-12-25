//! Files as programs write them, and those of the standards: read, and written again without a loss.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use std::fmt::Write as _;

use common::{at, berlin, calendar, file, files, series, times};
use my_mail_ical::{
    Address, AlarmAction, Answer, Attendee, AttendeeKind, Calendar, CalendarTime, Class, Component,
    Event, Length, MeetingService, Organizer, Role, ShowAs, Status, Trigger, ZoneSource,
};

/// Every line put together again, sorted: the order of components may change, but nothing else.
fn lines(text: &[u8]) -> Vec<String> {
    let text = String::from_utf8(text.to_vec())
        .unwrap()
        .replace("\r\n", "\n");
    let text = text.replace("\n ", "").replace("\n\t", "");
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    lines.sort();
    lines
}

#[test]
fn what_nobody_changed_is_written_as_it_was_read() {
    // Text that was not folded is; the lines are others then.
    let known = ["outlook-export.ics"];
    for folder in ["clients", "rfc"] {
        for (name, bytes) in files(folder) {
            let calendar = Calendar::read(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
            let written = calendar.to_text();
            assert!(!calendar.is_cut(), "{name}");
            let again = Calendar::read(written.as_bytes()).unwrap();
            assert_eq!(again.to_text(), written, "{name}");
            for line in written.split("\r\n") {
                assert!(line.len() <= 75 && !line.contains(['\r', '\n']), "{name}");
            }
            if calendar.left_out() > 0 || known.contains(&name.as_str()) {
                continue;
            }
            // Zones nobody names are not lost only because they are described: what is written has at
            // least every line that was read, and only descriptions of zones besides.
            let (before, after) = (lines(&bytes), lines(written.as_bytes()));
            for line in &before {
                assert!(after.contains(line), "{name}: {line}");
            }
        }
    }
}

#[test]
fn every_example_of_the_standards_is_understood() {
    let mut events = 0;
    for (name, bytes) in files("rfc") {
        let calendar = Calendar::read(&bytes).unwrap();
        assert_eq!(calendar.left_out(), 0, "{name}");
        for series in &calendar.series {
            events += 1;
            assert!(!series.uid().is_empty(), "{name}");
            for event in series.events() {
                // A cancellation or an answer needs no time (RFC 5546 3.2.3, 3.2.5).
                if event.component().property("DTSTART").is_some() {
                    assert!(event.start().is_some() && event.end().is_some(), "{name}");
                }
                assert_eq!(event.repeats().problem, None, "{name}");
                for person in event.attendees() {
                    // One example has a group's address without a scheme, the others have mailboxes.
                    assert!(
                        person.address.email().is_some(),
                        "{name}: {}",
                        person.address.as_str()
                    );
                }
            }
        }
    }
    assert!(events > 40);
}

#[test]
fn google() {
    let calendar = calendar("clients/google-invitation.ics");
    assert_eq!(calendar.method(), Some("REQUEST"));
    let series = &calendar.series[0];
    let event = series.master().unwrap();
    assert_eq!(event.summary(), "Design review");
    assert_eq!(event.location(), "Room 4, second floor");
    assert_eq!(event.status(), Status::Confirmed);
    assert_eq!(event.show_as(), ShowAs::Busy);
    let links = event.meeting_links();
    assert_eq!(links.len(), 1);
    assert_eq!(
        links[0].url.as_str(),
        "https://meet.google.com/abc-defg-hij"
    );
    assert_eq!(links[0].service, Some(MeetingService::GoogleMeet));
    let people = event.attendees();
    assert_eq!(people.len(), 3);
    assert_eq!(people[0].answer, Answer::NeedsAction);
    assert!(people[0].asks);
    assert_eq!(people[2].kind, AttendeeKind::Resource);
    assert_eq!(people[2].name, "Room 4, second floor");
    assert_eq!(event.organizer().unwrap().name, "Mara Weber");
    let alarms = event.alarms();
    assert_eq!(alarms[0].trigger, Trigger::minutes_before(10));
    assert_eq!(alarms[0].action, AlarmAction::Show);
    // The end of the rule is a moment in summer time, the last one is on the 30th.
    assert_eq!(
        times(series, "2027-03-20", "2027-05-01"),
        ["03-23 13:00-14:00", "03-30 13:00-14:00"]
    );
}

#[test]
fn outlook_and_teams() {
    let calendar = calendar("clients/outlook-teams.ics");
    let series = &calendar.series[0];
    let event = series.master().unwrap();
    assert_eq!(event.show_as(), ShowAs::Tentative);
    assert_eq!(event.class(), Class::Private);
    assert_eq!(event.priority(), Some(5));
    assert_eq!(event.organizer().unwrap().name, "Weber, Mara");
    assert_eq!(event.attendees()[1].role, Role::Informed);
    let links = event.meeting_links();
    assert_eq!(links.len(), 1, "the field and the text have the same link");
    assert_eq!(links[0].service, Some(MeetingService::Teams));
    let (zone, source) = calendar.zones().find("W. Europe Standard Time", &berlin());
    assert_eq!(
        (zone.iana_name(), source),
        (Some("Europe/Berlin"), ZoneSource::Name)
    );
    assert_eq!(
        times(series, "2026-12-01", "2027-03-01"),
        [
            "12-15 11:00-12:00",
            "01-12 11:00-12:00",
            "01-26 11:00-12:00"
        ],
        "one is left out, and the rule ends"
    );
}

#[test]
fn apple() {
    let calendar = calendar("clients/apple-icloud.ics");
    assert_eq!(calendar.colour(), Some("#1BADF8"));
    let series = &calendar.series[0];
    assert_eq!(series.changed().len(), 1);
    let event = series.master().unwrap();
    // The value is a path at iCloud; who it is stands beside it.
    assert_eq!(
        event.organizer().unwrap().address.email().as_deref(),
        Some("mara@example.com")
    );
    assert_eq!(event.attendees()[0].role, Role::Chair);
    assert_eq!(
        event.location(),
        "Museum Island\nBodestr. 1, 10178 Berlin, Germany"
    );
    assert_eq!(event.url(), None);
    assert_eq!(event.alarms()[0].action, AlarmAction::Sound);
    assert_eq!(
        times(series, "2026-12-01", "2027-03-01"),
        [
            "12-16 18:00-19:00",
            "12-23 19:00-20:00",
            "12-30 18:00-19:00",
            "01-06 18:00-19:00",
            "01-13 18:00-19:00",
            "01-20 18:00-19:00",
        ]
    );
}

#[test]
fn fastmail() {
    let calendar = calendar("clients/fastmail.ics");
    let series = &calendar.series[0];
    let event = series.master().unwrap();
    assert_eq!(event.colour(), Some("turquoise"));
    assert_eq!(event.show_as(), ShowAs::Free);
    let links = event.meeting_links();
    assert_eq!(links[0].label, "Zoom: month's end");
    assert_eq!(links[0].service, Some(MeetingService::Zoom));
    let alarm = &event.alarms()[0];
    assert_eq!(alarm.trigger, Trigger::End(Length::minutes(-5)));
    assert_eq!(alarm.acknowledged, Some(at("2026-12-31T14:00:00Z")));
    // The 31st, or the last day before it.
    assert_eq!(
        times(series, "2026-12-01", "2027-05-01"),
        [
            "12-31 15:00-16:30",
            "01-31 15:00-16:30",
            "02-28 15:00-16:30",
            "03-31 15:00-16:30",
            "04-30 15:00-16:30",
        ]
    );
}

#[test]
fn nextcloud() {
    let calendar = calendar("clients/nextcloud.ics");
    let event = calendar.series[0].master().unwrap();
    assert_eq!(event.categories(), ["Family", "Travel, long"]);
    assert_eq!(event.status(), Status::Tentative);
    assert!(event.summary().contains("🎄"));
    let attachments: Vec<_> = event.attachments().collect();
    assert_eq!(attachments[0].link(), Some("/f/42"));
    assert_eq!(attachments[0].name().as_deref(), Some("/tickets.pdf"));
    assert_eq!(attachments[1].bytes().as_deref(), Some(&b"Hello"[..]));
    assert_eq!(
        (attachments[1].link(), attachments[0].bytes()),
        (None, None)
    );
    assert_eq!(calendar.others.len(), 1);
    assert_eq!(
        times(&calendar.series[0], "2026-12-01", "2027-01-01"),
        ["12-24..12-26"]
    );
}

#[test]
fn an_export_with_a_zone_of_its_own_and_text_that_was_not_folded() {
    let calendar = calendar("clients/outlook-export.ics");
    let event = calendar.series[0].master().unwrap();
    assert_eq!(event.description(), "Line one\n\nLine two was not folded");
    assert_eq!(event.show_as(), ShowAs::Away);
    assert_eq!(
        event.meeting_links()[0].url.as_str(),
        "https://zoom.us/j/5?a=1&b=2"
    );
    assert!(event.html().unwrap().starts_with("<html>"));
    let (_, source) = calendar.zones().find("Customized Time Zone", &berlin());
    assert_eq!(source, ZoneSource::File);
    // Summer time, as the file itself says.
    assert_eq!(
        times(&calendar.series[0], "2026-07-01", "2026-08-01"),
        ["07-06 09:00-10:00"]
    );
}

#[test]
fn broken_lines_are_read_as_far_as_they_go() {
    let text = "junk before\r\nBEGIN:VCALENDAR\rBEGIN:VEVENT\n\
        UID:1\nno property here\nSUMMARY;X=\"a:b;c\"x\":Two \n words\nDTSTART:20261215T0948\nDTEND:rubbish\n\
        ;:nothing\nATTENDEE;CN=\"Mara \"the\" Weber\";RSVP=true:MAILTO:Mara@Example.com\n\
        ATTENDEE;CN=\"never closed;ROLE=CHAIR:mailto:jonas@example.com\nEND:NOTHING\nEND:VCALENDAR\n";
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(calendar.left_out(), 4);
    assert!(!calendar.is_cut());
    let event = calendar.series[0].master().unwrap();
    assert_eq!(event.summary(), "Two words");
    assert_eq!(event.start().unwrap().value(), "20261215T094800");
    let people = event.attendees();
    assert_eq!(people[0].name, "Mara \"the\" Weber");
    assert!(people[0].asks);
    assert!(
        people[0]
            .address
            .is_same(&Address::mailbox("mara@example.com"))
    );
    assert_eq!(
        people[1].address.email().as_deref(),
        Some("jonas@example.com")
    );
    assert_eq!(people[1].role, Role::Chair);

    let cut = Calendar::read(b"BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:1\nSUMM").unwrap();
    assert!(cut.is_cut());
}

#[test]
fn quotes_round_a_name() {
    let name = |name: &str| {
        let series = series(&format!("ATTENDEE;CN={name}:mailto:a@example.com"));
        series.master().unwrap().attendees().remove(0).name
    };
    assert_eq!(name("'a@example.com'"), "a@example.com");
    assert_eq!(name("The Boys'"), "The Boys'");
    assert_eq!(name("\"Weber\\, Mara\""), "Weber, Mara");
}

#[test]
fn letters_survive_folding_and_charsets() {
    let mut text = b"\xEF\xBB\xBFBEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Gr\xC3\r\n \xBC\xC3\x9Fe\r\n".to_vec();
    text.extend(b"LOCATION:Caf\xE9 \x96 1\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    let calendar = Calendar::read(&text).unwrap();
    let event = calendar.series[0].master().unwrap();
    assert_eq!(event.summary(), "Grüße");
    assert_eq!(event.location(), "Café – 1");

    let wide: Vec<u8> = [0xFEFF_u16]
        .into_iter()
        .chain("BEGIN:VCALENDAR\nX-WR-CALNAME:Fün\nEND:VCALENDAR".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(
        Calendar::read(&wide).unwrap().name().as_deref(),
        Some("Fün")
    );
}

#[test]
fn a_new_event_is_what_the_standard_asks_for() {
    let start = CalendarTime::parse("20261215T130000", Some("Europe/Berlin")).unwrap();
    let end = CalendarTime::parse("20261215T140000", Some("Europe/Berlin")).unwrap();
    let mut event = Event::new("0c7e", &start, &end, at("2026-12-01T09:00:00.5Z"));
    // Text cannot become a property of its own.
    event.set_summary("Lunch; with, Sam\\\r\nEND:VEVENT");
    event.set_description("x\u{0}\u{b}y");
    event.set_location("Room 4");
    event.set_categories(&["A, B", "C"]);
    event.set_class(Class::Private);
    event.set_priority(Some(12));
    event.set_show_as(ShowAs::Away);
    event.set_organizer(Some(&Organizer::new(
        Address::mailbox("mara@example.com"),
        "Mara\nX: \"W\"",
    )));
    let mut room = Attendee::new(Address::mailbox("room@example.com"), "");
    room.kind = AttendeeKind::Room;
    event.set_attendees(&[
        Attendee::new(Address::mailbox("jonas@example.com"), "Lind, Jonas"),
        room,
    ]);
    event.set_reminders(&[
        Trigger::minutes_before(15),
        Trigger::At(at("2026-12-14T08:00:00Z")),
    ]);
    event.attach_file(b"Hello", "note.txt", "text/plain");
    event.attach_link(
        &"https://files.example.com/1".parse().unwrap(),
        "one, two.pdf",
    );
    let link = "https://zoom.us/j/1?a=1;b=2,3".parse().unwrap();
    event.set_conference(Some(&link), "Zoom");

    let text = my_mail_ical::Series::new(event).to_calendar().to_text();
    assert!(text.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:"));
    assert!(text.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));
    assert_eq!(text.matches("BEGIN:VEVENT").count(), 1);
    assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 1, "{text}");
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    let event = calendar.series[0].master().unwrap();
    assert_eq!(event.summary(), "Lunch; with, Sam\\\nEND:VEVENT");
    assert_eq!(event.description(), "xy");
    assert_eq!(event.categories(), ["A, B", "C"]);
    assert_eq!(
        (event.class(), event.priority(), event.show_as()),
        (Class::Private, Some(9), ShowAs::Away)
    );
    assert_eq!(event.organizer().unwrap().name, "Mara\nX: \"W\"");
    let people = event.attendees();
    assert_eq!(
        (people[0].name.as_str(), people[0].asks),
        ("Lind, Jonas", true)
    );
    assert_eq!(people[1].kind, AttendeeKind::Room);
    assert_eq!(event.alarms().len(), 2);
    assert_eq!(event.meeting_links()[0].url, link);
    assert_eq!(event.created(), Some(at("2026-12-01T09:00:00Z")));
    let attachments: Vec<_> = event.attachments().collect();
    assert_eq!(attachments[0].bytes().as_deref(), Some(&b"Hello"[..]));
    assert_eq!(attachments[1].name().as_deref(), Some("one, two.pdf"));
}

#[test]
fn a_change_leaves_everything_else_alone() {
    let before = file("clients/apple-icloud.ics");
    let mut calendar = Calendar::read(&before).unwrap();
    let event = calendar.series[0].master_mut().unwrap();
    event.set_summary("Choir practice");
    let mut people = event.attendees();
    people[1].answer = Answer::Accepted;
    people[1].asks = false;
    people.push(Attendee::new(Address::mailbox("sam@example.com"), ""));
    event.set_attendees(&people);
    // The same again changes nothing.
    event.set_attendees(&event.attendees());
    event.set_organizer(event.organizer().as_ref());
    event.set_location(&event.location());
    let after = calendar.to_text();
    let (before, after) = (lines(&before), lines(after.as_bytes()));
    let gone: Vec<_> = before.iter().filter(|line| !after.contains(line)).collect();
    let new: Vec<_> = after.iter().filter(|line| !before.contains(line)).collect();
    assert_eq!(gone.len(), 2 + 1, "{gone:?}");
    assert_eq!(
        new,
        [
            "ATTENDEE;CN=\"Lena Fischer\";CUTYPE=INDIVIDUAL;EMAIL=\"lena@example.com\";PARTSTAT=ACCEPTED;\
             ROLE=REQ-PARTICIPANT;SCHEDULE-STATUS=1.1:mailto:lena@example.com",
            "ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:sam@example.com",
            "SUMMARY:Choir practice",
        ]
    );
}

#[test]
fn reminders_that_stay_keep_what_other_programs_wrote() {
    let mut calendar = calendar("clients/apple-icloud.ics");
    let event = calendar.series[0].master_mut().unwrap();
    let alarm = |event: &Event| -> Vec<Component> { event.component().components().to_vec() };
    let before = alarm(event);
    event.set_reminders(&[Trigger::minutes_before(30), Trigger::minutes_before(5)]);
    let after = alarm(event);
    assert_eq!((after.len(), &after[0]), (2, &before[0]));
    event.acknowledge(at("2026-12-16T17:00:00Z"));
    assert!(
        event
            .alarms()
            .iter()
            .all(|alarm| alarm.acknowledged.is_some())
    );
    event.set_reminders(&[]);
    assert_eq!(event.alarms().len(), 0);

    // The mail the server sends is nobody's window.
    let mut series = common::calendar("clients/nextcloud.ics").series.remove(0);
    series.master_mut().unwrap().set_reminders(&[]);
    assert_eq!(series.master().unwrap().alarms().len(), 1);
}

#[test]
fn ends_are_worked_out() {
    let end = |lines: &str| series(lines).master().unwrap().end().map(|end| end.value());
    let is = |text: &str| Some(text.to_owned());
    assert_eq!(end("DTSTART:20261215T100000"), is("20261215T100000"));
    assert_eq!(
        end("DTSTART:20261215T100000\nDURATION:PT1H30M"),
        is("20261215T113000")
    );
    assert_eq!(
        end("DTSTART:20261215T100000\nDURATION:-PT1H"),
        is("20261215T100000")
    );
    assert_eq!(
        end("DTSTART:20261215T100000\nDTEND:20261215T090000"),
        is("20261215T100000")
    );
    assert_eq!(
        end("DTSTART:20261215T100000Z\nDTEND;VALUE=DATE:20261216"),
        is("20261215T100000Z")
    );
    assert_eq!(end("DTSTART;VALUE=DATE:20261215"), is("20261216"));
    assert_eq!(
        end("DTSTART;VALUE=DATE:20261215\nDTEND;VALUE=DATE:20261215"),
        is("20261216")
    );
    assert_eq!(
        end("DTSTART;VALUE=DATE:20261215\nDURATION:P3D"),
        is("20261218")
    );
    assert_eq!(
        end("DTSTART;VALUE=DATE:20261215\nDTEND:20261217T000000"),
        is("20261217")
    );
    assert_eq!(end("DTSTART:99991231T235959\nDURATION:P1D"), None);
    assert_eq!(end("SUMMARY:x"), None);
}

#[test]
fn links_to_join_are_only_those_of_services() {
    let links = |lines: &str| {
        let links = series(lines).master().unwrap().meeting_links();
        links
            .iter()
            .map(|link| (link.url.to_string(), link.service))
            .collect::<Vec<_>>()
    };
    let zoom = |path: &str| {
        (
            format!("https://zoom.us/{path}"),
            Some(MeetingService::Zoom),
        )
    };
    assert_eq!(
        links("DESCRIPTION:HTTPS://zoom.us/j/1). See https://example.com/x"),
        [zoom("j/1")]
    );
    for text in [
        "https://zoom.us/",
        "https://zoom.us.example.com/j/1",
        "https://user@zoom.us/j/1",
        "https://zoom.us:8443/j/1",
        "http://zoom.us/j/1",
        "https://notzoom.us/j/1",
        "https://",
    ] {
        assert_eq!(links(&format!("DESCRIPTION:{text}")), [], "{text}");
    }
    // What the file calls the meeting's is given, but after what is known, and never as a service.
    assert_eq!(
        links(
            "CONFERENCE;VALUE=URI:https://meet.example.com/1\nCONFERENCE:tel:+4930555\nCONFERENCE:javascript:x\nLOCATION:https://zoom.us/j/2"
        ),
        [
            zoom("j/2"),
            ("https://meet.example.com/1".to_owned(), None),
            ("tel:+4930555".to_owned(), None)
        ]
    );
}

#[test]
fn several_calendars_in_a_file_and_the_same_event_twice() {
    let text = "BEGIN:VCALENDAR\nNAME:One\nBEGIN:VEVENT\nUID:a\nSEQUENCE:2\nSUMMARY:new\nEND:VEVENT\nEND:VCALENDAR\n\
        BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nSEQUENCE:1\nSUMMARY:old\nEND:VEVENT\n\
        BEGIN:VEVENT\nSUMMARY:no name\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:no name either\nEND:VEVENT\nEND:VCALENDAR";
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!(calendar.name().as_deref(), Some("One"));
    assert_eq!(calendar.series.len(), 3);
    assert_eq!(calendar.series[0].master().unwrap().summary(), "new");
    assert!(Calendar::read(b"BEGIN:VCARD\nEND:VCARD").is_err());
}

#[test]
fn nothing_private_is_in_the_debug_output() {
    let mut text = String::new();
    for (_, bytes) in files("clients") {
        let calendar = Calendar::read(&bytes).unwrap();
        let _ = write!(text, "{calendar:?}");
        for event in calendar
            .series
            .iter()
            .flat_map(my_mail_ical::Series::events)
        {
            let _ = write!(
                text,
                "{:?}{:?}{:?}{:?}",
                event.organizer(),
                event.attendees(),
                event.meeting_links(),
                event.attachments().collect::<Vec<_>>()
            );
        }
    }
    for private in ["example", "Mara", "Design", "zoom.us", "Berlin,"] {
        assert!(!text.contains(private), "{private}");
    }
}

#[test]
fn a_description_can_be_said_as_html_too() {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20260701T100000Z\r\n\
        STYLED-DESCRIPTION;VALUE=TEXT;FMTTYPE=text/html:<p>Old</p>\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let mut calendar = Calendar::read(text.as_bytes()).unwrap();
    let event = calendar.series[0].events_mut().next().unwrap();
    let html = "<p>Bring; the, \"oars\"</p>\n<b>now</b>";
    event.set_description("Bring the oars now");
    event.set_html(html);
    let again = Calendar::read(calendar.to_text().as_bytes()).unwrap();
    let own = again.series[0].events().next().unwrap();
    assert_eq!(own.html().as_deref(), Some(html));
    assert_eq!(own.description(), "Bring the oars now");
    let event = calendar.series[0].events_mut().next().unwrap();
    event.set_html(" ");
    assert_eq!(event.html(), None);
}
