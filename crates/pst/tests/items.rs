//! Appointments and contacts: what comes out is read again as any other program's file is.

#![expect(clippy::unwrap_used, reason = "the helpers of tests")]

mod maker;
mod support;

use jiff::civil::date;
use jiff::tz::TimeZone;
use maker::outlook::{
    ADDRESS, APPOINTMENT, BERLIN, COMMON, Change, ISTANBUL, KEYWORDS, MEETING, Repetition,
    appointment, at, contact, day, exception, global_id, item_id, list, named, one_off, series,
    with_names, wrapped, zone, zone_rule,
};
use maker::{Attachment, Coding, File, Folder, LAYOUTS, Layout, Message, Props, Val, props, text};
use my_mail_ical::{
    Answer, AttendeeKind, Calendar, CalendarTime, CardDate, Class, Contact, Event, Label, Member,
    PartialDate, Role, ShowAs, Status, Trigger, Window,
};
use my_mail_pst::{
    Damage, ItemKind, Limits, LossKind, MessageError, MessageId, Options, Pst, WrittenItem,
};
use proptest::prelude::*;
use support::{Open, mail, open, recipient};

fn id(index: u32) -> MessageId {
    MessageId::from_number((0x10000 + index) << 5 | 4)
}

fn made(layout: Layout, items: impl IntoIterator<Item = Message>) -> Vec<u8> {
    let folder = Folder::new(0x500, "Things").messages(items);
    with_names(File::new(layout, Coding::Permute).folders([folder]))
        .make()
        .bytes
}

fn holding(items: impl IntoIterator<Item = Message>) -> Open {
    open(made(Layout::Unicode, items))
}

fn write(pst: &mut Open, index: u32) -> (WrittenItem, String) {
    let mut out = Vec::new();
    let told = pst.write_item(id(index), &mut out).unwrap();
    assert_eq!(told.size, out.len() as u64);
    let text = String::from_utf8(out).unwrap();
    // As a file has to be: whole lines, none too long but where a zone is named.
    assert!(text.ends_with("\r\n") && !text.replace("\r\n", "").contains(['\r', '\n']));
    (told, text)
}

fn calendar(message: Message) -> (Calendar, WrittenItem, String) {
    let (told, text) = write(&mut holding([message]), 0);
    assert_eq!(told.kind, ItemKind::Calendar);
    let calendar = Calendar::read(text.as_bytes()).unwrap();
    assert_eq!((calendar.left_out(), calendar.is_cut()), (0, false));
    assert_eq!((calendar.series.len(), calendar.others.len()), (1, 0));
    (calendar, told, text)
}

fn event(message: Message) -> (Event, WrittenItem) {
    let (calendar, told, _) = calendar(message);
    (calendar.series[0].master().unwrap().clone(), told)
}

fn card(message: Message) -> (Contact, WrittenItem, String) {
    let (told, text) = write(&mut holding([message]), 0);
    assert_eq!(told.kind, ItemKind::Contact);
    let mut cards = Contact::read_all(text.as_bytes()).unwrap();
    assert_eq!(cards.len(), 1);
    (cards.remove(0), told, text)
}

fn losses(told: &WrittenItem) -> Vec<(LossKind, &str)> {
    let of = |loss: &'_ my_mail_pst::Loss| loss.what;
    told.losses
        .iter()
        .map(|loss| (of(loss), loss.name.as_deref().unwrap_or_default()))
        .collect()
}

fn with(mut message: Message, more: impl IntoIterator<Item = (u16, Val)>) -> Message {
    message.props.extend(more);
    message
}

fn own(name: u32) -> u16 {
    named(APPOINTMENT, name)
}

/// When the first times of a series are, in UTC, up to a year after the first.
fn moments(calendar: &Calendar) -> Vec<String> {
    let start = date(2014, 1, 1).at(0, 0, 0, 0);
    let utc = |at: jiff::civil::DateTime| TimeZone::UTC.to_timestamp(at).unwrap();
    let window = Window {
        from: utc(start),
        until: utc(date(2015, 3, 1).at(0, 0, 0, 0)),
        // Far from Berlin, so that nothing is right by chance.
        zone: TimeZone::fixed(jiff::tz::offset(-7)),
        most: 1000,
    };
    let expansion = calendar.series[0].expand(&window);
    assert!(!expansion.is_cut);
    let times = expansion.instances.iter().map(|instance| {
        use my_mail_ical::InstanceTime::{AllDay, Timed};
        match instance.time {
            AllDay { first, until } => format!("{first} {until}"),
            Timed { start, end } => format!("{start} {end}"),
        }
    });
    times.collect()
}

#[test]
fn a_plain_appointment_in_every_layout() {
    for layout in LAYOUTS {
        let mut pst = open(made(layout, [appointment("Plans")]));
        let (told, text) = write(&mut pst, 0);
        assert_eq!(told.losses, [], "{layout:?}");
        assert_eq!(
            text,
            "BEGIN:VCALENDAR\r\n\
             VERSION:2.0\r\n\
             PRODID:-//my-mail//my-mail//EN\r\n\
             X-WR-TIMEZONE:Europe/Berlin\r\n\
             BEGIN:VEVENT\r\n\
             UID:040000008200E00074C5B7101A82E008000000000000000000000000000000000000000\r\n \
             002000000ABCD\r\n\
             DTSTAMP:20140302T000000Z\r\n\
             LAST-MODIFIED:20140302T000000Z\r\n\
             SEQUENCE:0\r\n\
             DTSTART:20140303T090000Z\r\n\
             DTEND:20140303T100000Z\r\n\
             SUMMARY:Plans\r\n\
             LOCATION:Room 1\\, second floor\r\n\
             TRANSP:OPAQUE\r\n\
             DESCRIPTION:Bring the plans.\r\n\
             CREATED:20140301T000000Z\r\n\
             END:VEVENT\r\n\
             END:VCALENDAR\r\n"
        );
        // The same each time.
        assert_eq!(write(&mut pst, 0).1, text);
    }
}

#[test]
fn everything_an_appointment_says() {
    let common = |name| named(COMMON, name);
    let (event, told) = event(with(
        appointment("Plans"),
        [
            (own(0x8205), Val::I32(3)),
            (own(0x8201), Val::I32(4)),
            (own(0x825a), Val::Bool(true)),
            (0x0036, Val::I32(2)),
            (0x0017, Val::I32(2)),
            (
                KEYWORDS,
                Val::ManyStr(vec!["Work".into(), "Blau, hell".into()]),
            ),
            (common(0x8503), Val::Bool(true)),
            (common(0x8501), Val::I32(45)),
            (common(0x8535), text("4711")),
            (
                common(0x8539),
                Val::ManyStr(vec!["One".into(), "Two".into()]),
            ),
        ],
    ));
    assert_eq!(event.show_as(), ShowAs::Away);
    assert_eq!(event.sequence(), 4);
    assert!(!event.takes_proposals());
    assert_eq!(event.class(), Class::Private);
    assert_eq!(event.priority(), Some(1));
    assert_eq!(event.categories(), ["Work", "Blau, hell"]);
    let alarms = event.alarms();
    assert_eq!(alarms.len(), 1);
    assert_eq!(alarms[0].trigger, Trigger::minutes_before(45));
    assert_eq!(event.location(), "Room 1, second floor");
    assert_eq!(event.organizer(), None);
    assert_eq!(
        losses(&told),
        [
            (LossKind::Field, "Companies: One, Two"),
            (LossKind::Field, "Billing: 4711"),
        ]
    );

    for (word, shown) in [
        (0, ShowAs::Free),
        (1, ShowAs::Tentative),
        (2, ShowAs::Busy),
        (4, ShowAs::Elsewhere),
        (9, ShowAs::Busy),
    ] {
        let message = with(appointment("Plans"), [(own(0x8205), Val::I32(word))]);
        assert_eq!(self::event(message).0.show_as(), shown);
    }
    let (event, _) = self::event(with(
        appointment("Plans"),
        [
            (0x0036, Val::I32(3)),
            (0x0017, Val::I32(0)),
            (common(0x8503), Val::Bool(false)),
            (common(0x8501), Val::I32(45)),
        ],
    ));
    assert_eq!(event.class(), Class::Confidential);
    assert_eq!(event.priority(), Some(9));
    assert_eq!(event.alarms(), []);
}

#[test]
fn whole_days() {
    let berlin = zone("W. Europe Standard Time", BERLIN);
    for (start, end, made_in, days) in [
        // Midnight in Berlin, in UTC.
        (day(1) - 60, day(3) - 60, Some(berlin.clone()), [4, 6]),
        // Without an end after the start it is one day.
        (day(1) - 60, day(1) - 60, Some(berlin.clone()), [4, 5]),
        // Made in another zone than it says: the nearest day.
        (day(1), day(2), Some(berlin), [4, 5]),
        // Nobody knows where: from Hawaii and from Tokyo.
        (day(1) + 600, day(2) + 600, None, [4, 5]),
        // On Kiritimati it was the day after, and on Niue the day before: nobody can say, and that is told.
        (day(1) + 660, day(2) + 660, None, [5, 6]),
        (day(1) - 540, day(2) - 540, None, [4, 5]),
    ] {
        let mut message = with(
            appointment("Holiday"),
            [
                (own(0x8215), Val::Bool(true)),
                (own(0x820d), at(start)),
                (own(0x820e), at(end)),
            ],
        );
        message.props.remove(&own(0x825e));
        message
            .props
            .extend(made_in.map(|zone| (own(0x825e), zone)));
        let (event, told) = event(message);
        let [first, until] = days.map(|day| Some(CalendarTime::Day(date(2014, 3, day))));
        assert_eq!((event.start(), event.end()), (first, until));
        let is_doubtful = [day(1) + 600, day(1) + 660].contains(&start);
        let doubt = is_doubtful.then_some((LossKind::Doubtful, ""));
        assert_eq!(losses(&told), Vec::from_iter(doubt));
    }
}

#[test]
fn times_that_are_missing() {
    let without = |ids: &[u16], more: Vec<(u16, Val)>| {
        let mut message = appointment("Plans");
        for id in ids {
            message.props.remove(id);
        }
        with(message, more)
    };
    let end = |message| event(message).0.end().unwrap().value();
    // Only how long it is, nothing at all, and an end before the start.
    let long = (own(0x8213), Val::I32(90));
    assert_eq!(end(without(&[own(0x820e)], vec![long])), "20140303T103000Z");
    assert_eq!(end(without(&[own(0x820e)], vec![])), "20140303T090000Z");
    let early = (own(0x820e), at(day(0)));
    assert_eq!(end(without(&[], vec![early])), "20140303T090000Z");
    // Other names for the same.
    let start = (named(COMMON, 0x8516), at(day(1)));
    let message = without(&[own(0x820d), own(0x820e)], vec![start]);
    assert_eq!(end(message), "20140304T000000Z");
    let message = without(&[own(0x820d), own(0x820e)], vec![(0x0060, at(day(2)))]);
    assert_eq!(end(message), "20140305T000000Z");
    // No time is no appointment.
    let message = without(&[own(0x820d)], vec![]);
    let error = holding([message]).write_item(id(0), &mut Vec::new());
    assert!(matches!(error, Err(MessageError::Damaged(Damage::Heap))));
}

fn invited(kind: i32, name: &str, address: &str, flags: i32, answer: i32) -> Props {
    let mut one = recipient(kind, name, address);
    one.insert(0x5ffd, Val::I32(flags));
    one.insert(0x5fff, Val::I32(answer));
    one
}

#[test]
fn a_meeting_and_who_is_in_it() {
    let mut message = with(
        appointment("Review"),
        [
            (own(0x8217), Val::I32(3)),
            (own(0x8218), Val::I32(3)),
            (0x0076, text("alex@example.org")),
        ],
    );
    message.recipients = vec![
        invited(1, "Mara Weber", "mara@example.com", 3, 0),
        invited(1, "Alex Novak", "alex@example.org", 1, 0),
        invited(1, "Sam", "sam@example.com", 1, 2),
        invited(2, "Kim", "kim@example.com", 1, 4),
        invited(3, "Room 1", "room1@example.com", 1, 3),
        // Taken out again, and one whose address is only known in the company.
        invited(1, "Gone", "gone@example.com", 0x21, 0),
        invited(1, "Inside", "/o=Example/cn=inside", 1, 0),
    ];
    let (told_event, told) = event(message.clone());
    let organizer = told_event.organizer().unwrap();
    assert_eq!(organizer.name, "Mara Weber");
    assert_eq!(
        organizer.address.email().as_deref(),
        Some("mara@example.com")
    );
    let people = told_event.attendees();
    let people = people
        .iter()
        .map(|one| (one.name.as_str(), one.role, one.kind, one.answer, one.asks));
    assert_eq!(
        people.collect::<Vec<_>>(),
        [
            // What the user answered themselves.
            (
                "Alex Novak",
                Role::Required,
                AttendeeKind::Person,
                Answer::Accepted,
                false
            ),
            (
                "Sam",
                Role::Required,
                AttendeeKind::Person,
                Answer::Tentative,
                false
            ),
            (
                "Kim",
                Role::Optional,
                AttendeeKind::Person,
                Answer::Declined,
                false
            ),
            (
                "Room 1",
                Role::Required,
                AttendeeKind::Resource,
                Answer::Accepted,
                false
            ),
        ]
    );
    assert_eq!(losses(&told), [(LossKind::Address, "Inside")]);
    assert_eq!(told_event.status(), Status::Confirmed);

    // Nobody is marked as the one who holds it: whoever sent it does.
    message.recipients.remove(0);
    message.props.extend([
        (0x0042, text("Mara Weber")),
        (0x0065, text("mara@example.com")),
        (own(0x8217), Val::I32(7)),
    ]);
    let (told_event, _) = event(message.clone());
    assert_eq!(told_event.organizer(), Some(organizer));
    assert_eq!(told_event.status(), Status::Cancelled);
    // Nobody answered yet.
    message.props.insert(own(0x8218), Val::I32(5));
    let (told_event, _) = event(message.clone());
    let first = &told_event.attendees()[0];
    assert_eq!((first.answer, first.asks), (Answer::NeedsAction, true));

    // An appointment of one's own has nobody in it, whatever is left there.
    message.props.insert(own(0x8217), Val::I32(0));
    let (told_event, told) = event(message);
    assert!(!told_event.has_people());
    let guests = "Guests: Alex Novak, Sam, Kim, Room 1, Gone, Inside";
    assert_eq!(losses(&told), [(LossKind::Field, guests)]);
}

/// A meeting without an organiser would be the user's own, and a change of it would be sent to its guests.
#[test]
fn a_meeting_is_never_without_somebody_who_holds_it() {
    let meeting = |state, recipients| {
        let mut message = with(appointment("Review"), [(own(0x8217), Val::I32(state))]);
        message.recipients = recipients;
        message
    };
    let guest = || invited(1, "Alex Novak", "alex@example.org", 1, 0);
    let inside = || invited(1, "Mara Weber", "/o=Example/cn=mara", 3, 0);
    // Their address is only known in the company; nobody is named; only that it came from somebody is known.
    for (message, name, lost) in [
        (
            meeting(3, vec![inside(), guest()]),
            "Mara Weber",
            vec![(LossKind::Address, "Mara Weber")],
        ),
        (meeting(1, vec![guest()]), "", vec![(LossKind::Details, "")]),
        (meeting(2, vec![guest()]), "", vec![(LossKind::Details, "")]),
        (meeting(1, vec![]), "", vec![(LossKind::Details, "")]),
    ] {
        let guests = usize::from(!message.recipients.is_empty());
        let (event, told) = event(message);
        let holder = event.organizer().unwrap();
        assert_eq!(
            (holder.name.as_str(), holder.address.as_str()),
            (name, "invalid:nomail")
        );
        assert_eq!(holder.address.email(), None);
        assert_eq!(event.attendees().len(), guests);
        assert_eq!(losses(&told), lost);
    }

    // Somebody was invited to one time of a series of the user's own.
    let mut message = changed();
    message.props.insert(own(0x8217), Val::I32(0));
    message.recipients.clear();
    let (calendar, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Details, "")]);
    for event in calendar.series[0].events() {
        let holder = event.organizer().map(|holder| holder.address);
        let is_nobody = holder.is_some_and(|address| address.as_str() == "invalid:nomail");
        assert_eq!(is_nobody, event.has_people());
    }
    assert!(calendar.series[0].changed()[0].has_people());
}

#[test]
fn a_series_goes_by_the_clock_of_its_zone() {
    let mut weekly = Repetition::weekly();
    weekly.end = (0x2021, 10, day(35));
    weekly.deleted = vec![day(7)];
    let (calendar, told, text) = calendar(series("Weekly", &weekly));
    assert_eq!(told.losses, []);
    assert!(text.contains("DTSTART;TZID=Europe/Berlin:20140303T100000\r\n"));
    assert!(text.contains("RRULE:FREQ=WEEKLY;UNTIL=20140407;BYDAY=MO\r\n"));
    assert!(!text.contains("VTIMEZONE"));
    assert_eq!(
        moments(&calendar),
        [
            "2014-03-03T09:00:00Z 2014-03-03T10:00:00Z",
            "2014-03-17T09:00:00Z 2014-03-17T10:00:00Z",
            "2014-03-24T09:00:00Z 2014-03-24T10:00:00Z",
            // Summer began. The last day is one of them.
            "2014-03-31T08:00:00Z 2014-03-31T09:00:00Z",
            "2014-04-07T08:00:00Z 2014-04-07T09:00:00Z",
        ]
    );
}

#[test]
fn the_zone_of_a_series() {
    let mut weekly = Repetition::weekly();
    weekly.end = (0x2022, 5, 0);
    let told = |more: Vec<(u16, Val)>, gone: &[u32]| {
        let mut message = with(series("Weekly", &weekly), more);
        for name in gone {
            message.props.remove(&own(*name));
        }
        let (calendar, written, text) = calendar(message);
        let lost = losses(&written).into_iter().map(|(what, _)| what);
        let end = moments(&calendar).last().unwrap()[..17].to_owned();
        (end, lost.collect::<Vec<_>>(), text)
    };
    // On 31 March, in summer.
    let berlin = "2014-03-31T08:00:".to_owned();
    // Only the older way, with the words Outlook shows for it; and those that would be another zone.
    let words = "(GMT+01:00) Amsterdam, \"Berlin\"";
    for (words, name) in [
        (words, "\"(GMT+01:00) Amsterdam, Berlin\""),
        ("Europe/London", "Outlook"),
        ("GMT Standard Time", "Outlook"),
        (" ", "Outlook"),
    ] {
        let (at, lost, text) = told(vec![(own(0x8234), text(words))], &[0x8260, 0x825e]);
        assert_eq!((at, lost), (berlin.clone(), vec![]));
        assert!(
            text.contains(&format!("DTSTART;TZID={name}:20140303T100000\r\n")),
            "{text}"
        );
        assert!(text.contains("BEGIN:VTIMEZONE\r\n"));
    }
    // The name stands only beside what is shown.
    let (at, lost, text) = told(vec![], &[0x8260]);
    assert_eq!((at, lost), (berlin.clone(), vec![]));
    assert!(text.contains("TZID=Europe/Berlin:"));
    // Another program changed the older one, and it counts.
    let (at, lost, text) = told(vec![(own(0x8233), zone_rule(ISTANBUL))], &[]);
    assert_eq!((at.as_str(), lost), ("2014-03-31T07:00:", vec![]));
    assert!(text.contains("TZID=Outlook:"));
    // A name nobody knows, with its rules.
    let mine = zone("Mine", ISTANBUL);
    let (at, _, _) = told(vec![(own(0x8260), mine)], &[0x8233]);
    assert_eq!(at, "2014-03-31T07:00:");
    // UTC has no zone.
    let utc = zone("UTC", ([0; 3], [0; 4], [0; 4]));
    let (at, _, text) = told(vec![(own(0x8260), utc)], &[0x8233]);
    assert_eq!(at, "2014-03-31T10:00:");
    assert!(text.contains("DTSTART:20140303T100000Z\r\n"));
    // Nothing says it: the clock of whoever looks at it, and that is told.
    let (at, lost, text) = told(vec![], &[0x8260, 0x8233, 0x825e]);
    assert_eq!(
        (at.as_str(), lost),
        ("2014-03-31T17:00:", vec![LossKind::Doubtful])
    );
    assert!(text.contains("DTSTART:20140303T100000\r\n"));
}

/// A series with everything that can be different about one of its times.
fn changed() -> Message {
    let mut weekly = Repetition::weekly();
    weekly.end = (0x2022, 6, 0);
    weekly.changes = vec![
        Change {
            start: day(8) + 840,
            end: day(8) + 900,
            original: day(7) + 600,
            subject: Some("Weekly, a day later: Ağrı"),
            location: Some("Room 2"),
            reminder: Some(1),
            reminder_delta: Some(5),
            shown_as: Some(1),
            has_files: true,
            has_body: true,
            ..Change::default()
        },
        Change {
            start: day(14) + 600,
            end: day(14) + 660,
            original: day(14) + 600,
            reminder: Some(0),
            ..Change::default()
        },
        // In summer, on another day, and all day.
        Change {
            start: day(29),
            end: day(30),
            original: day(28) + 600,
            all_day: Some(1),
            ..Change::default()
        },
    ];
    let mut message = with(
        series("Weekly", &weekly),
        [
            (own(0x8217), Val::I32(1)),
            (0x1013, Val::Bin(b"<p>Bring <b>the</b> plans.</p>".to_vec())),
            (named(COMMON, 0x8503), Val::Bool(true)),
            (named(COMMON, 0x8501), Val::I32(30)),
        ],
    );
    message.recipients = vec![
        invited(1, "Mara Weber", "mara@example.com", 3, 0),
        invited(1, "Alex Novak", "alex@example.org", 1, 3),
    ];
    let first = exception(
        props([
            // 14:00 in Berlin.
            (own(0x820d), at(day(8) + 780)),
            (0x1000, text("This time without plans.")),
            (KEYWORDS, Val::ManyStr(vec!["Later".into()])),
        ]),
        vec![
            invited(1, "Alex Novak", "alex@example.org", 1, 3),
            invited(1, "Kim", "kim@example.com", 1, 0),
        ],
        vec![file("own.txt", b"own".to_vec())],
    );
    message.attachments = vec![first, file("plans.txt", b"plans".to_vec())];
    message
}

fn file(name: &str, bytes: Vec<u8>) -> Attachment {
    Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text(name)),
            (0x3701, Val::Bin(bytes)),
        ]),
        ..Attachment::default()
    }
}

fn files(event: &Event) -> Vec<(String, Vec<u8>)> {
    let files = event.attachments();
    files
        .map(|file| (file.name().unwrap(), file.bytes().unwrap()))
        .collect()
}

#[test]
fn single_times_that_are_different() {
    let (calendar, told, _) = calendar(changed());
    assert_eq!(told.losses, []);
    assert_eq!(
        moments(&calendar),
        [
            "2014-03-03T09:00:00Z 2014-03-03T10:00:00Z",
            "2014-03-11T13:00:00Z 2014-03-11T14:00:00Z",
            "2014-03-17T09:00:00Z 2014-03-17T10:00:00Z",
            "2014-03-24T09:00:00Z 2014-03-24T10:00:00Z",
            "2014-04-01 2014-04-02",
            "2014-04-07T08:00:00Z 2014-04-07T09:00:00Z",
        ]
    );
    let series = &calendar.series[0];
    let master = series.master().unwrap();
    assert_eq!(
        master.html().as_deref(),
        Some("<p>Bring <b>the</b> plans.</p>")
    );
    assert_eq!(files(master), [("plans.txt".to_owned(), b"plans".to_vec())]);
    let [first, second, third] = series.changed() else {
        panic!("{:?}", series.changed().len());
    };
    assert_eq!(first.summary(), "Weekly, a day later: Ağrı");
    assert_eq!(first.location(), "Room 2");
    assert_eq!(first.show_as(), ShowAs::Tentative);
    assert_eq!(first.description(), "This time without plans.");
    assert_eq!(first.html(), None);
    assert_eq!(first.categories(), ["Later"]);
    assert_eq!(first.alarms()[0].trigger, Trigger::minutes_before(5));
    assert_eq!(first.alarms().len(), 1);
    let names = first.attendees().into_iter().map(|one| one.name);
    assert_eq!(names.collect::<Vec<_>>(), ["Alex Novak", "Kim"]);
    assert_eq!(files(first), [("own.txt".to_owned(), b"own".to_vec())]);

    // What is not different is what the series says.
    assert_eq!(second.summary(), "Weekly");
    assert_eq!(second.html(), master.html());
    assert_eq!(second.attendees(), master.attendees());
    assert_eq!(files(second), files(master));
    assert_eq!(second.alarms(), []);
    assert_eq!(third.start(), Some(CalendarTime::Day(date(2014, 4, 1))));
    assert_eq!(third.alarms(), master.alarms());
    for one in series.events() {
        assert_eq!(one.uid(), master.uid());
        assert_eq!(one.organizer(), master.organizer());
    }
}

#[test]
fn what_is_missing_of_a_different_time_is_told() {
    let mut message = changed();
    // The message with its text is not there.
    message.attachments.remove(0);
    let (_, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Repetition, "")]);
    // It is there, but not to be read.
    let mut message = changed();
    message.attachments[0].message = None;
    let (_, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Repetition, "")]);

    // Those that say something about a time that the series has not, one of them twice.
    let mut message = changed();
    let first = message.attachments[0].clone();
    let mut other = first.clone();
    let inside = other.message.as_mut().unwrap();
    inside.props.insert(own(0x820d), at(day(9)));
    message.attachments.extend([first, other]);
    let (_, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Repetition, ""); 2]);
    // No time is left for any.
    let mut message = changed();
    message.props.remove(&own(0x8216));
    let (_, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Repetition, ""); 2]);

    // Without a zone it is found by the time its attachment names.
    let mut message = changed();
    for name in [0x8233, 0x8260, 0x825e] {
        message.props.remove(&own(name));
    }
    message.attachments[0]
        .props
        .insert(0x7ffb, at(day(8) + 840));
    let (calendar, told, _) = calendar(message);
    assert_eq!(losses(&told), [(LossKind::Doubtful, "")]);
    let first = &calendar.series[0].changed()[0];
    assert_eq!(first.description(), "This time without plans.");
}

#[test]
fn a_series_of_whole_days() {
    let mut yearly = Repetition::weekly();
    (yearly.frequency, yearly.kind) = (0x200d, 2);
    (yearly.period, yearly.specific) = (12, vec![3]);
    (yearly.from, yearly.to) = (0, 1440);
    yearly.end = (0x2022, 2, 0);
    let birthday =
        |yearly: &Repetition| with(series("Birthday", yearly), [(own(0x8215), Val::Bool(true))]);
    let (calendar, told, text) = calendar(birthday(&yearly));
    assert_eq!(told.losses, []);
    assert!(text.contains("DTSTART;VALUE=DATE:20140303\r\n"));
    assert_eq!(moments(&calendar), ["2014-03-03 2014-03-04"]);

    // Left out, and changed: both by their day.
    yearly.end = (0x2022, 3, 0);
    (yearly.frequency, yearly.period) = (0x200c, 1);
    yearly.deleted = vec![day(31)];
    yearly.changes = vec![Change {
        start: day(62),
        end: day(63),
        original: day(61),
        ..Change::default()
    }];
    let (calendar, told, text) = self::calendar(birthday(&yearly));
    assert_eq!(told.losses, []);
    assert!(text.contains("EXDATE;VALUE=DATE:20140403\r\n"));
    assert!(text.contains("RECURRENCE-ID;VALUE=DATE:20140503\r\n"));
    assert_eq!(
        moments(&calendar),
        ["2014-03-03 2014-03-04", "2014-05-04 2014-05-05"]
    );
}

#[test]
fn a_repetition_that_cannot_be_said() {
    // By the Hijri calendar.
    let mut hijri = Repetition::weekly();
    (hijri.frequency, hijri.kind) = (0x200c, 0xa);
    hijri.specific = vec![3];
    // Nothing that is a repetition, and none though it says there is one.
    let broken = with(
        appointment("Weekly"),
        [(own(0x8216), Val::Bin(vec![4, 0x30, 4, 0x30, 9]))],
    );
    let none = with(appointment("Weekly"), [(own(0x8223), Val::Bool(true))]);
    for message in [series("Weekly", &hijri), broken, none] {
        let (calendar, told, text) = calendar(message);
        assert_eq!(losses(&told), [(LossKind::Repetition, "")]);
        // Its first time is there.
        assert_eq!(
            moments(&calendar),
            ["2014-03-03T09:00:00Z 2014-03-03T10:00:00Z"]
        );
        assert!(!text.contains("RRULE"));
    }
    // One that was a series once.
    let once = with(
        series("Once", &Repetition::weekly()),
        [(own(0x8223), Val::Bool(false))],
    );
    let (calendar, told, _) = calendar(once);
    assert_eq!((moments(&calendar).len(), told.losses.len()), (1, 0));
    // The first time stands only in the repetition.
    let mut only = series("Weekly", &Repetition::weekly());
    only.props.remove(&own(0x820d));
    let (calendar, _, _) = self::calendar(only);
    assert_eq!(
        moments(&calendar)[0],
        "2014-03-03T09:00:00Z 2014-03-03T10:00:00Z"
    );
}

#[test]
fn names_stay_the_same_everywhere() {
    let uid = |message| event(message).0.uid();
    let one = |day| {
        let id = global_id(day, b"vCal-Uid\x01\0\0\0review-1@example.com\0");
        with(appointment("Review"), [(named(MEETING, 3), id)])
    };
    assert_eq!(uid(one([0; 4])), "review-1@example.com");
    // Invited to one time of a series alone.
    assert_eq!(uid(one([7, 0xde, 3, 3])), "review-1@example.com-20140303");
    // Without a name it gets one of its place, which no other has.
    let nameless = || {
        let mut message = appointment("Plans");
        message.props.remove(&named(MEETING, 0x23));
        message
    };
    let mut pst = holding([nameless(), nameless()]);
    let uids = [0, 1].map(|index| {
        let (_, text) = write(&mut pst, index);
        Calendar::read(text.as_bytes()).unwrap().series[0].uid()
    });
    assert_ne!(uids[0], uids[1]);
    assert_eq!(uids[0], uid(nameless()));
    assert_eq!((uids[0].len(), uids[0].as_bytes()[14]), (36, b'8'));
    // Another file has others.
    let folder = Folder::new(0x500, "Things").messages([nameless()]);
    let mut file = with_names(File::new(Layout::Unicode, Coding::None).folders([folder]));
    file.store.insert(0x0ff9, Val::Bin(vec![5; 16]));
    let (_, text) = write(&mut open(file.make().bytes), 0);
    assert_ne!(
        Calendar::read(text.as_bytes()).unwrap().series[0].uid(),
        uids[0]
    );
}

#[test]
fn text_with_and_without_a_look() {
    let rich = |rtf: &str| {
        let size = u32::try_from(rtf.len()).unwrap();
        let mut packed = [
            (size + 12).to_le_bytes(),
            size.to_le_bytes(),
            *b"MELA",
            [0; 4],
        ]
        .concat();
        packed.extend(rtf.as_bytes());
        let (event, told) = event(with(appointment("Plans"), [(0x1009, Val::Bin(packed))]));
        assert_eq!(event.description(), "Bring the plans.");
        losses(&told)
            .into_iter()
            .map(|(what, _)| what)
            .collect::<Vec<_>>()
    };
    assert_eq!(rich(r"{\rtf1\ansi\f0\fs20 Bring the plans.}"), []);
    assert_eq!(
        rich(r"{\rtf1\ansi Bring \b the\b0  plans.}"),
        [LossKind::Look]
    );
    // HTML that is far too long for a calendar.
    let html = format!(
        "<p>Bring the plans.<!-- {} --></p>",
        "x".repeat(1024 * 1024)
    );
    let (event, told) = event(with(
        appointment("Plans"),
        [(0x1013, Val::Bin(html.into_bytes()))],
    ));
    assert_eq!(event.html(), None);
    assert_eq!(losses(&told), [(LossKind::Look, "")]);
}

#[test]
fn files_have_their_room() {
    let mut message = appointment("Plans");
    let filled = |name: &str, size| {
        let mut one = file(name, Vec::new());
        one.props.insert(0x3701, Val::Fill(size));
        one
    };
    let mib = 1024 * 1024;
    let inner = Attachment {
        props: props([(0x3705, Val::I32(5)), (0x3001, text("Offer"))]),
        message: Some(Box::new(mail("Offer"))),
        is_missing: false,
    };
    let mut hidden = file("hidden.bin", vec![1]);
    hidden.props.insert(0x7ffe, Val::Bool(true));
    let mut gone = file("gone.txt", Vec::new());
    gone.is_missing = true;
    message.attachments = vec![
        filled("large.bin", 15 * mib),
        filled("more.bin", 6 * mib),
        inner,
        hidden,
        gone,
        file("small.txt", b"small".to_vec()),
        filled("rest.bin", 5 * mib),
    ];
    let (event, told) = event(message);
    let files = files(&event);
    let names = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.len()));
    let mail = files.iter().find(|(name, _)| name == "Offer.eml").unwrap();
    assert_eq!(
        names.collect::<Vec<_>>(),
        [
            ("large.bin", 15 * 1024 * 1024),
            ("Offer.eml", mail.1.len()),
            ("small.txt", 5),
        ]
    );
    let text = String::from_utf8(mail.1.clone()).unwrap();
    assert!(text.contains("\r\nSubject: Offer\r\n") && text.contains("\r\nMessage-ID: <"));
    assert_eq!(
        losses(&told),
        [
            (LossKind::File, "more.bin"),
            (LossKind::File, "hidden.bin"),
            (LossKind::File, "gone.txt"),
            (LossKind::File, "rest.bin"),
        ]
    );
}

#[test]
fn a_plain_contact() {
    for layout in LAYOUTS {
        let made = made(layout, [contact("Mara", "Weber", "mara@example.com")]);
        let (told, text) = write(&mut open(made), 0);
        assert_eq!((told.kind, told.losses.len()), (ItemKind::Contact, 0));
        let uid = Contact::read_all(text.as_bytes()).unwrap()[0].uid();
        assert_eq!(
            text,
            format!(
                "BEGIN:VCARD\r\n\
                 VERSION:3.0\r\n\
                 PRODID:-//my-mail//my-mail//EN\r\n\
                 UID:{uid}\r\n\
                 N:Weber;Mara;;;\r\n\
                 FN:Mara Weber\r\n\
                 EMAIL:mara@example.com\r\n\
                 REV:2014-03-03T00:00:00Z\r\n\
                 END:VCARD\r\n"
            )
        );
    }
}

/// A contact with everything in it.
fn full_contact(jpeg: &[u8]) -> Message {
    let own = |name| named(ADDRESS, name);
    let mut message = with(
        contact("Mara", "Weber", "mara@example.com"),
        [
            (0x3a45, text("Dr.")),
            (0x3a44, text("Lena")),
            (0x3a05, text("Jr.")),
            (0x3001, text("Dr. Mara L. Weber")),
            (0x3a4f, text("Mimi")),
            (0x3a16, text("Example; Sons")),
            (0x3a18, text("Halls")),
            (0x3a17, text("Head")),
            (0x3a08, text("+49 30 1")),
            (
                0x3a1b,
                Val::ManyStr(vec!["+49 30 1".into(), "+49 30 2".into()]),
            ),
            (0x3a1c, text("+49 170 1")),
            (0x3a1e, text("+49 30 3")),
            (0x3a24, text("+49 30 4")),
            (own(0x8093), text("/o=Example/cn=mara")),
            (own(0x8094), text("mara.weber@example.org")),
            (own(0x80a0), text("Only a name")),
            (own(0x80a3), text("/o=Example/cn=other")),
            (own(0x8045), text("Main Street 1")),
            (own(0x8046), text("Berlin")),
            (own(0x8048), text("10115")),
            (own(0x8049), text("Germany")),
            // Never taken apart.
            (own(0x801a), text("At home 5\r\n10117 Berlin")),
            (0x3a29, text("Main Street 1")),
            (0x3a51, text("https://example.com")),
            (own(0x802b), text("https://example.com")),
            (0x3a50, text("https://mara.example.com")),
            (own(0x8062), text("xmpp:mara@example.com")),
            // 30 January 1961, and a day in Berlin's own time.
            (own(0x80de), Val::Time(113_629_824_000_000_000)),
            (0x3a41, at(day(0) - 60)),
            (0x1000, text("Likes tea.\r\n")),
            (KEYWORDS, Val::ManyStr(vec!["Friends".into()])),
            (0x0036, Val::I32(2)),
            (0x3a19, text("Room 5")),
            (0x3a48, text("Sam")),
            (0x3a58, Val::ManyStr(vec!["Kim".into(), "Alex".into()])),
            (0x3a4d, Val::I32(1)),
            (own(0x804f), text("own")),
            (0x3a70, Val::ManyBin(vec![vec![1], vec![2]])),
        ],
    );
    message.attachments = vec![
        file("ContactPicture.jpg", jpeg.to_vec()),
        file("contract.pdf", b"%PDF".to_vec()),
    ];
    message
}

#[test]
fn everything_a_contact_says() {
    let jpeg = b"\xff\xd8\xff\xe0picture".to_vec();
    let (card, told, text) = card(full_contact(&jpeg));
    let name = card.name();
    assert_eq!(name.full(), "Dr. Mara Lena Weber Jr.");
    assert_eq!(card.full_name(), "Dr. Mara L. Weber");
    assert_eq!(card.nickname(), "Mimi");
    assert_eq!(
        card.company(),
        ("Example; Sons".to_owned(), "Halls".to_owned())
    );
    assert_eq!(card.title(), "Head");
    let phones = card.phones();
    let phones = phones
        .iter()
        .map(|one| (one.number.as_str(), one.label.clone()));
    assert_eq!(
        phones.collect::<Vec<_>>(),
        [
            ("+49 170 1", Label::Mobile),
            ("+49 30 1", Label::Work),
            ("+49 30 2", Label::Work),
            ("+49 30 3", Label::Custom("Car".to_owned())),
            ("+49 30 4", Label::WorkFax),
        ]
    );
    let emails = card.emails();
    let emails = emails
        .iter()
        .map(|one| (one.address.as_str(), one.is_preferred));
    assert_eq!(
        emails.collect::<Vec<_>>(),
        [
            ("mara@example.com", true),
            ("mara.weber@example.org", false)
        ]
    );
    let addresses = card.addresses();
    assert_eq!(addresses.len(), 2);
    assert_eq!(
        (addresses[0].city.as_str(), &addresses[0].label),
        ("Berlin", &Label::Work)
    );
    assert_eq!(addresses[1].label, Label::Home);
    assert_eq!(addresses[1].street.lines().count(), 2);
    let pages = card.pages();
    let pages = pages.iter().map(|page| page.address.as_str());
    assert_eq!(
        pages.collect::<Vec<_>>(),
        ["https://example.com", "https://mara.example.com"]
    );
    assert_eq!(card.chats()[0].address, "xmpp:mara@example.com");
    let on = |year, month, day| Some(CardDate::Day(PartialDate::full(date(year, month, day))));
    assert_eq!(card.birthday(), on(1961, 1, 30));
    assert_eq!(card.anniversary(), on(2014, 3, 3));
    assert_eq!(card.note(), "Likes tea.");
    assert_eq!(card.categories(), ["Friends"]);
    assert_eq!(card.picture().unwrap().bytes(), Some(jpeg));
    assert!(text.contains("\r\nCLASS:PRIVATE\r\n"));
    assert_eq!(
        losses(&told),
        [
            (LossKind::Address, "Only a name"),
            (LossKind::Field, "Office: Room 5"),
            (LossKind::Field, "Spouse: Sam"),
            (LossKind::Field, "Children: Kim, Alex"),
            (LossKind::Field, "User field 1: own"),
            (LossKind::Field, "Gender: Female"),
            (LossKind::Field, "Certificates: 2"),
            (LossKind::File, "contract.pdf"),
        ]
    );
}

#[test]
fn a_contact_with_little_in_it() {
    let own = |name| named(ADDRESS, name);
    let bare = |more: Vec<(u16, Val)>| {
        let mut message = Message::default();
        message.props.insert(0x001a, text("IPM.Contact"));
        message.props.extend(more);
        card(message).0
    };
    // Whatever there is names it.
    for (more, name) in [
        (vec![], ""),
        (vec![(own(0x8005), text("Filed"))], "Filed"),
        (vec![(0x0037, text("Subject"))], "Subject"),
        (
            vec![(own(0x8005), text("Filed")), (0x3a16, text("Example"))],
            "Example",
        ),
    ] {
        assert_eq!(bare(more).full_name(), name);
    }
    let addresses = |second: &str| {
        let first = (own(0x8083), text("mara@m\u{fc}nchen.example"));
        bare(vec![first, (own(0x8093), text(second))])
            .emails()
            .len()
    };
    assert_eq!(addresses("Mara@xn--mnchen-3ya.example"), 1);
    assert_eq!(addresses("mara@munchen.example"), 2);
    // The address letters go to is the only one, and a year nobody knows.
    let card = bare(vec![
        (0x3a29, text("Main Street 1")),
        // 3 March 1604.
        (own(0x80de), at((365 * 3 + 31 + 29 + 2) * 1440)),
    ]);
    assert_eq!(card.addresses()[0].street, "Main Street 1");
    let day = PartialDate::yearly(3, 3).map(CardDate::Day);
    assert_eq!(card.birthday(), day);
}

#[test]
fn a_list_of_contacts_is_a_group() {
    let away = item_id(99);
    let members = vec![
        // The first contact of this file by its second address, a list, and one that is not there any more.
        (
            wrapped(0xd3, &item_id(0)),
            one_off("Mara", "mara@example.com"),
        ),
        (wrapped(0xb4, &item_id(2)), one_off("Others", "")),
        (wrapped(0xc3, &away), one_off("Sam", "sam@example.com")),
        // Somebody without a contact, both ways, and twice.
        (one_off("Kim", "kim@example.com"), Vec::new()),
        (wrapped(0, &one_off("Kim", "kim@example.com")), Vec::new()),
        // Nobody can write to these.
        (wrapped(0xb5, &[1; 30]), one_off("Inside", "")),
        (vec![1, 2, 3], Vec::new()),
    ];
    let items = [
        contact("Mara", "Weber", "mara@example.com"),
        list("Hall", members.clone()),
        list("Others", Vec::new()),
    ];
    let mut pst = holding(items);
    let read = |pst: &mut Open, index| {
        let (told, text) = write(pst, index);
        let card = Contact::read_all(text.as_bytes()).unwrap().remove(0);
        (card, told)
    };
    let (mara, _) = read(&mut pst, 0);
    let (others, _) = read(&mut pst, 2);
    let (hall, told) = read(&mut pst, 1);
    assert!(hall.is_group() && others.is_group() && !mara.is_group());
    assert_eq!(hall.full_name(), "Hall");
    let expected = [
        Member::Card(mara.uid()),
        Member::Card(others.uid()),
        Member::Mailbox("sam@example.com".to_owned()),
        Member::Mailbox("kim@example.com".to_owned()),
    ];
    assert_eq!(hall.members(), expected);
    assert_eq!(
        losses(&told),
        [(LossKind::Address, "Inside"), (LossKind::Address, "")]
    );
    assert_eq!(others.members(), []);

    // A long list stands in a stream, and what is beside it is not all of it.
    let mut stream = [1, 0, 0, 4, 0, 0, 0].map(u32::to_le_bytes).concat();
    for (id, one_off) in &members[2..5] {
        for bytes in [&id[..], one_off, &[]] {
            stream.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
            stream.extend(bytes);
        }
    }
    let long = with(
        list("Hall", members[..1].to_vec()),
        [(named(ADDRESS, 0x8064), Val::Bin(stream))],
    );
    let (hall, told, _) = card(long);
    assert_eq!(hall.members(), expected[2..]);
    // The fourth is missing.
    assert_eq!(losses(&told), [(LossKind::People, "")]);
}

#[test]
fn what_is_neither_is_not_written() {
    let mut task = mail("Task");
    task.props.insert(0x001a, text("IPM.Task"));
    let mut pst = holding([mail("Mail"), task, appointment("Plans")]);
    for (index, kind) in [(0, ItemKind::Mail), (1, ItemKind::Task)] {
        let mut out = Vec::new();
        match pst.write_item(id(index), &mut out) {
            Err(MessageError::NoItem(found)) => assert_eq!(found, kind),
            other => panic!("{other:?}"),
        }
        assert_eq!(out, b"");
    }
    let missing = pst.write_item(id(77), &mut Vec::new());
    assert!(matches!(
        missing,
        Err(MessageError::Damaged(Damage::MissingNode))
    ));
    // One is as good as the other, but each by its own way.
    let error = pst.write_message(id(2), &mut Vec::new());
    assert!(matches!(
        error,
        Err(MessageError::NotMail(ItemKind::Calendar))
    ));
}

#[test]
fn items_have_the_limits_of_messages() {
    let bytes = made(Layout::Unicode, [appointment("Plans"), appointment("More")]);
    let size = write(&mut open(bytes.clone()), 0).0.size;
    let with_limits = |message, total| {
        let options = Options {
            limits: Limits { message, total },
            ..Options::default()
        };
        Pst::open(std::io::Cursor::new(bytes.clone()), options).unwrap()
    };
    let mut pst = with_limits(size - 1, u64::MAX);
    let error = pst.write_item(id(0), &mut Vec::new());
    assert!(matches!(error, Err(MessageError::TooLarge)));
    let mut pst = with_limits(size, size + 10);
    assert!(pst.write_item(id(0), &mut Vec::new()).is_ok());
    let error = pst.write_item(id(1), &mut Vec::new());
    assert!(matches!(error, Err(MessageError::TotalReached)));

    let folder = Folder::new(0x500, "Things").messages([appointment("Plans")]);
    let mut locked = with_names(File::new(Layout::Unicode, Coding::None).folders([folder]));
    locked.store.insert(0x67ff, Val::I32(5));
    let error = open(locked.make().bytes).write_item(id(0), &mut Vec::new());
    assert!(matches!(error, Err(MessageError::PasswordNeeded)));
}

#[test]
fn a_file_without_names_says_so() {
    // Another program wrote only what has a number of its own.
    let mut message = appointment("Plans");
    message.props.insert(0x0060, at(day(0) + 540));
    message.props.insert(0x0061, at(day(0) + 600));
    let folder = Folder::new(0x500, "Things").messages([message]);
    let file = File::new(Layout::Unicode, Coding::None).folders([folder]);
    let (told, text) = write(&mut open(file.make().bytes), 0);
    assert!(text.contains("DTSTART:20140303T090000Z\r\nDTEND:20140303T100000Z\r\n"));
    assert_eq!(told.losses, []);
}

/// One of everything, small.
fn everything() -> Vec<Message> {
    let mut contact = contact("Mara", "Weber", "mara@example.com");
    contact.attachments = vec![file("ContactPicture.jpg", b"\xff\xd8\xff\xe0".to_vec())];
    let members = vec![
        (
            wrapped(0xc3, &item_id(1)),
            one_off("Mara", "mara@example.com"),
        ),
        (one_off("Kim", "kim@example.com"), Vec::new()),
    ];
    vec![changed(), contact, list("Hall", members)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Whatever is changed in a file, what comes out can be read, and nothing breaks.
    #[test]
    fn a_changed_file_gives_items_or_an_error(
        changes in proptest::collection::vec(
            (any::<proptest::sample::Index>(), any::<proptest::sample::Index>(), any::<[u8; 4]>()),
            1..5,
        ),
    ) {
        static MADE: std::sync::LazyLock<maker::Made> = std::sync::LazyLock::new(|| {
            let folder = Folder::new(0x500, "Things").messages(everything());
            with_names(File::new(Layout::Unicode, Coding::None).folders([folder])).make()
        });
        let mut made = MADE.clone();
        for (part, at, new) in changes {
            let range = part.get(&made.parts).range.clone();
            let start = usize::try_from(range.start).unwrap();
            let end = usize::try_from(range.end).unwrap();
            let at = start + at.index(end - start - 3);
            made.bytes[at..at + 4].copy_from_slice(&new);
        }
        maker::mend(&mut made, Layout::Unicode);
        let Ok(mut pst) = Pst::open(std::io::Cursor::new(made.bytes), Options::default()) else {
            return Ok(());
        };
        for index in 0..3 {
            let mut out = Vec::new();
            let Ok(told) = pst.write_item(id(index), &mut out) else {
                continue;
            };
            if told.kind == ItemKind::Calendar {
                let calendar = Calendar::read(&out).unwrap();
                prop_assert_eq!((calendar.series.len(), calendar.left_out()), (1, 0));
                prop_assert!(calendar.series[0].master().is_some());
            } else {
                prop_assert_eq!(Contact::read_all(&out).unwrap().len(), 1);
            }
        }
    }
}

#[test]
fn an_error_of_the_disk_is_told_and_not_taken_for_a_loss() {
    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    /// Fails once, after so many reads.
    struct Flaky(Cursor<Vec<u8>>, std::rc::Rc<std::cell::Cell<Option<u32>>>);
    impl Read for Flaky {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            match self.1.get() {
                Some(0) => {
                    self.1.set(None);
                    return Err(io::Error::other("the disk"));
                }
                left => self.1.set(left.map(|left| left - 1)),
            }
            self.0.read(bytes)
        }
    }
    impl Seek for Flaky {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    let bytes = made(Layout::Unicode, everything());
    let expected = [0, 1, 2].map(|index| write(&mut open(bytes.clone()), index));
    let mut errors = 0;
    for at in 0.. {
        let left = std::rc::Rc::new(std::cell::Cell::new(None));
        let file = Flaky(Cursor::new(bytes.clone()), std::rc::Rc::clone(&left));
        let mut pst = Pst::open(file, Options::default()).unwrap();
        left.set(Some(at));
        for (index, (told, text)) in (0..).zip(&expected) {
            let mut out = Vec::new();
            let mut written = pst.write_item(id(index), &mut out);
            if matches!(written, Err(MessageError::Read(_))) {
                errors += 1;
                out.clear();
                written = pst.write_item(id(index), &mut out);
            }
            assert_eq!(&written.unwrap(), told, "read {at}");
            assert!(out == text.as_bytes(), "read {at}");
        }
        if left.get().is_some() {
            // Each read that failed was told, once.
            assert!(at > 0);
            assert_eq!(errors, at);
            break;
        }
    }
}
