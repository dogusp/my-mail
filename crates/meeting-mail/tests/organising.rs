//! What an organiser sends: who gets which mail, its words, and what each guest's program makes of it.

#![allow(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod common;

use common::{
    ALEX, JONAS, LENA, SAM, address, answer_in, arrived, as_alex, at, berlin, day, invite, judged,
    local, meeting, person, to, uninvite, updated, weekly,
};
use my_mail_compose::ThreadHeaders;
use my_mail_ical::{
    Address, Answer, Attendee, AttendeeKind, Method, Role, Series, Status, Update, Verdict,
};
use my_mail_meeting_mail::{Mails, MeetingMail, MeetingMailError, Organiser};

const WHEN: &str = "When: Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)";
const HOW: &str = "You can answer in your mail program, or simply reply to this mail.";

fn changed(before: &Series, after: &Series) -> Mails {
    as_alex(|alex| alex.changed(Some(before), after, "")).unwrap()
}

/// Subject and recipients of each.
fn sent(mails: &Mails) -> Vec<(String, Vec<&str>)> {
    let of = |mail: &MeetingMail| mail.subject.as_str().to_owned();
    mails
        .mails
        .iter()
        .map(|mail| (of(mail), to(mail)))
        .collect()
}

/// A meeting as the guest `who` has it after the invitation, answered with yes.
fn at_guest(series: &Series, who: &str) -> Series {
    let invited = |alex: Organiser<'_>| {
        let now = at("2026-12-02T08:00:00Z");
        Organiser { now, ..alex }.changed(None, series, "")
    };
    let mails = as_alex(invited).unwrap();
    let mail = mails.mails.iter().find(|mail| to(mail).contains(&who));
    let mut held = updated(judged(mail.unwrap(), who, None)).series;
    for event in held.events_mut() {
        event.set_answer(&address(who), Answer::Accepted);
    }
    held
}

/// Another version, as whoever saves it makes one.
fn renew(event: &mut my_mail_ical::Event) {
    event.touch(at(common::NOW), true);
}

fn repeats(mail: &MeetingMail) -> bool {
    let (_, message) = arrived(mail);
    let mut events = message.calendar.series.iter().flat_map(Series::events);
    events.any(|event| event.repeats().is_series())
}

fn at_lena(mail: &MeetingMail, series: &Series) -> Update {
    updated(judged(mail, LENA, Some(&at_guest(series, LENA))))
}

#[test]
fn a_new_meeting_invites_everybody_in_one_mail() {
    let mails = as_alex(|alex| alex.changed(None, &meeting(), "See you there")).unwrap();
    assert_eq!(mails.unreachable, []);
    let [mail] = mails.mails.as_slice() else {
        panic!("{mails:?}");
    };
    assert_eq!(mail.subject.as_str(), "Invitation: Q1 planning");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan invites you to a meeting.\n\n“See you there”\n\nQ1 planning\n{WHEN}\n\
             Where: Room 4\n\nBring your numbers.\nCoffee is there.\n\n{HOW}\n"
        )
    );
    assert_eq!(
        (to(mail), mail.method),
        (vec![JONAS, LENA], Method::Request)
    );
    let update = updated(judged(mail, LENA, None));
    assert!(update.is_new && update.asks && update.is_named);
}

#[test]
fn a_new_time_asks_everybody_again() {
    let mut before = meeting();
    let event = before.master_mut().unwrap();
    event.set_answer(&address(LENA), Answer::Accepted);
    let mut after = before.clone();
    let (start, end) = (local("20261218T100000"), local("20261218T110000"));
    after.move_to(&start, &end, &berlin());
    // Their programs would keep the old answers.
    let error = as_alex(|alex| alex.changed(Some(&before), &after, ""));
    assert_eq!(error, Err(MeetingMailError::SameVersion));
    renew(after.master_mut().unwrap());
    let mails = changed(&before, &after);
    let [mail] = mails.mails.as_slice() else {
        panic!("{mails:?}");
    };
    assert_eq!(mail.subject.as_str(), "Changed: Q1 planning");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan changed this meeting. The time is new, so please answer again.\n\n\
             Q1 planning\nWhen: Friday 18 December 2026, 10:00–11:00 (Berlin time, UTC+1)\n\
             Before: Thursday 17 December 2026, 14:00–15:00\nWhere: Room 4\n\n{HOW}\n"
        )
    );
    let update = at_lena(mail, &before);
    assert!(update.differences.time && update.asks);
    assert_eq!(
        answer_in(update.series.master().unwrap(), LENA),
        Answer::NeedsAction
    );
}

#[test]
fn another_change_does_not_ask_again() {
    let mut before = meeting();
    let event = before.master_mut().unwrap();
    event.set_answer(&address(LENA), Answer::Accepted);
    let mut after = before.clone();
    let event = after.master_mut().unwrap();
    event.set_location("Room 5");
    event.set_summary("Q1 plans");
    let mails = changed(&before, &after);
    let [mail] = mails.mails.as_slice() else {
        panic!("{mails:?}");
    };
    assert_eq!(mail.subject.as_str(), "Changed: Q1 plans");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan changed this meeting. The time is the same, so you don't need to answer \
             again.\n\nQ1 plans\nBefore: Q1 planning\n{WHEN}\nWhere: Room 5\nBefore: Room 4\n"
        )
    );
    let update = at_lena(mail, &before);
    assert!(update.differences.place && !update.differences.time && !update.asks);

    // A place that is gone, and one that is new.
    let mut nowhere = before.clone();
    nowhere.master_mut().unwrap().set_location("");
    let text = |before, after| changed(before, after).mails.remove(0).text;
    assert!(text(&before, &nowhere).ends_with(&format!("{WHEN}\nBefore: Room 4\n")));
    assert!(text(&nowhere, &before).ends_with(&format!("{WHEN}\nWhere: Room 4\n")));
}

#[test]
fn a_new_repetition_is_said() {
    let mut after = weekly();
    renew(after.master_mut().unwrap());
    let mails = changed(&meeting(), &after);
    assert!(mails.mails[0].text.contains(&format!(
        "{WHEN} · Every week on Thursday, 4 times\n\
         Before: Thursday 17 December 2026, 14:00–15:00 · Doesn't repeat\n"
    )));
}

#[test]
fn what_others_do_not_see_makes_no_mail() {
    let before = meeting();
    assert_eq!(changed(&before, &before), Mails::default());
    let mut after = before.clone();
    let event = after.master_mut().unwrap();
    event.set_categories(&["Work"]);
    event.set_reminders(&[my_mail_ical::Trigger::minutes_before(5)]);
    event.set_answer(&address(LENA), Answer::Declined);
    assert_eq!(changed(&before, &after), Mails::default());
}

#[test]
fn whoever_comes_and_goes_hears_that_alone() {
    let before = meeting();
    let mut after = before.clone();
    let event = after.master_mut().unwrap();
    uninvite(event, LENA);
    invite(event, SAM, "Sam Lee");
    let mails = changed(&before, &after);
    assert_eq!(
        sent(&mails),
        [
            ("No longer invited: Q1 planning".to_owned(), vec![LENA]),
            ("Invitation: Q1 planning".to_owned(), vec![SAM]),
        ]
    );
    let gone = &mails.mails[0];
    assert_eq!(
        gone.text,
        format!(
            "Alex Morgan took you off the guest list of this meeting. You don't need to come.\n\n\
             Q1 planning\n{WHEN}\nWhere: Room 4\n"
        )
    );
    assert_eq!(gone.method, Method::Cancel);
    assert!(!gone.calendar.contains(JONAS) && !gone.calendar.contains(SAM));
    let update = at_lena(gone, &before);
    assert_eq!(update.series.master().unwrap().status(), Status::Cancelled);

    // With something else changed the others hear of that.
    after.master_mut().unwrap().set_location("Room 5");
    assert_eq!(
        sent(&changed(&before, &after)),
        [
            ("No longer invited: Q1 planning".to_owned(), vec![LENA]),
            ("Changed: Q1 planning".to_owned(), vec![JONAS]),
            ("Invitation: Q1 planning".to_owned(), vec![SAM]),
        ]
    );
}

#[test]
fn two_who_are_uninvited_do_not_learn_of_each_other() {
    let before = meeting();
    let mut after = before.clone();
    after.master_mut().unwrap().set_attendees(&[]);
    let mails = changed(&before, &after);
    assert_eq!(mails.mails.len(), 2);
    for (mail, other) in mails.mails.iter().zip([JONAS, LENA]) {
        assert_eq!(mail.to.len(), 1);
        let (raw, _) = arrived(mail);
        assert!(!raw.contains(other) && !mail.calendar.contains(other));
    }
}

#[test]
fn a_change_of_one_day_is_about_that_day() {
    let before = weekly();
    let mut after = before.clone();
    let which = day(&before, "20261224");
    let one = after.change(which, &berlin()).unwrap();
    one.set_time(&local("20261223T140000"), &local("20261223T150000"));
    renew(one);
    let mails = changed(&before, &after);
    let [mail] = mails.mails.as_slice() else {
        panic!("{mails:?}");
    };
    assert!(mail.text.contains(
        "The time is new, so please answer again.\n\nQ1 planning\n\
         When: Wednesday 23 December 2026, 14:00–15:00 (Berlin time, UTC+1)\n\
         Before: Thursday 24 December 2026, 14:00–15:00\n"
    ));
    let update = at_lena(mail, &before);
    let instance = update.series.instance(which, &berlin()).unwrap();
    assert_eq!(instance.start, local("20261223T140000"));
    // Her yes to the other days stays.
    assert_eq!(
        answer_in(update.series.master().unwrap(), LENA),
        Answer::Accepted
    );
    assert_eq!(
        answer_in(&update.series.changed()[0], LENA),
        Answer::NeedsAction
    );

    // Back again: that is a change too, to the same day.
    let mut restored = before.clone();
    for _ in 0..2 {
        renew(restored.master_mut().unwrap());
    }
    let back = changed(&after, &restored);
    assert_eq!(
        sent(&back),
        [("Changed: Q1 planning".to_owned(), vec![JONAS, LENA])]
    );
    assert!(back.mails[0].text.contains("When: Thursday 24 December"));
}

#[test]
fn a_guest_of_one_day_gets_that_day_and_no_more() {
    let before = weekly();
    let mut after = before.clone();
    let which = day(&before, "20261224");
    invite(after.change(which, &berlin()).unwrap(), SAM, "Sam Lee");
    let mails = changed(&before, &after);
    assert_eq!(
        sent(&mails),
        [("Invitation: Q1 planning".to_owned(), vec![SAM])]
    );
    let mail = &mails.mails[0];
    assert!(
        mail.text
            .contains("When: Thursday 24 December 2026, 14:00–15:00")
    );
    assert!(!mail.text.contains("Every week") && !repeats(mail));
    // The same for a series that is new with it.
    let new = as_alex(|alex| alex.changed(None, &after, "")).unwrap();
    assert_eq!(
        new.mails.iter().map(to).collect::<Vec<_>>(),
        [vec![JONAS, LENA], vec![SAM]]
    );
    assert_eq!(new.mails[1].calendar, mail.calendar);

    // The whole changes: Sam's day is as it was.
    let mut moved = after.clone();
    moved.master_mut().unwrap().set_description("No numbers.");
    assert_eq!(
        sent(&changed(&after, &moved)),
        [("Changed: Q1 planning".to_owned(), vec![JONAS, LENA])]
    );
    // Uninvited from it: alone, and about that day.
    let gone = changed(&after, &before);
    assert_eq!(
        sent(&gone),
        [("No longer invited: Q1 planning".to_owned(), vec![SAM])]
    );
    assert!(gone.mails[0].text.contains("When: Thursday 24 December"));
    // Invited to all of it instead: once.
    let mut all = after.clone();
    invite(all.master_mut().unwrap(), SAM, "Sam Lee");
    assert_eq!(
        sent(&changed(&after, &all)),
        [("Invitation: Q1 planning".to_owned(), vec![SAM])]
    );
}

#[test]
fn a_guest_can_be_taken_off_one_day() {
    let before = weekly();
    let mut after = before.clone();
    let which = day(&before, "20261224");
    uninvite(after.change(which, &berlin()).unwrap(), LENA);
    let mails = changed(&before, &after);
    assert_eq!(
        sent(&mails),
        [("No longer invited: Q1 planning".to_owned(), vec![LENA])]
    );
    let update = at_lena(&mails.mails[0], &before);
    let kept = &update.series;
    assert_eq!(kept.master().unwrap().status(), Status::Confirmed);
    assert_eq!(kept.changed()[0].status(), Status::Cancelled);

    // Uninvited from everything, but not from one day.
    let mut only_one = before.clone();
    only_one
        .change(which, &berlin())
        .unwrap()
        .set_summary("Review");
    uninvite(only_one.master_mut().unwrap(), LENA);
    let mails = changed(&before, &only_one);
    assert_eq!(
        sent(&mails),
        [
            ("No longer invited: Q1 planning".to_owned(), vec![LENA]),
            ("Changed: Review".to_owned(), vec![JONAS]),
            ("Invitation: Review".to_owned(), vec![LENA]),
        ]
    );
}

/// An event the user had for themselves becomes a meeting, and one with nobody left in it is none any more.
#[test]
fn a_meeting_begins_and_ends_with_its_people() {
    let mut alone = weekly();
    let which = day(&alone, "20261224");
    let mut held = alone.clone();
    invite(held.change(which, &berlin()).unwrap(), SAM, "Sam Lee");
    let master = alone.master_mut().unwrap();
    master.set_attendees(&[]);
    master.set_organizer(None);
    assert_eq!(
        sent(&changed(&alone, &held)),
        [
            ("Invitation: Q1 planning".to_owned(), vec![JONAS, LENA]),
            ("Invitation: Q1 planning".to_owned(), vec![SAM]),
        ]
    );
    let ended = changed(&held, &alone);
    let of = |who| ("No longer invited: Q1 planning".to_owned(), vec![who]);
    assert_eq!(sent(&ended), [of(LENA), of(JONAS), of(SAM)]);
    assert!(ended.mails.iter().all(|mail| mail.method == Method::Cancel));
    assert!(ended.mails[2].text.contains("When: Thursday 24 December"));
    // Neither before nor after: nobody holds it.
    let error = as_alex(|alex| alex.changed(Some(&alone), &alone, ""));
    assert_eq!(error, Err(MeetingMailError::NotTheOrganiser));
}

#[test]
fn whoever_was_uninvited_can_be_invited_again() {
    let before = meeting();
    let mut without = before.clone();
    let event = without.master_mut().unwrap();
    uninvite(event, LENA);
    renew(event);
    let gone = at_lena(&changed(&before, &without).mails[0], &before);
    let mut again = without.clone();
    let event = again.master_mut().unwrap();
    invite(event, LENA, "Lena Fischer");
    let later = at("2026-12-11T08:00:00Z");
    let mails =
        as_alex(|alex| Organiser { now: later, ..alex }.changed(Some(&without), &again, ""));
    let mails = mails.unwrap();
    assert_eq!(to(&mails.mails[0]), [LENA]);
    let update = updated(judged(&mails.mails[0], LENA, Some(&gone.series)));
    assert_eq!(update.series.master().unwrap().status(), Status::Confirmed);
    assert!(update.asks);
}

#[test]
fn a_meeting_is_called_off() {
    let off = as_alex(|alex| alex.called_off(&meeting(), None, "I'm ill, sorry.")).unwrap();
    let [mail] = off.mails.as_slice() else {
        panic!("{off:?}");
    };
    assert_eq!(mail.subject.as_str(), "Cancelled: Q1 planning");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan cancelled this meeting.\n\n“I'm ill, sorry.”\n\nQ1 planning\n{WHEN}\n\
             Where: Room 4\n"
        )
    );
    let update = at_lena(mail, &meeting());
    assert_eq!(update.series.master().unwrap().status(), Status::Cancelled);
    // The same when it is saved as cancelled.
    let mut after = meeting();
    after.master_mut().unwrap().set_status(Status::Cancelled);
    let saved = as_alex(|alex| alex.changed(Some(&meeting()), &after, "I'm ill, sorry."));
    assert_eq!(saved.unwrap(), off);
}

#[test]
fn one_day_is_called_off_and_the_others_stay() {
    let mut series = weekly();
    let which = day(&series, "20261224");
    invite(series.change(which, &berlin()).unwrap(), SAM, "Sam Lee");
    let off = as_alex(|alex| alex.called_off(&series, Some(which), "")).unwrap();
    let texts: Vec<_> = off
        .mails
        .iter()
        .map(|mail| (to(mail), mail.text.lines().next().unwrap()))
        .collect();
    assert_eq!(
        texts,
        [
            (
                vec![JONAS, LENA],
                "Alex Morgan cancelled this meeting on one day. The other days stay."
            ),
            // Sam knows of no other day.
            (vec![SAM], "Alex Morgan cancelled this meeting."),
        ]
    );
    assert!(
        off.mails[0]
            .text
            .contains("When: Thursday 24 December 2026")
    );
    let update = at_lena(&off.mails[0], &series);
    assert_eq!(update.series.master().unwrap().status(), Status::Confirmed);

    // All of it: Sam hears of the one day.
    let off = as_alex(|alex| alex.called_off(&series, None, "")).unwrap();
    assert_eq!(
        off.mails.iter().map(to).collect::<Vec<_>>(),
        [vec![JONAS, LENA], vec![SAM]]
    );
    assert!(!repeats(&off.mails[1]));

    // Taken out of the series, with nothing else.
    let mut out = series.clone();
    assert!(out.leave_out(which, &berlin()));
    let gone = as_alex(|alex| alex.called_off(&out, Some(which), ""));
    assert_eq!(gone, Err(MeetingMailError::NoMeeting));
}

#[test]
fn only_who_has_not_answered_is_reminded() {
    let mut series = meeting();
    let event = series.master_mut().unwrap();
    event.touch(at("2026-12-05T08:00:00Z"), true);
    let mut people = event.attendees();
    let mut room = Attendee::new(address("room4@example.com"), "Room 4");
    room.kind = AttendeeKind::Room;
    let mut informed = Attendee::new(address(SAM), "Sam Lee");
    informed.role = Role::Informed;
    people.extend([room, informed]);
    event.set_attendees(&people);
    event.set_answer(&address(JONAS), Answer::Tentative);
    let sequence = event.sequence();
    let mails = as_alex(|alex| alex.reminder(&series, None, "")).unwrap();
    let [mail] = mails.mails.as_slice() else {
        panic!("{mails:?}");
    };
    assert_eq!(to(mail), [LENA]);
    assert_eq!(mail.subject.as_str(), "Reminder: Q1 planning");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan is waiting for your answer.\n\nQ1 planning\n{WHEN}\nWhere: Room 4\n\n\
             Bring your numbers.\nCoffee is there.\n\n{HOW}\n"
        )
    );
    let (_, message) = arrived(mail);
    assert_eq!(
        message.calendar.series[0].any().unwrap().sequence(),
        sequence
    );
    // Everybody has answered.
    let event = series.master_mut().unwrap();
    event.set_answer(&address(LENA), Answer::Declined);
    let none = as_alex(|alex| alex.reminder(&series, None, "")).unwrap();
    assert_eq!(none, Mails::default());
}

#[test]
fn the_time_stays() {
    let ids = my_mail_compose::MessageIdHeader::parse_all("<p@example.org>");
    let thread = ThreadHeaders::answering(Some(&ids[0]), &[]);
    let keep = |who: &str, thread: &ThreadHeaders| {
        as_alex(|alex| {
            alex.keeps_time(&meeting(), None, &address(who), "Only then", thread.clone())
        })
    };
    let mail = keep(LENA, &thread).unwrap();
    assert_eq!(mail.subject.as_str(), "Time stays: Q1 planning");
    assert_eq!(
        mail.text,
        format!(
            "Alex Morgan keeps the time of this meeting and doesn't take the one you proposed.\n\n\
             “Only then”\n\nQ1 planning\n{WHEN}\nWhere: Room 4\n"
        )
    );
    assert_eq!((to(&mail), &mail.thread), (vec![LENA], &thread));
    let held = at_guest(&meeting(), LENA);
    let verdict = judged(&mail, LENA, Some(&held));
    assert!(matches!(verdict, Verdict::ProposalDeclined { comment, .. } if comment == "Only then"));
    assert_eq!(keep(SAM, &thread), Err(MeetingMailError::NotInvited));
}

#[test]
fn the_user_is_never_a_guest_and_nobody_is_told_twice() {
    let mut series = meeting();
    let event = series.master_mut().unwrap();
    invite(event, "ALEX@example.com", "Alex Morgan");
    invite(event, "me@example.com", "Alex at home");
    invite(event, "Lena@Example.org", "Lena again");
    let (from, zone) = (person("Alex Morgan", ALEX), berlin());
    let own = [address("me@example.com")];
    let alex = Organiser {
        from: &from,
        own: &own,
        now: at(common::NOW),
        zone: &zone,
    };
    let mails = alex.changed(None, &series, "").unwrap();
    assert_eq!(to(&mails.mails[0]), [JONAS, LENA]);
}

#[test]
fn whoever_has_no_mail_address_is_named() {
    let mut series = meeting();
    let event = series.master_mut().unwrap();
    let mut people = event.attendees();
    let nobody = Address::parse("urn:uuid:77").unwrap();
    people.push(Attendee::new(nobody.clone(), "Nadia"));
    event.set_attendees(&people);
    let mails = as_alex(|alex| alex.changed(None, &series, "")).unwrap();
    assert_eq!(mails.mails.len(), 1);
    assert_eq!(mails.unreachable.len(), 1);
    assert_eq!(mails.unreachable[0].address, nobody);
    // Nobody but her: no mail to nobody.
    let event = series.master_mut().unwrap();
    event.set_attendees(&mails.unreachable);
    let mails = as_alex(|alex| alex.changed(None, &series, "")).unwrap();
    assert_eq!((mails.mails.len(), mails.unreachable.len()), (0, 1));
}

#[test]
fn only_those_the_server_did_not_reach() {
    let before = meeting();
    let mut after = before.clone();
    let event = after.master_mut().unwrap();
    event.set_location("Room 5");
    uninvite(event, LENA);
    let mails = changed(&before, &after);
    assert_eq!(mails.mails.len(), 2);
    let only = mails
        .clone()
        .only_to(&["Jonas@Example.org".parse().unwrap()]);
    assert_eq!(
        sent(&only),
        [("Changed: Q1 planning".to_owned(), vec![JONAS])]
    );
    assert_eq!(mails.only_to(&[]).mails, []);
}

#[test]
fn whoever_sends_for_the_organiser_says_so() {
    let (from, zone) = (person("Alex Morgan", "am@example.com"), berlin());
    let own = [address(ALEX)];
    let alex = Organiser {
        from: &from,
        own: &own,
        now: at(common::NOW),
        zone: &zone,
    };
    let mails = alex.changed(None, &meeting(), "").unwrap();
    let (_, message) = arrived(&mails.mails[0]);
    let organizer = message.calendar.series[0].any().unwrap().organizer();
    let organizer = organizer.unwrap();
    assert!(organizer.address.is_same(&address(ALEX)));
    assert!(
        organizer
            .sent_by
            .unwrap()
            .is_same(&address("am@example.com"))
    );
}

#[test]
fn nobody_speaks_for_somebody_else() {
    let (from, zone) = (person("Lena Fischer", LENA), berlin());
    let lena = Organiser {
        from: &from,
        own: &[],
        now: at(common::NOW),
        zone: &zone,
    };
    let not_hers = MeetingMailError::NotTheOrganiser;
    let series = meeting();
    assert_eq!(lena.changed(None, &series, ""), Err(not_hers));
    assert_eq!(lena.changed(Some(&series), &series, ""), Err(not_hers));
    assert_eq!(lena.called_off(&series, None, ""), Err(not_hers));
    assert_eq!(lena.reminder(&series, None, ""), Err(not_hers));
    let kept = lena.keeps_time(&series, None, &address(JONAS), "", ThreadHeaders::default());
    assert_eq!(kept, Err(not_hers));
}

#[test]
fn all_later_ones_at_once_are_refused() {
    let mut series = weekly();
    let which = day(&series, "20261224");
    series
        .change(which, &berlin())
        .unwrap()
        .set_location("Room 5");
    let text = series.to_calendar().to_text();
    let text = text.replace("RECURRENCE-ID;", "RECURRENCE-ID;RANGE=THISANDFUTURE;");
    let mut calendar = my_mail_ical::Calendar::read(text.as_bytes()).unwrap();
    let ranged = calendar.series.remove(0);
    let error = as_alex(|alex| alex.changed(Some(&weekly()), &ranged, ""));
    assert_eq!(error, Err(MeetingMailError::LaterOnes));
}

/// All of it changes and one day falls out at the same time: whoever hears of the whole isn't told of the day once more.
#[test]
fn a_day_that_falls_out_of_a_changed_series_is_in_its_mail() {
    let mut before = weekly();
    let which = day(&before, "20261224");
    invite(before.change(which, &berlin()).unwrap(), SAM, "Sam Lee");
    let mut after = before.clone();
    assert!(after.leave_out(which, &berlin()));
    let event = after.master_mut().unwrap();
    event.set_location("Room 9");
    renew(event);
    let mails = changed(&before, &after);
    assert_eq!(
        sent(&mails),
        [
            ("Changed: Q1 planning".to_owned(), vec![JONAS, LENA]),
            ("Cancelled: Q1 planning".to_owned(), vec![SAM]),
        ]
    );
    let update = at_lena(&mails.mails[0], &before);
    let there = update.series.about(Some(which), &berlin());
    assert!(there.is_none(), "the day is gone at the guest too");
}

/// Whoever is not invited to every day of a series gets it without the others, and does not learn that there are any.
#[test]
fn nobody_is_shown_a_day_they_are_not_invited_to() {
    let before = weekly();
    let mut series = before.clone();
    let which = day(&before, "20261224");
    let one = series.change(which, &berlin()).unwrap();
    uninvite(one, LENA);
    one.set_summary("About Lena");
    invite(series.master_mut().unwrap(), SAM, "Sam Lee");
    let one = series.change(which, &berlin()).unwrap();
    invite(one, SAM, "Sam Lee");

    let mut moved = series.clone();
    let event = moved.master_mut().unwrap();
    event.set_location("Room 5");
    renew(event);
    let invited = as_alex(|alex| alex.changed(None, &series, "")).unwrap();
    let told = changed(&series, &moved);
    let reminded = as_alex(|alex| alex.reminder(&series, None, "")).unwrap();
    for (mails, subject) in [
        (invited, "Invitation: Q1 planning"),
        (told, "Changed: Q1 planning"),
        (reminded, "Reminder: Q1 planning"),
    ] {
        assert_eq!(
            sent(&mails),
            [
                (subject.to_owned(), vec![LENA]),
                (subject.to_owned(), vec![JONAS, SAM])
            ]
        );
        let [lenas, theirs] = mails.mails.as_slice() else {
            panic!("{mails:?}");
        };
        let (raw, message) = arrived(lenas);
        assert!(!raw.contains("About Lena") && !lenas.calendar.contains("About Lena"));
        let seen = &message.calendar.series[0];
        assert!(seen.about(Some(which), &berlin()).is_none());
        assert!(
            seen.about(Some(day(&before, "20261231")), &berlin())
                .is_some()
        );
        assert!(theirs.calendar.contains("About Lena"));
        assert_eq!(lenas.text, theirs.text);
    }
}

/// The one who is uninvited hears nothing of the others, neither from a series nor from one day of it.
#[test]
fn whoever_is_uninvited_gets_no_list() {
    let before = weekly();
    let which = day(&before, "20261224");
    let mut day_only = before.clone();
    uninvite(day_only.change(which, &berlin()).unwrap(), LENA);
    let mut whole = before.clone();
    let event = whole.master_mut().unwrap();
    uninvite(event, LENA);
    renew(event);
    for after in [day_only, whole] {
        let mails = changed(&before, &after);
        let [mail] = mails.mails.as_slice() else {
            panic!("{mails:?}");
        };
        let (raw, message) = arrived(mail);
        let event = message.calendar.series[0].any().unwrap();
        let people: Vec<Address> = event
            .attendees()
            .into_iter()
            .map(|one| one.address)
            .collect();
        assert_eq!(people, [address(LENA)]);
        assert!(!raw.to_lowercase().contains("jonas"), "{raw}");
        assert!(!mail.calendar.to_lowercase().contains("jonas"));
    }
}

/// What the calendar reads is what was agreed to, whole, and the date is the one that was given.
#[test]
fn what_arrives_is_what_was_made() {
    let mails = as_alex(|alex| alex.changed(None, &weekly(), "")).unwrap();
    let mail = &mails.mails[0];
    let (raw, message) = arrived(mail);
    assert_eq!(message.calendar.to_text(), mail.calendar);
    assert!(mail.calendar.ends_with("END:VEVENT\r\nEND:VCALENDAR\r\n"));
    assert!(
        raw.contains("Date: Thu, 1 Jan 1970 01:00:00 +0100\r\n"),
        "{raw}"
    );
}
