//! Invitations, answers and cancellations: what each does to the calendar, and when it is ignored.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{at, berlin, calendar, times};
use my_mail_ical::{
    Address, Answer, Attendee, Calendar, CalendarTime, Event, Ignored, InMail, InstanceId, Message,
    Method, Organizer, Parties, Rule, SentBy, Series, ShowAs, Status, Trigger, Unlike, Update,
    Verdict,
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
fn an_older_whole_brings_no_single_one_back() {
    // She moves the 22nd, and then the series: the 22nd has another time to be known by. The two mails arrive the other way round.
    let mut hers = meeting();
    let one = hers.change(occurrence("22"), &berlin()).unwrap();
    one.set_time(&local("20261223T080000"), &local("20261223T090000"));
    one.touch(at(NOW), true);
    let first = hers.to_request(at(NOW));
    hers.move_to(
        &local("20261215T090000"),
        &local("20261215T100000"),
        &berlin(),
    );
    hers.master_mut().unwrap().touch(at(LATER), true);
    let second = hers.to_request(at(LATER));
    let update = updated(judge(&second, JONAS, MARA, Some(&at_jonas())));
    let all = |series: &Series| times(series, "2026-12-01", "2027-02-01");
    assert_eq!(all(&update.series), all(&hers));
    assert_eq!(
        judge(&first, JONAS, MARA, Some(&update.series)),
        Verdict::Ignore(Ignored::Older)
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
        .to_proposal(
            id,
            &me,
            Answer::Tentative,
            (&start, &end),
            "Dentist",
            at(NOW),
            &berlin(),
        )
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

#[test]
fn another_time_goes_with_a_maybe_or_a_no() {
    let (start, end) = (local("20261222T160000"), local("20261222T170000"));
    let propose = |answer| {
        let id = Some(occurrence("22"));
        let me = mailbox(JONAS);
        at_jonas().to_proposal(id, &me, answer, (&start, &end), "", at(NOW), &berlin())
    };
    for answer in [Answer::Tentative, Answer::Declined] {
        let Verdict::Proposed { by, .. } =
            judge(&propose(answer).unwrap(), MARA, JONAS, Some(&meeting()))
        else {
            panic!();
        };
        assert_eq!(by.who.answer, answer);
    }
    for answer in [Answer::Accepted, Answer::NeedsAction, Answer::Delegated] {
        assert_eq!(propose(answer), None, "{answer:?}");
    }
}

#[test]
fn who_is_not_named_can_answer_and_the_organiser_decides() {
    const NINA: &str = "nina@example.com";
    let request = meeting().to_request(at(NOW));
    let named = updated(judge(&request, JONAS, MARA, None));
    assert!(named.is_named);
    let mut held = updated(judge(&request, NINA, MARA, None));
    assert!(!held.is_named && !held.asks && held.is_new);

    let (nina, list) = (mailbox(NINA), mailbox("team@example.com"));
    let answer =
        |series: &Series| series.to_answer(None, &nina, Answer::Accepted, "", at(NOW), &berlin());
    assert_eq!(answer(&held.series), None);
    assert!(held.series.let_in(&[list], &nina, "Nina"));
    let reply = answer(&held.series).unwrap();
    assert_eq!(reply.series[0].master().unwrap().attendees().len(), 1);
    let Verdict::Answered { answers, .. } = judge(&reply, MARA, NINA, Some(&meeting())) else {
        panic!();
    };
    assert!(answers[0].is_uninvited && answers[0].sent_by == SentBy::Themselves);
    assert!(!judge(&reply, MARA, NINA, Some(&meeting())).is_trusted());

    // The change of a series that is about them.
    let changed = updated(judge(
        &meeting().to_request(at(LATER)),
        JONAS,
        MARA,
        Some(&at_jonas()),
    ));
    assert!(changed.is_named);
}

#[test]
fn nobody_is_let_in_twice() {
    let before = at_jonas();
    let jonas = mailbox(JONAS);
    for (mine, who) in [
        (vec![], jonas.clone()),
        (vec![jonas.clone()], mailbox("jonas@example.net")),
        (vec![mailbox(MARA)], mailbox("mara@example.net")),
    ] {
        let mut series = before.clone();
        assert!(!series.let_in(&mine, &who, "x"));
        assert_eq!(series, before);
    }
    // Invited to one occurrence, they answer for that one and not for all.
    let mut one = meeting();
    let event = one.change(occurrence("22"), &berlin()).unwrap();
    let mut people = event.attendees();
    people.push(Attendee::new(mailbox("nina@example.com"), "Nina"));
    event.set_attendees(&people);
    assert!(!one.let_in(&[], &mailbox("nina@example.com"), "Nina"));
}

#[test]
fn an_answer_from_another_address_says_whose_it_is() {
    let (jonas, other) = (mailbox(JONAS), mailbox("jonas@example.net"));
    let answer = |series: &Series| {
        series
            .to_answer(None, &jonas, Answer::Accepted, "", at(NOW), &berlin())
            .unwrap()
    };
    let sent_by = |calendar: &Calendar| {
        calendar.series[0].master().unwrap().attendees()[0]
            .sent_by
            .clone()
    };
    let mut reply = answer(&at_jonas());
    reply.set_answer_sent_by(&jonas);
    assert_eq!(sent_by(&reply), None, "they send it themselves");
    reply.set_answer_sent_by(&other);
    assert_eq!(sent_by(&reply), Some(other.clone()));
    let Verdict::Answered { answers, .. } =
        judge(&reply, MARA, "jonas@example.net", Some(&meeting()))
    else {
        panic!();
    };
    assert!(answers[0].who.address.is_same(&jonas));

    // What somebody else once sent for them is not in their own next answer.
    let mut held = at_jonas();
    let event = held.master_mut().unwrap();
    let mut people = event.attendees();
    for person in &mut people {
        person.sent_by = Some(other.clone());
    }
    event.set_attendees(&people);
    assert_eq!(sent_by(&answer(&held)), None);

    // An invitation speaks for the organiser.
    let mut request = meeting().to_request(at(NOW));
    let before = request.clone();
    request.set_answer_sent_by(&other);
    assert_eq!(request, before);
}

#[test]
fn an_organiser_can_take_no_other_time() {
    let says = |line: &str| {
        let text = format!(
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261215T090000Z\r\n{line}END:VEVENT\r\n\
             END:VCALENDAR\r\n"
        );
        let calendar = Calendar::read(text.as_bytes()).unwrap();
        calendar.series[0].master().unwrap().takes_proposals()
    };
    assert!(says(""));
    assert!(says("X-MICROSOFT-DISALLOW-COUNTER:FALSE\r\n"));
    assert!(!says("X-MICROSOFT-DISALLOW-COUNTER:TRUE\r\n"));
    assert!(!says("x-microsoft-disallow-counter: true\r\n"));
}

/// What a mail with these parts has.
fn in_mail(parts: &[(&str, &str)]) -> InMail {
    Message::of_mail(
        parts
            .iter()
            .map(|(method, text)| (*method, text.as_bytes())),
    )
}

#[test]
fn a_mail_has_one_message_or_files() {
    let request = meeting().to_request(at(NOW)).to_text();
    let one = InMail::One(Box::new(message(&meeting().to_request(at(NOW)))));
    assert_eq!(in_mail(&[]), InMail::Nothing);
    assert_eq!(in_mail(&[("REQUEST", &request)]), one);
    assert_eq!(in_mail(&[(" request ", &request)]), one);
    // The same as a version of the text and as a file, which says a little more.
    let file = request.replace("SUMMARY:Review", "SUMMARY:Review\r\nX-FILE:1");
    assert_ne!(file, request);
    assert_eq!(in_mail(&[("REQUEST", &request), ("REQUEST", &file)]), one);
    // What is no message does not hide the one there is.
    let broken = ("REQUEST", "BEGIN:VCAL");
    assert_eq!(in_mail(&[broken, ("REQUEST", &request)]), one);

    let without = request.replace("METHOD:REQUEST\r\n", "");
    let published = request.replace("METHOD:REQUEST", "METHOD:PUBLISH");
    let task = request.replace("VEVENT", "VTODO");
    for (method, text) in [
        ("CANCEL", &request),
        ("", &request),
        ("SOMETHING", &request),
        ("REQUEST", &without),
        ("PUBLISH", &published),
        ("REQUEST", &task),
        ("REQUEST", &String::new()),
    ] {
        assert_eq!(in_mail(&[(method, text)]), InMail::Nothing, "{method}");
    }
}

#[test]
fn a_mail_with_different_messages_has_none_to_show() {
    let request = meeting().to_request(at(NOW)).to_text();
    let part = ("REQUEST", request.as_str());
    let other = request.replace("UID:m1", "UID:m2");
    let later = meeting().to_request(at(LATER)).to_text();
    let numbered = request.replace("SEQUENCE:0", "SEQUENCE:1");
    assert_ne!(numbered, request);
    for text in [&other, &later, &numbered] {
        assert_eq!(in_mail(&[part, ("REQUEST", text)]), InMail::Several(2));
    }
    let cancelled = request.replace("METHOD:REQUEST", "METHOD:CANCEL");
    assert_eq!(in_mail(&[part, ("CANCEL", &cancelled)]), InMail::Several(2));
    // Each is counted once, however often it is there.
    let all = [part, ("REQUEST", other.as_str()), part, ("REQUEST", &later)];
    assert_eq!(in_mail(&all), InMail::Several(3));
    // Two in one file.
    let (start, end) = ("BEGIN:VEVENT", "END:VEVENT\r\n");
    let from = request.find(start).unwrap();
    let to = request.find(end).unwrap() + end.len();
    let second = request[from..to].replace("UID:m1", "UID:m2");
    let both = format!("{}{second}{}", &request[..to], &request[to..]);
    assert_eq!(in_mail(&[("REQUEST", &both)]), InMail::Several(2));
    assert_eq!(in_mail(&[("REQUEST", &both), part]), InMail::Several(2));
}

#[test]
fn one_occurrence_is_sent_without_the_series() {
    let id = occurrence("22");
    let request = meeting().to_request_for(id, at(LATER), &berlin()).unwrap();
    let [series] = request.series.as_slice() else {
        panic!("{request:?}");
    };
    assert!(series.master().is_none());
    let event = &series.changed()[0];
    assert_eq!(event.start(), Some(local("20261222T130000")));
    assert_eq!(event.attendees().len(), 2);
    assert!(!event.repeats().is_series() && event.alarms().is_empty());
    // Somebody who was invited to nothing else has only that.
    let update = updated(judge(&request, SAM, MARA, None));
    assert!(update.is_new && update.asks);
    let never = meeting().id_of(&local("20270622T130000"), &berlin());
    let none = meeting().to_request_for(never.unwrap(), at(LATER), &berlin());
    assert_eq!(none, None);
}

#[test]
fn everybody_but_the_organiser_is_asked_again() {
    let mut series = meeting();
    let event = series.master_mut().unwrap();
    let mut people = event.attendees();
    people.push(Attendee::new(mailbox(MARA), "Mara"));
    event.set_attendees(&people);
    for who in [MARA, JONAS] {
        assert!(event.set_answer(&mailbox(who), Answer::Accepted));
    }
    assert!(!event.attendees()[0].asks);
    event.ask_again();
    assert_eq!(answer_of(event, MARA), Answer::Accepted);
    assert_eq!(answer_of(event, JONAS), Answer::NeedsAction);
    assert_eq!(answer_of(event, SAM), Answer::NeedsAction);
    assert!(event.attendees()[..2].iter().all(|person| person.asks));
}

#[test]
fn one_that_only_takes_longer_has_another_time() {
    let mut hers = meeting();
    let change = hers.change(occurrence("22"), &berlin()).unwrap();
    change.set_time(&local("20261222T130000"), &local("20261222T150000"));
    change.touch(at(LATER), true);
    let request = hers
        .to_request_for(occurrence("22"), at(LATER), &berlin())
        .unwrap();
    let update = updated(judge(&request, JONAS, MARA, Some(&at_jonas())));
    assert!(update.differences.time);
    // Another place alone is no other time.
    let mut hers = meeting();
    let change = hers.change(occurrence("22"), &berlin()).unwrap();
    change.set_location("Room 5");
    change.touch(at(LATER), true);
    let request = hers
        .to_request_for(occurrence("22"), at(LATER), &berlin())
        .unwrap();
    let update = updated(judge(&request, JONAS, MARA, Some(&at_jonas())));
    assert!(update.differences.place && !update.differences.time);
}

/// A meeting of Mara's as a calendar server and other programs leave it, with much that is hers alone.
fn with_secrets() -> Series {
    let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//secret-program//EN\r\nX-WR-CALNAME:secret-calendar\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Elsewhere\r\nCOMMENT:secret-zone\r\nX-NOTE:secret-zone-note\r\nBEGIN:STANDARD\r\n\
        DTSTART:19700101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0100\r\nTZNAME;X-A=secret-name:EL\r\n\
        X-NOTE:secret-part\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
        BEGIN:VEVENT\r\nUID:s1\r\nDTSTAMP:20261201T080000Z\r\nSEQUENCE:3\r\n\
        DTSTART;TZID=Elsewhere;X-A=secret-start:20261215T130000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\n\
        SUMMARY;X-A=secret-summary:Review\r\nDESCRIPTION;ALTREP=\"file:///home/mara/secret-text.html\":Bring numbers\r\n\
        LOCATION:Room 4\r\nCLASS:CONFIDENTIAL\r\nTRANSP:TRANSPARENT\r\n\
        COMMENT:secret-comment\r\nCATEGORIES:secret-category\r\nCONTACT:secret-contact\r\nPRIORITY:1\r\nCOLOR:red\r\n\
        RELATED-TO:secret-other\r\nRESOURCES:secret-resource\r\nREQUEST-STATUS:3.7;secret-status\r\n\
        X-MICROSOFT-CDO-BUSYSTATUS:OOF\r\n\
        X-CALENDARSERVER-PRIVATE-COMMENT:secret-private\r\n\
        X-CALENDARSERVER-ATTENDEE-COMMENT;X-CALENDARSERVER-ATTENDEE-REF=\"mailto:sam@example.com\":secret-answer\r\n\
        X-SOMETHING-NEW:secret-new\r\nX-MY-MAIL-PROVED:secret-proved\r\n\
        ORGANIZER;CN=Mara;SCHEDULE-STATUS=1.1;X-A=secret-organizer:mailto:mara@example.com\r\n\
        ATTENDEE;CN=Jonas;PARTSTAT=ACCEPTED;X-RESPONSE-COMMENT=secret-response;X-MY-MAIL-ANSWERED=secret-when;\
        X-CALENDARSERVER-DTSTAMP=secret-stamp;SCHEDULE-STATUS=2.0;DIR=\"ldap://secret-directory\":mailto:jonas@example.com\r\n\
        ATTENDEE;CN=Sam;MEMBER=\"mailto:secret-list@example.com\":mailto:sam@example.com\r\n\
        ATTACH;FILENAME=\"/home/mara/secret-folder/plan.pdf\";X-LOCAL=secret-path;MANAGED-ID=secret-id:https://example.com/plan.pdf\r\n\
        ATTACH;ENCODING=BASE64;VALUE=BINARY;FILENAME=\"C:\\Users\\secret-user\\note.txt\":aGk=\r\n\
        ATTACH:file:///home/mara/secret-file.pdf\r\nATTACH:cid:secret-part@example.com\r\n\
        ATTACH:https://mara:secret-password@example.com/a.pdf\r\n\
        URL:message:%3Csecret-mail@example.com%3E\r\n\
        CONFERENCE;VALUE=URI;LABEL=Join;X-A=secret-label:https://meet.example.com/abc\r\n\
        CONFERENCE;VALUE=URI:file:///secret-conference\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nDESCRIPTION:secret-alarm\r\nEND:VALARM\r\n\
        BEGIN:X-PART\r\nX-NOTE:secret-inside\r\nEND:X-PART\r\n\
        END:VEVENT\r\nEND:VCALENDAR\r\n";
    Calendar::read(text.as_bytes()).unwrap().series.remove(0)
}

/// The text of a calendar in whole lines.
fn unfolded(calendar: &Calendar) -> String {
    calendar.to_text().replace("\r\n ", "")
}

#[test]
fn guests_see_what_is_on_the_list_and_nothing_else() {
    let hers = with_secrets();
    assert!(unfolded(&hers.to_calendar()).contains("secret-answer"));
    let zone = berlin();
    let one = hers.id_of(
        &CalendarTime::parse("20261222T130000", Some("Elsewhere")).unwrap(),
        &zone,
    );
    let (now, jonas) = (at(LATER), mailbox(JONAS));
    let request = hers.to_request(now);
    let messages = [
        request.clone(),
        hers.to_request_for(one.unwrap(), now, &zone).unwrap(),
        hers.to_cancellation(None, &[], "Ill", now, &zone).unwrap(),
        hers.to_cancellation(one, std::slice::from_ref(&jonas), "", now, &zone)
            .unwrap(),
        hers.to_answer(None, &jonas, Answer::Declined, "No time", now, &zone)
            .unwrap(),
        hers.to_answer(one, &jonas, Answer::Accepted, "", now, &zone)
            .unwrap(),
        hers.to_refresh(None, &jonas, now, &zone).unwrap(),
        hers.to_declined_proposal(None, &jonas, "Only then", now, &zone)
            .unwrap(),
    ];
    for message in &messages {
        let text = unfolded(message);
        for line in text.lines() {
            assert!(!line.contains("secret"), "{:?}: {line}", message.method());
        }
        for own in ["VALARM", "X-PART", "SCHEDULE-", "BUSYSTATUS", "PRIORITY"] {
            assert!(!text.contains(own), "{:?}: {own}", message.method());
        }
        // The clock of a zone nobody else knows goes along.
        assert!(text.contains("TZNAME:EL"));
    }
    // What a comment says it says for this message.
    let comments = messages.each_ref().map(|message| {
        let text = unfolded(message);
        let mut lines = text.lines().map(str::to_owned);
        lines.find(|line| line.starts_with("COMMENT"))
    });
    assert_eq!(
        comments.map(Option::unwrap_or_default),
        [
            "",
            "",
            "COMMENT:Ill",
            "",
            "COMMENT:No time",
            "",
            "",
            "COMMENT:Only then"
        ]
    );
    // And what is on it is there.
    let text = unfolded(&request);
    for line in [
        "UID:s1",
        "SEQUENCE:3",
        "DTSTART;TZID=Elsewhere:20261215T130000",
        "DURATION:PT1H",
        "RRULE:FREQ=WEEKLY;COUNT=4",
        "SUMMARY:Review",
        "DESCRIPTION:Bring numbers",
        "LOCATION:Room 4",
        "CLASS:CONFIDENTIAL",
        "TRANSP:TRANSPARENT",
        "ORGANIZER;CN=Mara:mailto:mara@example.com",
        "ATTENDEE;CN=Jonas;PARTSTAT=ACCEPTED:mailto:jonas@example.com",
        "ATTENDEE;CN=Sam:mailto:sam@example.com",
        "ATTACH;FILENAME=plan.pdf:https://example.com/plan.pdf",
        "ATTACH;ENCODING=BASE64;VALUE=BINARY;FILENAME=note.txt:aGk=",
        "CONFERENCE;VALUE=URI;LABEL=Join:https://meet.example.com/abc",
    ] {
        assert!(text.lines().any(|there| there == line), "{line}\n{text}");
    }
    assert_eq!(text.matches("ATTACH").count(), 2, "{text}");
}

#[test]
fn links_that_can_be_followed_go_along() {
    for (line, goes) in [
        ("URL:https://example.com/a", true),
        ("URL:http://example.com/a", true),
        ("URL:file:///a", false),
        ("URL:/home/mara/a", false),
        ("CONFERENCE;VALUE=URI:tel:+49301234", true),
        ("CONFERENCE;VALUE=URI:sip:a@example.com", true),
        ("CONFERENCE;VALUE=URI:my-program:a", false),
        ("X-ZOOM-JOIN-URL:https://zoom.us/j/1", true),
        ("X-ZOOM-JOIN-URL:file:///a", false),
        ("STYLED-DESCRIPTION;VALUE=URI:file:///a.html", false),
        ("STYLED-DESCRIPTION;VALUE=URI:https://example.com/a", true),
        (
            "STYLED-DESCRIPTION;VALUE=TEXT;FMTTYPE=text/html:<b>a</b>",
            true,
        ),
        ("X-ALT-DESC;FMTTYPE=text/html:<b>a</b>", true),
        ("GEO:52.5;13.4", true),
        ("X-MICROSOFT-DISALLOW-COUNTER:TRUE", true),
    ] {
        let text = unfolded(&meeting().to_calendar());
        let text = text.replace("SUMMARY:Review", &format!("SUMMARY:Review\r\n{line}"));
        let series = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
        let sent = unfolded(&series.to_request(at(NOW)));
        assert_eq!(sent.lines().any(|there| there == line), goes, "{line}");
    }
}

#[test]
fn a_guest_sees_the_days_they_are_invited_to() {
    let zone = berlin();
    let mut hers = meeting();
    let (without_sam, with_nina) = (occurrence("22"), occurrence("29"));
    let event = hers.change(without_sam, &zone).unwrap();
    event.set_summary("Only Jonas");
    event.set_attendees(&[Attendee::new(mailbox(JONAS), "Jonas")]);
    let event = hers.change(with_nina, &zone).unwrap();
    let mut people = event.attendees();
    people.push(Attendee::new(mailbox("nina@example.com"), "Nina"));
    event.set_attendees(&people);

    let jonas = hers.seen_by(&mailbox(JONAS), &zone).unwrap();
    assert_eq!(jonas, hers);
    let sam = hers.seen_by(&mailbox(SAM), &zone).unwrap();
    assert!(sam.instance(without_sam, &zone).is_none());
    assert!(sam.instance(with_nina, &zone).is_some());
    let text = unfolded(&sam.to_request(at(NOW)));
    assert!(!text.contains("Only Jonas") && text.contains("EXDATE"));

    // A day that is not planned any more is nobody's, and is not sent to who is not in it.
    let mut fewer = hers.clone();
    let rule = Rule::parse("FREQ=WEEKLY;COUNT=1").unwrap();
    fewer.master_mut().unwrap().set_rule(Some(&rule));
    let sam = fewer.seen_by(&mailbox(SAM), &zone).unwrap();
    assert!(!unfolded(&sam.to_calendar()).contains("Only Jonas"));

    // Nor in a series of which nobody knows when it is.
    let text = hers.to_calendar().to_text();
    let start = "DTSTART;TZID=Europe/Berlin:20261215T130000";
    assert!(text.contains(start));
    let unread = text.replace(start, "DTSTART:nonsense");
    let unread = Calendar::read(unread.as_bytes()).unwrap().series.remove(0);
    assert!(unfolded(&unread.to_calendar()).contains("Only Jonas"));
    let sam = unread.seen_by(&mailbox(SAM), &zone).unwrap();
    assert!(!unfolded(&sam.to_calendar()).contains("Only Jonas"));

    // Nor one whose own time nobody can read, which can't be left out by its day.
    let start = "DTSTART;TZID=Europe/Berlin:20261222T130000";
    let text = hers.to_calendar().to_text();
    assert!(text.contains(start));
    let unread = text.replace(start, "DTSTART:nonsense");
    let unread = Calendar::read(unread.as_bytes()).unwrap().series.remove(0);
    assert!(unfolded(&unread.to_calendar()).contains("Only Jonas"));
    let sam = unread.seen_by(&mailbox(SAM), &zone).unwrap();
    assert!(!unfolded(&sam.to_calendar()).contains("Only Jonas"));

    // Left out of all later ones at once.
    let text = hers.to_calendar().to_text();
    let text = text.replace("RECURRENCE-ID;", "RECURRENCE-ID;RANGE=THISANDFUTURE;");
    let later = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
    assert_eq!(later.seen_by(&mailbox(SAM), &zone), None);
    assert_eq!(later.seen_by(&mailbox(JONAS), &zone), Some(later.clone()));
    // Of single ones there is no series to leave anything out of.
    let single = hers.to_request_for(without_sam, at(NOW), &zone).unwrap();
    let single = &single.series[0];
    assert_eq!(single.seen_by(&mailbox(SAM), &zone).as_ref(), Some(single));
}

#[test]
fn a_calendar_that_is_cut_off_asks_nothing() {
    let request = meeting().to_request(at(NOW)).to_text();
    let part = |text: &str| in_mail(&[("REQUEST", text)]);
    assert!(matches!(part(&request), InMail::One(_)));
    let mut said = 0;
    for (at, _) in request.match_indices("\r\n") {
        if at + 2 < request.len() {
            assert_eq!(part(&request[..at + 2]), InMail::Nothing, "{at}");
            said += 1;
        }
    }
    assert!(said > 10);
    // The whole one beside it counts.
    let cut = &request[..request.find("ATTENDEE").unwrap()];
    let both = in_mail(&[("REQUEST", cut), ("REQUEST", &request)]);
    assert_eq!(both, part(&request));
}

#[test]
fn an_answer_has_no_comment_but_its_own() {
    let mut theirs = at_jonas();
    let text = theirs.to_calendar().to_text().replace(
        "SUMMARY:Review",
        "SUMMARY:Review\r\nCOMMENT:From Mara\r\nCOMMENT:From another program",
    );
    theirs = Calendar::read(text.as_bytes()).unwrap().series.remove(0);
    assert_eq!(theirs.master().unwrap().comment(), "From Mara");
    let me = mailbox(JONAS);
    let time = (&local("20261216T130000"), &local("20261216T140000"));
    for (said, count) in [("", 0), (" \r\n", 0), ("Mine", 1)] {
        let zone = berlin();
        let answer = theirs.to_answer(None, &me, Answer::Accepted, said, at(NOW), &zone);
        let other = theirs.to_proposal(None, &me, Answer::Declined, time, said, at(NOW), &zone);
        for sent in [answer.unwrap(), other.unwrap()] {
            let text = unfolded(&sent);
            assert!(!text.contains("From "), "{text}");
            assert_eq!(text.matches("COMMENT").count(), count, "{text}");
        }
    }
}

#[test]
fn what_takes_place_again_is_asked_again() {
    let hers = meeting();
    let mut held = at_jonas();
    for event in held.events_mut() {
        event.set_answer(&mailbox(JONAS), Answer::Accepted);
    }
    let off = hers.to_cancellation(None, &[], "", at(LATER), &berlin());
    let off = updated(judge(&off.unwrap(), JONAS, MARA, Some(&held)));
    let event = off.series.master().unwrap();
    assert_eq!(
        (event.status(), answer_of(event, JONAS)),
        (Status::Cancelled, Answer::Accepted)
    );
    // The same time as before, and a yes to it is there: he has to be asked all the same.
    let mut again = hers;
    let event = again.master_mut().unwrap();
    event.touch(at(LATER), true);
    event.touch(at(LATER), true);
    let later = at("2026-12-12T08:00:00Z");
    let update = updated(judge(
        &again.to_request(later),
        JONAS,
        MARA,
        Some(&off.series),
    ));
    let event = update.series.master().unwrap();
    assert_eq!(event.status(), Status::Confirmed);
    assert_eq!(answer_of(event, JONAS), Answer::NeedsAction);
    assert!(update.asks);
}

/// What Mara's message about `changed` says differently from what Jonas has.
fn unlike(changed: impl FnOnce(&mut Series), held: &Series) -> Unlike {
    let mut hers = meeting();
    changed(&mut hers);
    message(&hers.to_request(at(NOW))).unlike(held, &berlin())
}

#[test]
fn the_same_numbers_over_something_else_are_no_known_meeting() {
    let held = at_jonas();
    let none = Unlike::default();
    assert!(!unlike(|_| {}, &held).is_any());
    let of = |change: fn(&mut Event)| unlike(|hers| change(hers.master_mut().unwrap()), &held);
    let other_hour = of(|event| {
        event.set_time(&local("20261215T150000"), &local("20261215T160000"));
    });
    assert_eq!(other_hour, Unlike { time: true, ..none });
    let longer = of(|event| {
        event.set_time(&local("20261215T130000"), &local("20261215T170000"));
    });
    assert_eq!(longer, Unlike { time: true, ..none });
    let title = of(|event| event.set_summary("Payment"));
    assert_eq!(
        title,
        Unlike {
            summary: true,
            ..none
        }
    );
    assert_eq!(of(|event| event.set_summary(" Review ")), none);
    let place = of(|event| event.set_location("Room 9"));
    assert_eq!(
        place,
        Unlike {
            place: true,
            ..none
        }
    );
    let off = of(|event| event.set_status(Status::Cancelled));
    assert_eq!(
        off,
        Unlike {
            status: true,
            ..none
        }
    );
    let repetition = Unlike {
        repetition: true,
        ..none
    };
    let rule = of(|event| event.set_rule(Some(&Rule::parse("FREQ=WEEKLY;COUNT=5").unwrap())));
    assert_eq!(rule, repetition);
    assert_eq!(of(|event| event.set_rule(None)), repetition);
    // The same moment now, and an hour off in summer.
    let lagos = |text: &str| CalendarTime::parse(text, Some("Africa/Lagos")).unwrap();
    let mut hers = meeting();
    let event = hers.master_mut().unwrap();
    event.set_time(&lagos("20261215T130000"), &lagos("20261215T140000"));
    let clock = message(&hers.to_request(at(NOW))).unlike(&held, &berlin());
    assert_eq!(clock, repetition);
}

#[test]
fn single_days_are_held_against_themselves() {
    let zone = berlin();
    let moved = |hour: &str| {
        let mut hers = meeting();
        let day = hers.change(occurrence("22"), &zone).unwrap();
        let time = |hour: &str| local(&format!("20261222T{hour}0000"));
        day.set_time(&time(hour), &time("20"));
        hers
    };
    let mut held = moved("18");
    let same = message(&held.to_request(at(NOW)));
    assert!(!same.unlike(&held, &zone).is_any());
    let other = message(&moved("17").to_request(at(NOW)));
    let time = Unlike {
        time: true,
        ..Unlike::default()
    };
    assert_eq!(other.unlike(&held, &zone), time);
    // A day that is gone in the calendar is one it doesn't have; that it was called off is then no news.
    assert!(held.leave_out(occurrence("22"), &zone));
    assert!(other.unlike(&held, &zone).is_missing);
    let off = moved("17").to_cancellation(Some(occurrence("22")), &[], "", at(NOW), &zone);
    assert!(!message(&off.unwrap()).unlike(&held, &zone).is_any());
    // The invitation to the whole series, read once more after that, is still the one the calendar has.
    let first = message(&meeting().to_request(at(NOW)));
    assert!(!first.unlike(&held, &zone).is_any());
    // But not one that leaves out a day the calendar has.
    let mut fewer = meeting();
    assert!(fewer.leave_out(occurrence("29"), &zone));
    assert!(
        message(&fewer.to_request(at(NOW)))
            .unlike(&held, &zone)
            .repetition
    );
}

#[test]
fn a_cancellation_need_not_say_what_it_calls_off() {
    let mut held = at_jonas();
    held.master_mut().unwrap().set_status(Status::Cancelled);
    let off = |hers: &Series| {
        let off = hers.to_cancellation(None, &[], "", at(NOW), &berlin());
        message(&off.unwrap()).unlike(&held, &berlin())
    };
    let mut hers = meeting();
    hers.master_mut().unwrap().set_rule(None);
    assert!(!off(&hers).is_any());
    // What it does say is held against the calendar.
    let weekly = Rule::parse("FREQ=WEEKLY;COUNT=5").unwrap();
    hers.master_mut().unwrap().set_rule(Some(&weekly));
    assert!(off(&hers).repetition);
}

#[test]
fn who_sent_a_message_about_a_meeting_is_told_by_the_calendar() {
    let held = at_jonas().into();
    let request = message(&meeting().to_request(at(NOW)));
    let me = [mailbox(JONAS)];
    for (from, by) in [(MARA, SentBy::Themselves), (SAM, SentBy::SomebodyElse)] {
        let parties = Parties {
            me: &me,
            from: &mailbox(from),
            zone: &berlin(),
        };
        assert_eq!(request.sent_by(&held, &parties), by);
    }
}
