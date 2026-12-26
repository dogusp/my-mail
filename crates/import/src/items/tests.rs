use std::io::Write as _;
use std::path::Path;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_ical::{Address, Event, Trigger};
use proptest::prelude::*;

use super::index::Index;
use super::spans::looks;
use super::*;

const NOW: &str = "2026-12-24T12:00:00Z";

fn file(bytes: &[u8]) -> File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(bytes).unwrap();
    file.rewind().unwrap();
    file
}

fn shelf(text: &str) -> Shelf {
    Shelf::open("File", file(text.as_bytes())).unwrap().unwrap()
}

fn with_now<T>(work: impl FnOnce(&Now<'_>) -> T) -> T {
    let addresses = ["me@example.com", "also.me@example.org"].map(Address::mailbox);
    let zone = TimeZone::fixed(jiff::tz::offset(1));
    work(&Now {
        addresses: &addresses,
        at: NOW.parse::<Timestamp>().unwrap(),
        zone: &zone,
    })
}

fn read(shelf: &mut Shelf, at: usize) -> Result<Item, ItemError> {
    with_now(|now| shelf.read(at, now))
}

fn kinds(losses: &[ItemLoss]) -> Vec<ItemLossKind> {
    losses.iter().map(|loss| loss.kind).collect()
}

/// An event of a calendar with these lines in it, as it comes out.
fn event(lines: &str) -> (Calendar, Whose, Vec<ItemLoss>) {
    let lines = lines.replace('\n', "\r\n");
    let text = format!(
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    match read(&mut shelf(&text), 0).unwrap() {
        Item::Event {
            calendar,
            whose,
            losses,
        } => (*calendar, whose, losses),
        Item::Contact { .. } => panic!("a contact"),
    }
}

fn only(calendar: &Calendar) -> &Event {
    calendar.series[0].any().unwrap()
}

const FUTURE: &str = "DTSTART:20270104T090000Z\nDTEND:20270104T100000Z\n";

#[test]
fn a_calendar_with_everything_in_it() {
    let text = "\u{feff}begin:vcalendar\r\nVERSION:2.0\r\nX-WR-CALNAME:Work and\r\n  more\r\nX-WR-TIMEZONE:Europe/Berlin\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Mine\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0500\r\n\
        TZOFFSETTO:+0500\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Unused\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0600\r\n\
        TZOFFSETTO:+0600\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
        BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=\"Mi\r\n ne\":20270104T090000\r\nRRULE:FREQ=DAILY\r\nSUMMARY:First\r\nEND:VEVENT\r\n\
        BEGIN:VTODO\r\nUID:t\r\nEND:VTODO\r\nBEGIN:VJOURNAL\r\nEND:VJOURNAL\r\nBEGIN:VFREEBUSY\r\nEND:VFREEBUSY\r\n\
        BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20270105T090000Z\r\nSUMMARY:Second\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nuid;X-A=\"1:2\":a\r\nRECURRENCE-ID;TZID=\"Mine\":20270105T090000\r\n\
        DTSTART;TZID=\"Mine\":20270105T110000\r\nSUMMARY:Later\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    for text in [
        text.to_owned(),
        text.replace("\r\n", "\n"),
        text.replace("\r\n", "\r"),
    ] {
        let mut shelf = shelf(&text);
        assert_eq!(
            (shelf.name(), shelf.kind(), shelf.len()),
            ("Work and more", ItemKind::Calendar, 2)
        );
        assert_eq!(
            shelf.left_out(),
            [
                (What::Tasks, Some(1)),
                (What::Journal, Some(1)),
                (What::Other, Some(1))
            ]
        );
        let Item::Event {
            calendar,
            whose,
            losses,
        } = read(&mut shelf, 0).unwrap()
        else {
            panic!("a contact");
        };
        assert_eq!((whose, &losses[..]), (Whose::Own, &[][..]));
        let series = &calendar.series[0];
        assert_eq!(series.master().unwrap().summary(), "First");
        assert_eq!(series.changed()[0].summary(), "Later");
        // The clock of its zone, which nobody else knows.
        let start = series.master().unwrap().start().unwrap();
        let moment = calendar.zones().moment(&start, &TimeZone::UTC).unwrap();
        assert_eq!(moment.to_string(), "2027-01-04T04:00:00Z");
        let zone = calendar
            .properties()
            .iter()
            .find(|own| own.is("X-WR-TIMEZONE"));
        assert_eq!(zone.unwrap().value(), "Europe/Berlin");
        let Item::Event { calendar, .. } = read(&mut shelf, 1).unwrap() else {
            panic!("a contact");
        };
        assert_eq!(only(&calendar).summary(), "Second");
        assert!(matches!(read(&mut shelf, 2), Err(ItemError::Damaged)));
    }
}

#[test]
fn whose_a_meeting_is() {
    let guest = "ATTENDEE:mailto:sam@example.com\n";
    for (people, whose, holder, lost) in [
        ("", Whose::Own, None, false),
        // Their own, by any of their addresses.
        (
            "ORGANIZER:mailto:ME@example.com\n",
            Whose::Own,
            Some("mailto:ME@example.com"),
            false,
        ),
        (
            &format!("ORGANIZER:MAILTO:also.me@example.org\n{guest}"),
            Whose::Held,
            Some("MAILTO:also.me@example.org"),
            false,
        ),
        (
            &format!("ORGANIZER:mailto:mara@example.com\n{guest}"),
            Whose::Theirs,
            Some("mailto:mara@example.com"),
            false,
        ),
        (
            "ORGANIZER:mailto:mara@example.com\n",
            Whose::Theirs,
            Some("mailto:mara@example.com"),
            false,
        ),
        // Nobody says who; not by an address; by one of another kind that a server could take for the user.
        (guest, Whose::Theirs, Some("invalid:nomail"), true),
        (
            &format!("ORGANIZER;CN=Me:invalid:nomail\n{guest}"),
            Whose::Theirs,
            Some("invalid:nomail"),
            true,
        ),
        (
            &format!("ORGANIZER:/principals/me\n{guest}"),
            Whose::Theirs,
            Some("invalid:nomail"),
            true,
        ),
        // An empty one is none.
        ("ORGANIZER:\n", Whose::Own, None, false),
    ] {
        let (calendar, told, losses) = event(&format!("{FUTURE}{people}"));
        let own = only(&calendar);
        let address = own.organizer().map(|holder| holder.address);
        assert_eq!(told, whose, "{people}");
        assert_eq!(address.as_ref().map(Address::as_str), holder, "{people}");
        assert_eq!(
            kinds(&losses),
            Vec::from_iter(lost.then_some(ItemLossKind::Organizer))
        );
        assert!(!own.server_tells_the_invited() && !own.server_tells_the_organizer());
    }
    let (_, _, losses) = event(&format!("{FUTURE}ORGANIZER;CN=Me:invalid:nomail\n{guest}"));
    assert_eq!(losses[0].name.as_deref(), Some("Me"));
    assert!(!format!("{losses:?}").contains("Me"));

    // One time of the user's series is somebody else's.
    let text = format!(
        "DTSTART:20270104T090000Z\nRRULE:FREQ=DAILY\nORGANIZER:mailto:me@example.com\n{guest}END:VEVENT\nBEGIN:VEVENT\nUID:a\n\
         RECURRENCE-ID:20270105T090000Z\nDTSTART:20270105T100000Z\n{guest}"
    );
    assert_eq!(event(&text).1, Whose::Theirs);
}

#[test]
fn nothing_reminds_of_the_past_or_sends_mail() {
    let alarm = |action: &str, trigger: &str| {
        format!(
            "BEGIN:VALARM\nACTION:{action}\nTRIGGER{trigger}\nBEGIN:X-IN\nEND:X-IN\nEND:VALARM\n"
        )
    };
    let hour = alarm("DISPLAY", ":-PT1H");
    let daily = "DTSTART:20260101T090000Z\nRRULE:FREQ=DAILY";
    for (text, left) in [
        (format!("{FUTURE}{hour}"), 1),
        (format!("DTSTART:20261224T090000Z\n{hour}"), 0),
        // It begins in half an hour: the reminder was due before.
        (format!("DTSTART:20261224T123000Z\n{hour}"), 0),
        (
            format!(
                "{FUTURE}{}",
                alarm("AUDIO", ";VALUE=DATE-TIME:20261224T110000Z")
            ),
            0,
        ),
        (
            format!(
                "{FUTURE}{}",
                alarm("AUDIO", ";VALUE=DATE-TIME:20270101T110000Z")
            ),
            1,
        ),
        (format!("{FUTURE}{}", alarm("NONE", ":-PT1H")), 0),
        // A series that goes on, and one that is over.
        (format!("{daily}\n{hour}"), 1),
        (format!("{daily};UNTIL=20270201T000000Z\n{hour}"), 1),
        (format!("{daily};COUNT=3\n{hour}"), 0),
    ] {
        let (calendar, _, losses) = event(&text);
        let alarms = only(&calendar).alarms();
        assert_eq!((alarms.len(), &losses[..]), (left, &[][..]), "{text}");
        assert!(
            alarms
                .iter()
                .all(|alarm| alarm.acknowledged.is_some_and(|at| at.to_string() == NOW))
        );
        assert_eq!(calendar.to_text().matches("VALARM").count(), 2 * left);
    }

    let mails = alarm("email", ":-PT1H");
    let (calendar, _, losses) = event(&format!("{FUTURE}{mails}{hour}{mails}"));
    assert_eq!(kinds(&losses), [ItemLossKind::MailReminder(2)]);
    assert_eq!(
        only(&calendar).alarms()[0].trigger,
        Trigger::minutes_before(60)
    );
    assert!(!calendar.to_text().to_uppercase().contains("EMAIL"));

    // Each time that is different by itself.
    let change = |day: &str| {
        format!(
            "END:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:{day}T090000Z\nDTSTART:{day}T100000Z\n{hour}"
        )
    };
    let text = format!(
        "{daily}\n{hour}{}{}",
        change("20261201"),
        change("20270201")
    );
    let (calendar, _, losses) = event(&text);
    let left = calendar.series[0]
        .events()
        .map(|event| event.alarms().len());
    assert_eq!(
        (left.collect::<Vec<_>>(), &losses[..]),
        (vec![1, 0, 1], &[][..])
    );
}

#[test]
fn an_invitation_is_no_message_any_more() {
    let text = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270104T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let Item::Event { calendar, .. } = read(&mut shelf(text), 0).unwrap() else {
        panic!("a contact");
    };
    assert_eq!(calendar.method(), None);
}

#[test]
fn what_is_missing_is_named() {
    // The same event twice, a line that is none, and the end is not there.
    let text = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nDTSTART:20270104T090000Z\nSEQUENCE:1\nSUMMARY:New\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:a\nDTSTART:20270104T090000Z\nSUMMARY:Old\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:b\nDTSTART:20270104T090000Z\n;;;\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:c\nDTSTART:20270104T090000Z\n\
        BEGIN:VEVENT\nUID:d\nSUMMARY:No time\nEND:VEVENT\n\
        BEGIN:VEVENT\nUID:b\nDTSTART:20270104T090000Z\nSUMMARY:The en";
    let mut shelf = shelf(text);
    assert_eq!(shelf.len(), 5);
    let mut lost = |at| match read(&mut shelf, at) {
        Ok(Item::Event {
            losses, calendar, ..
        }) => Some((kinds(&losses), only(&calendar).summary())),
        Ok(Item::Contact { .. }) => panic!("a contact"),
        Err(ItemError::Damaged) => None,
        Err(error) => panic!("{error}"),
    };
    assert_eq!(
        lost(0),
        Some((vec![ItemLossKind::OlderCopy(1)], "New".to_owned()))
    );
    assert_eq!(lost(1), Some((vec![ItemLossKind::Lines(1)], String::new())));
    // It does not take the next one with it.
    assert_eq!(lost(2), Some((vec![ItemLossKind::End], String::new())));
    assert_eq!(lost(3), None);
    assert_eq!(
        lost(4),
        Some((vec![ItemLossKind::End], "The en".to_owned()))
    );
}

#[test]
fn a_zone_that_is_too_much_is_named() {
    let mut text = b"BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:Mine\r\n".to_vec();
    let line = format!("X-A:{}\r\n", "a".repeat(65_530));
    for _ in 0..=MOST_ZONES / 65_536 {
        text.extend(line.as_bytes());
    }
    text.extend(b"END:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Mine:20270104T090000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    let mut shelf = Shelf::open("a", file(&text)).unwrap().unwrap();
    let Item::Event { losses, .. } = read(&mut shelf, 0).unwrap() else {
        panic!("a contact");
    };
    assert_eq!(kinds(&losses), [ItemLossKind::Zone]);
}

/// A zone goes with the event however its name is written there, also when another one is named beside it.
#[test]
fn a_zone_with_another_spelling_goes_with_its_event() {
    let zone = |name: &str| {
        format!(
            "BEGIN:VTIMEZONE\nTZID:{name}\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0500\n\
             TZOFFSETTO:+0500\nEND:STANDARD\nEND:VTIMEZONE\n"
        )
    };
    for (there, beside) in [
        (r"Mine\, here", r#""Mine\, here""#),
        (r"Mine\, here", r#""Mine, here""#),
        (r#"My "best""#, "My ^'best^'"),
    ] {
        let text = format!(
            "BEGIN:VCALENDAR\n{}{}{}BEGIN:VEVENT\nUID:a\nDTSTART;TZID=Plain:20270104T090000\n\
             DTEND;TZID={beside}:20270104T100000\nEND:VEVENT\nEND:VCALENDAR\n",
            zone("Plain"),
            zone(there),
            zone("Unused")
        );
        let Item::Event { calendar, .. } = read(&mut shelf(&text), 0).unwrap() else {
            panic!("a contact");
        };
        let text = calendar.to_text();
        assert_eq!(text.matches("BEGIN:VTIMEZONE").count(), 2, "{text}");
        assert!(!text.contains("Unused"), "{text}");
    }
}

/// Outlook's names begin alike for more than one line.
#[test]
fn long_names_are_told_apart_and_too_long_ones_are_no_name() {
    let of = |uid: &str| {
        let folded = uid
            .as_bytes()
            .chunks(60)
            .map(|piece| std::str::from_utf8(piece).unwrap());
        let folded = folded.collect::<Vec<_>>().join("\r\n ");
        format!("BEGIN:VEVENT\r\nUID:{folded}\r\nDTSTART:20270104T090000Z\r\nEND:VEVENT\r\n")
    };
    let (one, long) = ("0".repeat(110), "1".repeat(5000));
    let long = [
        of(&long),
        format!("BEGIN:VEVENT\r\nUID:{long}\r\nDTSTART:20270104T090000Z\r\nEND:VEVENT\r\n"),
    ]
    .concat();
    let text = format!(
        "BEGIN:VCALENDAR\r\n{}{}{}{long}END:VCALENDAR\r\n",
        of(&format!("{one}A")),
        of(&format!("{one}B")),
        of(&format!("{one}A"))
    );
    assert_eq!(shelf(&text).len(), 4);
}

#[test]
fn contacts() {
    let text = "BEGIN:VCARD\r\nVERSION:2.1\r\nN:Weber;Mara\r\nAGENT:\r\nBEGIN:VCARD\r\nN:Agent\r\nEND:VCARD\r\nEND:VCARD\r\n\r\n\
        BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Alex Novak\r\n;;\r\nEMAIL:alex@example.org\r\nEND:VCARD\r\n\
        BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Kim";
    let mut shelf = shelf(text);
    assert_eq!(
        (shelf.name(), shelf.kind(), shelf.len()),
        ("File", ItemKind::Contacts, 3)
    );
    assert_eq!(shelf.left_out(), []);
    let mut of = |at| match read(&mut shelf, at).unwrap() {
        Item::Contact { contact, losses } => (contact.display_name(), kinds(&losses)),
        Item::Event { .. } => panic!("an event"),
    };
    assert_eq!(of(0), ("Mara Weber".to_owned(), vec![]));
    assert_eq!(
        of(1),
        ("Alex Novak".to_owned(), vec![ItemLossKind::Lines(1)])
    );
    assert_eq!(of(2), ("Kim".to_owned(), vec![ItemLossKind::End]));
}

#[test]
fn utf16_and_what_is_neither() {
    let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ağrı\r\nEND:VCARD\r\n";
    for (mark, write) in [
        ([0xff, 0xfe], u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ([0xfe, 0xff], u16::to_be_bytes),
    ] {
        let bytes = mark.into_iter().chain(text.encode_utf16().flat_map(write));
        let mut shelf = Shelf::open("a", file(&bytes.collect::<Vec<_>>()))
            .unwrap()
            .unwrap();
        let Item::Contact { contact, .. } = read(&mut shelf, 0).unwrap() else {
            panic!("an event");
        };
        assert_eq!(contact.display_name(), "Ağrı");
    }
    for bytes in [
        &b""[..],
        b"B",
        b"From a@b Mon Mar  3 10:12:00 2014\n\nHello\n",
        b"BEGIN:VTODO\r\nEND:VTODO\r\n",
    ] {
        assert!(Shelf::open("a", file(bytes)).unwrap().is_none());
    }
    let empty = shelf("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n");
    assert!(empty.is_empty() && empty.name() == "File");
}

fn write(root: &Path, inside: &str, text: &str) {
    let path = root.join(inside);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// As Google Takeout is said to lie: each contact in its groups, and all of them once more.
#[test]
fn a_folder_has_each_contact_once() {
    let root = tempfile::tempdir().unwrap();
    let card = |name: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{name}\r\nEND:VCARD\r\n");
    let calendar = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270104T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let everybody = ["Mara", "Alex", "Kim"].map(card).concat();
    for (path, text) in [
        ("Contacts/All Contacts/All Contacts.vcf", &everybody),
        ("Contacts/Rowing/Rowing.VCF", &card("Kim")),
        (
            "Contacts/Family/Family.vcf",
            &[card("Mara"), card("Mara")].concat(),
        ),
        ("Contacts/Copy/Copy.vcf", &everybody),
        ("Calendar/Work.ics", &calendar.to_owned()),
        ("Calendar/Broken.ics", &"Hello".to_owned()),
        ("Mail/All mail.mbox", &"From".to_owned()),
    ] {
        write(root.path(), path, text);
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink("Work.ics", root.path().join("Calendar/Link.ics")).unwrap();
    let finds = find(&[root.path().to_owned()]).unwrap();
    let shelves = finds
        .shelves
        .iter()
        .map(|own| (own.name(), own.len(), own.known()));
    assert_eq!(
        shelves.collect::<Vec<_>>(),
        [
            ("Work", 1, 0),
            ("All Contacts", 1, 2),
            // The same twice in one file is what the file says.
            ("Family", 2, 0),
            ("Rowing", 1, 0),
        ]
    );
    assert_eq!((finds.unreadable, finds.rest), (1, 0));
    assert_eq!(finds.links, u64::from(cfg!(unix)));

    // One that was chosen is read whatever it is called; one that is not there is told.
    write(root.path(), "contacts.txt", &everybody);
    let finds = find(&[root.path().join("contacts.txt")]).unwrap();
    assert_eq!(finds.shelves[0].len(), 3);
    assert!(find(&[root.path().join("gone.ics")]).is_err());
}

#[test]
fn a_file_that_became_shorter_is_not_read_half() {
    let mut own = tempfile::tempfile().unwrap();
    own.write_all(b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Kim\r\nEND:VCARD\r\n")
        .unwrap();
    let mut shelf = Shelf::open("a", own.try_clone().unwrap()).unwrap().unwrap();
    own.set_len(20).unwrap();
    assert!(matches!(read(&mut shelf, 0), Err(ItemError::Read(_))));
}

proptest! {
    /// What is found is what `crates/ical` finds when it reads the whole file, wherever the file is cut into pieces.
    #[test]
    fn nothing_is_missed(
        parts in proptest::collection::vec((0..7_u8, 0..4_u8), 0..12),
        end in prop_oneof![Just("\r\n"), Just("\n"), Just("\r")],
    ) {
        let mut text = "BEGIN:VCALENDAR\r\nPRODID:x\r\n".to_owned();
        for (part, uid) in &parts {
            let part = match part {
                0..=2 => format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:2027010{}T090000Z\r\nEND:VEVENT\r\n", uid + 1),
                3 => format!("BEGIN:VEVENT\r\nDTSTART:20270101T090000Z\r\nBEGIN:VALARM\r\nUID:{uid}\r\nEND:VALARM\r\nEND:VEVENT\r\n"),
                4 => format!("BEGIN:VEVENT\r\nUID:{uid}\r\nRECURRENCE-ID:20270102T090000Z\r\nDTSTART:20270102T100000Z\r\nEND:VEVENT\r\n"),
                5 => "BEGIN:VTODO\r\nBEGIN:VALARM\r\nEND:VALARM\r\nEND:VTODO\r\n".to_owned(),
                _ => "X-A:1\r\nEND:VCALENDAR\r\nBEGIN:VCALENDAR\r\n".to_owned(),
            };
            text += &part;
        }
        text += "END:VCALENDAR\r\n";
        let text = text.replace("\r\n", end);
        let whole = Calendar::read(text.as_bytes()).unwrap();
        let mut shelf = shelf(&text);
        prop_assert_eq!(shelf.len(), whole.series.len());
        for (at, series) in whole.series.iter().enumerate() {
            let Item::Event { calendar, .. } = read(&mut shelf, at).unwrap() else {
                panic!("a contact");
            };
            let events = |series: &my_mail_ical::Series| {
                series.events().map(|event| (event.uid(), event.start())).collect::<Vec<_>>()
            };
            prop_assert_eq!(events(&calendar.series[0]), events(series));
        }
    }
}

/// However many time zones and lines of its own a calendar has: to add one nobody goes through those before it.
#[test]
fn many_zones_are_not_gone_through_for_each_other() {
    for (piece, are_zones) in [
        ("BEGIN:VTIMEZONE\nEND:VTIMEZONE\n", true),
        ("A\nBEGIN:X\nEND:X\n", false),
    ] {
        let count = 50_000;
        let text = format!("BEGIN:VCALENDAR\n{}END:VCALENDAR\n", piece.repeat(count));
        looks();
        let index = Index::of(&mut text.as_bytes(), &mut { MOST_PIECES }).unwrap();
        assert_eq!(looks(), 0);
        let frame = &index.frames[0];
        let own = if are_zones {
            &frame.zones
        } else {
            &frame.properties
        };
        assert_eq!(own.iter().count(), count);
        assert_eq!(looks(), count as u64, "they are counted");
    }
}

/// What is more than a calendar may have is left out, and what still has room after it is not.
#[test]
fn only_so_much_of_the_zones_is_taken() {
    let span = |length| index::Span {
        at: 0,
        length,
        frame: 0,
    };
    let mut own = spans::Spans::default();
    let taken = [6, 5, 4, 1, u64::MAX].map(|length| own.push(span(length), 10));
    assert_eq!(taken, [true, false, true, false, false]);
    let lengths: Vec<_> = own.iter().map(|span| span.length).collect();
    assert_eq!(lengths, [6, 4]);
}

/// Which zones go with an event is what it names, whatever is in its words.
#[test]
fn the_names_of_zones_are_found_where_they_are_named() {
    for (line, names) in [
        ("DTSTART;TZID=Mine:20270104T090000", &["Mine"][..]),
        (
            "DTSTART;tzid = \"Mine, here;:\" ;X=1:2027",
            &["Mine, here;:"],
        ),
        ("DTSTART;TZID=:2027", &[""]),
        ("DTSTART;X-LIC-TZID=Mine;XTZID=Mine:2027", &[]),
        ("SUMMARY:TZID", &[]),
        ("=\nTZID=a\nTZID=\"b\nTZID=TZID=c", &["a", "b", "TZID", "c"]),
    ] {
        let found = zone_names(line.as_bytes()).map(|name| std::str::from_utf8(name).unwrap());
        assert_eq!(found.collect::<Vec<_>>(), names, "{line}");
    }
}

fn zone(name: &str, more: &str) -> String {
    format!(
        "BEGIN:VTIMEZONE\nTZID:{name}\n{more}BEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0500\n\
         TZOFFSETTO:+0500\nEND:STANDARD\nEND:VTIMEZONE\n"
    )
}

/// The changed times of one event, each naming `zone`.
fn times(zone: &str, count: usize) -> String {
    let one = |at: usize| {
        let (day, hour, minute) = (1 + at / 1440 % 28, at / 60 % 24, at % 60);
        let id = format!("202701{day:02}T{hour:02}{minute:02}00");
        format!(
            "BEGIN:VEVENT\nUID:a\nRECURRENCE-ID;TZID={zone}:{id}\nDTSTART;TZID={zone}:{id}\nEND:VEVENT\n"
        )
    };
    (0..count).map(one).collect()
}

/// Megabytes of zones stand beside an event once, and not for each of its ten thousand changed times.
#[test]
fn zones_are_not_repeated_for_every_changed_time() {
    let much = format!("X-A:{}\n", "a".repeat(60_000)).repeat(100);
    for named in ["Mine", "Nowhere/To_be_found"] {
        let text = format!(
            "BEGIN:VCALENDAR\n{}{}{}END:VCALENDAR\n",
            zone("Mine", &much),
            zone("Other", ""),
            times(named, 10_000)
        );
        let mut shelf = shelf(&text);
        let Item::Event { calendar, .. } = read(&mut shelf, 0).unwrap() else {
            panic!("a contact");
        };
        assert_eq!(calendar.series[0].changed().len(), 10_000, "{named}");
    }
}

#[test]
fn an_item_that_grows_too_large_as_it_is_put_together_is_named() {
    // Each calendar needs its own zones: 100 times a megabyte.
    let much = format!("X-A:{}\n", "a".repeat(60_000)).repeat(17);
    let one = format!(
        "BEGIN:VCALENDAR\n{}{}END:VCALENDAR\n",
        zone("Mine", &much),
        times("Mine", 1)
    );
    let error = read(&mut shelf(&one.repeat(100)), 0);
    assert!(matches!(error, Err(ItemError::TooLarge)), "{error:?}");
}

/// Every event and contact takes room in the memory, also those that belong to one: beyond so many they are only counted.
#[test]
fn only_so_many_pieces_are_kept() {
    let event = |uid: u8| format!("BEGIN:VEVENT\nUID:{uid}\nEND:VEVENT\n");
    let text = format!(
        "BEGIN:VCALENDAR\n{}{}{}{}END:VCALENDAR\n",
        event(1),
        event(1),
        event(2),
        event(1)
    );
    for (most, pieces, rest, left) in [
        (9, &[3, 1][..], 0, 5),
        (4, &[3, 1], 0, 0),
        (3, &[2, 1], 1, 0),
        (1, &[1], 3, 0),
        (0, &[], 4, 0),
    ] {
        let mut own = most;
        let index = Index::of(&mut text.as_bytes(), &mut own).unwrap();
        let found: Vec<_> = index.groups.iter().map(|one| one.spans.len()).collect();
        assert_eq!(
            (&found[..], index.rest, own),
            (pieces, rest, left),
            "{most}"
        );
    }
}

/// A folder can have more files in it than a program may have open.
#[test]
fn the_files_of_a_folder_are_not_all_open() {
    let root = tempfile::tempdir().unwrap();
    let card = |at| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Person {at}\r\nEND:VCARD\r\n");
    for at in 0..1500 {
        write(root.path(), &format!("{at:04}.vcf"), &card(at));
    }
    let mut finds = find(&[root.path().to_owned()]).unwrap();
    assert_eq!((finds.shelves.len(), finds.unreadable), (1500, 0));
    let is_away = |own: &Shelf| matches!(own.bytes, Bytes::Away) && own.frame.is_none();
    assert!(finds.shelves.iter().all(is_away));

    let own = &mut finds.shelves[7];
    let Item::Contact { contact, .. } = read(own, 0).unwrap() else {
        panic!("an event");
    };
    assert_eq!(contact.display_name(), "Person 7");
    assert!(!is_away(own) && own.is_untouched().unwrap());
    own.put_away();
    assert!(is_away(own) && own.is_untouched().unwrap());
    // What was written into it meanwhile is not taken for what was looked at.
    write(root.path(), "0007.vcf", &card(12_345));
    assert!(!own.is_untouched().unwrap());
    assert!(matches!(read(own, 0), Err(ItemError::Read(_))));
    std::fs::remove_file(root.path().join("0007.vcf")).unwrap();
    let error = own.is_untouched().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    // One that nobody can find again stays open.
    let mut alone = shelf(&card(1));
    alone.put_away();
    assert!(read(&mut alone, 0).is_ok());
}

/// Each time that is left out or different is looked for in all lines of its series.
#[test]
fn a_series_made_to_take_hours_is_named_as_too_large() {
    let of = |lines: usize, dates: usize, changed: usize| {
        let lines = "X-A:1\r\n".repeat(lines);
        let dates = vec!["20270105T090000Z"; dates].join(",");
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270104T090000Z\r\nRRULE:FREQ=DAILY\r\nEXDATE:{dates}\r\n{lines}\
             END:VEVENT\r\n{}END:VCALENDAR\r\n",
            times("Etc/UTC", changed)
        );
        with_now(|now| Item::event(text.as_bytes(), now))
    };
    assert!(of(100, 20_000, 100).is_ok());
    // Many of one alone are no work.
    assert!(of(300_000, 1, 0).is_ok());
    assert!(matches!(of(100_000, 20_000, 0), Err(ItemError::TooLarge)));
    assert!(matches!(of(300_000, 1, 1000), Err(ItemError::TooLarge)));
}

/// Each time of a series can be held by somebody else without an address.
#[test]
fn not_everybody_without_an_address_is_named() {
    use std::fmt::Write as _;

    let mut text = FUTURE.to_owned();
    for at in 0..50 {
        let day = 1 + at % 28;
        write!(text,
            "END:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:202702{day:02}T09{at:02}00Z\nDTSTART:20270201T100000Z\n\
             ORGANIZER;CN=Person {at}:invalid:nomail\nATTENDEE:mailto:sam@example.com\n"
        ).unwrap();
    }
    let (_, whose, losses) = event(&text);
    assert_eq!(whose, Whose::Theirs);
    let names: Vec<_> = losses.iter().map(|loss| loss.name.as_deref()).collect();
    assert_eq!(names.len(), 21);
    assert_eq!((names[19], names[20]), (Some("Person 19"), None));
}
