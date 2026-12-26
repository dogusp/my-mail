use my_mail_dav::Item;
use my_mail_ical::Calendar;
use my_mail_model::{
    AttendeeKind, CategoryName, Clock, Day, Description, EventSeen, EventTime, LocalTime,
    NewItemKey, Privacy, ShowAs, Timestamp,
};

use super::super::Made;
use super::*;

const PEOPLE: &str = "ORGANIZER:mailto:me@example.com\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:me@example.com\r\n\
    ATTENDEE;PARTSTAT=ACCEPTED:mailto:ben@example.org\r\nATTENDEE:mailto:lena@example.org\r\n";
const WORDS: &str = "SUMMARY:Review\r\nLOCATION:Room 7\r\nDESCRIPTION:Notes\r\nX-ALT-DESC;FMTTYPE=text/html:<b>Notes</b>\r\n\
    TRANSP:OPAQUE\r\nCLASS:PUBLIC\r\nCATEGORIES:Work\r\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\r\n\
    BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n";

/// Every day from the 14th on at nine, ten times. The 17th is an hour later and says `own`.
fn daily(own: &str) -> String {
    let event = |start: &str, more: &str| {
        format!(
            "BEGIN:VEVENT\r\nUID:1\r\nDTSTAMP:20261201T080000Z\r\nDTSTART:{start}0000Z\r\nDURATION:PT1H\r\n{more}END:VEVENT\r\n"
        )
    };
    let whole = format!("RRULE:FREQ=DAILY;COUNT=10\r\n{PEOPLE}{WORDS}");
    let own = format!("RECURRENCE-ID:20261217T090000Z\r\n{own}");
    let events = event("20261214T09", &whole) + &event("20261217T10", &own);
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//example.org//Made up//EN\r\n{events}END:VCALENDAR\r\n"
    )
}

/// What the 17th has from the series, with something else in place of `from`.
fn but(from: &str, to: &str) -> String {
    let usual = format!("{PEOPLE}{WORDS}");
    assert!(usual.contains(from), "{from}");
    usual.replace(from, to)
}

fn series(text: &str) -> Series {
    Calendar::read(text.as_bytes()).unwrap().series.remove(0)
}

fn with_writer<T>(work: impl FnOnce(&Writer<'_>) -> T) -> T {
    let own = jiff::tz::TimeZone::UTC;
    work(&Writer {
        me: &[Address::mailbox("me@example.com")],
        own: &own,
        at: Timestamp::from_unix_millis(1_797_000_000_000),
        is_by_mail: false,
    })
}

fn seen(occurrence: Option<&str>) -> EventSeen {
    EventSeen {
        id: "https://dav.example.org/calendars/me/work/it.ics"
            .parse()
            .unwrap(),
        occurrence: occurrence.map(|key| key.parse().unwrap()),
    }
}

/// The whole series after a change of all of it.
fn whole(text: &str, wish: &EventWish) -> Series {
    let mut series = series(text);
    let made = with_writer(|writer| writer.change(&mut series, &seen(None), wish));
    assert!(matches!(made, Ok(Made::Changed)));
    series
}

/// The new series after a cut at the 16th.
fn later(text: &str, wish: &EventWish) -> Series {
    let href = "https://dav.example.org/calendars/me/work/it.ics";
    let item = Item::of_stored(href.parse().unwrap(), None, None, text, true).unwrap();
    let key = NewItemKey::random(Timestamp::from_unix_millis(0));
    let seen = seen(Some("20261216T090000Z"));
    let split = with_writer(|writer| writer.split(&item, &seen, wish, &key));
    let Ok((before, mut after)) = split else {
        panic!("it can be cut");
    };
    // What was before it is nobody's wish.
    let old = &before.series[0];
    assert_eq!(old.changed(), []);
    assert_eq!(old.master().unwrap().summary(), "Review");
    assert!(names(old.master().unwrap()).contains(&"ben@example.org".to_owned()));
    after.series.remove(0)
}

fn both(text: &str, wish: &EventWish) -> [Series; 2] {
    [whole(text, wish), later(text, wish)]
}

fn apart(series: &Series) -> &Event {
    let [one] = series.changed() else {
        panic!("one is different");
    };
    one
}

fn names(event: &Event) -> Vec<String> {
    let people = event.attendees();
    let names = people.iter();
    names
        .map(|one| one.address.email().unwrap_or_else(|| "nobody".to_owned()))
        .collect()
}

fn titled(title: &str) -> EventWish {
    EventWish {
        title: Some(title.to_owned()),
        ..EventWish::default()
    }
}

fn invited(people: &[(&str, AttendeeKind)]) -> EventWish {
    let people = people.iter().map(|(name, kind)| Invitee {
        address: format!("{name}@example.org").parse().unwrap(),
        name: String::new(),
        kind: *kind,
    });
    EventWish {
        people: Some(people.collect()),
        ..EventWish::default()
    }
}

const NEEDED: AttendeeKind = AttendeeKind::Required;
const TEN: &str = "20261217T100000Z";

fn starts(event: &Event) -> String {
    event.start().unwrap().value()
}

/// One was only moved. Whoever is uninvited is in none of them, the new title is everywhere, and the time stays its own.
#[test]
fn who_leaves_a_series_is_not_left_in_a_meeting_that_was_moved() {
    let wish = EventWish {
        title: Some("Design".to_owned()),
        ..invited(&[("lena", NEEDED)])
    };
    for series in both(&daily(&but("", "")), &wish) {
        let text = series.to_calendar().to_text().replace("\r\n ", "");
        assert!(!text.contains("ben@example.org"), "{text}");
        let one = apart(&series);
        assert_eq!(one.summary(), "Design");
        assert_eq!(starts(one), TEN);
        assert_eq!(names(one), ["me@example.com", "lena@example.org"]);
        assert!(one.organizer().is_some());
    }
}

#[test]
fn a_meeting_keeps_who_is_its_own_and_gets_who_is_new() {
    // Sam comes only on that day, Lena does not, and somebody in it has no mail address.
    let own = but(
        "ATTENDEE:mailto:lena@example.org\r\n",
        "ATTENDEE:mailto:sam@example.org\r\nATTENDEE;CN=Board:urn:uuid:5\r\n",
    );
    let wish = invited(&[("lena", NEEDED), ("mara", NEEDED)]);
    for series in both(&daily(&own), &wish) {
        assert_eq!(
            names(series.master().unwrap()),
            ["me@example.com", "lena@example.org", "mara@example.org"]
        );
        assert_eq!(
            names(apart(&series)),
            [
                "me@example.com",
                "sam@example.org",
                "nobody",
                "mara@example.org"
            ]
        );
    }
}

/// Whoever holds a meeting is named only where there are guests.
#[test]
fn a_meeting_without_guests_has_nobody_who_holds_it() {
    let text = daily(&but("", ""));
    for series in both(&text, &invited(&[])) {
        for event in series.events() {
            assert_eq!(names(event), Vec::<String>::new());
            assert!(event.organizer().is_none());
        }
    }
    // Nobody was in this one.
    let wish = invited(&[("ben", NEEDED), ("lena", NEEDED), ("mara", NEEDED)]);
    for series in both(&daily(&but(PEOPLE, "")), &wish) {
        let one = apart(&series);
        assert_eq!(names(one), ["mara@example.org"]);
        let holds = one.organizer().unwrap().address;
        assert!(holds.is_same(&Address::mailbox("me@example.com")));
    }
}

#[test]
fn who_is_needed_no_more_is_so_where_they_were_needed() {
    let wish = invited(&[
        ("ben", AttendeeKind::Optional),
        ("lena", AttendeeKind::Optional),
    ]);
    // Lena stands for a room on that day.
    let own = but("ATTENDEE:", "ATTENDEE;CUTYPE=ROOM:");
    for series in both(&daily(&own), &wish) {
        let kinds: Vec<_> = apart(&series)
            .attendees()
            .iter()
            .map(|one| words::invited(one).kind)
            .collect();
        assert_eq!(
            kinds,
            [NEEDED, AttendeeKind::Optional, AttendeeKind::Resource]
        );
    }
    // What Ben said stays. After a cut everybody is asked again.
    let ben = &apart(&whole(&daily(&own), &wish)).attendees()[1];
    assert_eq!(ben.answer, my_mail_ical::Answer::Accepted);
}

type Said = fn(&Event) -> String;

/// Every field goes in where the meeting said what its series said, and stays where it had something of its own.
#[test]
fn each_field_goes_in_where_a_meeting_had_nothing_of_its_own() {
    let wish = |change: fn(&mut EventWish)| {
        let mut wish = EventWish::default();
        change(&mut wish);
        wish
    };
    let fields: [(EventWish, Said, &str, &str); 10] = [
        (
            titled("Design"),
            Event::summary,
            "SUMMARY:Review",
            "SUMMARY:Longer",
        ),
        (
            wish(|wish| wish.place = Some("Room 9".to_owned())),
            Event::location,
            "LOCATION:Room 7",
            "LOCATION:Hall",
        ),
        (
            wish(|wish| wish.description = Some(Description::Plain("Bring it".to_owned()))),
            |own| format!("{} {:?}", own.description(), own.html()),
            "DESCRIPTION:Notes",
            "DESCRIPTION:Other notes",
        ),
        // Only its look is another one: that is its own as well.
        (
            wish(|wish| wish.description = Some(Description::Plain("Bring it".to_owned()))),
            |own| format!("{} {:?}", own.description(), own.html()),
            "<b>Notes</b>",
            "<i>Notes</i>",
        ),
        (
            wish(|wish| wish.show_as = Some(ShowAs::Free)),
            |own| format!("{:?}", own.show_as()),
            "TRANSP:OPAQUE\r\n",
            "TRANSP:OPAQUE\r\nX-MICROSOFT-CDO-BUSYSTATUS:OOF\r\n",
        ),
        (
            wish(|wish| wish.privacy = Some(Privacy::Private)),
            |own| format!("{:?}", own.class()),
            "CLASS:PUBLIC",
            "CLASS:CONFIDENTIAL",
        ),
        (
            wish(|wish| wish.categories = Some(vec![CategoryName::new("Travel").unwrap()])),
            |own| own.categories().join(","),
            "CATEGORIES:Work",
            "CATEGORIES:Work,Mine",
        ),
        (
            wish(|wish| wish.reminder = Some(Some(30))),
            |own| format!("{:?}", shown(own)),
            "TRIGGER:-PT15M",
            "TRIGGER:-PT1H",
        ),
        (
            wish(|wish| wish.reminder = Some(None)),
            |own| format!("{:?}", shown(own)),
            "TRIGGER:-PT15M",
            "TRIGGER:-PT1H",
        ),
        (
            wish(|wish| wish.online = Some(false)),
            |own| own.meeting_links().len().to_string(),
            "abc-defg-hij",
            "xyz-defg-hij",
        ),
    ];
    for (wish, said, from, to) in fields {
        let old = series(&daily(&but("", "")));
        for series in both(&daily(&but("", "")), &wish) {
            let now = said(series.master().unwrap());
            assert_ne!(now, said(old.master().unwrap()), "{to}");
            assert_eq!(said(apart(&series)), now, "{to}");
        }
        let text = daily(&but(from, to));
        let own = said(apart(&series(&text)));
        for series in both(&text, &wish) {
            assert_ne!(said(series.master().unwrap()), own, "{to}");
            assert_eq!(said(apart(&series)), own, "{to}");
        }
    }
}

/// The answer to a change can be lost, and then it is made again.
#[test]
fn made_twice_it_is_made_once() {
    let wish = EventWish {
        title: Some("Design".to_owned()),
        place: Some("Room 9".to_owned()),
        reminder: Some(Some(30)),
        ..invited(&[("ben", AttendeeKind::Optional), ("mara", NEEDED)])
    };
    let own = but("LOCATION:Room 7", "LOCATION:Hall");
    let mut series = whole(&daily(&own), &wish);
    let once = series.clone();
    let made = with_writer(|writer| writer.change(&mut series, &seen(None), &wish));
    assert!(matches!(made, Ok(Made::Nothing)));
    assert_eq!(series, once);
}

/// A guest who is out of a meeting could not be invited to it again with the version they left; what nobody has to hear of makes no new
/// version, and a meeting in which nothing changed is as it was.
#[test]
fn only_a_meeting_that_changed_is_said_to_be_another_one() {
    let text = daily(&but("SUMMARY:Review", "SUMMARY:Longer"));
    let before = series(&text);
    let old = apart(&before);
    assert_eq!(apart(&whole(&text, &titled("Design"))), old);
    let free = EventWish {
        show_as: Some(ShowAs::Free),
        ..EventWish::default()
    };
    let there = whole(&text, &free);
    assert_ne!(apart(&there), old);
    assert_eq!(apart(&there).sequence(), old.sequence());
    let moved = EventWish {
        place: Some("Room 9".to_owned()),
        ..EventWish::default()
    };
    for wish in [moved, invited(&[("lena", NEEDED)])] {
        let there = whole(&text, &wish);
        assert_eq!(apart(&there).sequence(), old.sequence() + 1);
    }
}

#[test]
fn a_time_of_its_own_stays_when_all_of_them_move() {
    let at = |hour| {
        let day = Day::new(2026, 12, 14).unwrap();
        (LocalTime::new(day, hour, 0, 0).unwrap(), Clock::Utc)
    };
    let wish = EventWish {
        time: Some(EventTime::Timed {
            start: at(11),
            end: at(12),
        }),
        ..titled("Design")
    };
    let series = whole(&daily(&but("", "")), &wish);
    assert_eq!(starts(series.master().unwrap()), "20261214T110000Z");
    assert_eq!(starts(apart(&series)), TEN);
    assert_eq!(apart(&series).summary(), "Design");
}
