//! What a user does to mail, and what it was called once it is done: the vocabulary of the actions
//! (ARCHITECTURE §9.6), shared by the store that applies them, the engine that sends them and the
//! core that tells the interface.

use std::fmt;

use crate::text::clean_line;
use crate::{Classification, Day, FolderId, FolderName, Timestamp};

/// The longest category name, in characters (Outlook's limit).
pub const MAX_CATEGORY_CHARS: usize = 255;

/// A category's name, cleaned for one line like every text a server sends. Outlook takes names that
/// differ only in case for one category ([`CategoryName::key`]). Never empty.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CategoryName(String);

impl CategoryName {
    /// Cleans `name`; `None` when nothing is left. A longer one is cut to [`MAX_CATEGORY_CHARS`].
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        let name = clean_line(name, MAX_CATEGORY_CHARS);
        (!name.is_empty()).then_some(Self(name))
    }

    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What tells categories apart: the name in lower case.
    #[must_use]
    pub fn key(&self) -> String {
        self.0.to_lowercase()
    }
}

impl fmt::Display for CategoryName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for CategoryName {
    /// Redacted: a category can say something private.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CategoryName(<redacted>)")
    }
}

/// A category's colour: one of Outlook's 25 presets, or none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CategoryColour(Option<u8>);

impl CategoryColour {
    /// How many presets there are.
    pub const COUNT: u8 = 25;
    /// No colour.
    pub const NONE: Self = Self(None);

    /// The preset `number`, 0 to 24; `None` when there is no such preset.
    #[must_use]
    pub const fn preset(number: u8) -> Option<Self> {
        if number < Self::COUNT {
            Some(Self(Some(number)))
        } else {
            None
        }
    }

    /// The preset's number; `None` for no colour.
    #[must_use]
    pub const fn number(self) -> Option<u8> {
        self.0
    }
}

/// The days of a follow-up flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlagDates {
    /// When to begin; never after `due`.
    pub start: Day,
    /// When it is due.
    pub due: Day,
}

impl FlagDates {
    /// To be done on `due`, beginning on `today` or, when that is past, on the day itself.
    #[must_use]
    pub fn until(due: Day, today: Day) -> Self {
        Self {
            start: today.min(due),
            due,
        }
    }
}

/// What to do with a message's follow-up flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlagChange {
    /// Flag it, without dates.
    Set,
    /// Flag it with dates.
    Until(FlagDates),
    /// Take the flag away, with its dates.
    Clear,
    /// Mark it complete.
    Complete,
}

/// What the user does to the messages they chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailAction {
    /// Mark as read, or as unread.
    Read(bool),
    /// Change the follow-up flag.
    Flag(FlagChange),
    /// Give and take categories; the ones not named stay as they are.
    Categories {
        /// Those every message gets.
        add: Vec<CategoryName>,
        /// Those every message loses.
        remove: Vec<CategoryName>,
    },
    /// Move to a folder of the messages' own account.
    MoveTo(FolderId),
    /// Give the messages of a mailbox with labels this one, and take them out of the Inbox, Snoozed, Spam and the bin; other labels stay.
    /// Messages of an account without labels are left as they are ([`FailureReason::OtherAccount`]).
    MoveToLabel(CategoryName),
    /// Move to the Archive folder.
    Archive,
    /// Move to Deleted Items.
    Delete,
    /// Delete for good.
    DeleteForever,
    /// Move to Junk Email and tell the mailbox's filter.
    Junk,
    /// Move back to the Inbox and tell the mailbox's filter.
    NotJunk,
    /// Move under Focused or Other.
    Focus(Classification),
    /// Put away until then.
    Snooze(Timestamp),
    /// Bring back now.
    Unsnooze,
}

/// What a step was: what the toast says, and the undo history. Names are kept as they were when it
/// was done.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionKind {
    /// Marked as read (`true`) or unread.
    Read(bool),
    /// The flag was changed.
    Flag(FlagChange),
    /// Categories were given and taken.
    Categories {
        /// Given.
        added: Vec<CategoryName>,
        /// Taken.
        removed: Vec<CategoryName>,
    },
    /// Moved to this folder.
    Move {
        /// Its name.
        folder: FolderName,
    },
    /// Given this label and taken out of where they were. What was in none of these places was only given it: [`Self::Categories`].
    Label {
        /// The label.
        name: CategoryName,
        /// Some were in the Inbox.
        inbox: bool,
        /// The other folders they came out of, as the server calls them: Snoozed, Spam, the bin.
        folders: Vec<FolderName>,
    },
    /// Moved to Archive.
    Archive,
    /// Moved to Deleted Items.
    Delete,
    /// Deleted for good.
    DeleteForever,
    /// Moved to Junk Email.
    Junk,
    /// Moved from Junk Email to the Inbox.
    NotJunk,
    /// Moved to Focused or Other.
    Focus(Classification),
    /// Snoozed until then.
    Snooze(Timestamp),
    /// Brought back before its time.
    Unsnooze,
    /// Came back at its time, by itself.
    Woke,
    /// Everything in a folder or a favourite was marked as read.
    MarkAllRead,
    /// Everything in this folder was moved to Deleted Items, or deleted for good when it was Deleted
    /// Items or Junk Email.
    Empty {
        /// Its name.
        folder: FolderName,
    },
    /// This folder was created (and what was chosen moved into it).
    CreateFolder {
        /// Its name.
        folder: FolderName,
    },
    /// A folder was renamed.
    RenameFolder {
        /// Its old name.
        from: FolderName,
        /// Its new name.
        to: FolderName,
    },
    /// This folder was moved under another one.
    MoveFolder {
        /// Its name.
        folder: FolderName,
    },
    /// This folder was moved to Deleted Items.
    DeleteFolder {
        /// Its name.
        folder: FolderName,
    },
    /// This folder was deleted for good.
    DeleteFolderForever {
        /// Its name.
        folder: FolderName,
    },
    /// This category was created (and given to what was chosen).
    CreateCategory(CategoryName),
    /// This category got another colour.
    RecolourCategory(CategoryName),
    /// This category was taken off the list.
    DeleteCategory(CategoryName),
}

/// Why a change was refused and taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FailureReason {
    /// The folder it should go to is gone.
    FolderGone,
    /// The message or folder is in another account.
    OtherAccount,
    /// There is a folder or category of that name already.
    NameTaken,
    /// The mailbox is full.
    MailboxFull,
    /// The account may not do that.
    NotAllowed,
    /// Microsoft failed to do it, again and again.
    NoAnswer,
    /// New mail is in the folder that should have been deleted.
    NotEmpty,
    /// The message was moved somewhere else meanwhile, and was not deleted.
    MovedElsewhere,
    /// The folder is still being read for the first time: what is in it is not known.
    StillReading,
    /// The folder may have been there before it was to be made here, or been made on another device: it
    /// is not taken away with the step.
    NotMadeHere,
    /// The server refused it for a reason of its own.
    Refused,
}

/// The mark of the first characters of our own ids for what the server does not have yet.
const PROVISIONAL: &str = "my-mail:new:";

impl crate::ServerId {
    /// The id a folder has here until the server has created it. `number` is unique in the
    /// database.
    #[must_use]
    pub fn provisional(number: i64) -> Self {
        // Letters, a colon and digits are an id.
        Self::from_checked(format!("{PROVISIONAL}{number}"))
    }

    /// Whether the server does not know it yet.
    #[must_use]
    pub fn is_provisional(&self) -> bool {
        self.as_str().starts_with(PROVISIONAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ServerId;

    #[test]
    fn a_category_is_a_clean_line_and_told_apart_without_case() {
        let name = CategoryName::new("  Waiting\nfor\u{202E} reply ").unwrap();
        assert_eq!(name.as_str(), "Waiting for reply");
        assert_eq!(name.to_string(), "Waiting for reply");
        assert_eq!(
            name.key(),
            CategoryName::new("WAITING for Reply").unwrap().key()
        );
        assert_eq!(CategoryName::new(" \u{200B}\t"), None);
        assert_eq!(
            CategoryName::new(&"x".repeat(999)).unwrap().as_str().len(),
            MAX_CATEGORY_CHARS
        );
        assert!(!format!("{name:?}").contains("Waiting"));
        let action = MailAction::Categories {
            add: vec![name],
            remove: Vec::new(),
        };
        assert!(!format!("{action:?}").contains("Waiting"));
    }

    #[test]
    fn colours_are_outlooks_presets() {
        assert_eq!(CategoryColour::preset(24).unwrap().number(), Some(24));
        assert_eq!(CategoryColour::preset(25), None);
        assert_eq!(CategoryColour::NONE.number(), None);
        assert_eq!(CategoryColour::default(), CategoryColour::NONE);
    }

    #[test]
    fn a_flag_never_begins_after_it_is_due() {
        let day = |day| Day::new(2026, 12, day).unwrap();
        let dates = FlagDates::until(day(25), day(22));
        assert_eq!((dates.start, dates.due), (day(22), day(25)));
        let past = FlagDates::until(day(20), day(22));
        assert_eq!((past.start, past.due), (day(20), day(20)));
    }

    #[test]
    fn provisional_ids_are_ids_and_known_as_such() {
        let id = ServerId::provisional(12);
        assert!(id.is_provisional());
        assert_eq!(id.as_str().parse::<ServerId>().unwrap(), id);
        assert!(!"AAMkAGI2".parse::<ServerId>().unwrap().is_provisional());
    }
}
