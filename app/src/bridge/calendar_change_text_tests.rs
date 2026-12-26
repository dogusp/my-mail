//! The sentences about a change in the calendar, word for word as DESIGN has them. Today is Thursday 17 December 2026.

use my_mail_core::Mailbox;
use my_mail_core::calendar::{ClaimedAddress, DisplayName, LocalTime, Weekdays};

use super::super::calendar_rows::tests::day;
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

fn who(name: &str) -> Mailbox {
    let first = name.split(' ').next().unwrap_or_default().to_lowercase();
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(&format!("{first}@example.org")),
    }
}

fn on(date: u8) -> OccurrenceKey {
    OccurrenceKey::Day(day(date))
}

fn answer(name: &str, answer: Answer, note: &str, guests: u64) -> LostAnswer {
    LostAnswer {
        who: who(name),
        answer,
        note: note.to_owned(),
        guests,
    }
}

fn change(date: u8, parts: &[CutPart]) -> LostChange {
    LostChange {
        key: on(date),
        parts: parts.to_vec(),
        invited: Vec::new(),
        answers: 0,
        other: Vec::new(),
    }
}

fn titles(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.title.as_str()).collect()
}

#[test]
#[allow(clippy::too_many_lines, reason = "a table of sentences")]
fn a_toast_says_what_was_done_and_who_hears_of_it() {
    let said = |doing: &Doing, tells, silent, seconds| {
        done(doing, "Design review", tells, silent, seconds)
    };
    let make = Doing::Make("Thu 17 December, 11:00–12:00".to_owned());
    let time = Doing::Time("Fri 18 December, 11:00".to_owned());
    let movement = |series| Doing::Move {
        to: "Personal · Calendar".to_owned(),
        series,
    };
    let answered = |answer, name: &str| Doing::Answer(answer, name.to_owned());
    let proposed = |name: &str| Doing::Propose(name.to_owned());
    for (doing, tells, silent, seconds, words) in [
        (
            &make,
            0,
            false,
            Some(5),
            "Saved “Design review” for Thu 17 December, 11:00–12:00",
        ),
        (
            &make,
            5,
            false,
            Some(5),
            "Sending “Design review” to 5 people in 5 s",
        ),
        (
            &make,
            5,
            true,
            Some(5),
            "Saved “Design review”. my-mail told nobody.",
        ),
        (
            &time,
            0,
            false,
            Some(5),
            "Moved “Design review” to Fri 18 December, 11:00",
        ),
        (
            &time,
            1,
            false,
            Some(3),
            "Telling 1 person about the new time in 3 s",
        ),
        (&time, 2, false, None, "Telling 2 people about the new time"),
        (&Doing::Change, 0, false, Some(5), "Saved “Design review”"),
        (
            &Doing::Change,
            5,
            false,
            Some(5),
            "Telling 5 people about the change in 5 s",
        ),
        (
            &Doing::Change,
            1,
            false,
            None,
            "Telling 1 person about the change",
        ),
        (&Doing::Delete, 0, false, Some(5), "Deleted “Design review”"),
        (
            &Doing::Delete,
            1,
            false,
            Some(4),
            "Cancelling “Design review”: 1 person is told in 4 s",
        ),
        (
            &movement(false),
            0,
            false,
            Some(5),
            "Moved “Design review” to Personal · Calendar",
        ),
        (
            &movement(true),
            0,
            false,
            Some(5),
            "Moved the series “Design review” to Personal · Calendar",
        ),
        (
            &movement(false),
            4,
            false,
            Some(5),
            "Moving “Design review”: 4 people are told in 5 s",
        ),
        (
            &answered(Answer::Declined, "Priya Raman"),
            1,
            false,
            Some(5),
            "Declined “Design review”. Priya Raman is told in 5 s",
        ),
        (
            &answered(Answer::Accepted, ""),
            0,
            false,
            Some(5),
            "Accepted “Design review”",
        ),
        (
            &answered(Answer::Tentative, ""),
            1,
            false,
            None,
            "Maybe “Design review”. 1 person is told",
        ),
        (
            &proposed("Priya Raman"),
            1,
            false,
            Some(10),
            "Proposed a new time for “Design review”. Priya Raman is told in 10 s",
        ),
        (
            &proposed(""),
            1,
            false,
            Some(10),
            "Proposed a new time for “Design review”. 1 person is told in 10 s",
        ),
        (
            &proposed("Priya Raman"),
            0,
            false,
            None,
            "Proposed a new time for “Design review”",
        ),
    ] {
        assert_eq!(said(doing, tells, silent, seconds), words);
    }
    assert_eq!(
        done(&Doing::Copy("Team".to_owned()), "Lunch", 0, false, Some(9)),
        "Copied “Lunch” to Team"
    );
    assert_eq!(
        done(&Doing::Delete, " ", 0, false, None),
        "Deleted “(No title)”"
    );
}

#[test]
fn what_cant_be_done_has_a_reason_only_where_one_is_known() {
    let said = |why, what| cannot(why, "Lunch", "Work · Holidays", what);
    assert_eq!(
        said(Cannot::NotNow(NotNow::ReadOnly), What::Single),
        "Work · Holidays can only be read."
    );
    assert_eq!(
        said(Cannot::Gone, What::Move),
        "This meeting isn't in your calendar any more."
    );
    assert_eq!(
        said(Cannot::StillMoving, What::Single),
        said(Cannot::NotNow(NotNow::StillMoving), What::Move)
    );
    assert_eq!(
        said(Cannot::NotRead, What::Move),
        "“Lunch” can't be moved: my-mail couldn't read all of it."
    );
    assert!(said(Cannot::Offline, What::Move).starts_with("You're offline."));
    assert!(said(Cannot::Offline, What::Single).ends_with("Try again when you're online."));
    assert_eq!(
        said(Cannot::Changed, What::Move),
        "“Lunch” was changed by somebody else, so it wasn't moved."
    );
    assert!(said(Cannot::Changed, What::Series).starts_with("This series was changed meanwhile"));
    assert_eq!(
        said(Cannot::Changed, What::Single),
        "This meeting was changed meanwhile, so nothing was done yet. This is how it is now."
    );
    assert_eq!(
        said(Cannot::NotWritten, What::Move),
        "Couldn't move “Lunch”. It is still in Work · Holidays. my-mail couldn't write its data on this computer."
    );
    assert_eq!(said(Cannot::NotRead, What::Open), "Couldn't open “Lunch”.");
    // One without a title is not named, and a reason that has words of its own keeps them.
    for title in ["", " "] {
        assert_eq!(
            cannot(Cannot::NotRead, title, "Work · Holidays", What::Open),
            "Couldn't open this event."
        );
        assert_eq!(
            cannot(Cannot::Gone, title, "Work · Holidays", What::Open),
            said(Cannot::Gone, What::Open)
        );
    }
    assert_eq!(
        said(Cannot::Gone, What::Open),
        said(Cannot::Gone, What::Single)
    );
    assert_eq!(
        said(Cannot::Unfinished(FormProblem::WordsTooLong), What::Single),
        "The text is too long for an event. Make it shorter, or attach it as a file."
    );
    assert_eq!(
        said(Cannot::NotRead, What::Single),
        "Couldn't save “Lunch”. my-mail hasn't read all of it yet. Try again in a moment."
    );
}

/// None of the reasons the core gives is left out.
#[test]
fn every_reason_is_said() {
    let said = |why| cannot(why, "Lunch", "", What::Single);
    let problem = |problem| said(Cannot::Unfinished(problem));
    for (said, words) in [
        (
            said(Cannot::NotNow(NotNow::ReadOnly)),
            "Its calendar can only be read.",
        ),
        (
            said(Cannot::NotNow(NotNow::KeptAsItIs)),
            "Couldn't save “Lunch”. my-mail can't change this one.",
        ),
        (
            said(Cannot::TooLate),
            "“Lunch” isn't waiting for you any more, so nothing was done.",
        ),
        (
            said(Cannot::Propose),
            "This is somebody else's meeting. Only they can change its time.",
        ),
        (
            said(Cannot::Decline),
            "Couldn't save “Lunch”. It is an invitation: decline it instead.",
        ),
        (
            said(Cannot::NotOffered),
            "Couldn't save “Lunch”. This calendar can't do that.",
        ),
        (
            said(Cannot::NotWritten),
            "Couldn't save “Lunch”. my-mail couldn't write its data on this computer.",
        ),
        (
            said(Cannot::Refused(WhyNot::NoAnswer)),
            "Couldn't save “Lunch”. The server didn't answer.",
        ),
        (
            cannot(Cannot::Refused(WhyNot::NoRoom), "Lunch", "", What::Move),
            "Couldn't move “Lunch”. It is still in its calendar. There is no room left for it.",
        ),
        (
            cannot(Cannot::Refused(WhyNot::Gone), "", "", What::Open),
            "Couldn't open this event. It isn't there any more.",
        ),
        (
            problem(FormProblem::NoCalendar),
            "Couldn't save “Lunch”. Give the event a calendar.",
        ),
        (
            problem(FormProblem::EndBeforeStart),
            "Couldn't save “Lunch”. The end is before the start.",
        ),
        (
            problem(FormProblem::Repeats(
                my_mail_core::calendar::RepeatProblem::NoDay,
            )),
            "Couldn't save “Lunch”. It can't repeat like that. Choose again how it repeats.",
        ),
        (problem(FormProblem::ChangedElsewhere), MEETING_CHANGED),
        (
            problem(FormProblem::Gone),
            "This meeting isn't in your calendar any more.",
        ),
        (
            problem(FormProblem::NotPrivateThere),
            "Couldn't save “Lunch”. That calendar has no private events.",
        ),
        (
            problem(FormProblem::File),
            "Couldn't save “Lunch”. One of its files isn't there.",
        ),
        (
            problem(FormProblem::FilesComing),
            "Couldn't save “Lunch”. One of its files is still being copied.",
        ),
    ] {
        assert_eq!(said, words);
    }
}

#[test]
fn what_goes_with_a_change_is_counted() {
    let numbered = |id| my_mail_core::calendar::ItemChangeId::from_raw(id).expect("a change");
    let change = |deed, stands, needed_by: i64| WaitingChange {
        id: numbered(9),
        step: 1,
        account: account(AccountKind::MailServer, "alex@example.com").id,
        key: None,
        title: "Site visit".to_owned(),
        deed,
        stands,
        guests: 0,
        needed_by: (0..needed_by).map(|one| numbered(10 + one)).collect(),
        told: my_mail_core::calendar::ToldGuests::default(),
        told_before: my_mail_core::calendar::ToldGuests::default(),
        moved: None,
    };
    let failed = Stands::Failed(WhyNot::Refused);
    let elsewhere = Stands::Asks(Asks::ChangedElsewhere);
    for (change, title, words, act) in [
        (
            change(Deed::Make, failed, 1),
            "Discard “Site visit”?",
            "1 later change to it goes too, as it needs this one.",
            "Discard both",
        ),
        (
            change(Deed::Make, failed, 2),
            "Discard “Site visit”?",
            "2 later changes to it go too, as they need this one.",
            "Discard them all",
        ),
        (
            change(Deed::MakeCalendar, failed, 3),
            "Discard “Site visit”?",
            "3 later changes in it go too, as they need this one.",
            "Discard them all",
        ),
        (
            change(Deed::Change, elsewhere, 1),
            "Take over what somebody else saved?",
            "1 later change to it goes too, as it needs this one.",
            "Take that over",
        ),
        (
            change(Deed::Change, failed, 0),
            "Discard “Site visit”?",
            "",
            "Discard",
        ),
    ] {
        assert_eq!(
            goes_with(&change),
            (title.to_owned(), words.to_owned(), act)
        );
    }
}

#[test]
fn what_cannot_come_along_is_counted() {
    for (others, words) in [
        (
            1,
            "1 later change can't come along, as it was made to this one and all later ones.",
        ),
        (
            2,
            "2 later changes can't come along, as they were made to this one and all later ones.",
        ),
    ] {
        assert_eq!(cannot_come_along(others), words);
    }
}

#[test]
fn what_was_decided_too_late_or_not_stored_is_said() {
    let title = Some("Site visit");
    for (said, words) in [
        (
            not_waiting(title, true),
            "Too late to take that back: “Site visit” isn't waiting for you any more.",
        ),
        (not_waiting(None, true), "Too late to take that back."),
        (
            not_waiting(title, false),
            "“Site visit” isn't waiting for you any more, so nothing was done.",
        ),
        (
            not_waiting(None, false),
            "That change isn't waiting for you any more, so nothing was done.",
        ),
        (not_stored(title), "Couldn't save “Site visit”."),
        (not_stored(Some(" ")), "Couldn't save “(No title)”."),
        (not_stored(None), "Couldn't save that change."),
    ] {
        assert_eq!(said, words);
    }
}

#[test]
fn a_server_that_didnt_take_it_is_said_with_its_reason() {
    for (why, words) in [
        (WhyNot::NoAnswer, " Google didn't answer."),
        (WhyNot::SignInAgain, " Sign in again in Settings."),
        (WhyNot::NoRoom, " There is no room left for it."),
        (WhyNot::TooLarge, " It is too large for that calendar."),
        (WhyNot::NotAllowed, " You may not add events there."),
        (WhyNot::NotSupported, " This calendar can't keep that."),
        (WhyNot::Unsettled, " Others keep changing it."),
        (WhyNot::BothStay, " It is in both calendars."),
        (
            WhyNot::NotSeen,
            " my-mail couldn't check it, so it may be there all the same.",
        ),
        (WhyNot::NotInvited, " You aren't invited by name."),
        (WhyNot::Refused, " The server refused it."),
        (WhyNot::Gone, " It isn't there any more."),
        (WhyNot::CalendarGone, " Its calendar isn't there any more."),
        (
            WhyNot::FileGone,
            " my-mail's copy of an attached file is damaged or gone. Attach the file again.",
        ),
        (
            WhyNot::ProposalPassed,
            " The time you proposed is over by now.",
        ),
        (WhyNot::NotYours, " It is somebody else's meeting."),
        (WhyNot::MainCalendar, " It is the account's main calendar."),
        (
            WhyNot::LostHere,
            " my-mail's copy of it is damaged or gone. Try again to read it anew.",
        ),
    ] {
        assert_eq!(why_not(why, "Google"), words);
        assert_eq!(
            not_saved("Lunch", why, "Google"),
            format!("Couldn't save “Lunch”.{words}")
        );
    }
    assert_eq!(
        not_cancelled("Lunch"),
        "Couldn't cancel “Lunch”. It is still in the calendar."
    );
    assert_eq!(
        unsure_cancelled("Lunch"),
        "Nobody can say whether “Lunch” was cancelled."
    );
}

#[test]
fn a_change_that_waits_for_the_user_says_why() {
    for (asks, words) in [
        (
            Asks::ChangedElsewhere,
            " Somebody else changed it meanwhile.",
        ),
        (Asks::WouldTell, " The server may tell the others."),
        (Asks::LosesSomething, " Something of it would be lost."),
        (Asks::WasItDone, " Nobody can say whether it was saved."),
        (
            Asks::WholeSeries,
            " It would be a change of the whole series.",
        ),
        (
            Asks::WouldComeBack,
            " Meetings that were called off would come back.",
        ),
        (
            Asks::WhichMeeting,
            " The series was moved, and it isn't clear which meeting was meant.",
        ),
        (Asks::MailedInstead, " Your answer goes out by mail."),
        (Asks::Unknown, " A newer my-mail stopped it and knows why."),
    ] {
        assert_eq!(why_stopped(asks, Deed::Change), words);
    }
    // Nothing is saved where something is deleted.
    for deed in [Deed::Delete, Deed::DeleteLater] {
        assert_eq!(why_stopped(Asks::WasItDone, deed), "");
        assert_eq!(and_tell_them(deed), "Cancel and tell them");
    }
    assert_eq!(and_tell_them(Deed::Answer), "Send my answer");
    assert_eq!(and_tell_them(Deed::Move), "Move and tell them");
    for deed in [Deed::Change, Deed::ChangeLater, Deed::Make] {
        assert_eq!(and_tell_them(deed), "Save and tell them");
    }
}

#[test]
fn an_undo_that_comes_too_late_says_what_stands() {
    for doing in [
        Doing::Make("Thu 17 December, 12:00".to_owned()),
        Doing::Time("Thu 17 December, 13:00".to_owned()),
        Doing::Change,
        Doing::Move {
            to: "Team".to_owned(),
            series: false,
        },
        Doing::Copy("Team".to_owned()),
    ] {
        assert_eq!(
            too_late(&doing, "Lunch"),
            "Too late to take that back: “Lunch” is saved."
        );
    }
    assert_eq!(
        too_late(&Doing::Delete, "Lunch"),
        "Too late to take that back: “Lunch” is cancelled."
    );
    for doing in [
        Doing::Answer(Answer::Declined, String::new()),
        Doing::Propose(String::new()),
    ] {
        assert_eq!(
            too_late(&doing, "Lunch"),
            "Too late to take that back: your answer to “Lunch” is sent."
        );
    }
}

#[test]
fn what_the_later_meetings_lose_is_named_one_by_one() {
    let calendar = calendar(NOW);
    let losses = CutLosses {
        changed: vec![
            change(29, &[CutPart::Time, CutPart::Place]),
            LostChange {
                invited: vec![who("Paul Novak")],
                answers: 2,
                ..change(
                    30,
                    &[
                        CutPart::Description,
                        CutPart::People,
                        CutPart::Answers,
                        CutPart::Other,
                    ],
                )
            },
            change(31, &[CutPart::Repeats, CutPart::People]),
        ],
        answers: vec![
            answer("Lena Fischer", Answer::Accepted, "", 0),
            answer("Sam Lee", Answer::Accepted, "", 0),
            answer("Mateo Ruiz", Answer::Tentative, "", 0),
            answer("Priya Raman", Answer::Declined, "", 0),
        ],
        online: Some(LinkLoss::Another(MeetingService::Teams)),
        files: vec!["plan.pdf".to_owned(), "notes.txt".to_owned()],
        other: vec!["X-ROOM".to_owned()],
    };
    let lines = cut_lines(&losses, AccountKind::WorkOrSchool, &calendar);
    assert_eq!(
        titles(&lines),
        [
            "3 later meetings lose what is different in them",
            "4 people are asked again",
            "There is a new Teams link",
            "2 files don't come along",
            "Something my-mail doesn't know goes too",
        ]
    );
    let days = &lines[0].days;
    assert_eq!(
        days[0],
        (
            "Tue 29 December".to_owned(),
            "other time, other place".to_owned()
        )
    );
    assert_eq!(
        days[1].1,
        "its own description, Paul Novak invited, 2 answers to this day only, and something else"
    );
    assert_eq!(days[2].1, "something else");
    assert_eq!(
        lines[1].words,
        "Their answers go: 2 had said yes, 1 maybe, 1 no."
    );
    assert!(
        lines[2]
            .words
            .ends_with("Its chat and notes stay with the old one.")
    );
    assert_eq!(
        lines[3].words,
        "plan.pdf and notes.txt stay with the old series. Attach them to the new one if they are needed."
    );
    assert_eq!(
        (lines[4].words.as_str(), lines[4].code.as_str()),
        ("1 unknown field", "X-ROOM")
    );

    // Google has no chat in it; whoever wrote something stands there with it.
    let losses = CutLosses {
        changed: Vec::new(),
        answers: vec![answer("Lena Fischer", Answer::Accepted, "I'll be late", 2)],
        files: vec!["plan.pdf".to_owned()],
        online: Some(LinkLoss::None(Some(MeetingService::Zoom))),
        ..losses
    };
    let lines = cut_lines(&losses, AccountKind::Gmail, &calendar);
    assert_eq!(lines[0].title, "1 person is asked again");
    let row = |a: &str, b: &str, c: &str, d: &str| (a.into(), b.into(), c.into(), d.into());
    assert_eq!(
        lines[0].people,
        [row(
            "LF",
            "Lena Fischer",
            "Accepted",
            "“I'll be late”, brings 2 more"
        )]
    );
    assert_eq!(lines[0].words, "");
    assert!(lines[1].warning && lines[1].words.contains("are from Zoom"));
    assert!(
        lines[2]
            .words
            .starts_with("plan.pdf stays with the old series.")
    );
}

#[test]
fn a_series_at_microsoft_may_bring_called_off_meetings_back() {
    let losses = WholeLosses {
        changed: vec![change(22, &[CutPart::Title])],
        called_off: vec![on(29), on(30)],
    };
    let lines = whole_lines(&losses, &calendar(NOW));
    assert_eq!(
        titles(&lines),
        [
            "1 meeting loses what is different in it",
            "2 called-off meetings may come back"
        ]
    );
    assert_eq!(
        lines[1].words,
        "Tue 29 December and Wed 30 December. The people in them could be invited again."
    );
}

#[test]
fn a_move_names_its_mails_and_what_the_other_calendar_cant_keep() {
    let calendar = calendar(NOW);
    let losses = MoveLosses {
        event: CutLosses {
            answers: vec![answer("Sam Lee", Answer::Accepted, "", 0)],
            files: vec!["plan.pdf".to_owned()],
            online: Some(LinkLoss::None(None)),
            ..CutLosses::default()
        },
        fields: vec![
            EventField::Privacy,
            EventField::Reminder,
            EventField::Description,
            EventField::Title,
            EventField::Place,
            EventField::Time,
            EventField::Repeats,
        ],
    };
    let mails = |two, only_cancelled| MoveMails {
        two,
        only_cancelled,
    };
    let lines = move_lines(mails(1, 0), false, &losses, AccountKind::Gmail, &calendar);
    assert_eq!(
        titles(&lines),
        [
            "1 person gets two mails",
            "The new meeting has no way to join",
            "1 file is deleted with the old event",
            "It isn't private there",
            "Some things are different there",
        ]
    );
    assert_eq!(
        lines[0].words,
        "An invitation to the new meeting, and the cancellation of this one. They are asked again: 1 had said yes."
    );
    assert_eq!(
        lines[2].words,
        "plan.pdf. Go back to save it first if it is needed."
    );
    assert_eq!(
        lines[4].days,
        [
            ("Reminders".to_owned(), "not all of them".to_owned()),
            ("Text".to_owned(), "without formatting".to_owned()),
            ("Title".to_owned(), "cut short".to_owned()),
            ("Place".to_owned(), "cut short".to_owned()),
            ("Time".to_owned(), "in one fixed time zone".to_owned()),
            (
                "Short months".to_owned(),
                "left out, or on their last day".to_owned()
            ),
        ]
    );
    assert_eq!(
        move_lines(
            mails(0, 0),
            true,
            &MoveLosses::default(),
            AccountKind::Gmail,
            &calendar
        ),
        []
    );
    for (mails, expected) in [
        (mails(0, 1), vec!["1 person only gets a cancellation"]),
        (
            mails(4, 2),
            vec!["4 people get two mails", "2 people only get a cancellation"],
        ),
    ] {
        let nothing = MoveLosses::default();
        let lines = move_lines(mails, false, &nothing, AccountKind::Gmail, &calendar);
        assert_eq!(titles(&lines), expected);
        let last = lines.last().expect("a line");
        assert_eq!(
            (last.icon, last.words.as_str()),
            (
                "people",
                "They were invited to single meetings, which don't come along."
            )
        );
    }
}

#[test]
fn a_move_nobody_is_told_of_leaves_the_old_meeting_with_the_others() {
    let calendar = calendar(NOW);
    let nothing = MoveLosses::default();
    for (two, only_cancelled, title, words) in [
        (
            3,
            1,
            "4 people aren't told",
            "The old meeting stays in their calendars, and they don't know of the new one.",
        ),
        (
            1,
            0,
            "1 person isn't told",
            "The old meeting stays in that person's calendar, and that person doesn't know of the new one.",
        ),
    ] {
        let mails = MoveMails {
            two,
            only_cancelled,
        };
        let lines = move_lines(mails, true, &nothing, AccountKind::Personal, &calendar);
        assert_eq!(titles(&lines), [title]);
        assert_eq!(lines[0].words, words);
    }
}

/// A single event that went from Work to Personal, and how it stands.
fn moving(stands: Stands) -> (WaitingChange, Moving, Route) {
    let moved = Moving {
        events: Vec::new(),
        is_series: false,
        from: None,
        to: None,
        come_back: Vec::new(),
        has_begun: true,
        is_late: false,
        is_said: false,
        begins_anew: true,
    };
    let change = WaitingChange {
        id: my_mail_core::calendar::ItemChangeId::from_raw(9).expect("a change"),
        step: 1,
        account: account(AccountKind::Gmail, "alex@example.com").id,
        key: None,
        title: "Design review".to_owned(),
        deed: Deed::Move,
        stands,
        guests: 0,
        needed_by: Vec::new(),
        told: my_mail_core::calendar::ToldGuests::default(),
        told_before: my_mail_core::calendar::ToldGuests::default(),
        moved: Some(moved.clone()),
    };
    let route = Route {
        from: "Work · Calendar".to_owned(),
        to: "Personal · Calendar".to_owned(),
        there: "Personal".to_owned(),
        server: "Google",
    };
    (change, moved, route)
}

#[test]
fn a_move_names_the_calendars_and_the_server_it_can_be() {
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    let home = account(AccountKind::Personal, "alex@example.org");
    let google = account(AccountKind::Gmail, "alex@example.net");
    let mut data = MailData::default();
    data.apply(&my_mail_core::Event::Accounts(vec![
        work.clone(),
        home.clone(),
        google.clone(),
    ]));
    let place = |account: &my_mail_core::AccountSummary| {
        Some(MovePlace {
            calendar: my_mail_core::CalendarId::from_raw(1).expect("a calendar"),
            account: account.id,
            name: "Calendar".to_owned(),
        })
    };
    let (_, moved, _) = moving(Stands::Failed(WhyNot::Refused));
    let route = |from, to| {
        Route::of(
            &Moving {
                from,
                to,
                ..moved.clone()
            },
            &data,
        )
    };
    let both = route(place(&work), place(&home));
    assert_eq!(both.server, "Microsoft");
    assert_eq!(both.from, format!("{} · Calendar", data.name(work.id)));
    assert_eq!(both.to, format!("{} · Calendar", data.name(home.id)));
    assert_eq!(both.there, data.name(home.id));
    // Either of two can have refused it.
    assert_eq!(route(place(&work), place(&google)).server, "The server");
    let nowhere = route(None, None);
    assert_eq!((nowhere.from.as_str(), nowhere.to.as_str()), ("", ""));
}

#[test]
#[allow(clippy::too_many_lines, reason = "a table of sentences")]
fn the_notice_of_a_move_says_why_and_where_the_event_is() {
    let calendar = calendar(NOW);
    let said = |stands| {
        let (change, moved, route) = moving(stands);
        why_not_moved(&change, &moved, &route, &calendar)
    };
    let rest = "It is still in Work · Calendar, as it was. Nothing of it is left in Personal.";
    for (why, reason) in [
        (WhyNot::Refused, "Google refused it."),
        (WhyNot::TooLarge, "It is too large for that calendar."),
        (WhyNot::NoRoom, "There is no room left in Personal."),
        (WhyNot::NotAllowed, "You may not add events there."),
        (WhyNot::CalendarGone, "That calendar isn't there any more."),
    ] {
        assert_eq!(
            said(Stands::Failed(why)),
            ("This event wasn't moved", format!("{reason} {rest}"))
        );
    }
    let (_, words) = said(Stands::Asks(Asks::ChangedElsewhere));
    assert_eq!(
        words,
        "Somebody else changed it while it was being moved. It is still in Work · Calendar. Nothing of it is left in Personal."
    );
    // Guests may have been told before it stopped.
    let (mut change, mut moved, route) = moving(Stands::Failed(WhyNot::Refused));
    (change.guests, change.told.invited) = (4, true);
    let (_, words) = why_not_moved(&change, &moved, &route, &calendar);
    assert!(words.ends_with(
        " The 4 people may have got an invitation and its cancellation. This meeting still takes place."
    ));
    change.guests = 1;
    let (_, words) = why_not_moved(&change, &moved, &route, &calendar);
    assert!(words.contains(" The other person may have got an invitation "));
    // The calendars are gone, and it never got to a server.
    moved.has_begun = false;
    change.told.invited = false;
    let (_, words) = why_not_moved(&change, &moved, &Route::default(), &calendar);
    assert_eq!(words, "refused it. It is still where it was.");

    let (change, mut moved, route) = moving(Stands::Asks(Asks::WouldComeBack));
    moved.is_series = true;
    for (days, words) in [
        (
            vec![],
            "Some of its meetings were called off, and Personal · Calendar would bring them back.",
        ),
        (
            vec![22],
            "Tue 22 December was called off, and Personal · Calendar would bring it back.",
        ),
        (
            vec![22, 29],
            "Tue 22 December and Tue 29 December were called off, and Personal · Calendar would bring them back.",
        ),
        (
            vec![15, 22, 23, 29, 30],
            "Tue 15 December, Tue 22 December, Wed 23 December and 2 more were called off, and Personal · Calendar would bring them back.",
        ),
    ] {
        moved.come_back = days.into_iter().map(on).collect();
        let (title, said) = why_not_moved(&change, &moved, &route, &calendar);
        assert_eq!(title, "This series wasn't moved");
        assert_eq!(
            said,
            format!("{words} The series is still in Work · Calendar, as it was.")
        );
    }

    let (change, mut moved, route) = moving(Stands::Failed(WhyNot::NotSeen));
    moved.begins_anew = false;
    let (title, words) = why_not_moved(&change, &moved, &route, &calendar);
    assert_eq!(title, "Not moved completely");
    let toast = not_moved("Lunch", change.stands, &moved, &route);
    assert!(toast.contains("may be in both calendars"));
    assert!(words.starts_with("my-mail couldn't find out how far the move came, so it may be in both calendars. Try again,"));
    assert!(words.ends_with(
        " To end it yourself, delete the one you don't want in the provider's own app."
    ));

    // It is known to be in both.
    let (change, mut moved, route) = moving(Stands::Failed(WhyNot::BothStay));
    moved.begins_anew = false;
    let toast = not_moved("Lunch", change.stands, &moved, &route);
    assert_eq!(
        toast,
        "“Lunch” is in both calendars: somebody changed the new one while it was being moved."
    );
    let (title, words) = why_not_moved(&change, &moved, &route, &calendar);
    assert_eq!(title, "Not moved completely");
    assert_eq!(
        words,
        "Somebody changed the new one while it was being moved, so my-mail deleted neither, and it is in both calendars. Delete the one you don't want, then try again, and my-mail goes on from there."
    );
}

/// "Work" would be the account it is still in.
#[test]
fn within_one_account_the_calendar_is_named_that_has_nothing_left() {
    let (change, mut moved, mut route) = moving(Stands::Failed(WhyNot::Refused));
    let place = |raw, name: &str| MovePlace {
        calendar: my_mail_core::CalendarId::from_raw(raw).expect("a calendar"),
        account: change.account,
        name: name.to_owned(),
    };
    moved.from = Some(place(1, "Calendar"));
    moved.to = Some(place(2, "Team"));
    (route.to, route.there) = ("Work · Team".to_owned(), "Work".to_owned());
    let (_, words) = why_not_moved(&change, &moved, &route, &calendar(NOW));
    assert_eq!(
        words,
        "Google refused it. It is still in Work · Calendar, as it was. Nothing of it is left in Work · Team."
    );
}

#[test]
fn an_event_on_its_way_says_where_it_can_be() {
    let (_, mut moved, _) = moving(Stands::Failed(WhyNot::Refused));
    let (title, words) = on_its_way(&moved);
    assert_eq!(title, "");
    assert_eq!(
        words,
        "Still being moved. Other devices may show it in both calendars. my-mail goes on by itself."
    );
    moved.has_begun = false;
    assert_eq!(
        on_its_way(&moved).1,
        "Still being moved. my-mail goes on by itself."
    );
    (moved.has_begun, moved.is_late) = (true, true);
    let (title, words) = on_its_way(&moved);
    assert_eq!(title, "Not moved completely");
    assert!(words.starts_with("my-mail keeps trying. To end it yourself,"));
}

#[test]
fn a_series_is_said_with_its_end() {
    let calendar = calendar(NOW);
    let rule = |every, on, ends| Repeats::By(RepeatRule { every, on, ends });
    let weekly = |days: &[RepeatDay]| RepeatOn::Weeks {
        days: days.iter().copied().collect::<Weekdays>(),
        starts: RepeatDay::Monday,
    };
    let said = |rule: &Repeats| repeats_until(rule, &calendar);
    let tuesday = weekly(&[RepeatDay::Tuesday]);
    assert_eq!(
        said(&rule(2, tuesday, RepeatEnd::On(day(29)))),
        "Every second Tuesday until 29 December 2026"
    );
    assert_eq!(
        said(&rule(1, tuesday, RepeatEnd::After(8))),
        "Every Tuesday, 8 times"
    );
    assert_eq!(
        said(&rule(1, RepeatOn::Days, RepeatEnd::Never)),
        "Every day"
    );
    let last_friday = RepeatOn::MonthWeekday(WhichWeek::Last, RepeatDay::Friday);
    assert!(said(&rule(1, last_friday, RepeatEnd::Never)).contains("last Friday"));
}

#[test]
fn a_day_of_another_year_has_its_year() {
    let calendar = calendar(NOW);
    assert_eq!(date(day(29), &calendar), "29 December");
    assert_eq!(date(day(31).plus(1), &calendar), "1 January 2027");
    let noon = LocalTime::new(day(29), 12, 0, 0).expect("noon");
    assert_eq!(day_of(OccurrenceKey::Utc(noon)), day(29));
}
