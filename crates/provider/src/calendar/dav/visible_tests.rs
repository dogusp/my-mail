use my_mail_model::{
    Answer, AttendeeKind, Clock, Day, Description, EventTime, FilesWish, Invitee, LocalTime,
    Privacy, RepeatEnd, RepeatOn, RepeatRule, ShowAs, TakenBy, Telling, Timestamp,
};

use super::super::{keep, read_file};
use super::*;

const HREF: &str = "https://dav.example.org/calendars/me/work/it.ics";
const NEW: &str = "https://dav.example.org/calendars/me/work/new.ics";

/// What stands in the series besides its time: something of everything that is seen, and some of what is not.
const SAID: &str = "SUMMARY:Design review\r\nLOCATION:Room 7\r\nDESCRIPTION:Bring your notes\r\n\
    X-ALT-DESC;FMTTYPE=text/html:<p>Bring <b>your</b> notes</p>\r\nTRANSP:OPAQUE\r\nCLASS:PRIVATE\r\n\
    CATEGORIES:Work,Design\r\nATTACH:https://example.org/plan.pdf\r\nORGANIZER:mailto:me@example.com\r\n\
    ATTENDEE;PARTSTAT=ACCEPTED:mailto:me@example.com\r\nATTENDEE;CN=Mara:mailto:mara@example.org\r\n\
    ATTENDEE;ROLE=OPT-PARTICIPANT:mailto:sam@example.org\r\n\
    BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n";

fn event(uid: &str, start: &str, more: &str) -> String {
    let (day, hour) = start.split_at(9);
    let end: u32 = hour.parse::<u32>().unwrap() + 1;
    format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261201T080000Z\r\nDTSTART:{day}{hour}0000Z\r\n\
         DTEND:{day}{end:02}0000Z\r\n{more}END:VEVENT\r\n"
    )
}

fn calendar(events: &[String]) -> String {
    let events = events.concat();
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//example.org//Made up//EN\r\n{events}END:VCALENDAR\r\n"
    )
}

fn apart(date: u8, title: &str) -> String {
    let which = format!("RECURRENCE-ID:202612{date:02}T090000Z\r\n");
    let said = SAID.replace("Design review", title);
    event(
        "1",
        &format!("202612{date:02}T10"),
        &format!("{which}{said}"),
    )
}

/// Every day from the 14th on, ten times. The 16th is off, and the 17th is an hour later.
fn daily() -> String {
    let rule = "RRULE:FREQ=DAILY;COUNT=10\r\nEXDATE:20261216T090000Z\r\n";
    let whole = event("1", "20261214T09", &format!("{rule}{SAID}"));
    calendar(&[whole, apart(17, "Longer review")])
}

fn once() -> String {
    calendar(&[event("1", "20261214T09", SAID)])
}

fn item(href: &str, text: &str) -> Item<Calendar> {
    Item::of_stored(href.parse().unwrap(), None, None, text, true).unwrap()
}

fn news(href: &str, text: &str) -> Vec<EventNews> {
    let me = [my_mail_ical::Address::mailbox("me@example.com")];
    read_file(&item(href, text), &me, &TimeZone::UTC).unwrap()
}

fn key(date: u8) -> OccurrenceKey {
    format!("202612{date:02}T090000Z").parse().unwrap()
}

fn seen(occurrence: Option<OccurrenceKey>) -> EventSeen {
    EventSeen {
        id: HREF.parse().unwrap(),
        occurrence,
    }
}

fn call(work: EventWork) -> EventCall {
    EventCall {
        calendar: "https://dav.example.org/calendars/me/work/"
            .parse()
            .unwrap(),
        work,
        telling: Telling::People,
        at: Timestamp::from_unix_millis(1_797_000_000_000),
    }
}

fn change(occurrence: Option<OccurrenceKey>, wish: EventWish) -> EventCall {
    call(EventWork::Change {
        seen: seen(occurrence),
        wish: Box::new(wish),
        loses: Box::default(),
    })
}

fn is_right(call: &EventCall, before: &str, there: &str) -> bool {
    let kept = keep(&item(HREF, before));
    looks(call, kept.as_ref(), &news(HREF, there), &TimeZone::UTC).unwrap_or(false)
}

fn to_room_9() -> EventWish {
    EventWish {
        place: Some("Room 9".to_owned()),
        ..EventWish::default()
    }
}

/// Takes `from` out of a text that has it, and puts `to` there.
fn with(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replace(from, to)
}

fn at(date: u8, hour: u8) -> (LocalTime, Clock) {
    let day = Day::new(2026, 12, date).unwrap();
    (LocalTime::new(day, hour, 0, 0).unwrap(), Clock::Utc)
}

#[test]
fn what_nobody_sees_is_as_wished() {
    let call = change(None, to_room_9());
    let there = with(&once(), "Room 7", "Room 9");
    assert!(is_right(&call, &once(), &there));
    for (from, to) in [
        (
            "X-ALT-DESC;FMTTYPE=text/html:<p>Bring <b>your</b> notes</p>\r\n",
            "",
        ),
        ("TRANSP:OPAQUE\r\n", ""),
        (
            "ATTENDEE;CN=Mara:",
            "ATTENDEE;CN=Mara;SCHEDULE-AGENT=SERVER;RSVP=TRUE:",
        ),
        ("ATTENDEE;PARTSTAT=ACCEPTED:mailto:me@example.com\r\n", ""),
        ("ORGANIZER:", "ORGANIZER;CN=Me:"),
        (
            "DESCRIPTION:Bring your notes",
            "DESCRIPTION:Bring  your notes\\n",
        ),
        (
            "CATEGORIES:Work,Design",
            "CATEGORIES:Design\r\nCATEGORIES:Work",
        ),
        ("BEGIN:VALARM\r\n", "BEGIN:VALARM\r\nUID:x\r\n"),
        (
            "BEGIN:VALARM\r\n",
            "BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT1H\r\nEND:VALARM\r\nBEGIN:VALARM\r\n",
        ),
        ("CLASS:", "X-SERVER:1\r\nCLASS:"),
        ("20261201T080000Z", "20261202T080000Z"),
    ] {
        assert!(is_right(&call, &once(), &with(&there, from, to)), "{from}");
    }
}

#[test]
fn what_is_seen_to_be_otherwise_is_not() {
    let call = change(None, to_room_9());
    let there = with(&daily(), "Room 7", "Room 9");
    assert!(is_right(&call, &daily(), &there));
    // The one that is different has the new place as well, but where it had a place of its own.
    let own_place = |text: &str, from: &str, to: &str| {
        let (whole, own) = text.split_at(text.find("RECURRENCE-ID").unwrap());
        format!("{whole}{}", with(own, from, to))
    };
    let half = own_place(&there, "Room 9", "Room 7");
    assert!(!is_right(&call, &daily(), &half));
    let elsewhere = own_place(&daily(), "Room 7", "Room 3");
    let kept = own_place(&there, "Room 9", "Room 3");
    assert!(is_right(&call, &elsewhere, &kept));
    assert!(!is_right(&call, &elsewhere, &there));
    for (from, to) in [
        ("SUMMARY:Design review", "SUMMARY:Design rev"),
        ("SUMMARY:Longer review", "SUMMARY:Longer rev"),
        ("Room 9", "Room"),
        ("LOCATION:Room 9\r\n", ""),
        ("notes", "note"),
        ("ATTENDEE;CN=Mara:mailto:mara@example.org\r\n", ""),
        ("mara@example.org", "tara@example.org"),
        ("ROLE=OPT-PARTICIPANT", "ROLE=REQ-PARTICIPANT"),
        ("TRIGGER:-PT15M", "TRIGGER:-PT5M"),
        ("ACTION:DISPLAY", "ACTION:EMAIL"),
        ("TRANSP:OPAQUE", "TRANSP:TRANSPARENT"),
        ("CLASS:PRIVATE\r\n", ""),
        ("CATEGORIES:Work,Design", "CATEGORIES:Work"),
        ("ATTACH:https://example.org/plan.pdf\r\n", ""),
        ("DTSTART:20261214T09", "DTSTART:20261214T08"),
        ("DTEND:20261214T10", "DTEND:20261214T11"),
        ("COUNT=10", "COUNT=9"),
        ("FREQ=DAILY", "FREQ=WEEKLY"),
        ("EXDATE:20261216T090000Z\r\n", ""),
        ("DTSTART:20261217T10", "DTSTART:20261217T09"),
        ("CLASS:", "STATUS:CANCELLED\r\nCLASS:"),
    ] {
        assert!(
            !is_right(&call, &daily(), &with(&there, from, to)),
            "{from}"
        );
    }
    // What was wished is not there, and a meeting that was different is gone.
    assert!(!is_right(&call, &daily(), &daily()));
    let alone = there.replace(&with(&apart(17, "Longer review"), "Room 7", "Room 9"), "");
    assert_ne!(alone, there);
    assert!(!is_right(&call, &daily(), &alone));
}

/// Without the text with its look the words are gone when nothing else says them.
#[test]
fn words_that_stood_in_one_place_only_are_missed() {
    let before = with(&once(), "DESCRIPTION:Bring your notes\r\nX-ALT", "X-ALT");
    let there = with(&before, "Room 7", "Room 9");
    let call = change(None, to_room_9());
    assert!(is_right(&call, &before, &there));
    let html = "X-ALT-DESC;FMTTYPE=text/html:<p>Bring <b>your</b> notes</p>\r\n";
    assert!(!is_right(&call, &before, &with(&there, html, "")));
    let plain = with(&there, html, "DESCRIPTION:Bring your notes\r\n");
    assert!(is_right(&call, &before, &plain));
}

#[test]
fn everything_that_can_be_wished_is_looked_for() {
    let person = |address: &str, kind| Invitee {
        address: address.parse().unwrap(),
        name: String::new(),
        kind,
    };
    let wish = EventWish {
        title: Some(" Lunch ".to_owned()),
        description: Some(Description::Plain("At noon".to_owned())),
        place: Some("Canteen".to_owned()),
        time: Some(EventTime::Timed {
            start: at(15, 12),
            end: at(15, 13),
        }),
        people: Some(vec![person("lena@example.org", AttendeeKind::Required)]),
        show_as: Some(ShowAs::Free),
        privacy: Some(Privacy::Normal),
        categories: Some(Vec::new()),
        reminder: Some(Some(5)),
        ..EventWish::default()
    };
    let call = change(None, wish);
    let said = "SUMMARY:Lunch\r\nLOCATION:Canteen\r\nDESCRIPTION:At noon\r\nTRANSP:TRANSPARENT\r\n\
        ATTACH:https://example.org/plan.pdf\r\nORGANIZER:mailto:me@example.com\r\nATTENDEE:mailto:lena@example.org\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:x\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n";
    let there = calendar(&[event("1", "20261215T12", said)]);
    assert!(is_right(&call, &once(), &there));
    // The same moment on another clock.
    let berlin = with(
        &there,
        "DTSTART:20261215T120000Z",
        "DTSTART;TZID=Europe/Berlin:20261215T130000",
    );
    assert!(is_right(&call, &once(), &berlin));
    for (from, to) in [
        ("SUMMARY:Lunch", "SUMMARY:Lun"),
        ("At noon", "At"),
        ("Canteen", "Room 7"),
        ("20261215T12", "20261214T12"),
        ("lena@", "mara@"),
        ("TRANSP:TRANSPARENT", "TRANSP:OPAQUE"),
        ("-PT5M", "-PT15M"),
        ("ATTACH:", "CLASS:PRIVATE\r\nATTACH:"),
        ("ATTACH:", "CATEGORIES:Work\r\nATTACH:"),
    ] {
        assert!(!is_right(&call, &once(), &with(&there, from, to)), "{from}");
    }
}

#[test]
fn one_meeting_of_a_series_is_looked_at_with_all_the_others() {
    let wish = EventWish {
        title: Some("Longest review".to_owned()),
        ..EventWish::default()
    };
    let own = |title| {
        let which = "RECURRENCE-ID:20261218T090000Z\r\n";
        let said = with(SAID, "Design review", title);
        event("1", "20261218T09", &format!("{which}{said}"))
    };
    let whole = |more: &str| with(&daily(), "END:VCALENDAR", &format!("{more}END:VCALENDAR"));
    let call = change(Some(key(18)), wish);
    let there = whole(&own("Longest review"));
    assert!(is_right(&call, &daily(), &there));
    let without_look = with(
        &there,
        "X-ALT-DESC;FMTTYPE=text/html:<p>Bring <b>your</b> notes</p>\r\n",
        "",
    );
    assert!(is_right(&call, &daily(), &without_look));
    assert!(!is_right(&call, &daily(), &whole(&own("Longest"))));
    assert!(!is_right(&call, &daily(), &daily()));

    let off = call_to_delete(18);
    let gone = with(&daily(), "EXDATE:", "EXDATE:20261218T090000Z\r\nEXDATE:");
    assert!(is_right(&off, &daily(), &gone));
    assert!(!is_right(&off, &daily(), &daily()), "it is still there");
}

fn call_to_delete(date: u8) -> EventCall {
    call(EventWork::Delete {
        seen: seen(Some(key(date))),
        note: String::new(),
    })
}

#[test]
fn an_answer_is_looked_for_where_it_was_given() {
    let invited = with(
        &once(),
        "ORGANIZER:mailto:me@example.com",
        "ORGANIZER:mailto:mara@example.org",
    );
    let invited = with(&invited, "PARTSTAT=ACCEPTED", "PARTSTAT=NEEDS-ACTION");
    let answer = |note: &str| {
        call(EventWork::Answer {
            seen: seen(None),
            reply: Reply {
                note: note.to_owned(),
                ..Reply::new(Answer::Accepted)
            },
        })
    };
    let there = with(&invited, "PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    let there = with(&there, "TRANSP:OPAQUE\r\n", "");
    assert!(is_right(&answer(""), &invited, &there));
    assert!(!is_right(&answer(""), &invited, &invited));
    assert!(
        !is_right(&answer("I may be late"), &invited, &there),
        "the words are gone"
    );
    let title = with(&there, "Design review", "Design");
    assert!(!is_right(&answer(""), &invited, &title));
}

#[test]
fn both_series_are_looked_at_after_a_cut() {
    let new_key = NewItemKey::random(Timestamp::from_unix_millis(1_797_000_000_000));
    let wish = EventWish {
        title: Some("Another review".to_owned()),
        ..EventWish::default()
    };
    let cut = call(EventWork::Cut {
        seen: seen(Some(key(20))),
        wish: Box::new(wish.clone()),
        key: new_key,
    });
    let kept = keep(&item(HREF, &daily()));
    // As the server is sent it: worked out by the same means, and only what a server does to it is of interest here.
    let first = times::instance(key(20)).unwrap();
    let split = held(kept.as_ref().unwrap()).unwrap();
    let (old, new) = split
        .try_split_at(first, "2", jiff::Timestamp::UNIX_EPOCH, &TimeZone::UTC)
        .unwrap();
    let (old, new) = (old.to_calendar().to_text(), new.to_calendar().to_text());
    let new = with(&new, "Design review", "Another review");
    let is_right = |old: &str, new: &str| {
        let all = [news(HREF, old), news(NEW, new)].concat();
        looks(&cut, kept.as_ref(), &all, &TimeZone::UTC).unwrap_or(false)
    };
    assert!(is_right(&old, &new));
    let quiet = |text: &str| with(text, "TRANSP:OPAQUE\r\n", "");
    assert!(is_right(&quiet(&old), &quiet(&new)));
    assert!(!is_right(&old, &with(&new, "Another review", "Another")));
    assert!(!is_right(&with(&old, "Design review", "Design"), &new));
    assert!(!is_right(&daily(), &new), "the old one goes on");
    // Nothing is known of the new one.
    let alone = news(HREF, &old);
    assert_eq!(looks(&cut, kept.as_ref(), &alone, &TimeZone::UTC), None);

    let end = call(EventWork::End {
        seen: seen(Some(key(20))),
    });
    let is_ended = |text: &str| looks(&end, kept.as_ref(), &news(HREF, text), &TimeZone::UTC);
    assert_eq!(is_ended(&quiet(&old)), Some(true));
    assert_eq!(is_ended(&daily()), Some(false));
}

#[test]
fn a_new_event_is_compared_with_what_was_written() {
    let rule = RepeatRule {
        every: 1,
        on: RepeatOn::Days,
        ends: RepeatEnd::After(3),
    };
    let draft = |files| EventDraft {
        time: EventTime::Timed {
            start: at(15, 12),
            end: at(15, 13),
        },
        says: EventWish {
            title: Some("Lunch".to_owned()),
            repeats: Some(Some(rule)),
            files,
            ..EventWish::default()
        },
    };
    let made = |files| {
        call(EventWork::Create {
            key: NewItemKey::random(Timestamp::from_unix_millis(0)),
            draft: Box::new(draft(files)),
        })
    };
    let there = "SUMMARY:Lunch\r\nRRULE:FREQ=DAILY;COUNT=3\r\n";
    let there = calendar(&[event("1", "20261215T12", there)]);
    let looks = |call: &EventCall, there: &str| {
        looks(call, None, &news(NEW, there), &TimeZone::UTC).unwrap_or(false)
    };
    assert!(looks(&made(None), &there));
    for (from, to) in [("Lunch", "Lun"), ("COUNT=3", "COUNT=2")] {
        assert!(!looks(&made(None), &with(&there, from, to)));
    }
    // What becomes of files is said by itself.
    assert!(!looks(&made(Some(FilesWish::default())), &there));
}

#[test]
fn an_invitation_that_was_taken_can_have_more_beside_it() {
    let invited = with(
        &once(),
        "ORGANIZER:mailto:me@example.com",
        "ORGANIZER:mailto:mara@example.org",
    );
    let invited = with(&invited, "PARTSTAT=ACCEPTED", "PARTSTAT=NEEDS-ACTION");
    let take = |method: &str, answer| {
        call(EventWork::Take {
            seen: None,
            key: NewItemKey::random(Timestamp::from_unix_millis(0)),
            came: Box::new(CameByMail {
                text: with(&invited, "PRODID", &format!("METHOD:{method}\r\nPRODID")),
                delegates: Vec::new(),
            }),
            from: "mara@example.org".parse().unwrap(),
            is_checked: true,
            by: TakenBy::User,
            answer: Some(Reply::new(answer)),
            shown: None,
        })
    };
    let there = with(&invited, "PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");
    // The user's own reminder, and nothing of the text with its look.
    let there = with(&there, "-PT15M", "-PT30M");
    let there = with(
        &there,
        "X-ALT-DESC;FMTTYPE=text/html:<p>Bring <b>your</b> notes</p>\r\n",
        "",
    );
    let looks = |call: &EventCall, there: &str| {
        looks(call, None, &news(NEW, there), &TimeZone::UTC).unwrap_or(false)
    };
    assert!(looks(&take("REQUEST", Answer::Accepted), &there));
    assert!(!looks(&take("REQUEST", Answer::Tentative), &there));
    assert!(!looks(&take("ADD", Answer::Accepted), &there));
    let title = with(&there, "Design review", "Design");
    assert!(!looks(&take("REQUEST", Answer::Accepted), &title));
    let guest = with(
        &there,
        "ATTENDEE;ROLE=OPT-PARTICIPANT:mailto:sam@example.org\r\n",
        "",
    );
    assert!(!looks(&take("REQUEST", Answer::Accepted), &guest));
}

/// The kept text of a server whose events are no files, wishes about files, and an event nobody read: then it stays as the server said.
#[test]
fn where_nobody_can_say_it_nothing_is_taken_for_right() {
    let there = with(&once(), "Room 7", "Room 9");
    let call = change(None, to_room_9());
    let kept = keep(&item(HREF, &once()));
    assert!(looks_as_wished(&call, kept.as_ref(), &news(HREF, &there)));
    assert!(!looks_as_wished(&call, None, &news(HREF, &there)));
    let other = Kept::new("{\"id\":\"1\"}".to_owned());
    assert!(!looks_as_wished(&call, Some(&other), &news(HREF, &there)));
    assert!(!looks_as_wished(&call, kept.as_ref(), &[]));
    assert!(!looks_as_wished(&call, kept.as_ref(), &news(NEW, &there)));
    let with_files = EventWish {
        files: Some(FilesWish::default()),
        ..to_room_9()
    };
    let call = change(None, with_files);
    assert!(!looks_as_wished(&call, kept.as_ref(), &news(HREF, &there)));
}

#[test]
fn an_event_that_was_moved_looks_as_it_did() {
    let kept = keep(&item(HREF, &daily())).unwrap();
    let quiet = with(&daily(), "TRANSP:OPAQUE\r\n", "");
    assert!(moved_looks_the_same(&kept, &news(NEW, &quiet)));
    let title = with(&daily(), "SUMMARY:Design review", "SUMMARY:Design");
    assert!(!moved_looks_the_same(&kept, &news(NEW, &title)));
    assert!(!moved_looks_the_same(&kept, &[]));
    let other = Kept::new("{\"id\":\"1\"}".to_owned());
    assert!(!moved_looks_the_same(&other, &news(NEW, &quiet)));
}
