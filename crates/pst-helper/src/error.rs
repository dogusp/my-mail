//! What can go wrong with a file that is read by another process.

use my_mail_pst::{MessageError, PstError};

/// Why something did not come out of the file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file, or one folder of it, cannot be read.
    #[error(transparent)]
    File(#[from] PstError),
    /// This message did not come out ([`MessageError`] says whether the next one may), or it could not be written
    /// where it goes ([`MessageError::Output`]).
    #[error(transparent)]
    Message(#[from] MessageError),
    /// The process that reads the file ended at this. What was asked for is lost and has to be named; everything
    /// else can still be asked for.
    #[error("reading was stopped here: {0}")]
    Stopped(#[source] Cause),
    /// It ended at too many places one after the other. Nothing more will come of this file.
    #[error("reading the file fails again and again")]
    GivenUp,
    /// No process to read the file can be started on this computer, or it cannot be locked in, or it belongs to
    /// another version of my-mail. That has nothing to do with the file.
    #[error("Outlook files cannot be read here: {0}")]
    NotHere(#[source] my_mail_confine::Error),
}

/// How the process that reads the file ended.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Cause {
    /// It died, took too long, or broke a rule.
    #[error(transparent)]
    Ended(#[from] my_mail_confine::Error),
    /// It said what cannot be, and was ended.
    #[error("it said what cannot be: {0}")]
    Lied(#[from] Lie),
}

/// What the process that reads the file said, and cannot be so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum Lie {
    /// An answer to another question, or too early or too late.
    #[error("an answer out of its place")]
    OutOfPlace,
    /// It stopped without having answered.
    #[error("no answer")]
    NoAnswer,
    /// More than a file can hold, or more than was asked for.
    #[error("too many of something")]
    TooMany,
    /// A folder twice, or in one that did not come before it, or too deep.
    #[error("a folder in a place that cannot be")]
    Folder,
    /// A name longer than the reader makes them.
    #[error("a name that is too long")]
    Name,
    /// Messages that are not in the order of their numbers, or no step further.
    #[error("messages out of their order")]
    Order,
    /// A size that is not that of what came.
    #[error("a wrong size")]
    Size,
    /// Bytes for a place that is not in the message.
    #[error("bytes for a place outside the message")]
    Patch,
    /// It knew the password a moment ago.
    #[error("another answer than before")]
    Otherwise,
}
