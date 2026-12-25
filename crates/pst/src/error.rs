//! What can go wrong: with the whole file ([`PstError`]), with one message ([`MessageError`]), and what is damaged
//! ([`Damage`]).

use std::io;

use crate::ItemKind;

/// Why a file cannot be read, or not any further.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PstError {
    /// It is no Outlook data file.
    #[error("the file is not an Outlook data file")]
    NotPst,
    /// It is one, in a layout nobody has described.
    #[error("the file has an unknown layout")]
    Unknown,
    /// It is locked by the rules of a company (Windows Information Protection), and only that company's computers
    /// can open it.
    #[error("the file is protected by an organisation")]
    Protected,
    /// It ends within its first bytes.
    #[error("the file is cut off at its beginning")]
    CutOff,
    /// It has a password, and [`Pst::unlock`](crate::Pst::unlock) was not called with it.
    #[error("the file has a password")]
    PasswordNeeded,
    /// It asks for more work than any real file of its size, and nothing came of it. It was built to do so.
    #[error("the file would take more work than any real one")]
    TooMuchWork,
    /// Nothing in it leads to its folders.
    #[error("the file is damaged and its folders cannot be found")]
    NoFolders,
    /// It could not be read. [`is_in_use`](crate::is_in_use) tells when another program holds it.
    #[error("the file could not be read")]
    Read(#[source] io::Error),
}

/// Why a message did not come out. After [`Damaged`](Self::Damaged), [`NotMail`](Self::NotMail), [`NoItem`](Self::NoItem),
/// [`TooLarge`](Self::TooLarge) and [`Read`](Self::Read) the next one may well do; the output holds a part of
/// a message by then, which has to be thrown away.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MessageError {
    /// It is damaged so that nothing of it can be read.
    #[error("the message cannot be read")]
    Damaged(#[source] Damage),
    /// It is no mail.
    #[error("the item is not a message")]
    NotMail(ItemKind),
    /// It is mail, or something [`Pst::write_item`](crate::Pst::write_item) does not write: a task, a note.
    #[error("the item is neither an appointment nor a contact")]
    NoItem(ItemKind),
    /// It is larger than [`Limits::message`](crate::Limits::message), or larger or more work than anything in a file
    /// of this size can be. Nothing is wrong with the others.
    #[error("the message is too large")]
    TooLarge,
    /// With this message more would have been written in all than [`Limits::total`](crate::Limits::total) allows, or
    /// than a file of this size can hold. The next one will hardly fit either: time to stop.
    #[error("too much was written from this file")]
    TotalReached,
    /// The file could not be read at this place.
    #[error("the file could not be read")]
    Read(#[source] io::Error),
    /// It could not be written.
    #[error("the message could not be written")]
    Output(#[source] io::Error),
    /// The file has a password, and it was not given.
    #[error("the file has a password")]
    PasswordNeeded,
}

/// What is damaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Damage {
    /// A place beyond the end of the file.
    #[error("a part is beyond the end of the file")]
    CutOff,
    /// A page of the two trees that hold everything together.
    #[error("a page is broken")]
    Page,
    /// A block that is not what it should be.
    #[error("a block is broken")]
    Block,
    /// A block nothing knows the place of.
    #[error("a block is missing")]
    MissingBlock,
    /// A node nothing knows of.
    #[error("a node is missing")]
    MissingNode,
    /// The structure inside a node.
    #[error("the structure of a node is broken")]
    Heap,
    /// Packed text.
    #[error("packed text is broken")]
    Packed,
    /// It would take more memory, depth or time than any real message.
    #[error("a limit was reached")]
    Limit,
}

/// What reading a part gives instead of it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Fault {
    /// The part is damaged; others may not be.
    #[error("a part is damaged")]
    Damaged(#[from] Damage),
    /// The work that was allowed is used up. It says nothing about the part that was asked for, so it is never
    /// taken for damage or for an end: [`whole`] lets it through.
    #[error("the work that was allowed is used up")]
    Spent,
    /// The file cannot be read.
    #[error("the file could not be read")]
    Io(#[source] io::Error),
    /// What is read cannot be written.
    #[error("the output could not be written")]
    Output(#[source] io::Error),
}

impl From<Fault> for MessageError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Damaged(damage) => Self::Damaged(damage),
            Fault::Spent => Self::TooLarge,
            Fault::Io(error) => Self::Read(error),
            Fault::Output(error) => Self::Output(error),
        }
    }
}

/// Turns damage into a value, and lets everything else through: the errors of the disk and the end of the work.
pub(crate) fn whole<T>(result: Result<T, Fault>) -> Result<Result<T, Damage>, Fault> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(Fault::Damaged(damage)) => Ok(Err(damage)),
        Err(error) => Err(error),
    }
}

/// Whether a file could not be opened or read because another program, usually Outlook, holds it. Only Windows
/// does that.
#[must_use]
pub fn is_in_use(error: &io::Error) -> bool {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}
