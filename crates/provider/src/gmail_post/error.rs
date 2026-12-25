//! Why a message did not leave through Gmail, and what is done about it.

use std::time::Duration;

use my_mail_gmail::{ErrorKind as Gmail, GmailError, TokenProblem};

use crate::error::ErrorKind;
use crate::post::{MarkError, Next, Refusal};

/// A message that was **not sent** by this attempt. `Display` names no person and can be logged.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GmailPostError {
    /// Gmail said no, or was not reached.
    #[error(transparent)]
    Gmail(#[from] GmailError),
    /// Somebody else changed the draft: it is not what was to be sent, and it stays as it is.
    #[error("the draft at Gmail was changed elsewhere")]
    ChangedElsewhere,
    /// The draft is gone: sent or deleted elsewhere.
    #[error("the draft at Gmail is gone")]
    Gone,
    /// Another device sent it, from a draft that was asked for and never heard of: nothing is left to do.
    #[error("the message was sent from another device")]
    SentElsewhere,
    /// It could not be written down, so nothing was asked for.
    #[error("what is about to happen could not be written down")]
    NotMarked(#[source] MarkError),
    /// my-mail is ending, or the user took it back.
    #[error("sending was stopped")]
    Stopped,
    /// The stored bytes are no message my-mail made.
    #[error("the stored message is damaged")]
    Damaged,
    /// The header names others than those the message is for, or, though it is encrypted, somebody in Bcc beside others. Gmail would
    /// deliver by it.
    #[error("the message names the wrong people")]
    WrongPeople,
    /// What was stored does not belong to this step or this message: a fault of the caller.
    #[error("the message was not laid into a draft")]
    NotLaid,
}

impl GmailPostError {
    /// What is done about it; `None` when the draft is not what it was, and the user or a look at it decides
    /// ([`GmailPostError::ChangedElsewhere`], [`GmailPostError::Gone`]), or when nothing is to be done.
    #[must_use]
    pub fn next(&self) -> Option<Next> {
        Some(match self {
            Self::ChangedElsewhere | Self::Gone | Self::SentElsewhere => return None,
            Self::NotMarked(_) | Self::Stopped => Next::Later,
            Self::Damaged | Self::WrongPeople | Self::NotLaid => Next::Never(Refusal::Damaged),
            Self::Gmail(error) => match error.kind() {
                Gmail::SignInAgain => Next::SignIn,
                Gmail::Offline => Next::WhenOnline,
                // Too much for now, a service that fails, a history that is too short, a check that took too long; and a
                // draft of which nobody knows whether it was made: it is looked for first.
                Gmail::Throttled
                | Gmail::ServiceUnavailable
                | Gmail::HistoryExpired
                | Gmail::Changed
                | Gmail::OutcomeUnknown => Next::Later,
                // Some servers count tries against the day's limit, so only the user tries again.
                Gmail::SendingLimit
                | Gmail::PermissionMissing
                | Gmail::BlockedByAdmin
                | Gmail::ApiDisabled
                | Gmail::AccessDenied => Next::Never(Refusal::Account),
                Gmail::TooLarge => Next::Never(Refusal::TooLarge),
                _ => match error {
                    // A hotel's network does this for a while.
                    GmailError::Tls(_) => Next::WhenOnline,
                    GmailError::Token(token) if token.problem() == TokenProblem::KeyringLocked => {
                        Next::Later
                    }
                    GmailError::Token(_)
                    | GmailError::Decode(_)
                    | GmailError::UnexpectedResponse { .. } => Next::Later,
                    _ => Next::Never(Refusal::Other),
                },
            },
        })
    }

    /// How long Gmail asked to wait.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Gmail(error) => error.retry_after(),
            _ => None,
        }
    }

    /// The kind that means the same at every provider, for the account's own status.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Gmail(GmailError::Tls(_)) => ErrorKind::NotSecure,
            Self::Gmail(error) => error.kind().into(),
            Self::ChangedElsewhere | Self::SentElsewhere => ErrorKind::Changed,
            Self::Gone => ErrorKind::NotFound,
            Self::Stopped => ErrorKind::Cancelled,
            Self::NotMarked(_) | Self::Damaged | Self::WrongPeople | Self::NotLaid => {
                ErrorKind::Other
            }
        }
    }

    /// Whether the keyring stayed locked.
    #[must_use]
    pub fn is_keyring_locked(&self) -> bool {
        matches!(self, Self::Gmail(GmailError::Token(token)) if token.problem() == TokenProblem::KeyringLocked)
    }
}
