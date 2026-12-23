//! Invitations, answers and cancellations: what each does to the calendar, and when it is ignored.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, berlin, calendar, times};
use my_mail_ical::{
    Address, Answer, Attendee, Calendar, CalendarTime, Event, Ignored, InstanceId, Message, Method,
    Organizer, Parties, Rule, SentBy, Series, ShowAs, Status, Trigger, Update, Verdict,
};

const MARA: &str = "mara@example.com";
const JONAS: &str = "jonas@example.com";
const SAM: &str = "sam@example.com";
const NOW: &str = "2026-12-10T08:00:00Z";
const LATER: &str = "2026-12-11T08:00:00Z";

fn mailbox(address: &str) -> Address {
    Address::mailbox(address)
}

fn local(text: &str) -> CalendarTime {
    CalendarTime::parse(text, Some("Europe/Berlin")).unwrap()
}

/// Mara's weekly meeting with Jonas and Sam, as she has it.
fn meeting() -> Series {
    let mut event = Event::new(
        "m1",
        &local("20261215T130000"),
        &local("20261215T140000"),
        at("2026-12-01T08:00:00Z"),
    );
    event.set_summary("Review");
    event.set_rule(Some(&Rule::parse("FREQ=WEEKLY;COUNT=4").unwrap()));
    event.set_organizer(Some(&Organizer::new(mailbox(MARA), "Mara")));
    event.set_attendees(&[
        Attendee::new(mailbox(JONAS), "Jonas"),
        Attendee::new(mailbox(SAM), "Sam"),
    ]);
    event.set_reminders(&[Trigger::minutes_before(5)]);
    Series::new(event)
}

fn message(calendar: &Calendar) -> Message {
    Message::read(calendar.to_text().as_bytes())
        .unwrap()
        .unwrap()
}

/// What `me` makes of a message from `from`, having `held`.
fn judge(calendar: &Calendar, me: &str, from: &str, held: Option<&Series>) -> Verdict {
    let message = message(calendar);
    let me = [mailbox(me)];
    let from = mailbox(from);
    let parties = Parties {
        me: &me,
        from: &from,
        zone: &berlin(),
    };
    let mut verdicts: Vec<Verdict> = message
        .judge(parties, |uid| {
            held.filter(|held| held.uid() == uid).cloned()
        })
        .collect();
    assert_eq!(verdicts.len(), 1);
    verdicts.remove(0)
}

fn updated(verdict: Verdict) -> Update {
    match verdict {
        Verdict::Update(update) => *update,
        other => panic!("{other:?}"),
    }
}

/// The meeting as Jonas has it after the invitation, with what is his own.
fn at_jonas() -> Series {
    let request = meeting().to_request(at(NOW));
    let update = updated(judge(&request, JONAS, MARA, None));
    assert!(update.is_new && update.asks);
    assert_eq!(update.sent_by, SentBy::Themselves);
    let mut series = update.series;
    let event = series.master_mut().unwrap();
    assert!(event.alarms().is_empty(), "her reminder is not his");
    event.set_reminders(&[Trigger::minutes_before(30)]);
    event.set_categories(&["Work"]);
    event.set_show_as(ShowAs::Tentative);
    assert!(event.set_answer(&mailbox(JONAS), Answer::Accepted));
    series
}

fn occurrence(day: &str) -> InstanceId {
    meeting()
        .id_of(&local(&format!("202612{day}T130000")), &berlin())
        .unwrap()
}

fn answer_of(event: &Event, who: &str) -> Answer {
    let people = event.attendees();
    people
        .iter()
        .find(|person| person.address.is_same(&mailbox(who)))
        .unwrap()
        .answer
}

#[test]
fn a_change_keeps_what_is_the_users_own() {
    let held = at_jonas();
    let mut hers = meeting();
    hers.master_mut().unwrap().set_location("Room 4");
    hers.master_mut().unwrap().touch(at(LATER), false);
    let update = updated(judge(&hers.to_request(at(LATER)), JONAS, MARA, Some(&held)));
    assert!(!update.is_new && !update.asks);
    let differences = update.differences;
    assert!(differences.place && !differences.time && !differences.people && !differences.summary);
    let event = update.series.master().unwrap();
    assert_eq!(event.location(), "Room 4");
    assert_eq!(
        (event.categories(), event.alarms().len()),
        (vec!["Work".to_owned()], 1)
    );
    assert_eq!(event.show_as(), ShowAs::Tentative);
    assert_eq!(answer_of(event, JONAS), Answer::Accepted);
    // Twice is once.
    let twice = judge(
        &hers.to_request(at(LATER)),
        JONAS,
        MARA,
        Some(&update.series),
    );
    assert_eq!(twice, Verdict::Ignore(Ignored::Known));
}

#[test]
fn another_time_asks_again() {
    let held = at_jonas();
    let mut hers = meeting();
    hers.move_to(
        &local("20261216T090000"),
        &local("20261216T100000"),
        &berlin(),
    );
    hers.master_mut().unwrap().touch(at(LATER), true);
    let update = updated(judge(&hers.to_request(at(LATER)), JONAS, MARA, Some(&held)));
    assert!(update.differences.time && update.asks);
    assert_eq!(
        answer_of(update.series.master().unwrap(), JONAS),
        Answer::NeedsAction
    );
    // The first invitation arrives after it.
    let late = judge(
        &meeting().to_request(at(NOW)),
        JONAS,
        MARA,
        Some(&update.series),
    );
    assert_eq!(late, Verdict::Ignore(Ignored::Older));
}

#[test]
fn one_occurrence_is_changed() {
    let held = at_jonas();
    let mut hers = meeting();
    let event = hers.change(occurrence("22"), &berlin()).unwrap();
    event.set_time(&local("20261222T150000"), &local("20261222T160000"));
    event.touch(at(LATER), true);
    // Only this one is sent, as Google and Outlook do.
    let mut request = hers.to_request(at(LATER)).to_text();
    let master = request.find("BEGIN:VEVENT").unwrap();
    let change = request.rfind("BEGIN:VEVENT").unwrap();
    request.replace_range(master..change, "");
    let request = Calendar::read(request.as_bytes()).unwrap();
    assert!(request.series[0].master().is_none());

    let update = updated(judge(&request, JONAS, MARA, Some(&held)));
    assert!(update.differences.time);
    assert_eq!(
        times(&update.series, "2026-12-01", "2027-02-01"),
        [
            "12-15 13:00-14:00",
            "12-22 15:00-16:00",
            "12-29 13:00-14:00",
            "01-05 13:00-14:00"
        ]
    );
    assert_eq!(
        update.series.changed()[0].alarms().len(),
        1,
        "his reminder is there too"
    );
    assert_eq!(
        answer_of(&update.series.changed()[0], JONAS),
        Answer::NeedsAction
    );
    assert_eq!(
        judge(&request, JONAS, MARA, Some(&update.series)),
        Verdict::Ignore(Ignored::Known)
    );
    // Somebody who has nothing of the series gets this one.
    let alone = updated(judge(&request, JONAS, MARA, None));
    assert_eq!(
        times(&alone.series, "2026-12-01", "2027-02-01"),
        ["12-22 15:00-16:00"]
    );
}

#[test]
fn who_sent_it_is_said() {
    let held = at_jonas();
    let mut hers = meeting();
    hers.master_mut().unwrap().set_location("Room 5");
    let request = hers.to_request(at(LATER));
    let sent_by =
        |request: &Calendar, from: &str, held| updated(judge(request, JONAS, from, held)).sent_by;
    assert_eq!(
        sent_by(&request, SAM, None),
        SentBy::SomebodyElse,
        "forwarded"
    );
    assert_eq!(sent_by(&request, SAM, Some(&held)), SentBy::SomebodyElse);
    assert_eq!(
        sent_by(&request, "MARA@example.com", Some(&held)),
        SentBy::Themselves
    );

    // Somebody who says that they act for her is not believed, also not when the event says the same: only when she said it.
    let mut organizer = Organizer::new(mailbox(MARA), "Mara");
    organizer.sent_by = Some(mailbox(SAM));
    hers.master_mut().unwrap().set_organizer(Some(&organizer));
    let by_sam = hers.to_request(at(LATER));
    assert_eq!(sent_by(&by_sam, SAM, Some(&held)), SentBy::SomebodyElse);
    let mut known = held.clone();
    known.master_mut().unwrap().set_organizer(Some(&organizer));
    assert_eq!(sent_by(&by_sam, SAM, Some(&known)), SentBy::SomebodyElse);
}

#[test]
fn another_organiser_changes_nothing() {
    let held = at_jonas();
    let mut theirs = meeting();
    theirs
        .master_mut()
        .unwrap()
        .set_organizer(Some(&Organizer::new(mailbox(SAM), "Mara")));
    for _ in 0..9 {
        theirs.master_mut().unwrap().touch(at(LATER), true);
    }
    let not_theirs = Verdict::Ignore(Ignored::NotTheOrganizer);
    assert_eq!(
        judge(&theirs.to_request(at(LATER)), JONAS, SAM, Some(&held)),
        not_theirs
    );
    let cancel = theirs
        .to_cancellation(None, &[], "", at(LATER), &berlin())
        .unwrap();
    assert_eq!(judge(&cancel, JONAS, SAM, Some(&held)), not_theirs);
    // Without an organiser only who the mail is from can say.
    let text = theirs
        .to_cancellation(None, &[], "", at(LATER), &berlin())
        .unwrap()
        .to_text();
    let lines: Vec<&str> = text
        .split("\r\n")
        .filter(|line| !line.starts_with("ORGANIZER"))
        .collect();
    let nobody = Calendar::read(lines.join("\r\n").as_bytes()).unwrap();
    assert_eq!(judge(&nobody, JONAS, SAM, Some(&held)), not_theirs);
    assert!(matches!(
        judge(&nobody, JONAS, MARA, Some(&held)),
        Verdict::Update(_)
    ));
    // Nobody can invite Mara to her own meeting, or cancel it for her.
    let own = Verdict::Ignore(Ignored::Own);
    assert_eq!(
        judge(
            &meeting().to_request(at(LATER)),
            MARA,
            MARA,
            Some(&meeting())
        ),
        own
    );
    assert_eq!(
        judge(&meeting().to_request(at(LATER)), MARA, SAM, None),
        own
    );
    let cancel = meeting()
        .to_cancellation(None, &[], "", at(LATER), &berlin())
        .unwrap();
    assert_eq!(judge(&cancel, MARA, SAM, Some(&meeting())), own);
    // An event of his own that has the same name.
    let mut own_event = meeting();
    own_event.master_mut().unwrap().set_organizer(None);
    assert_eq!(
        judge(
            &meeting().to_request(at(LATER)),
            JONAS,
            MARA,
            Some(&own_event)
        ),
        not_theirs
    );
}

#[test]
fn cancelled() {
    let held = at_jonas();
    let none = Verdict::Ignore(Ignored::NotInCalendar);
    let all = meeting()
        .to_cancellation(None, &[], "Ill", at(LATER), &berlin())
        .unwrap();
    assert_eq!(all.method(), Some("CANCEL"));
    let update = updated(judge(&all, JONAS, MARA, Some(&held)));
    let event = update.series.master().unwrap();
    assert_eq!(
        (event.status(), event.comment()),
        (Status::Cancelled, "Ill".to_owned())
    );
    assert!(update.differences.status && !update.asks);
    assert_eq!(event.summary(), "Review");
    assert_eq!(
        judge(&all, JONAS, MARA, Some(&update.series)),
        Verdict::Ignore(Ignored::Known)
    );
    assert_eq!(judge(&all, JONAS, MARA, None), none);
    // The invitation comes after its cancellation.
    let late = judge(
        &meeting().to_request(at(NOW)),
        JONAS,
        MARA,
        Some(&update.series),
    );
    assert_eq!(late, Verdict::Ignore(Ignored::Older));

    let one = meeting()
        .to_cancellation(Some(occurrence("22")), &[], "", at(LATER), &berlin())
        .unwrap();
    let update = updated(judge(&one, JONAS, MARA, Some(&held)));
    assert_eq!(update.series.master().unwrap().status(), Status::Confirmed);
    assert_eq!(update.series.changed()[0].status(), Status::Cancelled);
    let kept = times(&update.series, "2026-12-01", "2027-02-01");
    assert_eq!(kept.len(), 4, "it is shown as cancelled");

    let later = one
        .to_text()
        .replace("RECURRENCE-ID;", "RECURRENCE-ID;RANGE=THISANDFUTURE;");
    let later = Calendar::read(later.as_bytes()).unwrap();
    let update = updated(judge(&later, JONAS, MARA, Some(&held)));
    let expansion = update
        .series
        .expand(&common::window("2026-12-01", "2027-02-01"));
    let states: Vec<Status> = expansion
        .instances
        .iter()
        .map(|one| update.series.event_of(one.source).unwrap().status())
        .collect();
    assert_eq!(
        states,
        [
            Status::Confirmed,
            Status::Cancelled,
            Status::Cancelled,
            Status::Cancelled
        ]
    );

    let gone = meeting().to_cancellation(
        Some(InstanceId::Moment(at(NOW))),
        &[],
        "",
        at(LATER),
        &berlin(),
    );
    assert!(gone.is_none());
}

#[test]
fn uninvited() {
    let text = meeting()
        .to_cancellation(None, &[mailbox(JONAS)], "", at(LATER), &berlin())
        .unwrap();
    let event = text.series[0].master().unwrap();
    assert_eq!(event.attendees().len(), 1);
    assert_ne!(event.status(), Status::Cancelled, "the others still meet");
    let update = updated(judge(&text, JONAS, MARA, Some(&at_jonas())));
    assert_eq!(
        update.series.master().unwrap().status(),
        Status::Cancelled,
        "for him it is over"
    );
}

#[test]
fn answers() {
    let hers = meeting();
    let theirs = at_jonas();
    let me = mailbox(JONAS);
    let reply = theirs
        .to_answer(None, &me, Answer::Accepted, "See you", at(NOW), &berlin())
        .unwrap();
    assert_eq!(reply.method(), Some("REPLY"));
    let sent = reply.series[0].master().unwrap();
    assert_eq!(
        sent.attendees().len(),
        1,
        "it says nothing about the others"
    );
    assert!(sent.alarms().is_empty() && sent.categories().is_empty());

    let Verdict::Answered { answers, series } = judge(&reply, MARA, JONAS, Some(&hers)) else {
        panic!();
    };
    let answer = &answers[0];
    assert_eq!(
        (answer.who.answer, answer.comment.as_str()),
        (Answer::Accepted, "See you")
    );
    assert_eq!(
        (answer.sent_by, answer.is_uninvited, answer.occurrence),
        (SentBy::Themselves, false, None)
    );
    let event = series.master().unwrap();
    assert_eq!(
        (answer_of(event, JONAS), answer_of(event, SAM)),
        (Answer::Accepted, Answer::NeedsAction)
    );
    assert_eq!(
        event.stamp(),
        hers.master().unwrap().stamp(),
        "the meeting is not another one for it"
    );

    // An earlier answer that comes later, and the same one twice.
    let earlier = theirs
        .to_answer(
            None,
            &me,
            Answer::Declined,
            "",
            at("2026-12-09T08:00:00Z"),
            &berlin(),
        )
        .unwrap();
    assert_eq!(
        judge(&earlier, MARA, JONAS, Some(&series)),
        Verdict::Ignore(Ignored::Older)
    );
    assert_eq!(
        judge(&reply, MARA, JONAS, Some(&series)),
        Verdict::Ignore(Ignored::Known)
    );
    let later = theirs
        .to_answer(None, &me, Answer::Declined, "", at(LATER), &berlin())
        .unwrap();
    let Verdict::Answered { series, .. } = judge(&later, MARA, JONAS, Some(&series)) else {
        panic!();
    };
    assert_eq!(answer_of(series.master().unwrap(), JONAS), Answer::Declined);
    assert!(
        !series.to_request(at(LATER)).to_text().contains("X-MY-MAIL"),
        "that is hers alone"
    );

    // To a version that is over.
    let mut moved = meeting();
    moved.master_mut().unwrap().touch(at(LATER), true);
    assert_eq!(
        judge(&later, MARA, JONAS, Some(&moved)),
        Verdict::Ignore(Ignored::Older)
    );
    // To somebody who does not organise it.
    assert_eq!(
        judge(&later, SAM, JONAS, Some(&hers)),
        Verdict::Ignore(Ignored::NotTheOrganizer)
    );
    assert_eq!(
        judge(&later, MARA, JONAS, None),
        Verdict::Ignore(Ignored::NotInCalendar)
    );
    // In somebody's name.
    let Verdict::Answered { answers, .. } = judge(&later, MARA, SAM, Some(&hers)) else {
        panic!();
    };
    let answer = &answers[0];
    assert_eq!(answer.sent_by, SentBy::SomebodyElse);
    assert!(
        theirs
            .to_answer(
                None,
                &mailbox("nobody@example.com"),
                Answer::Accepted,
                "",
                at(NOW),
                &berlin()
            )
            .is_none()
    );
}

#[test]
fn an_answer_for_one_occurrence_and_one_from_somebody_new() {
    let hers = meeting();
    let id = occurrence("22");
    let reply = at_jonas()
        .to_answer(
            Some(id),
            &mailbox(JONAS),
            Answer::Declined,
            "",
            at(NOW),
            &berlin(),
        )
        .unwrap();
    let Verdict::Answered { answers, series } = judge(&reply, MARA, JONAS, Some(&hers)) else {
        panic!();
    };
    let answer = &answers[0];
    assert_eq!(answer.occurrence, Some(id));
    assert_eq!(
        answer_of(series.master().unwrap(), JONAS),
        Answer::NeedsAction
    );
    assert_eq!(answer_of(&series.changed()[0], JONAS), Answer::Declined);

    let text = reply.to_text().replace(JONAS, "nina@example.com");
    let reply = Calendar::read(text.as_bytes()).unwrap();
    let Verdict::Answered { answers, series } =
        judge(&reply, MARA, "nina@example.com", Some(&hers))
    else {
        panic!();
    };
    let answer = &answers[0];
    assert!(answer.is_uninvited);
    assert_eq!(series.changed()[0].attendees().len(), 3);
}

#[test]
fn another_time_is_proposed() {
    let hers = meeting();
    let id = Some(occurrence("22"));
    let (start, end) = (local("20261222T160000"), local("20261222T170000"));
    let me = mailbox(JONAS);
    let proposal = at_jonas()
        .to_proposal(id, &me, (&start, &end), "Dentist", at(NOW), &berlin())
        .unwrap();
    assert_eq!(proposal.method(), Some("COUNTER"));
    let Verdict::Proposed {
        by,
        start: from,
        end: until,
    } = judge(&proposal, MARA, JONAS, Some(&hers))
    else {
        panic!();
    };
    assert_eq!((from, until, by.occurrence), (start, end, id));
    assert_eq!(by.comment, "Dentist");
    let no = hers
        .to_declined_proposal(id, &me, "Sorry", at(LATER), &berlin())
        .unwrap();
    let verdict = judge(&no, JONAS, MARA, Some(&at_jonas()));
    assert_eq!(
        verdict,
        Verdict::ProposalDeclined {
            claims: Vec::new(),
            comment: "Sorry".to_owned(),
            sent_by: SentBy::Themselves
        }
    );
}

#[test]
fn the_invitation_is_asked_for_again() {
    let ask = at_jonas()
        .to_refresh(None, &mailbox(JONAS), at(NOW), &berlin())
        .unwrap();
    assert_eq!(ask.method(), Some(Method::Refresh.name()));
    let Verdict::AskedAgain(who) = judge(&ask, MARA, JONAS, Some(&meeting())) else {
        panic!();
    };
    assert!(who.who.address.is_same(&mailbox(JONAS)) && !who.is_uninvited);
}

#[test]
fn an_occurrence_is_added() {
    let request = meeting().to_request(at(LATER)).to_text();
    let add = request
        .replace("METHOD:REQUEST", "METHOD:ADD")
        .replace("20261215T", "20261217T")
        .replace("RRULE:FREQ=WEEKLY;COUNT=4\r\n", "");
    let add = Calendar::read(add.as_bytes()).unwrap();
    let update = updated(judge(&add, JONAS, MARA, Some(&at_jonas())));
    assert_eq!(
        times(&update.series, "2026-12-01", "2027-02-01"),
        [
            "12-15 13:00-14:00",
            "12-17 13:00-14:00",
            "12-22 13:00-14:00",
            "12-29 13:00-14:00",
            "01-05 13:00-14:00"
        ]
    );
    assert_eq!(
        judge(&add, JONAS, MARA, Some(&update.series)),
        Verdict::Ignore(Ignored::Known)
    );
}

#[test]
fn what_lacks_something() {
    let judge = |lines: &str, method: &str| {
        let text = format!(
            "BEGIN:VCALENDAR\nMETHOD:{method}\nBEGIN:VEVENT\n{lines}\nEND:VEVENT\nEND:VCALENDAR"
        );
        judge(
            &Calendar::read(text.as_bytes()).unwrap(),
            JONAS,
            MARA,
            Some(&at_jonas()),
        )
    };
    let incomplete = Verdict::Ignore(Ignored::Incomplete);
    assert_eq!(judge("SUMMARY:x", "REQUEST"), incomplete);
    assert_eq!(
        judge("UID:m1\nORGANIZER:mailto:mara@example.com", "REQUEST"),
        incomplete
    );
    assert_eq!(
        judge("UID:m1", "REPLY"),
        Verdict::Ignore(Ignored::NotTheOrganizer)
    );
    assert!(
        Message::read(b"BEGIN:VCALENDAR\nMETHOD:X-OTHER\nEND:VCALENDAR")
            .unwrap()
            .is_none()
    );
    let plain = Message::read(b"BEGIN:VCALENDAR\nEND:VCALENDAR")
        .unwrap()
        .unwrap();
    assert_eq!(plain.method, Method::Publish);
}

/// Every message of RFC 5546, to everybody in it, with and without the one it is about: nothing is only half understood.
#[test]
fn every_message_of_the_standard() {
    let messages: Vec<Message> = common::files("rfc")
        .iter()
        .filter(|(name, _)| name.starts_with("rfc5546"))
        .map(|(_, bytes)| Message::read(bytes).unwrap().unwrap())
        .collect();
    let all: Vec<&Series> = messages
        .iter()
        .flat_map(|message| &message.calendar.series)
        .collect();
    let mut updates = 0;
    for message in &messages {
        for series in &message.calendar.series {
            let organizer = series
                .any()
                .and_then(Event::organizer)
                .map(|one| one.address);
            let from = match (message.method, organizer) {
                (Method::Reply | Method::Counter | Method::Refresh, _) | (_, None) => series
                    .any()
                    .unwrap()
                    .attendees()
                    .first()
                    .map(|one| one.address.clone()),
                (_, organizer) => organizer,
            };
            let Some(from) = from else { continue };
            let me = [mailbox("b@example.com")];
            let parties = Parties {
                me: &me,
                from: &from,
                zone: &berlin(),
            };
            let holds = [None]
                .into_iter()
                .chain(all.iter().map(|held| Some((*held).clone())));
            for held in holds {
                for verdict in
                    message.judge(parties, |uid| held.clone().filter(|held| held.uid() == uid))
                {
                    if let Verdict::Update(update) = &verdict {
                        updates += 1;
                        let text = update.series.to_calendar().to_text();
                        assert_eq!(Calendar::read(text.as_bytes()).unwrap().to_text(), text);
                    }
                    if held.is_none() && message.method == Method::Request {
                        // In a few of them B is the one who invites.
                        let is_understood =
                            matches!(verdict, Verdict::Update(_) | Verdict::Ignore(Ignored::Own));
                        assert!(is_understood, "{verdict:?}");
                    }
                }
            }
        }
    }
    assert!(updates > 40, "{updates}");
}

#[test]
fn an_invitation_by_google_is_answered() {
    let request = calendar("clients/google-invitation.ics");
    let update = updated(judge(&request, JONAS, MARA, None));
    assert!(update.asks);
    let reply = update
        .series
        .to_answer(
            None,
            &mailbox(JONAS),
            Answer::Tentative,
            "",
            at(NOW),
            &berlin(),
        )
        .unwrap();
    let text = reply.to_text();
    for part in [
        "METHOD:REPLY",
        "PARTSTAT=TENTATIVE",
        "SEQUENCE:0",
        "UID:7kukuqrfedlm2f9tsample0001@example.com",
        "ORGANIZER;CN=Mara Weber:mailto:mara@example.com",
        "DTSTAMP:20261210T080000Z",
    ] {
        assert!(text.contains(part), "{part}");
    }
    assert!(!text.contains("VALARM") && !text.contains("room4"));
}
