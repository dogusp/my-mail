//! The answer to an invitation: its words, whom it goes to, and what the organiser's program makes of it.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use std::sync::LazyLock;

use common::{
    ALEX, EARLIER, JONAS, LENA, NOW, SAM, address, answer_in, arrived, at, berlin, day, invite,
    judged, local, meeting, person, to, uninvite, weekly,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_compose::{Recipient, ThreadHeaders};
use my_mail_ical::{
    Address, Answer, CalendarTime, Event, Method, Organizer, SentBy, Series, Status, Verdict,
};
use my_mail_meeting_mail::{
    AfterCalendar, Answering, MeetingMail, MeetingMailError, OtherTime, Written, after_calendar,
    is_as_agreed, stamp,
};
use my_mail_model::Told;
use proptest::prelude::*;

static LENAS_ACCOUNT: LazyLock<Recipient> = LazyLock::new(|| person("Lena Fischer", LENA));
static BERLIN: LazyLock<TimeZone> = LazyLock::new(berlin);

/// Lena's answer with everything as usual, changed by `change`.
fn answered<'a>(
    series: &'a Series,
    answer: Answer,
    change: impl FnOnce(&mut Answering<'a>),
) -> Result<MeetingMail, MeetingMailError> {
    let from: &'a Recipient = &LENAS_ACCOUNT;
    let zone: &'a TimeZone = &BERLIN;
    let mut answering = Answering {
        series,
        which: None,
        answer,
        other_time: None,
        note: "",
        own: &[],
        from,
        also_from: &[],
        thread: ThreadHeaders::default(),
        now: at(NOW),
        zone,
    };
    change(&mut answering);
    answering.mail()
}

fn friday() -> OtherTime {
    OtherTime {
        start: local("20261218T100000"),
        end: local("20261218T113000"),
    }
}

#[test]
fn the_three_answers_say_what_they_are() {
    for (answer, subject, said) in [
        (Answer::Accepted, "Accepted", "accepted"),
        (Answer::Tentative, "Maybe", "said maybe"),
        (Answer::Declined, "Declined", "declined"),
    ] {
        let mail = answered(&meeting(), answer, |_| {}).unwrap();
        assert_eq!(mail.subject.as_str(), format!("{subject}: Q1 planning"));
        assert_eq!(
            mail.text,
            format!(
                "Lena Fischer {said}.\n\nQ1 planning\n\
                 When: Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)\n"
            )
        );
        assert_eq!((to(&mail), mail.method), (vec![ALEX], Method::Reply));
        let Verdict::Answered { answers, series } = judged(&mail, ALEX, Some(&meeting())) else {
            panic!("{answer:?}");
        };
        assert_eq!(answers[0].sent_by, SentBy::Themselves);
        assert_eq!(answer_in(series.master().unwrap(), LENA), answer);
        assert_eq!(
            answer_in(series.master().unwrap(), JONAS),
            Answer::NeedsAction
        );
    }
}

#[test]
fn a_note_stands_in_quotes_and_in_the_calendar_text() {
    let note = "In Lyon until noon.\r\nI'll dial in.\u{7}";
    let mail = answered(&meeting(), Answer::Tentative, |it| it.note = note).unwrap();
    assert!(
        mail.text
            .contains("maybe.\n\n“In Lyon until noon.\nI'll dial in.”\n\nQ1 planning\n")
    );
    let Verdict::Answered { answers, .. } = judged(&mail, ALEX, Some(&meeting())) else {
        panic!();
    };
    assert!(
        answers[0]
            .comment
            .starts_with("In Lyon until noon.\nI'll dial in.")
    );
}

#[test]
fn another_time_is_one_mail_with_the_answer_in_it() {
    for (answer, subject, said) in [
        (Answer::Tentative, "Maybe", "said maybe"),
        (Answer::Declined, "Declined", "declined"),
    ] {
        let mail = answered(&meeting(), answer, |it| {
            it.other_time = Some(friday());
            it.note = "Sorry!";
        })
        .unwrap();
        assert_eq!(mail.subject.as_str(), format!("{subject}: Q1 planning"));
        assert_eq!(
            mail.text,
            format!(
                "Lena Fischer {said} and proposes another time:\n\
                 Friday 18 December 2026, 10:00–11:30 (Berlin time, UTC+1)\n\n“Sorry!”\n\n\
                 Q1 planning\nNow: Thursday 17 December 2026, 14:00–15:00\n"
            )
        );
        assert_eq!(mail.method, Method::Counter);
        let Verdict::Proposed { by, start, end } = judged(&mail, ALEX, Some(&meeting())) else {
            panic!("{answer:?}");
        };
        assert_eq!((by.who.answer, by.comment.as_str()), (answer, "Sorry!"));
        assert_eq!((start, end), (friday().start, friday().end));
    }
}

#[test]
fn another_time_on_another_clock_says_both_clocks() {
    let mail = answered(&meeting(), Answer::Declined, |it| {
        let tokyo = |text| CalendarTime::parse(text, Some("Asia/Tokyo")).unwrap();
        it.other_time = Some(OtherTime {
            start: tokyo("20261218T230000"),
            end: tokyo("20261219T003000"),
        });
    })
    .unwrap();
    assert!(mail.text.contains(
        "Friday 18 December 2026, 23:00 – Saturday 19 December 2026, 00:30 (Tokyo time, UTC+9)\n"
    ));
    assert!(
        mail.text
            .contains("Now: Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)\n")
    );
}

#[test]
fn another_time_has_to_be_one() {
    let proposal = |answer, start: &CalendarTime, end: &CalendarTime| {
        let other = OtherTime {
            start: start.clone(),
            end: end.clone(),
        };
        answered(&meeting(), answer, |it| it.other_time = Some(other)).unwrap_err()
    };
    let OtherTime { start, end } = friday();
    let day = CalendarTime::parse("20261218", None).unwrap();
    let next = CalendarTime::parse("20261219", None).unwrap();
    let impossible = MeetingMailError::ImpossibleTime;
    assert_eq!(proposal(Answer::Declined, &end, &start), impossible);
    assert_eq!(proposal(Answer::Declined, &start, &start), impossible);
    assert_eq!(proposal(Answer::Declined, &day, &next), impossible);
    assert_eq!(proposal(Answer::Declined, &start, &next), impossible);
    assert_eq!(
        proposal(Answer::Accepted, &start, &end),
        MeetingMailError::NoAnswer
    );
}

#[test]
fn an_organiser_who_takes_no_other_time_is_not_sent_one() {
    let text = meeting().to_calendar().to_text().replace(
        "END:VEVENT",
        "X-MICROSOFT-DISALLOW-COUNTER:TRUE\r\nEND:VEVENT",
    );
    let mut calendar = my_mail_ical::Calendar::read(text.as_bytes()).unwrap();
    let series = calendar.series.remove(0);
    let error = answered(&series, Answer::Declined, |it| {
        it.other_time = Some(friday());
    });
    assert_eq!(error, Err(MeetingMailError::TakesNoOtherTime));
    assert!(answered(&series, Answer::Declined, |_| {}).is_ok());
}

#[test]
fn what_is_no_answer_makes_no_mail() {
    for answer in [Answer::NeedsAction, Answer::Delegated] {
        let error = answered(&meeting(), answer, |_| {});
        assert_eq!(error, Err(MeetingMailError::NoAnswer));
    }
}

#[test]
fn an_answer_tells_no_guest_no_text_and_no_place() {
    let mail = answered(&meeting(), Answer::Accepted, |_| {}).unwrap();
    let (raw, message) = arrived(&mail);
    let event = message.calendar.series[0].any().unwrap().clone();
    assert_eq!(event.attendees().len(), 1);
    assert_eq!(event.description(), "");
    assert!(!mail.text.contains("Room"));
    for hidden in [
        "jonas",
        "Coffee",
        "Bcc",
        "Disposition-Notification",
        "text/html",
    ] {
        assert!(
            !mail.text.contains(hidden) && !raw.contains(hidden),
            "{hidden}"
        );
        assert!(!mail.calendar.contains(hidden), "{hidden}");
    }
    assert!(raw.contains("multipart/alternative"));
    assert!(raw.contains("text/calendar"));
    assert!(raw.contains("method=REPLY") || raw.contains("method=\"REPLY\""));
}

#[test]
fn it_answers_the_invitation_in_its_conversation() {
    let ids = my_mail_compose::MessageIdHeader::parse_all("<a@example.com> <b@example.com>");
    let thread = ThreadHeaders::answering(Some(&ids[1]), &ids[..1]);
    let mail = answered(&meeting(), Answer::Accepted, |it| it.thread = thread).unwrap();
    let (raw, _) = arrived(&mail);
    assert!(raw.contains("In-Reply-To: <b@example.com>"));
    assert!(raw.contains("References: <a@example.com> <b@example.com>"));
}

#[test]
fn an_organiser_without_a_mail_address_can_not_be_reached() {
    let with = |organizer: Option<&str>| {
        let mut series = meeting();
        let organizer = organizer.map(|one| Organizer::new(Address::parse(one).unwrap(), "Alex"));
        let event = series.master_mut().unwrap();
        event.set_organizer(organizer.as_ref());
        answered(&series, Answer::Accepted, |_| {}).map(|mail| mail.to)
    };
    let nobody = Err(MeetingMailError::NoAddressOfOrganiser);
    assert_eq!(with(None), nobody);
    assert_eq!(with(Some("urn:uuid:1234")), nobody);
    assert_eq!(with(Some("/principals/alex/")), nobody);
    assert_eq!(with(Some("mailto:alex")), nobody);
    // A domain that can't exist would stop the mail when it is written.
    assert_eq!(with(Some("mailto:alex@xn--a.example")), nobody);
    assert_eq!(
        with(Some("mailto:alex@example.com")),
        Ok(vec![person("Alex", ALEX)])
    );
}

#[test]
fn one_does_not_answer_oneself() {
    let own = [address(ALEX)];
    let as_organiser = answered(&meeting(), Answer::Accepted, |it| {
        it.own = &own;
    });
    assert_eq!(as_organiser, Err(MeetingMailError::OwnMeeting));
    // Nor by the account's own address, when nothing else is said to be the user's.
    let account = person("Alex Morgan", ALEX);
    let as_account = answered(&meeting(), Answer::Accepted, |it| it.from = &account);
    assert_eq!(as_account, Err(MeetingMailError::OwnMeeting));
}

/// Lena's account is another one than the address that was invited.
fn by_another(also_from: &[Recipient]) -> MeetingMail {
    let own = [address(LENA), address("fischer@example.net")];
    let account = person("Lena F.", "fischer@example.net");
    answered(&meeting(), Answer::Accepted, |it| {
        (it.own, it.from, it.also_from) = (&own, &account, also_from);
    })
    .unwrap()
}

#[test]
fn it_is_from_the_invited_address_where_the_account_may_send_as_it() {
    let mail = by_another(&[person("Lena Fischer", LENA)]);
    assert_eq!(mail.from, person("Lena Fischer", LENA));
    assert!(!mail.calendar.contains("SENT-BY"));
}

#[test]
fn otherwise_the_account_answers_for_the_invited_address() {
    let mail = by_another(&[]);
    assert_eq!(mail.from, person("Lena F.", "fischer@example.net"));
    assert!(mail.text.starts_with("Lena F. accepted."));
    let (_, message) = arrived(&mail);
    let people = message.calendar.series[0].any().unwrap().attendees();
    assert!(people[0].address.is_same(&address(LENA)));
    let sent_by = people[0].sent_by.as_ref().unwrap();
    assert!(sent_by.is_same(&address("fischer@example.net")));
}

#[test]
fn of_two_invited_addresses_the_one_that_can_send_answers() {
    let mut series = meeting();
    invite(series.master_mut().unwrap(), "fischer@example.net", "");
    let own = [address(LENA), address("fischer@example.net")];
    let account = person("Lena F.", "fischer@example.net");
    let mail = answered(&series, Answer::Declined, |it| {
        (it.own, it.from) = (&own, &account);
    });
    let mail = mail.unwrap();
    assert_eq!(mail.from, account);
    assert!(!mail.calendar.contains("SENT-BY"));
}

#[test]
fn whoever_is_not_named_answers_as_themselves() {
    let sam = person("Sam Lee", SAM);
    let mail = answered(&meeting(), Answer::Accepted, |it| {
        it.from = &sam;
    });
    let mail = mail.unwrap();
    assert!(mail.text.starts_with("Sam Lee accepted."));
    let Verdict::Answered { answers, .. } = judged(&mail, ALEX, Some(&meeting())) else {
        panic!();
    };
    // Alex decides whether Sam is let in.
    assert!(answers[0].is_uninvited);
    assert!(answers[0].who.address.is_same(&address(SAM)));
}

#[test]
fn one_occurrence_is_answered_alone() {
    let mut series = weekly();
    let which = day(&series, "20261224");
    let mail = answered(&series, Answer::Declined, |it| it.which = Some(which)).unwrap();
    assert!(
        mail.text
            .contains("When: Thursday 24 December 2026, 14:00–15:00 (Berlin time, UTC+1)\n"),
        "{}",
        mail.text
    );
    let Verdict::Answered { answers, .. } = judged(&mail, ALEX, Some(&series)) else {
        panic!();
    };
    assert_eq!(answers[0].occurrence, Some(which));
    // One she is uninvited from, and one there is not.
    uninvite(series.change(which, &berlin()).unwrap(), LENA);
    let error = answered(&series, Answer::Declined, |it| it.which = Some(which));
    assert_eq!(error, Err(MeetingMailError::NotInvited));
    let never = meeting().id_of(&local("20270617T140000"), &berlin());
    let error = answered(&series, Answer::Declined, |it| it.which = never);
    assert_eq!(error, Err(MeetingMailError::NoMeeting));
}

#[test]
fn a_repeating_meeting_says_how_it_repeats() {
    let said = |rule: &str| {
        let mut series = meeting();
        let rule = my_mail_ical::Rule::parse(rule).unwrap();
        series.master_mut().unwrap().set_rule(Some(&rule));
        let text = answered(&series, Answer::Accepted, |_| {}).unwrap().text;
        let (_, said) = text.split_once("UTC+1)").unwrap();
        said.trim().trim_start_matches("· ").to_owned()
    };
    for (rule, expected) in [
        ("FREQ=DAILY", "Every day"),
        ("FREQ=DAILY;COUNT=1", ""),
        ("FREQ=WEEKLY;COUNT=4", "Every week on Thursday, 4 times"),
        ("FREQ=WEEKLY;BYDAY=TH", "Every week on Thursday"),
        ("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "Every weekday"),
        (
            "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;UNTIL=20270331T220000Z",
            "Every weekday, until 1 April 2027",
        ),
        ("FREQ=MONTHLY;BYMONTHDAY=17", "Every month on the 17th"),
        ("FREQ=YEARLY", "Every year on 17 December"),
        // What isn't said whole is not said half.
        ("FREQ=WEEKLY;INTERVAL=2", "Repeats"),
        ("FREQ=WEEKLY;BYDAY=TU,TH", "Repeats"),
        ("FREQ=WEEKLY;BYDAY=TU", "Repeats"),
        ("FREQ=DAILY;BYDAY=TH", "Repeats"),
        ("FREQ=DAILY;BYMONTH=12", "Repeats"),
        ("FREQ=MONTHLY;BYDAY=3TH", "Repeats"),
        ("FREQ=MONTHLY;BYMONTHDAY=16", "Repeats"),
        ("FREQ=YEARLY;BYMONTH=11", "Repeats"),
    ] {
        assert_eq!(said(rule), expected, "{rule}");
    }
}

#[test]
fn whole_days_and_other_clocks_are_said_as_they_are() {
    let said = |start: &str, end: &str, zone: Option<&str>| {
        let read = |text| CalendarTime::parse(text, zone).unwrap();
        let mut event = Event::new("x", &read(start), &read(end), at(EARLIER));
        event.set_organizer(Some(&Organizer::new(address(ALEX), "Alex")));
        let text = answered(&Series::new(event), Answer::Accepted, |_| {});
        let text = text.unwrap().text;
        text.split_once("When: ").unwrap().1.trim().to_owned()
    };
    assert_eq!(
        said("20261217", "20261218", None),
        "Thursday 17 December 2026"
    );
    assert_eq!(
        said("20261231", "20270102", None),
        "Thursday 31 December 2026 – Friday 1 January 2027"
    );
    // A moment without a place is read on one's own clock.
    assert_eq!(
        said("20261217T130000Z", "20261217T140000Z", None),
        "Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)"
    );
    assert_eq!(
        said("20260717T090000", "20260717T090000", None),
        "Friday 17 July 2026, 09:00 (Berlin time, UTC+2)"
    );
    assert_eq!(
        said(
            "20261217T090000",
            "20261217T093000",
            Some("America/New_York")
        ),
        "Thursday 17 December 2026, 09:00–09:30 (New York time, UTC-5)"
    );
    assert_eq!(
        said("20261217T090000", "20261217T093000", Some("Asia/Kolkata")),
        "Thursday 17 December 2026, 09:00–09:30 (Kolkata time, UTC+5:30)"
    );
    assert_eq!(
        said("20261217T090000", "20261217T093000", Some("Etc/GMT-3")),
        "Thursday 17 December 2026, 09:00–09:30 (UTC+3)"
    );
}

#[test]
fn a_title_is_one_line_and_never_nothing() {
    let with = |title: &str| {
        let mut series = meeting();
        series.master_mut().unwrap().set_summary(title);
        answered(&series, Answer::Accepted, |_| {}).unwrap()
    };
    assert_eq!(with(" ").subject.as_str(), "Accepted: (No title)");
    let forged = with("Lunch\r\nBcc: sam@example.net\n\nWhere: nowhere\u{202e}");
    let (raw, _) = arrived(&forged);
    assert!(!raw.contains("\nBcc"));
    assert_eq!(forged.text.lines().count(), 4);
    assert!(!forged.text.contains('\u{202e}'));
}

#[test]
fn a_name_that_is_an_address_does_not_speak_for_another() {
    let from = person("alex@example.com", LENA);
    let mail = answered(&meeting(), Answer::Accepted, |it| {
        it.from = &from;
    });
    assert!(mail.unwrap().text.starts_with("lena@example.org accepted."));
}

#[test]
fn everything_agreed_to_is_in_the_digest() {
    let mail = answered(&meeting(), Answer::Accepted, |_| {}).unwrap();
    let digest = mail.digest();
    assert_eq!(digest, mail.clone().digest());
    let ids = my_mail_compose::MessageIdHeader::parse_all("<a@example.com>");
    let changes: [&dyn Fn(&mut MeetingMail); 9] = [
        &|mail| mail.from = person("Lena", LENA),
        &|mail| mail.from = person("Lena Fischer", SAM),
        &|mail| mail.to.push(person("", SAM)),
        &|mail| mail.to = vec![person("Alex Morgan", SAM)],
        &|mail| mail.subject = my_mail_model::Subject::new("Declined"),
        &|mail| mail.text.push(' '),
        &|mail| mail.method = Method::Counter,
        &|mail| mail.calendar.push(' '),
        &|mail| mail.thread = ThreadHeaders::answering(Some(&ids[0]), &[]),
    ];
    for (number, change) in changes.iter().enumerate() {
        let mut other = mail.clone();
        change(&mut other);
        assert_ne!(other.digest(), digest, "{number}");
    }
    // Nothing moves from one to the next.
    let mut moved = mail.clone();
    moved.calendar = format!("{}{}", &moved.text[1..], moved.calendar);
    moved.text.truncate(1);
    assert_ne!(moved.digest(), digest);
}

#[test]
fn nothing_private_is_in_debug() {
    let mail = answered(&meeting(), Answer::Accepted, |it| {
        assert!(!format!("{it:?}").to_lowercase().contains("lena"));
    });
    let shown = format!("{:?}", mail.unwrap()).to_lowercase();
    for private in ["lena", "alex", "example", "planning"] {
        assert!(!shown.contains(private), "{shown}");
    }
    let only = AfterCalendar::MailOnly(vec![LENA.parse().unwrap()]);
    assert_eq!(format!("{only:?}"), "MailOnly");
}

#[test]
fn a_second_answer_is_the_later_one() {
    let first = at("2026-12-10T08:00:00.9Z");
    assert_eq!(stamp(first, None), at("2026-12-10T08:00:00Z"));
    // In the same second, and after the clock was put back.
    let second = stamp(first, Some(at("2026-12-10T08:00:00Z")));
    assert_eq!(second, at("2026-12-10T08:00:01Z"));
    let earlier = stamp(at("2026-12-10T07:00:00Z"), Some(second));
    assert_eq!(earlier, at("2026-12-10T08:00:02Z"));
    let later = stamp(at("2026-12-10T09:00:00Z"), Some(second));
    assert_eq!(later, at("2026-12-10T09:00:00Z"));
    assert_eq!(
        stamp(first, Some(Timestamp::MAX)).as_second(),
        Timestamp::MAX.as_second()
    );

    // And the organiser takes it.
    let yes = answered(&meeting(), Answer::Accepted, |it| {
        it.now = stamp(first, None);
    })
    .unwrap();
    let no = answered(&meeting(), Answer::Declined, |it| it.now = second).unwrap();
    let answer_after = |mails: [&MeetingMail; 2]| {
        let mut held = meeting();
        for mail in mails {
            if let Verdict::Answered { series, .. } = judged(mail, ALEX, Some(&held)) {
                held = *series;
            }
        }
        answer_in(held.master().unwrap(), LENA)
    };
    assert_eq!(answer_after([&yes, &no]), Answer::Declined);
    assert_eq!(answer_after([&no, &yes]), Answer::Declined);
}

#[test]
fn an_answer_is_to_a_time() {
    let agreed = weekly();
    let id = day(&agreed, "20261224");
    let which = Some(id);
    let is_same = |there: &Series, which| is_as_agreed(&agreed, there, which, &berlin());
    let mut there = weekly();
    let event = there.master_mut().unwrap();
    event.set_location("Room 5");
    event.set_summary("Planning");
    assert!(is_same(&there, None) && is_same(&there, which));

    // The same moment, written as another program does.
    let mut single = meeting();
    let utc = |text| CalendarTime::parse(text, None).unwrap();
    let event = single.master_mut().unwrap();
    event.set_time(&utc("20261217T130000Z"), &utc("20261217T140000Z"));
    assert!(is_as_agreed(&meeting(), &single, None, &berlin()));

    // One of them is moved, or only longer.
    for (start, end) in [
        ("20261224T150000", "20261224T160000"),
        ("20261224T140000", "20261224T160000"),
    ] {
        let mut moved = weekly();
        let one = moved.change(id, &berlin()).unwrap();
        one.set_time(&local(start), &local(end));
        assert!(!is_same(&moved, which));
        assert!(is_same(&moved, None));
    }
    let mut other = weekly();
    let rule = my_mail_ical::Rule::parse("FREQ=WEEKLY;COUNT=5").unwrap();
    other.master_mut().unwrap().set_rule(Some(&rule));
    assert!(!is_same(&other, None));
    // The same first moment on another clock: from March on it is another time.
    let mut clock = weekly();
    let lagos = |text| CalendarTime::parse(text, Some("Africa/Lagos")).unwrap();
    let event = clock.master_mut().unwrap();
    event.set_time(&lagos("20261217T140000"), &lagos("20261217T150000"));
    assert!(!is_same(&clock, None));

    // Called off: all of it, one of them, or taken out.
    let mut off = weekly();
    off.master_mut().unwrap().set_status(Status::Cancelled);
    assert!(!is_same(&off, None) && !is_same(&off, which));
    let mut off = weekly();
    let one = off.change(id, &berlin()).unwrap();
    one.set_status(Status::Cancelled);
    assert!(!is_same(&off, which) && is_same(&off, None));
    let mut out = weekly();
    assert!(out.leave_out(id, &berlin()));
    assert!(!is_same(&out, which));
}

#[test]
fn a_mail_follows_only_a_known_outcome() {
    let lena = || vec![LENA.parse().unwrap()];
    let by_server = |not_reached| Written::Done(Told::ByServer { not_reached });
    for (written, expected) in [
        (Written::Done(Told::Nobody), AfterCalendar::Nothing),
        (by_server(vec![]), AfterCalendar::Nothing),
        (by_server(lena()), AfterCalendar::MailOnly(lena())),
        (Written::Done(Told::ByMail), AfterCalendar::MailAll),
        (Written::Done(Told::Unknown), AfterCalendar::Ask),
        (Written::Refused, AfterCalendar::MailWithoutEntry),
        (Written::Unknown, AfterCalendar::LookAgain),
    ] {
        assert_eq!(after_calendar(written.clone()), expected, "{written:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Whatever a stranger wrote into the invitation, one mail goes to the one organiser, and the text keeps its shape.
    #[test]
    fn no_title_name_or_note_breaks_out(title in "\\PC*|[\\r\\n\\t -~]*", name in "\\PC{0,40}|[\\r\\n -~]{0,40}", note in "\\PC*|[\\r\\n -~]*") {
        let mut series = meeting();
        let event = series.master_mut().unwrap();
        event.set_summary(&title);
        event.set_organizer(Some(&Organizer::new(address(ALEX), &name)));
        let mail = answered(&series, Answer::Declined, |it| { it.note = &note;  }).unwrap();
        prop_assert_eq!(to(&mail), vec![ALEX]);
        prop_assert!(mail.text.starts_with("Lena Fischer declined.\n\n"));
        let last = mail.text.trim_end().lines().last().unwrap();
        prop_assert_eq!(last, "When: Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)");
        let is_answered = matches!(judged(&mail, ALEX, Some(&series)), Verdict::Answered { .. });
        prop_assert!(is_answered);
    }
}
