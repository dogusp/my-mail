//! What a mail comes to, for every kind of mail and sender (DESIGN §3.1), and the answer to it.

use my_mail_compose::Recipient;
use my_mail_ical::{Calendar, SentBy as By, Series};
use my_mail_meeting_mail::MeetingMailError;
use my_mail_model::Timestamp;
use my_mail_provider::{CalendarText, Names};
use my_mail_store::{AttachmentKind, BodyKind, InvitationAnswer};

mod google;

use super::*;
use crate::reading::meeting::reply::{CannotAnswer, Press, answer};
use crate::reading::view::{
    AnswerProgress, Availability, CalendarOffer, Invitation, InvitationState,
};

const PRIYA: &str = "priya@example.com";
const ME: &str = "me@example.org";
const SAM: &str = "sam@example.net";

/// A meeting of Priya's, to which the user is asked.
const EVENT: &str = "UID:m1\r\nDTSTAMP:20261210T080000Z\r\nSEQUENCE:1\r\n\
    DTSTART:20261217T130000Z\r\nDTEND:20261217T140000Z\r\nSUMMARY:Q1 planning\r\nLOCATION:Room 4\r\n\
    ORGANIZER;CN=Priya Raman:mailto:priya@example.com\r\n\
    ATTENDEE;CN=Me;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:me@example.org\r\n\
    ATTENDEE;CN=Lena:mailto:lena@example.com\r\n";
/// It, sent once more with another time.
const LATER: [(&str, &str); 3] = [
    ("SEQUENCE:1", "SEQUENCE:2"),
    ("20261217T130000Z", "20261218T130000Z"),
    ("20261217T140000Z", "20261218T140000Z"),
];

fn with(changes: &[(&str, &str)]) -> String {
    let mut event = EVENT.to_owned();
    for (from, to) in changes {
        assert!(event.contains(from), "{from}");
        event = event.replace(from, to);
    }
    event
}

fn text(method: &str, event: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\n{event}END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    )
}

fn mail(method: &str, event: &str) -> ByMail {
    ByMail {
        parts: vec![(method.to_owned(), text(method, event))],
        sender: Sender::Unknown,
        id: Some("invitation@example.com".to_owned()),
        references: vec!["first@example.com".to_owned()],
    }
}

fn from(name: &str, address: &str) -> Reading {
    Reading {
        me: vec![Address::mailbox(ME)],
        from: Some(Person {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
        }),
        subject: Subject::new("The subject"),
        is_thrown_away: false,
        zone: TimeZone::UTC,
    }
}

fn priya() -> Reading {
    from("Priya Raman", PRIYA)
}

fn series(event: &str) -> Series {
    let calendar = Calendar::read(text("PUBLISH", event).as_bytes()).unwrap();
    calendar.series[0].clone()
}

/// The calendar with this event.
fn known(event: &str) -> Known {
    series(event).into()
}

fn judged(mail: &ByMail, reading: &Reading, held: Held<'_>) -> Option<Meeting> {
    match mail.judge(reading, held) {
        Found::Card(card) => Some(card),
        Found::Nothing => None,
        Found::Several(count) => panic!("{count}"),
    }
}

fn shown(meeting: &Meeting) -> Invitation {
    meeting.card(AnswerProgress::None, None, Availability::Unknown)
}

/// The card, whether an answer is asked for, and whether another time can be proposed.
fn seen(mail: &ByMail, reading: &Reading, held: Held<'_>) -> (Invitation, bool, bool) {
    let card = judged(mail, reading, held).expect("a card");
    (shown(&card), card.asks_answer, card.takes_proposals)
}

fn notes(invitation: &Invitation) -> Vec<String> {
    let notes = invitation.notes.iter();
    notes.map(|note| format!("{note:?}")).collect()
}

#[test]
fn an_invitation_says_what_it_is() {
    let (card, asks, proposes) = seen(&mail("REQUEST", EVENT), &priya(), Held::NotAsked);
    assert_eq!(card.state, InvitationState::Open);
    assert_eq!(
        (card.title.as_str(), card.location.as_str()),
        ("Q1 planning", "Room 4")
    );
    let Some(super::super::InvitationTime::Timed { start, end }) = card.time else {
        panic!("{card:?}");
    };
    assert_eq!(start.unix_millis(), 1_797_512_400_000);
    assert_eq!(end.unix_millis() - start.unix_millis(), 3_600_000);
    assert!(!card.repeats && card.notes.is_empty());
    assert!(asks && proposes);
    // By itself it has no buttons: whether somebody sends the answer is the hub's to know.
    assert!(!card.can_answer && !card.can_propose);
}

fn key(event: &str) -> MeetingKey {
    mail("REQUEST", event).key(&priya()).expect("a key")
}

#[test]
fn an_answer_is_one_to_a_meeting_at_a_time() {
    let first = key(EVENT);
    assert_eq!((first.uid.as_str(), first.occurrence.as_str()), ("m1", ""));
    // Another room, title or version leaves it as it was answered.
    let words = with(&[
        ("LOCATION:Room 4", "LOCATION:Room 2"),
        ("SUMMARY:Q1 planning", "SUMMARY:Planning"),
        ("SEQUENCE:1", "SEQUENCE:5"),
    ]);
    assert!(key(&words) == first);
    // The same moment, on another clock.
    let there = with(&[(
        "DTSTART:20261217T130000Z",
        "DTSTART;TZID=Europe/Berlin:20261217T140000",
    )]);
    assert!(key(&there) == first);
    let others = [
        with(&LATER),
        with(&[("DTEND:20261217T140000Z", "DTEND:20261217T150000Z")]),
        with(&[
            ("DTSTART:20261217T130000Z", "DTSTART;VALUE=DATE:20261217"),
            ("DTEND:20261217T140000Z", "DTEND;VALUE=DATE:20261218"),
        ]),
        format!("{EVENT}RRULE:FREQ=WEEKLY;COUNT=4\r\n"),
        format!("{EVENT}RRULE:FREQ=WEEKLY;COUNT=5\r\n"),
    ];
    for (at, one) in others.iter().enumerate() {
        let other = key(one);
        assert!(other.uid == "m1" && other.about != first.about, "{at}");
        assert!(
            others[..at].iter().all(|before| key(before) != other),
            "{at}"
        );
    }
    // One day of a series is something else than the series.
    let day = |at: &str| key(&format!("{EVENT}RECURRENCE-ID:{at}\r\n"));
    let one = day("20261217T130000Z");
    assert_eq!(one.occurrence, "20261217T130000Z");
    assert!(one != day("20261224T130000Z") && one != first);
}

#[test]
fn what_has_no_name_or_time_has_no_key() {
    let nameless = with(&[("UID:m1\r\n", "")]);
    let timeless = with(&[("DTSTART:20261217T130000Z\r\n", "")]);
    for event in [nameless, timeless] {
        assert!(mail("REQUEST", &event).key(&priya()).is_none());
    }
}

#[test]
fn whole_days_and_series_say_so() {
    let days = with(&[
        ("DTSTART:20261217T130000Z", "DTSTART;VALUE=DATE:20261217"),
        ("DTEND:20261217T140000Z", "DTEND;VALUE=DATE:20261219"),
    ]);
    let (card, asks, proposes) = seen(&mail("REQUEST", &days), &priya(), Held::NotAsked);
    let Some(super::super::InvitationTime::AllDay { first, last }) = card.time else {
        panic!("{card:?}");
    };
    assert_eq!(
        (first.date(), last.date()),
        ((2026, 12, 17), (2026, 12, 18))
    );
    // A day is no time to propose another for.
    assert!(asks && !proposes);
    let series = format!("{EVENT}RRULE:FREQ=WEEKLY;COUNT=4\r\n");
    let (card, asks, proposes) = seen(&mail("REQUEST", &series), &priya(), Held::NotAsked);
    assert!(card.repeats && asks && !proposes);
    let one = format!("{EVENT}RECURRENCE-ID:20261217T130000Z\r\n");
    let (_, asks, proposes) = seen(&mail("REQUEST", &one), &priya(), Held::NotAsked);
    assert!(asks && !proposes);
    let no = format!("{EVENT}X-MICROSOFT-DISALLOW-COUNTER:TRUE\r\n");
    let (_, asks, proposes) = seen(&mail("REQUEST", &no), &priya(), Held::NotAsked);
    assert!(asks && !proposes);
}

#[test]
fn a_meeting_without_a_title_has_that_of_the_mail() {
    let bare = with(&[("SUMMARY:Q1 planning\r\n", "")]);
    let (card, ..) = seen(&mail("REQUEST", &bare), &priya(), Held::NotAsked);
    assert_eq!(card.title, "The subject");
}

#[test]
fn only_who_is_asked_can_answer() {
    let asks = |event: &str, reading: &Reading| {
        let (card, asks, _) = seen(&mail("REQUEST", event), reading, Held::NotAsked);
        (notes(&card), asks)
    };
    let none = Vec::<String>::new;
    assert_eq!(
        asks(&with(&[("RSVP=TRUE;", "")]), &priya()),
        (none(), false)
    );
    // Somebody writes that the user has accepted: that is no answer of theirs, and they can still give one.
    let claimed = with(&[("RSVP=TRUE;PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED")]);
    assert_eq!(asks(&claimed, &priya()), (none(), true));
    let (card, ..) = seen(&mail("REQUEST", &claimed), &priya(), Held::NotAsked);
    assert_eq!(card.answer, None);
    // It came by a list.
    let mut club = priya();
    club.me = vec![Address::mailbox("club@example.org")];
    assert_eq!(asks(EVENT, &club), (vec!["NotNamed".to_owned()], true));
    // Nobody could get the answer.
    let far = with(&[("mailto:priya@example.com", "urn:uuid:1")]);
    assert_eq!(
        asks(&far, &priya()),
        (vec!["OrganiserUnreachable".to_owned()], false)
    );
    // A click in junk tells the sender that the address lives.
    let mut junk = priya();
    junk.is_thrown_away = true;
    assert_eq!(asks(EVENT, &junk), (none(), false));
}

#[test]
fn who_is_asked_to_another_day_is_not_asked_to_the_series() {
    let mine = "ATTENDEE;CN=Me;RSVP=TRUE;PARTSTAT=NEEDS-ACTION:mailto:me@example.org\r\n";
    let whole = with(&[(mine, "")]) + "RRULE:FREQ=WEEKLY;COUNT=4\r\n";
    let one = with(&LATER) + "RECURRENCE-ID:20261224T130000Z\r\n";
    let both = format!("{whole}END:VEVENT\r\nBEGIN:VEVENT\r\n{one}");
    let (card, asks, _) = seen(&mail("REQUEST", &both), &priya(), Held::NotAsked);
    assert!(!asks && card.notes.is_empty());
}

#[test]
fn a_sender_who_did_not_pass_gets_no_buttons() {
    let mut failed = mail("REQUEST", EVENT);
    failed.sender = Sender::Failed;
    let two_faced = from("priya@example.com", SAM);
    let mut nobody = priya();
    nobody.from = None;
    for (mail, reading) in [
        (&failed, &priya()),
        (&mail("REQUEST", EVENT), &two_faced),
        (&mail("REQUEST", EVENT), &nobody),
    ] {
        let (card, asks, proposes) = seen(mail, reading, Held::NotAsked);
        assert!(!asks && !proposes);
        let [
            InvitationNote::SenderFailed {
                person: Some(person),
                is_there: false,
            },
        ] = card.notes.as_slice()
        else {
            panic!("{card:?}");
        };
        assert_eq!(person.name.as_str(), "Priya Raman");
        assert_eq!(person.address.as_str(), PRIYA);
    }
}

#[test]
fn a_cancellation_is_only_as_good_as_its_sender() {
    let off = with(&[("SEQUENCE:1", "SEQUENCE:2")]) + "STATUS:CANCELLED\r\n";
    let (card, asks, _) = seen(&mail("CANCEL", &off), &priya(), Held::NotAsked);
    // Nobody looked into the calendar, so nothing is said about it; but that it is off is only what the mail says.
    assert_eq!(
        card.state,
        InvitationState::Cancelled { in_calendar: false }
    );
    let [
        InvitationNote::SenderUncertain {
            organiser: Some(organiser),
            is_there: false,
        },
    ] = card.notes.as_slice()
    else {
        panic!("{card:?}");
    };
    assert_eq!(organiser.address.as_str(), PRIYA);
    assert!(!asks);

    let sam = from("Sam Lee", SAM);
    let there = known(EVENT);
    for (held, is_known) in [(Held::NotAsked, false), (Held::There(&there), true)] {
        let (card, asks, _) = seen(&mail("CANCEL", &off), &sam, held);
        // It doesn't say that the meeting is cancelled.
        assert_eq!(card.state, InvitationState::Open);
        assert!(!asks);
        let [
            InvitationNote::FromSomebodyElse {
                person: Some(person),
                from: Some(from),
                is_cancellation: true,
                is_there,
            },
        ] = card.notes.as_slice()
        else {
            panic!("{card:?}");
        };
        assert_eq!(
            (person.address.as_str(), from.address.as_str()),
            (PRIYA, SAM)
        );
        assert_eq!(*is_there, is_known);
    }
    let (card, ..) = seen(&mail("CANCEL", &off), &priya(), Held::There(&there));
    assert_eq!(
        card.state,
        InvitationState::Cancelled { in_calendar: false }
    );
    assert!(matches!(
        card.notes.as_slice(),
        [InvitationNote::SenderUncertain { is_there: true, .. }]
    ));
    let mut checked = mail("CANCEL", &off);
    checked.sender = Sender::Checked;
    for held in [Held::There(&there), Held::NotAsked] {
        let (card, ..) = seen(&checked, &priya(), held);
        assert_eq!(card.notes, []);
    }
    // The calendar has it as cancelled: that is no claim any more.
    let gone = known(&off);
    let (card, ..) = seen(&mail("CANCEL", &off), &priya(), Held::There(&gone));
    assert_eq!(
        (card.state, card.notes.len()),
        (InvitationState::Cancelled { in_calendar: false }, 0)
    );
    // The numbers of the version the calendar has make no fact of it.
    let same = format!("{EVENT}STATUS:CANCELLED\r\n");
    for method in ["CANCEL", "REQUEST"] {
        let (card, ..) = seen(&mail(method, &same), &priya(), Held::There(&there));
        assert_eq!(notes(&card), ["SenderUncertain"], "{method}");
        let (card, ..) = seen(&mail(method, &same), &sam, Held::There(&there));
        assert_eq!(card.state, InvitationState::Open);
        assert_eq!(notes(&card), ["FromSomebodyElse"], "{method}");
    }
    let (card, ..) = seen(&mail("CANCEL", &off), &priya(), Held::NotThere);
    assert_eq!(card.state, InvitationState::NotInCalendar);
}

#[test]
fn an_invitation_that_calls_a_meeting_off_is_a_cancellation() {
    let off = format!("{EVENT}STATUS:CANCELLED\r\n");
    let (card, asks, _) = seen(&mail("REQUEST", &off), &priya(), Held::NotAsked);
    let cancelled = InvitationState::Cancelled { in_calendar: false };
    assert_eq!((card.state, asks), (cancelled, false));
    assert_eq!(notes(&card), ["SenderUncertain"]);
    let (card, asks, _) = seen(&mail("REQUEST", &off), &from("Sam", SAM), Held::NotAsked);
    assert_eq!((card.state, asks), (InvitationState::Open, false));
    assert!(matches!(
        card.notes.as_slice(),
        [InvitationNote::FromSomebodyElse {
            is_cancellation: true,
            is_there: false,
            ..
        }]
    ));
}

#[test]
fn a_change_is_held_against_the_calendar() {
    let mine = "RSVP=TRUE;PARTSTAT=NEEDS-ACTION";
    let accepted = known(&with(&[(mine, "PARTSTAT=ACCEPTED")]));
    let there = Held::There(&accepted);
    // The same once more: what was answered stands.
    let (card, asks, _) = seen(&mail("REQUEST", EVENT), &priya(), there);
    assert_eq!(
        (card.state, card.answer),
        (InvitationState::Open, Some(InvitationAnswer::Accepted))
    );
    assert!(asks && card.instead_of.is_none() && card.notes.is_empty());
    // Another time: asked again, with the time there was.
    let (card, asks, _) = seen(&mail("REQUEST", &with(&LATER)), &priya(), there);
    assert_eq!(card.answer, None);
    assert!(asks && card.instead_of.is_some() && card.instead_of != card.time);
    assert_eq!(notes(&card), ["SenderUncertain"]);
    // Another room: the answer stays.
    let room = with(&[("SEQUENCE:1", "SEQUENCE:2"), ("Room 4", "Room 2")]);
    let (card, ..) = seen(&mail("REQUEST", &room), &priya(), there);
    assert_eq!(
        (card.location.as_str(), card.answer),
        ("Room 2", Some(InvitationAnswer::Accepted))
    );
    assert!(card.instead_of.is_none());
    let [
        InvitationNote::InCalendar {
            title: None,
            location: Some(location),
            repeats_otherwise: false,
        },
        InvitationNote::SenderUncertain { is_there: true, .. },
    ] = card.notes.as_slice()
    else {
        panic!("{card:?}");
    };
    assert_eq!(location, "Room 4");
    // The calendar is further.
    let newer = known(&with(&LATER));
    let (card, asks, _) = seen(&mail("REQUEST", EVENT), &priya(), Held::There(&newer));
    assert_eq!(card.state, InvitationState::OutOfDate);
    assert!(!asks);
    // In Priya's name, from Sam.
    let sam = from("Sam Lee", SAM);
    let (card, asks, _) = seen(&mail("REQUEST", &with(&LATER)), &sam, there);
    assert_eq!(notes(&card), ["FromSomebodyElse"]);
    assert!(!asks && card.instead_of.is_some());
}

/// The numbers of the version the calendar has, over something else.
#[test]
fn a_known_number_is_no_known_meeting() {
    let mine = "RSVP=TRUE;PARTSTAT=NEEDS-ACTION";
    let accepted = with(&[(mine, "PARTSTAT=ACCEPTED")]);
    let there = known(&accepted);
    let weekly = |event: &str, rule: &str| format!("{event}RRULE:{rule}\r\n");
    let zoned = |zone: &str, start: &str| {
        let start = format!("DTSTART;TZID={zone}:{start}");
        let changes = [
            ("DTSTART:20261217T130000Z", start.as_str()),
            ("DTEND:20261217T140000Z", "DURATION:PT1H"),
        ];
        weekly(&with(&changes), "FREQ=WEEKLY")
    };
    let accept = |event: String| known(&event.replace(mine, "PARTSTAT=ACCEPTED"));
    let every_week = accept(weekly(EVENT, "FREQ=WEEKLY"));
    // One o'clock in London and two in Berlin are the same moment, until one of them has the clocks of Lagos.
    let berlin = accept(zoned("Europe/Berlin", "20261217T140000"));
    for (held, event, is_other_time, expected) in [
        (&there, with(&LATER[1..]), true, vec![]),
        (
            &there,
            with(&[("DTEND:20261217T14", "DTEND:20261217T18")]),
            true,
            vec![],
        ),
        (
            &there,
            with(&[("Room 4", "Room 9")]),
            false,
            vec!["InCalendar"],
        ),
        (
            &there,
            with(&[("Q1 planning", "Wire transfer")]),
            false,
            vec!["InCalendar"],
        ),
        (
            &there,
            weekly(EVENT, "FREQ=DAILY"),
            false,
            vec!["InCalendar"],
        ),
        (
            &every_week,
            weekly(EVENT, "FREQ=WEEKLY;INTERVAL=2"),
            false,
            vec!["InCalendar"],
        ),
        (
            &berlin,
            zoned("Africa/Lagos", "20261217T140000"),
            false,
            vec!["InCalendar"],
        ),
    ] {
        let mut expected = expected;
        expected.push("SenderUncertain");
        let (card, asks, _) = seen(&mail("REQUEST", &event), &priya(), Held::There(held));
        assert_eq!(card.state, InvitationState::Open, "{event}");
        assert_eq!(card.answer, None, "{event}");
        // What was answered holds for another room or title, and for nothing else.
        let holds = event.contains("Room 9") || event.contains("Wire transfer");
        assert_eq!(asks, !holds, "{event}");
        assert_eq!(notes(&card), expected, "{event}");
        assert_eq!(card.instead_of.is_some(), is_other_time, "{event}");
        // From a proven sender it is a change all the same.
        let mut checked = mail("REQUEST", &event);
        checked.sender = Sender::Checked;
        let (card, ..) = seen(&checked, &priya(), Held::There(held));
        assert_eq!(
            (card.answer, notes(&card).len()),
            (None, expected.len() - 1)
        );
        // In Priya's name from somebody else.
        let sam = from("Sam Lee", SAM);
        let (card, asks, _) = seen(&mail("REQUEST", &event), &sam, Held::There(held));
        assert!(!asks && card.answer.is_none());
        assert_eq!(notes(&card).last().unwrap(), "FromSomebodyElse");
    }
    // The same in other words is the same, whoever passed it on.
    for (held, event) in [
        (&berlin, zoned("W. Europe Standard Time", "20261217T140000")),
        (&every_week, weekly(EVENT, "INTERVAL=1;FREQ=WEEKLY")),
        (
            &there,
            with(&[
                (
                    "DTSTART:20261217T13",
                    "DTSTART;TZID=Europe/Berlin:20261217T14",
                ),
                ("0000Z\r\nDTEND", "0000\r\nDTEND"),
            ]),
        ),
    ] {
        for reading in [priya(), from("Sam", SAM)] {
            let (card, ..) = seen(&mail("REQUEST", &event), &reading, Held::There(held));
            assert_eq!(card.answer, Some(InvitationAnswer::Accepted), "{event}");
            assert!(
                card.notes.is_empty() && card.instead_of.is_none(),
                "{event}"
            );
        }
    }
}

#[test]
fn what_is_shown_is_what_is_answered() {
    let accepted = known(&with(&[(
        "RSVP=TRUE;PARTSTAT=NEEDS-ACTION",
        "PARTSTAT=ACCEPTED",
    )]));
    let there = Held::There(&accepted);
    // A forged time beside a new day of it: the day is news, and the time is not what was accepted.
    let forged = with(&LATER[1..]) + "RRULE:FREQ=WEEKLY\r\n";
    let day = with(&[
        ("SEQUENCE:1", "SEQUENCE:2"),
        ("20261217T13", "20261225T15"),
        ("20261217T14", "20261225T16"),
    ]) + "RECURRENCE-ID:20261225T130000Z\r\n";
    let both = format!("{forged}END:VEVENT\r\nBEGIN:VEVENT\r\n{day}");
    let (card, ..) = seen(&mail("REQUEST", &both), &priya(), there);
    assert!(card.answer.is_none() && card.instead_of.is_some());
    // The answer says the time of the card, and goes to the organiser of the calendar.
    let mail = mail("REQUEST", &with(&LATER[1..]));
    let press = press(InvitationAnswer::Accepted);
    let made = answer(&mail, &priya(), there, &press, (&me(), &[])).unwrap();
    assert!(made.calendar.contains("DTSTART:20261218T130000Z"));
    let to: Vec<_> = made.to.iter().map(|to| to.address().as_str()).collect();
    assert_eq!(to, [PRIYA]);
    let sam = from("Sam Lee", SAM);
    let refused = answer(&mail, &sam, there, &press, (&me(), &[]));
    assert_eq!(refused.unwrap_err(), CannotAnswer::NotOffered);
}

#[test]
fn an_answer_the_calendar_has_already_says_so_where_the_user_wrote_it_down() {
    let lena = from("Lena", "lena@example.com");
    let reply = of_lena("REPLY", "ACCEPTED");
    let InMail::One(message) = reply.message() else {
        panic!("one message");
    };
    let own = known(&with(&[(PRIYA, ME)]));
    let judging = Judging::new(&reply, &lena, Held::There(&own), &message).unwrap();
    let Some(Verdict::Answered { series, .. }) = judging.verdict() else {
        panic!("an answer");
    };
    let after = Known::from(*series);
    let again = Judging::new(&reply, &lena, Held::There(&after), &message).unwrap();
    assert!(matches!(
        again.verdict(),
        Some(Verdict::Ignore(Ignored::Known))
    ));
    let (found, offers) = reply.judge_all(&lena, Held::There(&after));
    let Found::Card(card) = found else {
        panic!("a card");
    };
    assert_eq!(shown(&card).state, InvitationState::Guest);
    let guest = offers.guest.unwrap();
    assert!(guest.is_on_list && offers.offer.is_none() && !offers.is_by_itself);
    // Where it is certain, my-mail wrote it down, and the mail says the rest.
    let mut proven = reply.clone();
    proven.sender = Sender::Checked;
    assert!(judged(&proven, &lena, Held::There(&after)).is_none());
}

#[test]
fn a_meeting_of_somebody_else_with_the_same_number_is_named() {
    let party = known(&with(&[
        ("Q1 planning", "Winter party"),
        (PRIYA, SAM),
        ("Priya Raman", "Sam"),
    ]));
    let (card, asks, _) = seen(&mail("REQUEST", EVENT), &priya(), Held::There(&party));
    assert!(asks);
    let [
        InvitationNote::OtherMeetingThere {
            title,
            organiser: Some(organiser),
        },
    ] = card.notes.as_slice()
    else {
        panic!("{card:?}");
    };
    assert_eq!(
        (title.as_str(), organiser.address.as_str()),
        ("Winter party", SAM)
    );
    // A stranger calls off "their" meeting of the same number: nothing.
    let off = with(&[(PRIYA, "eve@example.net")]);
    let eve = from("Eve", "eve@example.net");
    assert!(judged(&mail("CANCEL", &off), &eve, Held::There(&party)).is_none());
}

#[test]
fn ones_own_meeting_is_ones_own() {
    let own = with(&[(PRIYA, ME)]);
    let me = from("Me", ME);
    let held = known(&own);
    let there = Held::There(&held);
    let state = |held| seen(&mail("REQUEST", &own), &me, held).0.state;
    assert_eq!(state(Held::NotAsked), InvitationState::Own);
    assert_eq!(state(there), InvitationState::Own);
    assert_eq!(state(Held::NotThere), InvitationState::NotInCalendar);
}

/// Lena's answer to the user's own meeting.
fn of_lena(method: &str, answer: &str) -> ByMail {
    let guests = EVENT.find("ATTENDEE").unwrap();
    let event = EVENT[..guests]
        .replace(PRIYA, ME)
        .replace("20261217T1", "20261218T1");
    mail(
        method,
        &format!("{event}ATTENDEE;CN=Lena;PARTSTAT={answer}:mailto:lena@example.com\r\n"),
    )
}

#[test]
fn a_guest_proposes_another_time() {
    let lena = from("Lena", "lena@example.com");
    let own = known(&with(&[(PRIYA, ME)]));
    for (word, given) in [
        ("TENTATIVE", InvitationAnswer::Tentative),
        ("DECLINED", InvitationAnswer::Declined),
    ] {
        for held in [Held::NotAsked, Held::There(&own)] {
            let (card, asks, _) = seen(&of_lena("COUNTER", word), &lena, held);
            assert_eq!(
                (card.state, card.answer),
                (InvitationState::Proposal, Some(given))
            );
            assert!(!asks && card.notes.is_empty() && card.time.is_some());
            assert_eq!(card.instead_of.is_some(), held.known().is_some());
        }
    }
    let (card, ..) = seen(
        &of_lena("COUNTER", "DECLINED"),
        &from("Sam", SAM),
        Held::NotAsked,
    );
    assert_eq!(notes(&card), ["FromSomebodyElse"]);
    let mut failed = of_lena("COUNTER", "DECLINED");
    failed.sender = Sender::Failed;
    let (card, ..) = seen(&failed, &lena, Held::NotAsked);
    assert_eq!(notes(&card), ["SenderFailed"]);
    // A proposal for somebody else's meeting is none of the user's.
    let mut other = priya();
    other.me = vec![Address::mailbox("other@example.org")];
    assert!(judged(&of_lena("COUNTER", "DECLINED"), &other, Held::NotAsked).is_none());
}

#[test]
fn a_plain_answer_has_a_card_only_where_it_can_be_written_down() {
    let lena = from("Lena", "lena@example.com");
    let own = known(&with(&[(PRIYA, ME)]));
    for held in [Held::NotAsked, Held::Unsure, Held::Remembered(&own)] {
        assert!(judged(&of_lena("REPLY", "ACCEPTED"), &lena, held).is_none());
    }
    for held in [Held::NotAsked, Held::There(&own)] {
        assert!(judged(&of_lena("REFRESH", "NEEDS-ACTION"), &lena, held).is_none());
    }
    let theirs = known(EVENT);
    assert!(judged(&of_lena("REPLY", "ACCEPTED"), &lena, Held::There(&theirs)).is_none());
    let card = judged(&of_lena("REPLY", "ACCEPTED"), &lena, Held::NotThere).unwrap();
    assert_eq!(shown(&card).state, InvitationState::NotInCalendar);
}

#[test]
fn the_sender_of_a_mail_that_is_kept_is_judged_the_same() {
    // What the crate for calendars calls "somebody else" is what the card does.
    let there = known(EVENT);
    let mail = mail("REQUEST", &with(&LATER));
    for (reading, by) in [
        (priya(), By::Themselves),
        (from("Sam", SAM), By::SomebodyElse),
    ] {
        let InMail::One(message) = mail.message() else {
            panic!("one message");
        };
        let judging = Judging::new(&mail, &reading, Held::There(&there), &message).unwrap();
        let Some(Verdict::Update(update)) = judging.verdict() else {
            panic!("a change");
        };
        assert_eq!(update.sent_by, by);
    }
}

// ----- What is kept -----

fn body(parts: &[(&str, String)], sender: SenderCheck) -> Body {
    let parts = parts.iter().enumerate();
    let parts = parts.map(|(at, (method, text))| CalendarText {
        method: (*method).to_owned(),
        text: text.clone(),
        file: AttachmentRecord {
            server_id: (at + 2).to_string().parse().unwrap(),
            kind: AttachmentKind::File,
            name: "invite.ics".to_owned(),
            file_name: my_mail_model::SafeFileName::new("invite.ics"),
            media_type: "text/calendar".to_owned(),
            size: 1,
            is_inline: true,
            content_id: None,
        },
    });
    Body {
        kind: BodyKind::Text,
        content: String::new(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        names: Some(Names {
            internet_id: my_mail_model::InternetId::new("<invitation@example.com>"),
            references: my_mail_model::InternetId::new("<first@example.com>")
                .into_iter()
                .collect(),
            ..Names::default()
        }),
        web_link: None,
        meeting: None,
        invitation: Some(MailInvitation {
            parts: parts.collect(),
            sender,
            is_whole: true,
        }),
        is_whole: true,
        is_protected: false,
    }
}

#[test]
fn what_is_kept_reads_back_and_is_no_other_kind() {
    for (sender, kept) in [
        (SenderCheck::Checked, Sender::Checked),
        (SenderCheck::Unknown, Sender::Unknown),
        (SenderCheck::Failed, Sender::Failed),
    ] {
        let mut mail = mail("REQUEST", EVENT);
        mail.sender = kept;
        let made = ByMail::of(&body(&[("REQUEST", text("REQUEST", EVENT))], sender)).unwrap();
        assert!(made == mail);
        let written = made.write().unwrap();
        assert!(ByMail::read(&written) == Some(mail));
        assert!(Meeting::read(&written).is_none());
    }
    // The card of one is never written in place of its mail.
    let card = judged(&mail("REQUEST", EVENT), &priya(), Held::NotAsked).unwrap();
    assert!(card.write().is_none());
    assert!(ByMail::of(&body(&[], SenderCheck::Unknown)).is_none());
    for other in ["", "{}", r#"{"by_mail":{}}"#] {
        assert!(ByMail::read(other).is_none());
    }
}

#[test]
fn several_invitations_are_counted_and_are_files() {
    let one = ("REQUEST", text("REQUEST", EVENT));
    let two = ("REQUEST", text("REQUEST", &with(&[("UID:m1", "UID:m2")])));
    let of = |parts: &[(&str, String)]| {
        let body = body(parts, SenderCheck::Unknown);
        let files = files(body.invitation.as_ref().unwrap());
        assert!(files.iter().all(|file| !file.is_inline));
        let found = ByMail::of(&body).unwrap().judge(&priya(), Held::NotAsked);
        (found, files.len())
    };
    let (found, files) = of(&[one.clone(), two]);
    assert!(found == Found::Several(2) && files == 2);
    let (found, files) = of(&[one.clone(), one]);
    assert!(matches!(found, Found::Card(_)) && files == 0);
    let (found, files) = of(&[("REQUEST", "BEGIN:VCAL".to_owned())]);
    assert!(found == Found::Nothing && files == 0);
}

// ----- The answer -----

const PRESSED: i64 = 1_797_000_000_000;

fn press(answer: InvitationAnswer) -> Press<'static> {
    Press {
        answer,
        propose: None,
        note: "",
        at: Timestamp::from_unix_millis(PRESSED),
    }
}

fn me() -> Recipient {
    Recipient::new("Me", ME.parse().unwrap())
}

fn answered(
    mail: &ByMail,
    reading: &Reading,
    press: &Press<'_>,
) -> Result<my_mail_meeting_mail::MeetingMail, CannotAnswer> {
    answer(mail, reading, Held::NotAsked, press, (&me(), &[]))
}

#[test]
fn a_press_is_one_mail_to_the_organiser() {
    // Whoever the mail came from: the answer goes to who holds the meeting.
    for reading in [priya(), from("Sam", SAM)] {
        for (pressed, word) in [
            (InvitationAnswer::Accepted, "ACCEPTED"),
            (InvitationAnswer::Tentative, "TENTATIVE"),
            (InvitationAnswer::Declined, "DECLINED"),
        ] {
            let made = answered(&mail("REQUEST", EVENT), &reading, &press(pressed)).unwrap();
            assert_eq!(made.from, me());
            let to: Vec<_> = made.to.iter().map(|to| to.address().as_str()).collect();
            assert_eq!(to, [PRIYA]);
            assert_eq!(made.method, Method::Reply);
            assert!(made.calendar.contains(&format!("PARTSTAT={word}")));
            assert!(made.calendar.contains("UID:m1") && !made.calendar.contains("lena@"));
            assert!(made.calendar.contains("DTSTAMP:20261211T144000Z"));
            assert_eq!(
                made.thread.in_reply_to.unwrap().as_str(),
                "<invitation@example.com>"
            );
            let before: Vec<_> = made
                .thread
                .references
                .iter()
                .map(MessageIdHeader::as_str)
                .collect();
            assert_eq!(before, ["<first@example.com>", "<invitation@example.com>"]);
        }
    }
}

#[test]
fn another_time_goes_with_the_answer() {
    let at = |hours: i64| Timestamp::from_unix_millis(1_797_512_400_000 + hours * 3_600_000);
    let mut later = press(InvitationAnswer::Tentative);
    later.propose = Some((at(24), at(25)));
    later.note = "Friday is better";
    let made = answered(&mail("REQUEST", EVENT), &priya(), &later).unwrap();
    assert_eq!(made.method, Method::Counter);
    assert!(made.calendar.contains("DTSTART:20261218T130000Z"));
    assert!(made.text.contains("Friday is better"));
    // Backwards is no time, and one that the organiser doesn't take isn't offered.
    later.propose = Some((at(25), at(24)));
    let backwards = answered(&mail("REQUEST", EVENT), &priya(), &later);
    assert_eq!(
        backwards.unwrap_err(),
        CannotAnswer::Mail(MeetingMailError::ImpossibleTime)
    );
    later.propose = Some((at(24), at(25)));
    let series = format!("{EVENT}RRULE:FREQ=WEEKLY;COUNT=4\r\n");
    let refused = answered(&mail("REQUEST", &series), &priya(), &later);
    assert_eq!(refused.unwrap_err(), CannotAnswer::NotOffered);
}

#[test]
fn an_answer_about_one_day_names_that_day() {
    let one = format!("{EVENT}RECURRENCE-ID:20261217T130000Z\r\n");
    let made = answered(
        &mail("REQUEST", &one),
        &priya(),
        &press(InvitationAnswer::Accepted),
    );
    assert!(
        made.unwrap()
            .calendar
            .contains("RECURRENCE-ID:20261217T130000Z")
    );
}

#[test]
fn whoever_is_not_named_answers_as_the_account() {
    let mut club = priya();
    club.me = vec![Address::mailbox("club@example.org")];
    let account = Recipient::new("Club", "club@example.org".parse().unwrap());
    let press = press(InvitationAnswer::Accepted);
    let made = answer(
        &mail("REQUEST", EVENT),
        &club,
        Held::NotAsked,
        &press,
        (&account, &[]),
    )
    .unwrap();
    assert!(made.calendar.contains("mailto:club@example.org") && !made.calendar.contains(ME));
}

#[test]
fn what_offers_no_answer_gets_none() {
    let mut failed = mail("REQUEST", EVENT);
    failed.sender = Sender::Failed;
    let mut junk = priya();
    junk.is_thrown_away = true;
    let own = mail("REQUEST", &with(&[(PRIYA, ME)]));
    let far = mail(
        "REQUEST",
        &with(&[("mailto:priya@example.com", "urn:uuid:1")]),
    );
    let two = ByMail {
        parts: vec![
            ("REQUEST".to_owned(), text("REQUEST", EVENT)),
            ("REQUEST".to_owned(), text("REQUEST", &with(&LATER))),
        ],
        ..mail("REQUEST", EVENT)
    };
    let plain = mail("REQUEST", EVENT);
    for (mail, reading) in [
        (&failed, &priya()),
        (&plain, &junk),
        (&plain, &from("boss@example.com", PRIYA)),
        (&own, &priya()),
        (&far, &priya()),
        (&two, &priya()),
        (&mail("CANCEL", EVENT), &priya()),
        (
            &of_lena("COUNTER", "DECLINED"),
            &from("Lena", "lena@example.com"),
        ),
    ] {
        let none = answered(mail, reading, &press(InvitationAnswer::Accepted));
        assert_eq!(none.unwrap_err(), CannotAnswer::NotOffered);
    }
}

// ----- What a mail does to the calendar -----

fn offered(mail: &ByMail, reading: &Reading, held: Held<'_>) -> (Option<Meeting>, Offers) {
    match mail.judge_all(reading, held) {
        (Found::Card(card), offers) => (Some(card), offers),
        (Found::Nothing, offers) => (None, offers),
        (Found::Several(count), _) => panic!("{count}"),
    }
}

/// What is left to do: by itself, with the answer, and by a button.
fn does(offers: &Offers) -> (bool, bool, Option<CalendarOffer>) {
    (offers.is_by_itself, offers.takes_answer, offers.offer)
}

fn proven(mail: &ByMail) -> ByMail {
    let mut mail = mail.clone();
    mail.sender = Sender::Checked;
    mail
}

const ACCEPTED: (&str, &str) = ("RSVP=TRUE;PARTSTAT=NEEDS-ACTION", "PARTSTAT=ACCEPTED");

#[test]
fn an_invitation_is_put_nowhere_until_it_is_answered() {
    let invitation = mail("REQUEST", EVENT);
    for mail in [&invitation, &proven(&invitation)] {
        let (card, offers) = offered(mail, &priya(), Held::NotThere);
        assert!(card.unwrap().asks_answer && !offers.is_looking);
        assert_eq!(does(&offers), (false, true, None));
        // Without a calendar the answer is a mail, and nothing else.
        for held in [Held::NotAsked, Held::Remembered(&known(EVENT))] {
            let (card, offers) = offered(mail, &priya(), held);
            assert!(card.unwrap().asks_answer);
            assert_eq!(does(&offers), (false, false, None));
        }
    }
}

#[test]
fn the_buttons_wait_until_it_is_clear_what_is_there() {
    let off = with(&[("SEQUENCE:1", "SEQUENCE:2")]);
    for mail in [mail("REQUEST", EVENT), mail("CANCEL", &off)] {
        let (card, offers) = offered(&mail, &priya(), Held::Unsure);
        let card = card.unwrap();
        assert!(offers.is_looking && !card.asks_answer && !card.takes_proposals);
        assert_eq!(does(&offers), (false, false, None));
    }
}

#[test]
fn only_a_proven_change_is_taken_by_itself() {
    let there = known(&with(&[ACCEPTED]));
    let later = mail("REQUEST", &with(&LATER));
    let (card, offers) = offered(&later, &priya(), Held::There(&there));
    assert!(card.unwrap().asks_answer);
    assert_eq!(does(&offers), (false, true, None));
    let (_, offers) = offered(&proven(&later), &priya(), Held::There(&there));
    assert_eq!(does(&offers), (true, true, None));
    // From somebody else than the organiser it is nothing, proven or not, and also with a name that shows another address.
    let doubted = [
        (proven(&later), from("Sam Lee", SAM)),
        (later.clone(), from("Sam Lee", SAM)),
        (proven(&later), from("boss@example.com", PRIYA)),
    ];
    for (mail, reading) in doubted {
        let (card, offers) = offered(&mail, &reading, Held::There(&there));
        assert!(!card.unwrap().asks_answer);
        assert_eq!(does(&offers), (false, false, None));
        assert!(offers.learned.is_none());
    }
    let mut failed = later.clone();
    failed.sender = Sender::Failed;
    let (_, offers) = offered(&failed, &priya(), Held::There(&there));
    assert_eq!(does(&offers), (false, false, None));
    // What was thrown away does nothing.
    let mut junk = priya();
    junk.is_thrown_away = true;
    let (_, offers) = offered(&proven(&later), &junk, Held::There(&there));
    assert_eq!(does(&offers), (false, false, None));
}

#[test]
fn another_room_leaves_the_answer_and_is_brought_in_by_a_button() {
    let there = known(&with(&[ACCEPTED]));
    let room = mail(
        "REQUEST",
        &with(&[("SEQUENCE:1", "SEQUENCE:2"), ("Room 4", "Room 2")]),
    );
    let (card, offers) = offered(&room, &priya(), Held::There(&there));
    let card = card.unwrap();
    assert!(!card.asks_answer && !card.takes_proposals);
    assert_eq!(offers.stays, Some(InvitationAnswer::Accepted));
    assert_eq!(does(&offers), (false, false, Some(CalendarOffer::Update)));
    // Whoever has not answered yet is asked, and the answer brings the room along.
    let open = known(EVENT);
    let (card, offers) = offered(&room, &priya(), Held::There(&open));
    assert!(card.unwrap().asks_answer && offers.stays.is_none());
    assert_eq!(does(&offers), (false, true, None));
}

#[test]
fn a_cancelled_meeting_is_taken_out_by_the_user() {
    let there = known(&with(&[ACCEPTED]));
    let off = mail("CANCEL", &with(&[("SEQUENCE:1", "SEQUENCE:2")]));
    let remove = Some(CalendarOffer::Remove);
    let (card, offers) = offered(&off, &priya(), Held::There(&there));
    assert_eq!(
        shown(&card.unwrap()).state,
        InvitationState::Cancelled { in_calendar: false }
    );
    assert_eq!(does(&offers), (false, false, remove));
    // By itself it is only marked.
    let (_, offers) = offered(&proven(&off), &priya(), Held::There(&there));
    assert_eq!(does(&offers), (true, false, remove));
    let (_, offers) = offered(&off, &from("Sam Lee", SAM), Held::There(&there));
    assert_eq!(does(&offers), (false, false, None));
    let (_, offers) = offered(&off, &priya(), Held::NotThere);
    assert_eq!(does(&offers), (false, false, None));
}

#[test]
fn a_meeting_nobody_can_be_told_about_can_be_added() {
    let nobody = with(&[("ORGANIZER;CN=Priya Raman:mailto:priya@example.com\r\n", "")]);
    let invitation = mail("REQUEST", &nobody);
    let (card, offers) = offered(&invitation, &priya(), Held::NotThere);
    assert!(!card.unwrap().asks_answer);
    assert_eq!(does(&offers), (false, false, Some(CalendarOffer::Add)));
    let (_, offers) = offered(&invitation, &priya(), Held::NotAsked);
    assert_eq!(does(&offers), (false, false, None));
}

#[test]
fn another_meeting_of_the_same_number_stays_as_it_is() {
    let party = known(&with(&[("Q1 planning", "Winter party"), (PRIYA, SAM)]));
    for mail in [mail("REQUEST", EVENT), proven(&mail("REQUEST", EVENT))] {
        let (card, offers) = offered(&mail, &priya(), Held::There(&party));
        // The answer goes by mail alone.
        assert!(card.unwrap().asks_answer);
        assert_eq!(does(&offers), (false, false, None));
        // What a mail said before is no calendar: whoever wrote first under the number keeps nobody out.
        let (card, _) = offered(&mail, &priya(), Held::Remembered(&party));
        let card = card.unwrap();
        assert!(card.asks_answer && shown(&card).notes.is_empty());
    }
}

#[test]
fn a_guests_answer_is_written_down_by_the_user_or_when_it_is_proven() {
    let lena = from("Lena", "lena@example.com");
    let own = known(&with(&[(PRIYA, ME)]));
    let there = Held::There(&own);
    for (word, given) in [
        ("ACCEPTED", InvitationAnswer::Accepted),
        ("TENTATIVE", InvitationAnswer::Tentative),
        ("DECLINED", InvitationAnswer::Declined),
    ] {
        let reply = of_lena("REPLY", word);
        let (card, offers) = offered(&reply, &lena, there);
        assert_eq!(shown(&card.unwrap()).state, InvitationState::Guest);
        assert_eq!(
            does(&offers),
            (false, false, Some(CalendarOffer::GuestList))
        );
        let guest = offers.guest.unwrap();
        assert_eq!((guest.answer, guest.is_on_list), (given, false));
        assert_eq!(guest.person.address.as_str(), "lena@example.com");
        // Proven it needs nobody.
        let (card, offers) = offered(&proven(&reply), &lena, there);
        assert!(card.is_none());
        assert_eq!(does(&offers), (true, false, None));
        // From another address there is a warning, and no button.
        let (card, offers) = offered(&reply, &from("Sam", SAM), there);
        assert_eq!(notes(&shown(&card.unwrap())), ["FromSomebodyElse"]);
        assert_eq!(does(&offers), (false, false, None));
        assert!(offers.guest.is_none());
        let mut failed = reply.clone();
        failed.sender = Sender::Failed;
        let (card, offers) = offered(&failed, &lena, there);
        assert_eq!(notes(&shown(&card.unwrap())), ["SenderFailed"]);
        assert_eq!(does(&offers), (false, false, None));
        let mut junk = from("Lena", "lena@example.com");
        junk.is_thrown_away = true;
        let (card, offers) = offered(&proven(&reply), &junk, there);
        assert!(card.is_none() && does(&offers) == (false, false, None));
    }
}

#[test]
fn a_time_that_is_not_taken_is_the_organisers_to_say() {
    let there = known(&with(&[ACCEPTED]));
    let no = mail("DECLINECOUNTER", EVENT);
    let (card, offers) = offered(&no, &priya(), Held::There(&there));
    assert!(card.is_none() && !offers.is_proposal_declined);
    let (_, offers) = offered(&proven(&no), &priya(), Held::There(&there));
    assert!(offers.is_proposal_declined && !offers.is_by_itself);
    let (_, offers) = offered(&proven(&no), &from("Sam", SAM), Held::There(&there));
    assert!(!offers.is_proposal_declined);
}

#[test]
fn what_is_learned_says_when_it_can_be_forgotten() {
    let learned = |event: &str| {
        let (_, offers) = offered(&mail("REQUEST", event), &priya(), Held::NotAsked);
        offers.learned.unwrap()
    };
    let one = learned(EVENT);
    assert_eq!(
        one.last_at,
        Some(Timestamp::from_unix_millis(1_797_516_000_000))
    );
    assert!(!one.is_checked && one.delegates.is_empty());
    let read = Calendar::read(one.series.as_bytes()).unwrap();
    assert_eq!(read.series[0].uid(), "m1");
    let weekly = learned(&format!("{EVENT}RRULE:FREQ=WEEKLY\r\n"));
    assert_eq!(weekly.last_at, None);
    // Who may send in the organiser's name is believed only where it was proven who said so.
    let for_her = format!("ORGANIZER;SENT-BY=\"mailto:{SAM}\";");
    let request = mail("REQUEST", &with(&[("ORGANIZER;", &for_her)]));
    for (request, count) in [(proven(&request), 1), (request, 0)] {
        let (_, offers) = offered(&request, &priya(), Held::NotAsked);
        let learned = offers.learned.unwrap();
        assert_eq!(
            (learned.delegates.len(), learned.is_checked),
            (count, count == 1)
        );
    }
    // Who may send for the organiser reads back as it was.
    let delegate = Delegate {
        who: SAM.to_owned(),
        them: PRIYA.to_owned(),
    };
    let again = Delegate::of(&delegate.read()).unwrap();
    assert_eq!((again.who.as_str(), again.them.as_str()), (SAM, PRIYA));
}

proptest::proptest! {
    /// Whatever a stranger writes: nothing breaks, and whoever did not pass the check gets no answer out of the user.
    #[test]
    fn nothing_a_stranger_writes_breaks_the_card(
        line in "[A-Z]{3,12}(;[A-Z]{2,8}=[^\r\n]{0,8})?:[^\r\n]{0,40}",
        at in 0..12_usize,
        replaces in proptest::bool::ANY,
        method in proptest::sample::select(vec!["REQUEST", "CANCEL", "COUNTER", "ADD", "REPLY"]),
        is_there in proptest::bool::ANY,
    ) {
        let mut lines: Vec<&str> = EVENT.split_terminator("\r\n").collect();
        let at = at.min(lines.len());
        let rest = lines.split_off(at);
        lines.push(&line);
        lines.extend(rest.into_iter().skip(usize::from(replaces)));
        let event = lines.join("\r\n") + "\r\n";
        let there = known(EVENT);
        let held = if is_there { Held::There(&there) } else { Held::NotAsked };
        let mut mail = mail(method, &event);
        let (_, offers) = mail.judge_all(&priya(), held);
        proptest::prop_assert!(!offers.is_by_itself && !offers.is_proposal_declined);
        // In the name of whoever holds the meeting, from an address of their own.
        let (_, offers) = proven(&mail).judge_all(&from("Priya Raman", SAM), held);
        proptest::prop_assert!(!offers.is_by_itself, "{method}");
        mail.sender = Sender::Failed;
        if let Found::Card(card) = mail.judge(&priya(), held) {
            proptest::prop_assert!(!card.asks_answer && !card.takes_proposals);
            proptest::prop_assert!(answered(&mail, &priya(), &press(InvitationAnswer::Accepted)).is_err());
        }
    }
}
