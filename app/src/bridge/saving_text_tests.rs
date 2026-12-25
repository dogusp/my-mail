use my_mail_core::{AccountId, ExportId, ExportKind};

use super::super::mail_data::tests::account;
use super::*;

fn thing(
    what: ExportThingLoss,
    title: Option<&str>,
    name: Option<&str>,
    count: Option<u64>,
) -> ExportThingLossRow {
    ExportThingLossRow {
        id: 1,
        shelf: 1,
        title: title.map(ToOwned::to_owned),
        what,
        name: name.map(ToOwned::to_owned),
        count,
    }
}

fn shelf(is_contacts: bool, state: ExportShelfState) -> ExportShelfRow {
    ExportShelfRow {
        export: ExportId::new(1),
        shelf: 1,
        is_contacts,
        name: if is_contacts { "" } else { "Rowing" }.to_owned(),
        state,
        why: None,
        items: 0,
        unreadable: 0,
        losses: 0,
    }
}

fn some_account() -> AccountId {
    account(my_mail_core::AccountKind::Personal, "alex@example.org").id
}

fn row(chosen: u64) -> ExportRow {
    ExportRow {
        export: ExportId::new(1),
        account: some_account(),
        kind: ExportKind::Mbox,
        place: "/srv/Documents/Personal".into(),
        state: ExportState::Running,
        reason: None,
        until: None,
        after: None,
        chosen,
        written: chosen,
        failed: 0,
        left: None,
        ended: None,
    }
}

#[test]
fn every_loss_of_an_event_has_its_words() {
    use ExportThingLoss as Loss;
    let title = Some("Team lunch");
    for (what, name, count, words) in [
        (
            Loss::File,
            Some("Plan.pdf"),
            None,
            "Plan.pdf · this attached file is missing",
        ),
        (Loss::File, None, None, "an attached file is missing"),
        (
            Loss::MailReminder,
            None,
            None,
            "a reminder by mail was left out",
        ),
        (
            Loss::People,
            None,
            Some(1),
            "1 person is missing, my-mail couldn't read who it is",
        ),
        (
            Loss::People,
            None,
            Some(1200),
            "1,200 people are missing, my-mail couldn't read who they are",
        ),
        (
            Loss::Answer,
            None,
            None,
            "your answer to the invitation is missing",
        ),
        (
            Loss::Zone,
            None,
            None,
            "its time zone couldn't be read, check the time",
        ),
        (
            Loss::Repeats,
            None,
            None,
            "only its first time is saved, as a file can't say how it repeats",
        ),
        (
            Loss::Detail,
            Some("locations"),
            None,
            "what the server calls “locations” is missing",
        ),
        (
            Loss::Detail,
            Some("fileAses"),
            None,
            "the name each contact is filed under is missing",
        ),
        (Loss::Detail, None, None, "something is missing"),
        (
            Loss::OwnField,
            Some("Shoe size"),
            None,
            "the field “Shoe size” is missing",
        ),
        (Loss::OwnField, None, None, "something is missing"),
        (Loss::Something, None, None, "something is missing"),
    ] {
        assert_eq!(
            loss(&thing(what, title, name, count)),
            format!("Team lunch · {words}")
        );
    }
}

#[test]
fn a_loss_of_the_whole_file_begins_with_a_capital() {
    use ExportThingLoss as Loss;
    for (what, name, count, words) in [
        (
            Loss::Pictures,
            None,
            None,
            "The pictures of the contacts are missing, as the server doesn't give them out with the contacts",
        ),
        (
            Loss::EmptyGroup,
            Some("Board"),
            None,
            "The group “Board” is missing, as nobody is in it",
        ),
        (
            Loss::EmptyGroup,
            None,
            None,
            "A group is missing, as nobody is in it",
        ),
        (
            Loss::Books,
            None,
            Some(2),
            "2 address books are in one file, which doesn't say who was in which",
        ),
        (
            Loss::Books,
            None,
            None,
            "Several address books are in one file, which doesn't say who was in which",
        ),
        (
            Loss::BookGone,
            None,
            None,
            "An address book was deleted meanwhile, contacts of it may be missing",
        ),
        (
            Loss::Unsent,
            None,
            Some(1),
            "1 change you made is missing, as the server doesn't have it yet",
        ),
        (
            Loss::Unsent,
            None,
            Some(3),
            "3 changes you made are missing, as the server doesn't have them yet",
        ),
        (
            Loss::CalledOff,
            None,
            Some(2),
            "2 meetings that were called off are in the file as if they took place",
        ),
        (
            Loss::CalledOff,
            None,
            Some(1),
            "1 meeting that was called off is in the file as if it took place",
        ),
        (Loss::Something, None, None, "Something is missing"),
    ] {
        assert_eq!(loss(&thing(what, None, name, count)), words);
        // An event without a title is one with nothing before it.
        assert_eq!(loss(&thing(what, Some(" "), name, count)), words);
    }
}

#[test]
fn names_of_strangers_stay_on_one_line() {
    let own = thing(
        ExportThingLoss::File,
        Some("Team\nlunch\u{202e}"),
        Some(&"a".repeat(300)),
        None,
    );
    let said = loss(&own);
    assert!(!said.contains(['\n', '\u{202e}']), "{said}");
    assert!(said.chars().count() < 200, "{said}");
}

#[test]
fn a_calendar_or_contacts_without_a_file_say_why() {
    use ExportShelfState::{Failed, Ready, Waiting};
    let said = |is_contacts, state, why| {
        let own = ExportShelfRow {
            why,
            ..shelf(is_contacts, state)
        };
        let line = lines(&row(0), &[&own]).remove(0);
        assert_eq!(line.sign, "warning");
        (line.text, line.more)
    };
    for (why, calendar, contacts) in [
        (
            Some(ExportLoss::Gone),
            "It isn't in the account any more.",
            "They aren't in the account any more.",
        ),
        (
            Some(ExportLoss::TooSlow),
            "The connection was too slow for it.",
            "The connection was too slow for them.",
        ),
        (
            Some(ExportLoss::TooLarge),
            "It is too large to be saved.",
            "They are too large to be saved.",
        ),
        (
            Some(ExportLoss::Refused),
            "The server didn't give it out.",
            "The server didn't give them out.",
        ),
        (Some(ExportLoss::Something), "", ""),
        (None, "", ""),
    ] {
        let own = |text: &str, more: &str| (text.to_owned(), more.to_owned());
        assert_eq!(
            said(false, Failed, why),
            own("Rowing isn't saved", calendar)
        );
        assert_eq!(
            said(true, Failed, why),
            own("The contacts aren't saved", contacts)
        );
    }
    assert_eq!(
        said(false, Failed, Some(ExportLoss::NotSent)).1,
        "It is only on this computer: the server doesn't have it yet."
    );
    for state in [Waiting, Ready] {
        assert_eq!(said(true, state, None).1, "Saving was stopped before that.");
    }
}

#[test]
fn the_lines_of_the_end_count_what_is_in_each_file() {
    let whole = ExportShelfRow {
        items: 1,
        unreadable: 2,
        losses: 1200,
        ..shelf(false, ExportShelfState::Whole)
    };
    let contacts = ExportShelfRow {
        items: 312,
        ..shelf(true, ExportShelfState::Whole)
    };
    let mut mail = row(10);
    (mail.written, mail.failed) = (9, 1);
    let lines = lines(&mail, &[&whole, &contacts]);
    let lines: Vec<_> = (lines.iter())
        .map(|line| (line.sign, line.text.as_str(), line.more.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("warning", "9 messages, 1 couldn't be saved", ""),
            (
                "warning",
                "Rowing: 1 event",
                "2 events couldn't be read. 1,200 things are missing."
            ),
            ("check", "312 contacts", ""),
        ]
    );
}

#[test]
fn an_empty_calendar_is_saved_like_any_other() {
    let empty = shelf(false, ExportShelfState::Whole);
    assert_eq!(written(&row(0), &[&empty]), "0 events");
    assert!(!is_any_lacking(&[&empty]));
    assert!(is_any_saved(&[&empty]));
}

#[test]
fn what_stops_is_said_in_one_sentence() {
    use ImportKind::{Calendar, Contacts, Mail};
    assert_eq!(
        (has_stopped(&[]), stops(&[])),
        (String::new(), String::new())
    );
    for (kinds, words) in [
        (&[Mail][..], "mail"),
        (&[Calendar][..], "calendars"),
        (&[Calendar, Contacts][..], "calendars and contacts"),
        (
            &[Mail, Calendar, Contacts][..],
            "mail, calendars and contacts",
        ),
    ] {
        assert_eq!(
            has_stopped(kinds),
            format!(" Saving its {words} as files has stopped.")
        );
        assert_eq!(
            stops(kinds),
            format!(" Saving its {words} as files stops. The files that are there stay.")
        );
    }
}

#[test]
fn more_than_can_be_named_are_counted() {
    assert_eq!(more_missing(1), "1 more is missing and isn't in this list");
    assert_eq!(
        more_missing(1204),
        "1,204 more are missing and aren't in this list"
    );
}
