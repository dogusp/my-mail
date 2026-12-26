//! The words about the calendars themselves. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::Subject;
use my_mail_core::calendar::{Asks, CalendarContents, EventId, ItemChangeId, ToldGuests};

use super::super::calendar_rows::tests::day;
use super::super::when::tests::{NOW, calendar};
use super::*;
use my_mail_core::{AccountId, Timestamp};

const MINUTE: i64 = 60_000;

fn next(title: &str, time: OccurrenceTime) -> NextEvent {
    NextEvent {
        event: EventId::from_raw(1).expect("an event"),
        title: Subject::new(title),
        time,
    }
}

/// Friday 18 December, 10:00 to 11:00.
fn tomorrow() -> OccurrenceTime {
    let at = |minutes: i64| Timestamp::from_unix_millis(NOW + minutes * MINUTE);
    OccurrenceTime::Timed(at(24 * 60), at(25 * 60))
}

fn asked(contents: CalendarContents, for_new: &str) -> Question {
    let goes = Goes {
        contents,
        new_events_go_to: None,
    };
    question("Team events", &goes, for_new, &calendar(NOW))
}

fn lines(contents: CalendarContents) -> Vec<String> {
    let asked = asked(contents, "");
    let all = asked.text.lines().chain(asked.details.lines());
    all.map(str::to_owned).collect()
}

#[test]
fn everything_that_goes_with_a_calendar_is_said() {
    let contents = CalendarContents {
        events: 214,
        is_all: true,
        next: Some(next("Offsite", tomorrow())),
        invited: vec![next("Offsite", tomorrow()), next("Review", tomorrow())],
        invited_count: 3,
        changes: 2,
    };
    let asked = asked(contents, "Work · Calendar");
    assert_eq!(asked.title, "Delete “Team events”?");
    assert_eq!(
        asked.text,
        "Its 214 events are deleted too. This can't be undone."
    );
    assert_eq!(
        asked.details.lines().collect::<Vec<_>>(),
        [
            "The next one is “Offsite”, Fri 18 December, 10:00.",
            "You invited people to “Offsite” and 2 more. They may not be told. Cancel those first if they should know.",
            "2 changes that aren't saved online yet are lost.",
            "New events go to Work · Calendar from then on.",
        ]
    );
    assert_eq!(
        asked.remark,
        "If you share it with others, they lose it too."
    );
}

#[test]
fn only_what_is_so_is_said() {
    for (events, is_all, expected) in [
        (0, true, "It has no events. This can't be undone."),
        (
            1,
            true,
            "Its only event is deleted too. This can't be undone.",
        ),
        (
            0,
            false,
            "Its events are deleted too. This can't be undone.",
        ),
        (
            1,
            false,
            "Its events are deleted too, at least 1 of them. This can't be undone.",
        ),
        (
            214,
            false,
            "Its events are deleted too, at least 214 of them. This can't be undone.",
        ),
    ] {
        let contents = CalendarContents {
            events,
            is_all,
            ..CalendarContents::default()
        };
        assert_eq!(lines(contents), [expected]);
    }
    let one = CalendarContents {
        events: 1,
        is_all: true,
        next: Some(next("", OccurrenceTime::AllDay(day(20), day(21)))),
        invited: vec![next("Offsite", tomorrow())],
        invited_count: 1,
        changes: 1,
    };
    assert_eq!(
        lines(one)[1..],
        [
            "The next one is “(No title)”, Sun 20 December.",
            "You invited people to “Offsite”. They may not be told. Cancel it first if they should know.",
            "1 change that isn't saved online yet is lost.",
        ]
    );
}

#[test]
fn why_a_calendar_cannot_be_deleted() {
    let said = |removal| why_off(removal, "Google");
    assert_eq!(
        said(Removal::Main),
        "Invitations arrive here, so it can't be deleted."
    );
    assert_eq!(said(Removal::NotAllowed), "Google doesn't allow it.");
    assert_eq!(said(Removal::Offline), "You're offline.");
    assert_eq!(said(Removal::StillMoving), "An event is still being moved.");
    for on in [Removal::Yes, Removal::FromList, Removal::Going] {
        assert_eq!(said(on), "");
    }
    assert_eq!(
        not_deleted(true, "Calendar", "Work", "Microsoft", false),
        "Invitations to Work arrive in “Calendar”, so it can't be deleted. You can hide it."
    );
    assert_eq!(
        not_deleted(true, "Calendar", "Work", "Microsoft", true),
        "Invitations to Work arrive in “Calendar”, so it can't be deleted."
    );
    assert_eq!(
        not_deleted(false, "Birthdays", "Personal", "Google", false),
        "Google doesn't allow “Birthdays” to be deleted. You can hide it."
    );
}

#[test]
fn a_colleague_s_leaves_the_list() {
    assert_eq!(
        taken_out("Mara Lindqvist"),
        "Took “Mara Lindqvist” out of your list. Mara still has it."
    );
    assert_eq!(
        taken_out("Lindqvist, Mara"),
        "Took “Lindqvist, Mara” out of your list. Mara still has it."
    );
    assert_eq!(
        has_changes(2),
        "2 changes in this calendar aren't saved online yet. Take it out of your list when they are."
    );
    assert_eq!(
        has_changes(1),
        "1 change in this calendar isn't saved online yet. Take it out of your list when it is."
    );
}

#[test]
fn what_is_wrong_with_a_name() {
    let said = |why| name_problem(why, "  Team \t events ", "Google");
    assert_eq!(
        said(ListCannot::NoName).as_deref(),
        Some("A calendar needs a name.")
    );
    assert_eq!(
        said(ListCannot::NameTooLong).as_deref(),
        Some("That name is too long.")
    );
    assert_eq!(
        said(ListCannot::NameTaken).as_deref(),
        Some("There is already a calendar called Team events here.")
    );
    assert_eq!(
        said(ListCannot::NotAllowed).as_deref(),
        Some("Google doesn't allow it.")
    );
    assert_eq!(
        said(ListCannot::NotWritten).as_deref(),
        Some("my-mail couldn't write its data on this computer.")
    );
    assert_eq!(said(ListCannot::Gone), None);
}

#[test]
fn a_server_that_does_not_take_it() {
    let said = |deed, stands| {
        let change = WaitingChange {
            id: ItemChangeId::from_raw(1).expect("a change"),
            step: 1,
            account: AccountId::random(),
            key: None,
            title: "Team events".to_owned(),
            deed,
            stands,
            guests: 0,
            needed_by: Vec::new(),
            told: ToldGuests::default(),
            told_before: ToldGuests::default(),
            moved: None,
        };
        not_changed(&change, "Google")
    };
    let failed = Stands::Failed;
    for (deed, stands, expected) in [
        (
            Deed::DeleteCalendar,
            failed(WhyNot::NoAnswer),
            "Couldn't delete “Team events”. It is still there with its events.",
        ),
        (
            Deed::ChangeCalendar,
            failed(WhyNot::NoAnswer),
            "Couldn't save “Team events”. Google didn't answer.",
        ),
        (
            Deed::MakeCalendar,
            failed(WhyNot::NotAllowed),
            "Couldn't save “Team events”. Google doesn't allow it.",
        ),
        (
            Deed::MakeCalendar,
            Stands::Asks(Asks::WasItDone),
            "Couldn't save “Team events”. Nobody can say whether it was saved.",
        ),
        (
            Deed::MakeCalendar,
            Stands::OnItsWay {
                undo_until: None,
                retry_at: None,
            },
            "Couldn't save “Team events”.",
        ),
    ] {
        assert_eq!(said(deed, stands), expected);
    }
}

#[test]
fn the_name_is_marked_in_what_a_drag_says() {
    let said = |name| drop_text(name);
    assert_eq!(
        said("Team events"),
        ("Move to Team events".to_owned(), "8+11".to_owned())
    );
    // As Qt counts: this sign is two.
    assert_eq!(said("🎂").1, "8+2");
}
