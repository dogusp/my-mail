//! What is said of the user's actions (DESIGN §3.8, §3.12, §6): the toasts of what was done, taken back
//! or refused, and the notes over a message. Plain Rust, tested without Qt.

use my_mail_core::{
    ActionCommand, ActionDone, ActionFailed, ActionKind, ActionUndone, CategoryName,
    CategoryProblem, Classification, Command, FailureReason, FlagChange, FlagDates, FolderName,
    FolderProblem, MailCommand, Subject, Timestamp, message_count,
};

use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// The longest part of a subject a toast repeats, in characters.
const SUBJECT: usize = 60;

/// A toast, and what its second button does.
pub(crate) type Told = (Notice, Option<(&'static str, Offer)>);

/// Has the core do this.
pub(crate) fn act(command: ActionCommand) -> Command {
    Command::Mail(MailCommand::Do(command))
}

/// "12 messages", or the subject of the one: “Budget for the offsite”.
fn named(messages: u32, subject: Option<&Subject>) -> String {
    match subject {
        Some(subject) if messages == 1 => quoted(subject),
        _ => message_count(messages),
    }
}

fn quoted(subject: &Subject) -> String {
    let text = subject.as_str();
    if text.is_empty() {
        return "“(No subject)”".to_owned();
    }
    match text.char_indices().nth(SUBJECT) {
        None => format!("“{text}”"),
        Some((end, _)) => format!("“{}…”", text[..end].trim_end()),
    }
}

/// The toast of something done; `None` when its row shows it. `labels`: its account has labels in place of categories.
pub(crate) fn done(done: &ActionDone, calendar: &Calendar, labels: bool) -> Option<Told> {
    if !done.toast {
        return None;
    }
    let undo = done.undo.then(|| {
        let undo = ActionCommand::Undo {
            step: Some(done.step),
        };
        ("Undo", Offer::Send(act(undo)))
    });
    let always = done.always_for.then(|| {
        let always = ActionCommand::AlwaysForSender { step: done.step };
        ("Always for this sender", Offer::Send(act(always)))
    });
    let notice = Notice {
        text: words(done, calendar, labels),
        undoable: undo.is_some(),
        offer: undo,
        error: false,
    };
    Some((notice, always))
}

fn words(done: &ActionDone, calendar: &Calendar, labels: bool) -> String {
    let (word, all) = word(labels);
    let what = named(done.messages, done.subject.as_ref());
    let moved = |folder: &str| format!("Moved {what} to {folder}");
    match &done.kind {
        ActionKind::Read(true) | ActionKind::MarkAllRead => format!("Marked {what} as read"),
        ActionKind::Read(false) => format!("Marked {what} as unread"),
        ActionKind::Flag(FlagChange::Set | FlagChange::Until(_)) => format!("Flagged {what}"),
        ActionKind::Flag(FlagChange::Clear) => format!("Cleared the flag of {what}"),
        ActionKind::Flag(FlagChange::Complete) => format!("Marked {what} as complete"),
        ActionKind::Categories { added, removed } => match (&added[..], &removed[..]) {
            ([one], []) => format!("Added {one} to {what}"),
            ([], [one]) => format!("Removed {one} from {what}"),
            _ => format!("Changed the {all} of {what}"),
        },
        ActionKind::Label {
            name,
            inbox,
            folders,
        } => labelled(name, *inbox, folders),
        ActionKind::Move { folder } => moved(folder.as_str()),
        ActionKind::Archive => format!("Archived {what}"),
        ActionKind::Delete => moved("Deleted Items"),
        ActionKind::Junk => moved("Junk Email"),
        ActionKind::NotJunk => moved("Inbox"),
        ActionKind::Focus(to) => {
            let to = match to {
                Classification::Focused => "Focused",
                Classification::Other => "Other",
            };
            match done.messages {
                1 => format!("Moved to {to}"),
                _ => moved(to),
            }
        }
        ActionKind::Snooze(until) => {
            let (day, time) = calendar.ahead(*until);
            match done.messages {
                1 => format!("Snoozed until {day} {time}"),
                _ => format!("Snoozed {what} until {day} {time}"),
            }
        }
        ActionKind::Unsnooze | ActionKind::Woke => back(&what, done.messages, "Inbox"),
        ActionKind::Empty { .. } if done.undo => moved("Deleted Items"),
        ActionKind::DeleteForever | ActionKind::Empty { .. } => {
            format!("Deleted {what} permanently")
        }
        ActionKind::CreateFolder { folder } if done.messages > 0 => moved(folder.as_str()),
        ActionKind::CreateFolder { folder } => format!("Created the folder {}", folder.as_str()),
        ActionKind::RenameFolder { from, to } => {
            format!("Renamed {} to {}", from.as_str(), to.as_str())
        }
        ActionKind::MoveFolder { folder } => format!("Moved the folder {}", folder.as_str()),
        ActionKind::DeleteFolder { folder } => {
            format!("Moved the folder {} to Deleted Items", folder.as_str())
        }
        ActionKind::DeleteFolderForever { folder } => {
            format!("Deleted the folder {} permanently", folder.as_str())
        }
        ActionKind::CreateCategory(name) if done.messages > 0 => format!("Added {name} to {what}"),
        ActionKind::CreateCategory(name) => format!("Created the {word} {name}"),
        ActionKind::RecolourCategory(name) => format!("Changed the colour of {name}"),
        ActionKind::DeleteCategory(name) => format!("Deleted the {word} {name}"),
        _ => "Done".to_owned(),
    }
}

/// "Labelled Travel, out of the Inbox", or out of the folders it was in, as they are called there.
fn labelled(name: &CategoryName, inbox: bool, folders: &[FolderName]) -> String {
    let places: Vec<&str> = inbox
        .then_some("the Inbox")
        .into_iter()
        .chain(folders.iter().map(FolderName::as_str))
        .collect();
    match &places[..] {
        [] => format!("Labelled {name}"),
        [one] => format!("Labelled {name}, out of {one}"),
        [first @ .., last] => {
            format!("Labelled {name}, out of {} and {last}", first.join(", "))
        }
    }
}

/// What they are called in an account: one, and several.
fn word(labels: bool) -> (&'static str, &'static str) {
    if labels {
        ("label", "labels")
    } else {
        ("category", "categories")
    }
}

/// "12 messages are back in Inbox".
fn back(what: &str, messages: u32, folder: &str) -> String {
    let are = if messages == 1 { "is" } else { "are" };
    format!("{what} {are} back in {folder}")
}

/// Whether the messages of a step went to another folder.
fn moves(kind: &ActionKind) -> bool {
    matches!(
        kind,
        ActionKind::Move { .. }
            | ActionKind::Label { .. }
            | ActionKind::Archive
            | ActionKind::Delete
            | ActionKind::Junk
            | ActionKind::NotJunk
            | ActionKind::Snooze(_)
            | ActionKind::Unsnooze
            | ActionKind::Empty { .. }
            | ActionKind::CreateFolder { .. }
    )
}

/// The toast after an undo. It offers nothing and goes by itself.
pub(crate) fn undone(undone: &ActionUndone, labels: bool) -> Notice {
    let (word, _) = word(labels);
    let what = message_count(undone.messages);
    let one = undone.messages == 1;
    let text = match (&undone.back_in, undone.messages) {
        (Some(folder), 1..) => back(&what, undone.messages, folder.as_str()),
        (None, 1..) if moves(&undone.kind) && one => "1 message is back where it was".to_owned(),
        (None, 1..) if moves(&undone.kind) => format!("{what} are back where they were"),
        _ => match &undone.kind {
            ActionKind::CreateFolder { folder } => {
                format!("The folder {} is gone again", folder.as_str())
            }
            ActionKind::RenameFolder { from, .. } => {
                format!("The folder is called {} again", from.as_str())
            }
            ActionKind::DeleteFolder { folder } | ActionKind::MoveFolder { folder } => {
                format!("The folder {} is back where it was", folder.as_str())
            }
            ActionKind::CreateCategory(name) => format!("The {word} {name} is gone again"),
            ActionKind::RecolourCategory(name) => format!("{name} has its colour back"),
            ActionKind::DeleteCategory(name) => format!("The {word} {name} is back"),
            _ if one => "1 message is as it was before".to_owned(),
            _ => format!("{what} are as they were before"),
        },
    };
    Notice {
        text,
        offer: None,
        error: false,
        undoable: false,
    }
}

/// The toast of something the server refused: it stays until it is dismissed.
pub(crate) fn failed(failed: &ActionFailed, labels: bool) -> Notice {
    let (word, all) = word(labels);
    let what = if failed.failed < failed.messages {
        format!("{} of {}", failed.failed, message_count(failed.messages))
    } else {
        named(failed.messages, failed.subject.as_ref())
    };
    let one = failed.failed == 1 && failed.messages == 1;
    let tried = match &failed.kind {
        ActionKind::Read(true) | ActionKind::MarkAllRead => format!("mark {what} as read"),
        ActionKind::Read(false) => format!("mark {what} as unread"),
        ActionKind::Flag(_) => format!("change the flag of {what}"),
        ActionKind::Categories { .. } => format!("change the {all} of {what}"),
        ActionKind::Archive => format!("archive {what}"),
        ActionKind::Delete | ActionKind::DeleteForever | ActionKind::Empty { .. } => {
            format!("delete {what}")
        }
        ActionKind::Snooze(_) => format!("snooze {what}"),
        ActionKind::CreateFolder { folder } if failed.failed == 0 => {
            format!("create the folder {}", folder.as_str())
        }
        ActionKind::RenameFolder { from, .. } => format!("rename the folder {}", from.as_str()),
        ActionKind::MoveFolder { folder } => format!("move the folder {}", folder.as_str()),
        ActionKind::DeleteFolder { folder } | ActionKind::DeleteFolderForever { folder } => {
            format!("delete the folder {}", folder.as_str())
        }
        ActionKind::CreateCategory(name) => format!("create the {word} {name}"),
        ActionKind::RecolourCategory(name) => format!("change the colour of {name}"),
        ActionKind::DeleteCategory(name) => format!("delete the {word} {name}"),
        _ => format!("move {what}"),
    };
    let mut text = format!("Couldn't {tried}.");
    if let Some(why) = why(failed.reason, &failed.kind, labels) {
        text.push(' ');
        text.push_str(why);
    }
    if failed.failed > 0 {
        let (they, were) = if one {
            ("It's", "it was")
        } else {
            ("They're", "they were")
        };
        let back = match &failed.back_in {
            Some(folder) if moves(&failed.kind) => format!("in {}", folder.as_str()),
            _ => format!("as {were}"),
        };
        for word in [" ", they, " back ", &back, "."] {
            text.push_str(word);
        }
    }
    Notice {
        text,
        offer: failed.try_again.then(|| {
            let again = ActionCommand::TryAgain {
                failure: failed.failure,
            };
            ("Try again", Offer::Send(act(again)))
        }),
        error: true,
        undoable: false,
    }
}

/// The reason, when it tells the user something they can act on.
fn why(reason: FailureReason, kind: &ActionKind, labels: bool) -> Option<&'static str> {
    Some(match reason {
        FailureReason::FolderGone => "The folder is gone.",
        FailureReason::OtherAccount if matches!(kind, ActionKind::Label { .. }) => {
            "The label is in another account."
        }
        FailureReason::OtherAccount => "The folder is in another account.",
        FailureReason::NameTaken
            if matches!(
                kind,
                ActionKind::CreateCategory(_) | ActionKind::RecolourCategory(_)
            ) =>
        {
            if labels {
                "There is already a label of that name."
            } else {
                "There is already a category of that name."
            }
        }
        FailureReason::NameTaken => "There is already a folder of that name.",
        FailureReason::MailboxFull => "The mailbox is full.",
        FailureReason::NotAllowed => "The account isn't allowed to do that.",
        FailureReason::NotEmpty => "New mail came into it.",
        FailureReason::MovedElsewhere => "It was moved somewhere else meanwhile.",
        FailureReason::StillReading => "Its mail is still being read for the first time.",
        FailureReason::NotMadeHere => "It may have been there before.",
        // No answer, a refusal without a reason, and what the core may learn to tell later.
        _ => return None,
    })
}

/// The mail database refused: nothing was changed.
pub(crate) fn not_done() -> Notice {
    Notice {
        text: "Couldn't do that: my-mail couldn't write its data on this computer. Nothing was \
               changed."
            .to_owned(),
        offer: None,
        error: true,
        undoable: false,
    }
}

pub(crate) const STORAGE: &str = "my-mail couldn't write its data on this computer.";

/// Why a folder cannot have this name, or this place.
pub(crate) fn folder_problem(problem: &FolderProblem, name: &str) -> String {
    match problem {
        FolderProblem::NameTaken => {
            return format!("There is already a folder called {} here.", name.trim());
        }
        FolderProblem::NoName => "Give the folder a name.",
        FolderProblem::NameTooLong => "The name is too long.",
        FolderProblem::Standard => "Every mailbox has this folder: it keeps its name.",
        FolderProblem::InsideItself => "A folder can't be inside itself.",
        FolderProblem::Gone => "The folder is gone.",
        FolderProblem::Storage { .. } => STORAGE,
        // It passes by itself, and docs/DESIGN.md has no words for it.
        FolderProblem::NotReadYet => "",
        _ => "The folder can't be changed that way.",
    }
    .to_owned()
}

/// Why a category, or a label where the account has those, cannot have this name.
pub(crate) fn category_problem(problem: &CategoryProblem, name: &str, labels: bool) -> String {
    let word = if labels { "label" } else { "category" };
    match problem {
        CategoryProblem::NameTaken => {
            return format!("There is already a {word} called {}.", name.trim());
        }
        CategoryProblem::NoName => return format!("Give the {word} a name."),
        CategoryProblem::NameTooLong => "The name is too long.",
        CategoryProblem::Gone => "The account is gone.",
        CategoryProblem::Storage { .. } => STORAGE,
        _ => return format!("The {word} can't be changed that way."),
    }
    .to_owned()
}

/// "Back in Inbox tomorrow at 08:00".
pub(crate) fn snoozed(until: Timestamp, calendar: &Calendar) -> String {
    let (day, time) = calendar.ahead(until);
    format!("Back in Inbox {day} at {time}")
}

/// "Flagged · due Friday 18 December".
pub(crate) fn flagged(dates: FlagDates, calendar: &Calendar) -> String {
    format!("Flagged · due {}", calendar.due(dates.due))
}

#[cfg(test)]
mod tests {
    use my_mail_core::StepId;

    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn category(name: &str) -> CategoryName {
        CategoryName::new(name).expect("a name")
    }

    fn folder(name: &str) -> FolderName {
        FolderName::new(name)
    }

    fn step(kind: ActionKind, messages: u32) -> ActionDone {
        ActionDone {
            step: StepId::from_raw(4).expect("a step"),
            kind,
            messages,
            subject: (messages == 1).then(|| Subject::new("Budget for the offsite")),
            account: None,
            toast: true,
            undo: true,
            always_for: false,
        }
    }

    fn said(kind: ActionKind, messages: u32) -> String {
        done(&step(kind, messages), &calendar(NOW), false)
            .expect("a toast")
            .0
            .text
    }

    #[test]
    #[allow(clippy::too_many_lines)] // One list of sentences.
    fn what_was_done_is_said_as_on_the_board() {
        let tomorrow = Timestamp::from_unix_millis(NOW + 22 * 3_600_000);
        let projects = || folder("Projects");
        for (kind, one, several) in [
            (
                ActionKind::Archive,
                "Archived “Budget for the offsite”",
                "Archived 12 messages",
            ),
            (
                ActionKind::Delete,
                "Moved “Budget for the offsite” to Deleted Items",
                "Moved 12 messages to Deleted Items",
            ),
            (
                ActionKind::Move { folder: projects() },
                "Moved “Budget for the offsite” to Projects",
                "Moved 12 messages to Projects",
            ),
            (
                ActionKind::Junk,
                "Moved “Budget for the offsite” to Junk Email",
                "Moved 12 messages to Junk Email",
            ),
            (
                ActionKind::NotJunk,
                "Moved “Budget for the offsite” to Inbox",
                "Moved 12 messages to Inbox",
            ),
            (
                ActionKind::Snooze(tomorrow),
                "Snoozed until tomorrow 08:00",
                "Snoozed 12 messages until tomorrow 08:00",
            ),
            (
                ActionKind::Unsnooze,
                "“Budget for the offsite” is back in Inbox",
                "12 messages are back in Inbox",
            ),
            (
                ActionKind::Focus(Classification::Other),
                "Moved to Other",
                "Moved 12 messages to Other",
            ),
            (
                ActionKind::Focus(Classification::Focused),
                "Moved to Focused",
                "Moved 12 messages to Focused",
            ),
            (
                ActionKind::Categories {
                    added: vec![category("Travel")],
                    removed: Vec::new(),
                },
                "Added Travel to “Budget for the offsite”",
                "Added Travel to 12 messages",
            ),
            (
                ActionKind::Categories {
                    added: Vec::new(),
                    removed: vec![category("Travel")],
                },
                "Removed Travel from “Budget for the offsite”",
                "Removed Travel from 12 messages",
            ),
            (
                ActionKind::Read(true),
                "Marked “Budget for the offsite” as read",
                "Marked 12 messages as read",
            ),
            (
                ActionKind::Read(false),
                "Marked “Budget for the offsite” as unread",
                "Marked 12 messages as unread",
            ),
            (
                ActionKind::Flag(FlagChange::Set),
                "Flagged “Budget for the offsite”",
                "Flagged 12 messages",
            ),
            (
                ActionKind::Flag(FlagChange::Clear),
                "Cleared the flag of “Budget for the offsite”",
                "Cleared the flag of 12 messages",
            ),
            (
                ActionKind::Empty { folder: projects() },
                "Moved “Budget for the offsite” to Deleted Items",
                "Moved 12 messages to Deleted Items",
            ),
            (
                ActionKind::CreateFolder { folder: projects() },
                "Moved “Budget for the offsite” to Projects",
                "Moved 12 messages to Projects",
            ),
            (
                ActionKind::CreateCategory(category("Travel")),
                "Added Travel to “Budget for the offsite”",
                "Added Travel to 12 messages",
            ),
        ] {
            assert_eq!(said(kind.clone(), 1), one);
            assert_eq!(said(kind, 12), several);
        }
        for (kind, text) in [
            (
                ActionKind::DeleteFolder { folder: projects() },
                "Moved the folder Projects to Deleted Items",
            ),
            (
                ActionKind::DeleteFolderForever { folder: projects() },
                "Deleted the folder Projects permanently",
            ),
            (
                ActionKind::CreateFolder { folder: projects() },
                "Created the folder Projects",
            ),
            (
                ActionKind::RenameFolder {
                    from: projects(),
                    to: folder("Projects 2027"),
                },
                "Renamed Projects to Projects 2027",
            ),
            (
                ActionKind::CreateCategory(category("Travel")),
                "Created the category Travel",
            ),
            (
                ActionKind::RecolourCategory(category("Travel")),
                "Changed the colour of Travel",
            ),
            (
                ActionKind::DeleteCategory(category("Travel")),
                "Deleted the category Travel",
            ),
        ] {
            assert_eq!(said(kind, 0), text);
        }
    }

    #[test]
    fn a_toast_offers_what_the_step_can() {
        let mut one = step(ActionKind::Focus(Classification::Other), 1);
        one.always_for = true;
        let (notice, second) = done(&one, &calendar(NOW), false).expect("a toast");
        assert!(notice.undoable && !notice.error);
        assert_eq!(
            notice.offer,
            Some((
                "Undo",
                Offer::Send(act(ActionCommand::Undo {
                    step: Some(one.step)
                }))
            ))
        );
        assert_eq!(
            second.map(|(words, _)| words),
            Some("Always for this sender")
        );
        one.undo = false;
        one.always_for = false;
        let (notice, second) = done(&one, &calendar(NOW), false).expect("a toast");
        assert!(!notice.undoable && notice.offer.is_none() && second.is_none());
        one.toast = false;
        assert_eq!(done(&one, &calendar(NOW), false), None);
        // What cannot be taken back says so.
        let mut emptied = step(
            ActionKind::Empty {
                folder: folder("Junk Email"),
            },
            23,
        );
        emptied.undo = false;
        let (notice, _) = done(&emptied, &calendar(NOW), false).expect("a toast");
        assert_eq!(notice.text, "Deleted 23 messages permanently");
    }

    #[test]
    fn long_and_missing_subjects_keep_the_toast_short() {
        assert_eq!(quoted(&Subject::new("")), "“(No subject)”");
        let long = quoted(&Subject::new(&"ä".repeat(100)));
        assert_eq!(long.chars().count(), SUBJECT + 3);
        assert!(long.ends_with("…”"));
    }

    #[test]
    fn an_undo_says_where_things_are() {
        let said = |kind, messages, back_in: Option<&str>| {
            undone(
                &ActionUndone {
                    kind,
                    messages,
                    back_in: back_in.map(FolderName::new),
                    account: None,
                },
                false,
            )
            .text
        };
        assert_eq!(
            said(ActionKind::Archive, 12, Some("Inbox")),
            "12 messages are back in Inbox"
        );
        assert_eq!(
            said(ActionKind::Archive, 1, Some("Inbox")),
            "1 message is back in Inbox"
        );
        assert_eq!(
            said(ActionKind::Delete, 3, None),
            "3 messages are back where they were"
        );
        assert_eq!(
            said(ActionKind::Read(true), 3, None),
            "3 messages are as they were before"
        );
        assert_eq!(
            said(
                ActionKind::DeleteFolder {
                    folder: folder("Projects")
                },
                0,
                None
            ),
            "The folder Projects is back where it was"
        );
        assert_eq!(
            said(ActionKind::DeleteCategory(category("Travel")), 0, None),
            "The category Travel is back"
        );
    }

    fn failure(kind: ActionKind, failed: u32, messages: u32) -> ActionFailed {
        ActionFailed {
            failure: StepId::from_raw(4).expect("a step"),
            kind,
            failed,
            messages,
            subject: (messages == 1).then(|| Subject::new("Budget for the offsite")),
            account: None,
            back_in: Some(folder("Inbox")),
            reason: FailureReason::NoAnswer,
            try_again: true,
            details: Some("503".to_owned()),
        }
    }

    #[test]
    fn a_failure_says_what_is_back_and_offers_to_try_again() {
        let to = || ActionKind::Move {
            folder: folder("Projects"),
        };
        let notice = failed(&failure(to(), 1, 1), false);
        assert_eq!(
            notice.text,
            "Couldn't move “Budget for the offsite”. It's back in Inbox."
        );
        assert!(notice.error && !notice.undoable);
        assert_eq!(notice.offer.map(|(words, _)| words), Some("Try again"));
        assert_eq!(
            failed(&failure(to(), 2, 12), false).text,
            "Couldn't move 2 of 12 messages. They're back in Inbox."
        );
        let mut full = failure(ActionKind::Archive, 12, 12);
        full.reason = FailureReason::MailboxFull;
        full.back_in = None;
        full.try_again = false;
        let notice = failed(&full, false);
        assert_eq!(
            notice.text,
            "Couldn't archive 12 messages. The mailbox is full. They're back as they were."
        );
        assert_eq!(notice.offer, None);
        let mut taken = failure(
            ActionKind::CreateFolder {
                folder: folder("Projects"),
            },
            0,
            0,
        );
        taken.reason = FailureReason::NameTaken;
        assert_eq!(
            failed(&taken, false).text,
            "Couldn't create the folder Projects. There is already a folder of that name."
        );
        assert_eq!(
            failed(&failure(ActionKind::Read(true), 1, 1), false).text,
            "Couldn't mark “Budget for the offsite” as read. It's back as it was."
        );
        // The technical detail is never in it.
        assert!(!failed(&failure(to(), 1, 1), false).text.contains("503"));
    }

    #[test]
    fn a_refused_name_says_why() {
        let details = || "disk full".to_owned();
        for (problem, text) in [
            (
                FolderProblem::NameTaken,
                "There is already a folder called Clients here.",
            ),
            (FolderProblem::NoName, "Give the folder a name."),
            (FolderProblem::NameTooLong, "The name is too long."),
            (
                FolderProblem::Standard,
                "Every mailbox has this folder: it keeps its name.",
            ),
            (
                FolderProblem::InsideItself,
                "A folder can't be inside itself.",
            ),
            (FolderProblem::Gone, "The folder is gone."),
            (FolderProblem::Storage { details: details() }, STORAGE),
            (FolderProblem::NotReadYet, ""),
        ] {
            assert_eq!(folder_problem(&problem, " Clients "), text);
        }
        for (problem, text) in [
            (
                CategoryProblem::NameTaken,
                "There is already a category called Travel.",
            ),
            (CategoryProblem::NoName, "Give the category a name."),
            (CategoryProblem::NameTooLong, "The name is too long."),
            (CategoryProblem::Gone, "The account is gone."),
            (CategoryProblem::Storage { details: details() }, STORAGE),
        ] {
            assert_eq!(category_problem(&problem, "Travel", false), text);
            assert_eq!(
                category_problem(&problem, "Travel", true),
                text.replace("category", "label")
            );
        }
    }

    #[test]
    fn the_notes_say_when() {
        let calendar = calendar(NOW);
        let tomorrow = Timestamp::from_unix_millis(NOW + 22 * 3_600_000);
        assert_eq!(
            snoozed(tomorrow, &calendar),
            "Back in Inbox tomorrow at 08:00"
        );
        let today = calendar.today().expect("a day");
        assert_eq!(
            flagged(FlagDates::until(today.plus(1), today), &calendar),
            "Flagged · due Friday 18 December"
        );
    }

    #[test]
    fn at_an_account_with_labels_they_are_called_so() {
        let said = |kind, messages, labels| {
            done(&step(kind, messages), &calendar(NOW), labels)
                .expect("a toast")
                .0
        };
        let travel = || category("Travel/Norway");
        let label = |inbox, folders: &[&str]| ActionKind::Label {
            name: travel(),
            inbox,
            folders: folders.iter().map(|name| FolderName::new(name)).collect(),
        };
        let moved = said(label(true, &[]), 1, true);
        assert_eq!(moved.text, "Labelled Travel/Norway, out of the Inbox");
        assert!(moved.undoable);
        for (inbox, folders, places) in [
            (false, &["Spam"][..], "Spam"),
            (true, &["Bin"], "the Inbox and Bin"),
            (true, &["Snoozed", "Spam"], "the Inbox, Snoozed and Spam"),
        ] {
            assert_eq!(
                said(label(inbox, folders), 3, true).text,
                format!("Labelled Travel/Norway, out of {places}")
            );
        }
        let several = || ActionKind::Categories {
            added: vec![travel(), category("Family")],
            removed: Vec::new(),
        };
        for (labels, text) in [
            (true, "Changed the labels of 12 messages"),
            (false, "Changed the categories of 12 messages"),
        ] {
            assert_eq!(said(several(), 12, labels).text, text);
        }
        let made = || ActionKind::CreateCategory(travel());
        let gone = || ActionKind::DeleteCategory(travel());
        assert_eq!(
            said(made(), 0, true).text,
            "Created the label Travel/Norway"
        );
        assert_eq!(
            said(gone(), 0, true).text,
            "Deleted the label Travel/Norway"
        );
        assert_eq!(
            said(gone(), 0, false).text,
            "Deleted the category Travel/Norway"
        );

        let back = |kind, messages, back_in: Option<&str>| {
            let step = ActionUndone {
                kind,
                messages,
                back_in: back_in.map(FolderName::new),
                account: None,
            };
            undone(&step, true).text
        };
        assert_eq!(back(gone(), 0, None), "The label Travel/Norway is back");
        assert_eq!(
            back(made(), 0, None),
            "The label Travel/Norway is gone again"
        );
        assert_eq!(
            back(label(true, &[]), 2, Some("Inbox")),
            "2 messages are back in Inbox"
        );

        let refused = |kind| failed(&failure(kind, 1, 1), true).text;
        assert!(refused(several()).starts_with("Couldn't change the labels of "));
        assert!(refused(made()).starts_with("Couldn't create the label Travel/Norway."));
        // The words are the label's, although the mail that stayed is of an account with categories.
        let mut elsewhere = failure(label(true, &[]), 1, 2);
        elsewhere.reason = FailureReason::OtherAccount;
        assert_eq!(
            failed(&elsewhere, false).text,
            "Couldn't move 1 of 2 messages. The label is in another account. They're back in Inbox."
        );
        let mut taken = failure(made(), 0, 0);
        taken.reason = FailureReason::NameTaken;
        assert_eq!(
            failed(&taken, true).text,
            "Couldn't create the label Travel/Norway. There is already a label of that name."
        );
    }
}
