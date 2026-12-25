//! How what a step was, and why it failed, are written in the database.

use my_mail_model::{
    ActionKind, CategoryName, FailureReason, FlagChange, FlagStatus, FolderName, Timestamp,
};
use serde::{Deserialize, Serialize};

use super::value::{Flag, Value};
use crate::StoreError;
use crate::db::Db;

/// [`ActionKind`] in the forms the database keeps.
#[derive(Serialize, Deserialize)]
enum Stored {
    Read(bool),
    Flag {
        flag: Flag,
        keeps_days: bool,
    },
    Categories {
        added: Vec<String>,
        removed: Vec<String>,
    },
    Move(String),
    Label {
        name: String,
        inbox: bool,
        folders: Vec<String>,
    },
    Archive,
    Delete,
    DeleteForever,
    Junk,
    NotJunk,
    Focus(i64),
    Snooze(i64),
    Unsnooze,
    Woke,
    MarkAllRead,
    Empty(String),
    CreateFolder(String),
    RenameFolder(String, String),
    MoveFolder(String),
    DeleteFolder(String),
    DeleteFolderForever(String),
    CreateCategory(String),
    RecolourCategory(String),
    DeleteCategory(String),
}

/// The flag a change sets; `true` when a flag that is up already keeps its days.
pub(crate) fn flag_of(change: FlagChange) -> (Flag, bool) {
    match change {
        FlagChange::Set => (Flag::new(FlagStatus::Flagged, None), true),
        FlagChange::Until(dates) => (Flag::new(FlagStatus::Flagged, Some(dates)), false),
        FlagChange::Clear => (Flag::new(FlagStatus::NotFlagged, None), false),
        FlagChange::Complete => (Flag::new(FlagStatus::Complete, None), false),
    }
}

pub(crate) fn write(kind: &ActionKind) -> String {
    let names =
        |names: &[CategoryName]| names.iter().map(|name| name.as_str().to_owned()).collect();
    let folder = |name: &FolderName| name.as_str().to_owned();
    let category = |name: &CategoryName| name.as_str().to_owned();
    let stored = match kind {
        ActionKind::Read(read) => Stored::Read(*read),
        ActionKind::Flag(change) => {
            let (flag, keeps_days) = flag_of(*change);
            Stored::Flag { flag, keeps_days }
        }
        ActionKind::Categories { added, removed } => Stored::Categories {
            added: names(added),
            removed: names(removed),
        },
        ActionKind::Move { folder: name } => Stored::Move(folder(name)),
        ActionKind::Label {
            name,
            inbox,
            folders,
        } => Stored::Label {
            name: category(name),
            inbox: *inbox,
            folders: folders.iter().map(folder).collect(),
        },
        ActionKind::Archive => Stored::Archive,
        ActionKind::Delete => Stored::Delete,
        ActionKind::DeleteForever => Stored::DeleteForever,
        ActionKind::Junk => Stored::Junk,
        ActionKind::NotJunk => Stored::NotJunk,
        ActionKind::Focus(to) => match Value::focus(*to) {
            Value::Focus(column) => Stored::Focus(column),
            _ => Stored::Focus(0),
        },
        ActionKind::Snooze(until) => Stored::Snooze(until.unix_millis()),
        ActionKind::Unsnooze => Stored::Unsnooze,
        ActionKind::MarkAllRead => Stored::MarkAllRead,
        ActionKind::Empty { folder: name } => Stored::Empty(folder(name)),
        ActionKind::CreateFolder { folder: name } => Stored::CreateFolder(folder(name)),
        ActionKind::RenameFolder { from, to } => Stored::RenameFolder(folder(from), folder(to)),
        ActionKind::MoveFolder { folder: name } => Stored::MoveFolder(folder(name)),
        ActionKind::DeleteFolder { folder: name } => Stored::DeleteFolder(folder(name)),
        ActionKind::DeleteFolderForever { folder: name } => {
            Stored::DeleteFolderForever(folder(name))
        }
        ActionKind::CreateCategory(name) => Stored::CreateCategory(category(name)),
        ActionKind::RecolourCategory(name) => Stored::RecolourCategory(category(name)),
        ActionKind::DeleteCategory(name) => Stored::DeleteCategory(category(name)),
        // `Woke`, and nothing else: the enum is only open for other crates.
        _ => Stored::Woke,
    };
    // Plain data with text keys: it always has a JSON form.
    serde_json::to_string(&stored).unwrap_or_default()
}

pub(crate) fn read(db: Db<'_>, text: &str) -> Result<ActionKind, StoreError> {
    let invalid = || db.invalid("action_steps", "kind");
    let names = |names: Vec<String>| {
        names
            .iter()
            .filter_map(|name| CategoryName::new(name))
            .collect()
    };
    let category = |name: String| CategoryName::new(&name).ok_or_else(invalid);
    let folder = |name: String| FolderName::new(&name);
    Ok(match serde_json::from_str(text).map_err(|_| invalid())? {
        Stored::Read(read) => ActionKind::Read(read),
        Stored::Flag { flag, keeps_days } => {
            ActionKind::Flag(match (flag.status().ok_or_else(invalid)?, flag.dates()) {
                (FlagStatus::Flagged, Some(dates)) if !keeps_days => FlagChange::Until(dates),
                (FlagStatus::Flagged, _) => FlagChange::Set,
                (FlagStatus::NotFlagged, _) => FlagChange::Clear,
                (FlagStatus::Complete, _) => FlagChange::Complete,
            })
        }
        Stored::Categories { added, removed } => ActionKind::Categories {
            added: names(added),
            removed: names(removed),
        },
        Stored::Move(name) => ActionKind::Move {
            folder: folder(name),
        },
        Stored::Label {
            name,
            inbox,
            folders,
        } => ActionKind::Label {
            name: category(name)?,
            inbox,
            folders: folders.into_iter().map(folder).collect(),
        },
        Stored::Archive => ActionKind::Archive,
        Stored::Delete => ActionKind::Delete,
        Stored::DeleteForever => ActionKind::DeleteForever,
        Stored::Junk => ActionKind::Junk,
        Stored::NotJunk => ActionKind::NotJunk,
        Stored::Focus(to) => ActionKind::Focus(Value::classification(to).ok_or_else(invalid)?),
        Stored::Snooze(until) => ActionKind::Snooze(Timestamp::from_unix_millis(until)),
        Stored::Unsnooze => ActionKind::Unsnooze,
        Stored::Woke => ActionKind::Woke,
        Stored::MarkAllRead => ActionKind::MarkAllRead,
        Stored::Empty(name) => ActionKind::Empty {
            folder: folder(name),
        },
        Stored::CreateFolder(name) => ActionKind::CreateFolder {
            folder: folder(name),
        },
        Stored::RenameFolder(from, to) => ActionKind::RenameFolder {
            from: folder(from),
            to: folder(to),
        },
        Stored::MoveFolder(name) => ActionKind::MoveFolder {
            folder: folder(name),
        },
        Stored::DeleteFolder(name) => ActionKind::DeleteFolder {
            folder: folder(name),
        },
        Stored::DeleteFolderForever(name) => ActionKind::DeleteFolderForever {
            folder: folder(name),
        },
        Stored::CreateCategory(name) => ActionKind::CreateCategory(category(name)?),
        Stored::RecolourCategory(name) => ActionKind::RecolourCategory(category(name)?),
        Stored::DeleteCategory(name) => ActionKind::DeleteCategory(category(name)?),
    })
}

/// The reasons and their names in the `failed` columns.
const REASONS: [(FailureReason, &str); 11] = [
    (FailureReason::FolderGone, "folder_gone"),
    (FailureReason::OtherAccount, "other_account"),
    (FailureReason::NameTaken, "name_taken"),
    (FailureReason::MailboxFull, "mailbox_full"),
    (FailureReason::NotAllowed, "not_allowed"),
    (FailureReason::NoAnswer, "no_answer"),
    (FailureReason::NotEmpty, "not_empty"),
    (FailureReason::MovedElsewhere, "moved_elsewhere"),
    (FailureReason::StillReading, "still_reading"),
    (FailureReason::NotMadeHere, "not_made_here"),
    (FailureReason::Refused, "refused"),
];

pub(crate) fn reason_column(reason: FailureReason) -> &'static str {
    REASONS
        .iter()
        .find(|(known, _)| *known == reason)
        .map_or("refused", |(_, name)| name)
}

/// The reason with this name; a name that is not known is [`FailureReason::Refused`].
pub(crate) fn reason_from_column(name: &str) -> FailureReason {
    REASONS
        .iter()
        .find(|(_, known)| *known == name)
        .map_or(FailureReason::Refused, |(reason, _)| *reason)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{Classification, Day, FlagDates};

    use super::*;

    #[test]
    fn every_kind_comes_back_as_it_was_written() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        let db = Db::new(&connection, std::path::Path::new("/x"));
        let folder = FolderName::new("Projects \"2027\"");
        let name = CategoryName::new("Waiting").unwrap();
        let day = Day::new(2026, 12, 24).unwrap();
        let until = FlagChange::Until(FlagDates {
            start: day,
            due: day.plus(1),
        });
        for kind in [
            ActionKind::Read(true),
            ActionKind::Read(false),
            ActionKind::Flag(FlagChange::Set),
            ActionKind::Flag(FlagChange::Clear),
            ActionKind::Flag(FlagChange::Complete),
            ActionKind::Flag(until),
            ActionKind::Categories {
                added: vec![name.clone()],
                removed: vec![],
            },
            ActionKind::Move {
                folder: folder.clone(),
            },
            ActionKind::Label {
                name: name.clone(),
                inbox: true,
                folders: Vec::new(),
            },
            ActionKind::Label {
                name: name.clone(),
                inbox: false,
                folders: vec![FolderName::new("Spam"), folder.clone()],
            },
            ActionKind::Archive,
            ActionKind::Delete,
            ActionKind::DeleteForever,
            ActionKind::Junk,
            ActionKind::NotJunk,
            ActionKind::Focus(Classification::Focused),
            ActionKind::Focus(Classification::Other),
            ActionKind::Snooze(Timestamp::from_unix_millis(7)),
            ActionKind::Unsnooze,
            ActionKind::Woke,
            ActionKind::MarkAllRead,
            ActionKind::Empty {
                folder: folder.clone(),
            },
            ActionKind::CreateFolder {
                folder: folder.clone(),
            },
            ActionKind::RenameFolder {
                from: folder.clone(),
                to: FolderName::new("x"),
            },
            ActionKind::MoveFolder {
                folder: folder.clone(),
            },
            ActionKind::DeleteFolder {
                folder: folder.clone(),
            },
            ActionKind::DeleteFolderForever { folder },
            ActionKind::CreateCategory(name.clone()),
            ActionKind::RecolourCategory(name.clone()),
            ActionKind::DeleteCategory(name),
        ] {
            assert_eq!(read(db, &write(&kind)).unwrap(), kind);
        }
        assert!(matches!(
            read(db, "\"Unknown\""),
            Err(StoreError::InvalidRow { column: "kind", .. })
        ));
    }

    #[test]
    fn every_reason_has_a_name_of_its_own() {
        for (reason, name) in REASONS {
            assert_eq!(reason_column(reason), name);
            assert_eq!(reason_from_column(name), reason);
        }
        assert_eq!(reason_from_column("?"), FailureReason::Refused);
    }
}
