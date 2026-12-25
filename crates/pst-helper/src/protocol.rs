//! What my-mail asks the program that reads the file, and what that answers.
//!
//! Every question has its own answers, in a fixed order that `check.rs` knows. What can be long comes in several
//! answers, so that none is larger than the channel takes.

use std::fmt;
use std::io;

use my_mail_confine::Secret;
use my_mail_pst::{Folder, FolderId, ItemKind, LeftOut, Loss, MessageError, MessageId, PstError};
use serde::{Deserialize, Serialize};

/// The most messages of a folder in one answer.
pub const MOST_ENTRIES: u32 = 500;
/// The most folders and losses in one answer: with the longest names they stay well below 1 MiB.
pub(crate) const FOLDERS: usize = 400;
pub(crate) const LOSSES: usize = 500;

/// A question.
#[derive(Serialize, Deserialize)]
pub enum Request {
    /// Open the file. Once, and first. The answer is [`Answer::Opened`] or [`Answer::NotRead`].
    Open {
        /// The code page of texts that do not say theirs.
        code_page: Option<u32>,
        /// The most bytes of one message.
        message: u64,
        /// The most bytes of all messages together.
        total: u64,
    },
    /// Try a password: [`Answer::Unlocked`].
    Unlock(Secret),
    /// Which folders there are: [`Answer::Folders`] as often as it takes, then [`Answer::Contents`]; or
    /// [`Answer::NotRead`].
    Contents,
    /// Go through the folders without telling them: [`Answer::Ready`] or [`Answer::NotRead`].
    Prepare,
    /// The messages of a folder after a number: one [`Answer::Entries`], or [`Answer::NotRead`].
    List {
        /// The folder.
        folder: FolderId,
        /// The number to go on after.
        after: Option<MessageId>,
        /// How many at most.
        most: u32,
    },
    /// A message: its content, [`Answer::Patch`] if it needs one, [`Answer::Losses`] as often as it takes, and
    /// [`Answer::Written`]; or [`Answer::NotWritten`] at any place before that.
    Message(MessageId),
    /// An appointment or a contact as a calendar or address file: its content, [`Answer::Losses`] as often as it takes, and
    /// [`Answer::ItemWritten`]; or [`Answer::NotWritten`] at any place before that.
    Item(MessageId),
}

impl fmt::Debug for Request {
    /// Without what is in it: one is a password.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Open { .. } => "Open",
            Self::Unlock(_) => "Unlock",
            Self::Contents => "Contents",
            Self::Prepare => "Prepare",
            Self::List { .. } => "List",
            Self::Message(_) => "Message",
            Self::Item(_) => "Item",
        })
    }
}

/// An answer.
#[derive(Debug, Serialize, Deserialize)]
pub enum Answer {
    /// The file is open.
    Opened {
        /// It is Outlook's working copy of an account.
        is_working_copy: bool,
        /// It wants a password.
        has_password: bool,
        /// Its end is missing.
        is_cut_off: bool,
    },
    /// Whether the password is the right one.
    Unlocked(bool),
    /// More folders.
    Folders(Vec<Folder>),
    /// That were all folders.
    Contents {
        /// What is in those that hold no mail.
        left_out: LeftOut,
        /// Whether some of the file is damaged.
        is_damaged: bool,
        /// Whether all of it was gone through.
        is_complete: bool,
    },
    /// The folders were gone through.
    Ready,
    /// Messages of the folder.
    Entries {
        /// In the order of their numbers.
        entries: Vec<Entry>,
        /// The number to go on after, or `None` at the end of the folder.
        next: Option<MessageId>,
    },
    /// Bytes to be put into the content that was sent.
    Patch {
        /// Where, from the first byte of the message.
        at: u64,
        /// How long the message is.
        size: u64,
        /// The bytes.
        bytes: Vec<u8>,
    },
    /// More of what is missing in the message.
    Losses(Vec<Loss>),
    /// The message is there.
    Written {
        /// The date to file it under, in milliseconds since 1970.
        date: Option<i64>,
        /// Whether it was read.
        is_read: bool,
        /// Whether it never was sent.
        is_draft: bool,
        /// Whether it had no number and got one. Only then can there have been a patch: with files its number is
        /// known at the end.
        has_made_number: bool,
        /// How many bytes it has.
        size: u64,
    },
    /// The appointment or contact is there.
    ItemWritten {
        /// Which of the two it is.
        kind: ItemKind,
        /// How many bytes it has.
        size: u64,
    },
    /// The file, or the folder, cannot be read.
    NotRead(NotRead),
    /// The message cannot be read, and what came of it is of no use.
    NotWritten(NotWritten),
}

/// A message of a folder. Its subject is left out: nobody needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its number.
    pub id: MessageId,
    /// Its date, in milliseconds since 1970.
    pub date: Option<i64>,
    /// How large it is, about.
    pub size: Option<u64>,
    /// What it is.
    pub kind: ItemKind,
}

/// Why something could not be read from the disk: the number the system gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble(Option<i32>);

impl From<&io::Error> for Trouble {
    fn from(error: &io::Error) -> Self {
        Self(error.raw_os_error())
    }
}

impl From<Trouble> for io::Error {
    fn from(trouble: Trouble) -> Self {
        trouble.0.map_or_else(
            || Self::other("the reading process could not read"),
            Self::from_raw_os_error,
        )
    }
}

/// [`PstError`], as it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs)] // They are those of `PstError`.
pub enum NotRead {
    NotPst,
    Unknown,
    Protected,
    CutOff,
    PasswordNeeded,
    TooMuchWork,
    NoFolders,
    Read(Trouble),
}

impl From<&PstError> for NotRead {
    fn from(error: &PstError) -> Self {
        match error {
            PstError::NotPst => Self::NotPst,
            PstError::Protected => Self::Protected,
            PstError::CutOff => Self::CutOff,
            PstError::PasswordNeeded => Self::PasswordNeeded,
            PstError::TooMuchWork => Self::TooMuchWork,
            PstError::NoFolders => Self::NoFolders,
            PstError::Read(error) => Self::Read(error.into()),
            // `Unknown`, and what is new: a file my-mail does not know its way in.
            _ => Self::Unknown,
        }
    }
}

impl From<NotRead> for PstError {
    fn from(error: NotRead) -> Self {
        match error {
            NotRead::NotPst => Self::NotPst,
            NotRead::Unknown => Self::Unknown,
            NotRead::Protected => Self::Protected,
            NotRead::CutOff => Self::CutOff,
            NotRead::PasswordNeeded => Self::PasswordNeeded,
            NotRead::TooMuchWork => Self::TooMuchWork,
            NotRead::NoFolders => Self::NoFolders,
            NotRead::Read(trouble) => Self::Read(trouble.into()),
        }
    }
}

/// [`MessageError`], as it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs)] // They are those of `MessageError`.
pub enum NotWritten {
    Damaged(my_mail_pst::Damage),
    NotMail(ItemKind),
    NoItem(ItemKind),
    TooLarge,
    TotalReached,
    Read(Trouble),
    PasswordNeeded,
}

impl NotWritten {
    /// What is sent for an error; `None` for one of the channel, on which nothing can be sent.
    pub(crate) fn of(error: &MessageError) -> Option<Self> {
        Some(match error {
            MessageError::Damaged(damage) => Self::Damaged(*damage),
            MessageError::NotMail(kind) => Self::NotMail(*kind),
            MessageError::NoItem(kind) => Self::NoItem(*kind),
            MessageError::TooLarge => Self::TooLarge,
            MessageError::TotalReached => Self::TotalReached,
            MessageError::Read(error) => Self::Read(error.into()),
            MessageError::PasswordNeeded => Self::PasswordNeeded,
            // `Output`, and what is new.
            _ => return None,
        })
    }
}

impl From<NotWritten> for MessageError {
    fn from(error: NotWritten) -> Self {
        match error {
            NotWritten::Damaged(damage) => Self::Damaged(damage),
            NotWritten::NotMail(kind) => Self::NotMail(kind),
            NotWritten::NoItem(kind) => Self::NoItem(kind),
            NotWritten::TooLarge => Self::TooLarge,
            NotWritten::TotalReached => Self::TotalReached,
            NotWritten::Read(trouble) => Self::Read(trouble.into()),
            NotWritten::PasswordNeeded => Self::PasswordNeeded,
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_pst::Damage;

    use super::*;

    #[test]
    fn errors_come_out_as_they_went_in() {
        for error in [
            NotRead::NotPst,
            NotRead::Unknown,
            NotRead::Protected,
            NotRead::CutOff,
            NotRead::PasswordNeeded,
            NotRead::TooMuchWork,
            NotRead::NoFolders,
            NotRead::Read(Trouble(Some(5))),
            NotRead::Read(Trouble(None)),
        ] {
            assert_eq!(NotRead::from(&PstError::from(error)), error);
        }
        for error in [
            NotWritten::Damaged(Damage::Packed),
            NotWritten::NotMail(ItemKind::Task),
            NotWritten::NoItem(ItemKind::Note),
            NotWritten::TooLarge,
            NotWritten::TotalReached,
            NotWritten::Read(Trouble(Some(5))),
            NotWritten::PasswordNeeded,
        ] {
            assert_eq!(NotWritten::of(&MessageError::from(error)), Some(error));
        }
        let channel = MessageError::Output(io::ErrorKind::BrokenPipe.into());
        assert_eq!(NotWritten::of(&channel), None);
    }

    #[test]
    fn a_password_is_not_shown() {
        let request = Request::Unlock(Secret::from(b"hunter2".as_slice()));
        assert_eq!(format!("{request:?}"), "Unlock");
    }
}
