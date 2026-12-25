//! What can go wrong with a source ([`OpenError`]) and with one message ([`ReadError`]).

use std::io;

use my_mail_pst::PstError;
use my_mail_pst_helper::Error as HelperError;

/// Why files cannot be read, or not any further.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// None of the files my-mail knows.
    #[error("this is not a mail file my-mail knows")]
    Unknown,
    /// Files packed into one (`.zip`, `.tgz` and others). They have to be unpacked first.
    #[error("the file is packed")]
    Packed,
    /// Outlook's working copy (`.ost`). It has to be saved as `.pst` first.
    #[error("this is Outlook's working copy of an account")]
    WorkingCopy,
    /// Only the computers of a company can open it.
    #[error("the file is protected by an organisation")]
    Protected,
    /// An Outlook file is brought in alone, not together with others.
    #[error("an Outlook file is brought in alone")]
    OnlyAlone,
    /// It has a password: [`Source::unlock`](crate::Source::unlock).
    #[error("the file has a password")]
    PasswordNeeded,
    /// Another program has it open. Only Windows says so.
    #[error("the file is open in another program")]
    InUse,
    /// It is not there any more.
    #[error("the file is not there")]
    Missing,
    /// It is not the one any more that was looked at.
    #[error("the file has changed")]
    Changed,
    /// It is damaged so that nothing can be read, or built to take for ever.
    #[error("the file is damaged")]
    Damaged,
    /// The look came to its end, or failed, before.
    #[error("the look is over")]
    Over,
    /// It cannot be read.
    #[error("the file could not be read")]
    Read(#[source] io::Error),
    /// Outlook files cannot be read on this computer, whatever is in them.
    #[error("Outlook files cannot be read here")]
    NotHere(#[source] my_mail_confine::Error),
}

/// Why a message did not come out. What was written of it is of no use.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// It cannot be read; the others can. It has to be named.
    #[error("the message cannot be read")]
    Damaged,
    /// The process that reads the file ended over it; the others can still be read. It has to be named.
    #[error("the message ended the reading")]
    Stopped,
    /// It is no mail, such as a task in a folder of mail.
    #[error("the item is not a message")]
    NotMail,
    /// It is larger than what was allowed.
    #[error("the message is too large")]
    TooLarge,
    /// All messages together are more than what was allowed, or than a file of this size can hold.
    #[error("too much came out of the file")]
    TotalReached,
    /// It could not be written where it goes. Nothing is wrong with the file.
    #[error("the message could not be written")]
    Output(#[source] io::Error),
    /// This file, or all of the source, cannot be read any further.
    #[error(transparent)]
    Source(#[from] OpenError),
}

impl ReadError {
    /// Whether it is about this message alone, so that the next one may do.
    #[must_use]
    pub const fn is_about_message(&self) -> bool {
        matches!(
            self,
            Self::Damaged | Self::Stopped | Self::NotMail | Self::TooLarge
        )
    }
}

impl From<io::Error> for OpenError {
    /// What the system said about a file of the source.
    fn from(error: io::Error) -> Self {
        if my_mail_pst::is_in_use(&error) {
            return Self::InUse;
        }
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Missing,
            _ => Self::Read(error),
        }
    }
}

impl From<PstError> for OpenError {
    fn from(error: PstError) -> Self {
        match error {
            PstError::NotPst => Self::Unknown,
            PstError::Protected => Self::Protected,
            PstError::PasswordNeeded => Self::PasswordNeeded,
            PstError::Read(error) => error.into(),
            // Cut off at the beginning, an unknown layout, no folders, too much work.
            _ => Self::Damaged,
        }
    }
}

impl From<HelperError> for OpenError {
    fn from(error: HelperError) -> Self {
        match error {
            HelperError::File(error) => error.into(),
            HelperError::NotHere(error) => Self::NotHere(error),
            // It ended over the file itself, or again and again.
            _ => Self::Damaged,
        }
    }
}

impl From<HelperError> for ReadError {
    fn from(error: HelperError) -> Self {
        use my_mail_pst::MessageError;
        match error {
            HelperError::Stopped(_) => Self::Stopped,
            HelperError::Message(error) => match error {
                MessageError::NotMail(_) => Self::NotMail,
                MessageError::TooLarge => Self::TooLarge,
                MessageError::TotalReached => Self::TotalReached,
                MessageError::Output(error) => Self::Output(error),
                MessageError::PasswordNeeded => Self::Source(OpenError::PasswordNeeded),
                // One bad place on a disk is about one message; a disk that is gone is noticed at the next.
                _ => Self::Damaged,
            },
            other => Self::Source(other.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_pst::{Damage, ItemKind, MessageError};

    use super::*;

    #[test]
    fn what_the_reader_of_outlook_files_says() {
        let open = |error| format!("{:?}", OpenError::from(HelperError::File(error)));
        for (error, expected) in [
            (PstError::NotPst, "Unknown"),
            (PstError::Unknown, "Damaged"),
            (PstError::Protected, "Protected"),
            (PstError::CutOff, "Damaged"),
            (PstError::PasswordNeeded, "PasswordNeeded"),
            (PstError::TooMuchWork, "Damaged"),
            (PstError::NoFolders, "Damaged"),
            (PstError::Read(io::ErrorKind::NotFound.into()), "Missing"),
        ] {
            assert_eq!(open(error), expected);
        }
        assert!(matches!(
            OpenError::from(HelperError::GivenUp),
            OpenError::Damaged
        ));
        let gone = || my_mail_confine::Error::Gone;
        assert!(matches!(
            OpenError::from(HelperError::NotHere(gone())),
            OpenError::NotHere(_)
        ));
        let full = || io::Error::from(io::ErrorKind::StorageFull);
        for (error, expected, is_about_message) in [
            (HelperError::Stopped(gone().into()), "Stopped", true),
            (MessageError::Damaged(Damage::Heap).into(), "Damaged", true),
            (
                MessageError::NotMail(ItemKind::Task).into(),
                "NotMail",
                true,
            ),
            (MessageError::TooLarge.into(), "TooLarge", true),
            (MessageError::Read(full()).into(), "Damaged", true),
            (MessageError::TotalReached.into(), "TotalReached", false),
            (MessageError::Output(full()).into(), "Output", false),
            (
                MessageError::PasswordNeeded.into(),
                "Source(PasswordNeeded)",
                false,
            ),
            (HelperError::GivenUp, "Source(Damaged)", false),
            (HelperError::NotHere(gone()), "Source(NotHere", false),
        ] {
            let error = ReadError::from(error);
            assert_eq!(error.is_about_message(), is_about_message, "{expected}");
            assert!(format!("{error:?}").starts_with(expected), "{error:?}");
        }
    }
}
