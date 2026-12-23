//! What can go wrong. The kinds and the answers are those of the transport (`crates/gmail`); the sentences
//! name the service that was asked.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use my_mail_gmail::{ErrorKind, GmailError, ServiceError};

/// Which of Google's services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Service {
    /// The Calendar API.
    Calendar,
    /// The People API.
    Contacts,
}

impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Calendar => "Google Calendar",
            Self::Contacts => "Google Contacts",
        })
    }
}

/// Everything that can go wrong with Google's calendar and contacts.
///
/// `Display` is a plain sentence with the status and Google's reasons; it never holds a token, an address, a
/// title or Google's message, so it can be logged and shown under "Details".
#[derive(Debug)]
#[non_exhaustive]
pub enum GoogleError {
    /// A request failed.
    Request {
        /// Who was asked.
        service: Service,
        /// What happened. Its own sentence speaks of Gmail; this error's does not.
        error: GmailError,
    },
    /// What changed since the last round is not known any more: read everything again, keeping what is
    /// stored until that is done.
    CursorExpired {
        /// Who was asked.
        service: Service,
        /// The answer.
        error: ServiceError,
    },
    /// Something asked for that would be refused or do harm; nothing was sent.
    InvalidInput(&'static str),
    /// The answer was not what the documentation describes.
    UnexpectedAnswer {
        /// Who was asked.
        service: Service,
        /// What was wrong, in a few words.
        problem: &'static str,
    },
    /// It was done, and the answer says something this version does not understand.
    Unconfirmed {
        /// Which service.
        service: Service,
        /// What is wrong with it.
        problem: &'static str,
    },
    /// A list does not end: a page came again, or there are more than any account has.
    EndlessList(Service),
}

impl GoogleError {
    pub(crate) fn request(service: Service) -> impl Fn(GmailError) -> Self {
        move |error| Self::Request { service, error }
    }

    /// The same error, as the end of a change of which nobody knows whether it was made.
    pub(crate) fn in_doubt(self) -> Self {
        match self {
            Self::Request { service, error } if error.kind() != ErrorKind::OutcomeUnknown => {
                Self::Request {
                    service,
                    error: GmailError::OutcomeUnknown(Arc::new(error)),
                }
            }
            Self::UnexpectedAnswer { service, problem } => Self::Unconfirmed { service, problem },
            other => other,
        }
    }

    /// What to do about it. [`ErrorKind::HistoryExpired`] stands for [`GoogleError::CursorExpired`].
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Request { error, .. } => error.kind(),
            Self::CursorExpired { .. } => ErrorKind::HistoryExpired,
            Self::Unconfirmed { .. } => ErrorKind::OutcomeUnknown,
            Self::InvalidInput(_) | Self::UnexpectedAnswer { .. } | Self::EndlessList(_) => {
                ErrorKind::Other
            }
        }
    }

    /// How long Google asked to wait before the next request, when it said.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Request { error, .. } => error.retry_after(),
            _ => None,
        }
    }

    /// Google's answer, when there was one.
    #[must_use]
    pub fn service_error(&self) -> Option<&ServiceError> {
        match self {
            Self::Request { error, .. } => error.service_error(),
            Self::CursorExpired { error, .. } => Some(error),
            _ => None,
        }
    }

    pub(crate) fn status(&self) -> Option<u16> {
        self.service_error().map(ServiceError::status)
    }

    pub(crate) fn has_reason(&self, reason: &str) -> bool {
        self.service_error()
            .is_some_and(|error| error.has_reason(reason))
    }
}

impl fmt::Display for GoogleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (service, error) = match self {
            Self::InvalidInput(problem) => return write!(f, "not a usable request: {problem}"),
            Self::UnexpectedAnswer { service, problem } => {
                return write!(f, "unexpected answer from {service}: {problem}");
            }
            Self::Unconfirmed { service, problem } => {
                return write!(
                    f,
                    "{service} did it, and answered something unexpected: {problem}"
                );
            }
            Self::EndlessList(service) => {
                return write!(f, "the list from {service} does not end");
            }
            Self::CursorExpired { service, error } => {
                return write!(
                    f,
                    "{service} does not know any more what changed since ({error})"
                );
            }
            Self::Request { service, error } => (service, error),
        };
        match error.kind() {
            ErrorKind::SignInAgain => write!(f, "{service} refused the sign-in")?,
            ErrorKind::Offline => write!(f, "{service} could not be reached")?,
            ErrorKind::Throttled => write!(f, "{service} is slowing this account down")?,
            ErrorKind::ServiceUnavailable => write!(f, "{service} is unavailable")?,
            ErrorKind::NotFound => write!(f, "not found in {service}")?,
            ErrorKind::PermissionMissing => {
                write!(
                    f,
                    "the sign-in did not include the permission for {service}"
                )?;
            }
            ErrorKind::BlockedByAdmin => {
                write!(
                    f,
                    "the organisation does not allow this app to use {service}"
                )?;
            }
            ErrorKind::ApiDisabled => {
                write!(
                    f,
                    "{service} is not switched on in the Google Cloud project"
                )?;
            }
            ErrorKind::AccessDenied => write!(f, "{service} does not allow this")?,
            ErrorKind::OutcomeUnknown => {
                write!(f, "it is not known whether {service} did what it was asked")?;
            }
            ErrorKind::AlreadyExists => write!(f, "{service} has it already")?,
            _ => write!(f, "the request to {service} failed")?,
        }
        match error.service_error() {
            Some(answer) => write!(f, " ({answer})"),
            None => Ok(()),
        }
    }
}

impl std::error::Error for GoogleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            // Past the sentence about Gmail.
            Self::Request { error, .. } => match error {
                GmailError::OutcomeUnknown(cause) => std::error::Error::source(cause.as_ref()),
                error => std::error::Error::source(error),
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_gmail::{TokenProblem, TokenUnavailable};

    use super::*;

    #[test]
    fn sentences_name_the_service_and_never_gmail() {
        let error = |error| GoogleError::Request {
            service: Service::Calendar,
            error,
        };
        let token = |problem| GmailError::from(TokenUnavailable::bare(problem));
        for (error, kind, words) in [
            (
                error(GmailError::Timeout),
                ErrorKind::ServiceUnavailable,
                "Google Calendar is unavailable",
            ),
            (
                error(GmailError::Timeout).in_doubt().in_doubt(),
                ErrorKind::OutcomeUnknown,
                "it is not known whether Google Calendar did what it was asked",
            ),
            (
                error(token(TokenProblem::SignInAgain)),
                ErrorKind::SignInAgain,
                "Google Calendar refused the sign-in",
            ),
            (
                error(token(TokenProblem::BlockedByAdmin)),
                ErrorKind::BlockedByAdmin,
                "the organisation does not allow this app to use Google Calendar",
            ),
            (
                error(GmailError::EndlessList),
                ErrorKind::Other,
                "the request to Google Calendar failed",
            ),
            (
                GoogleError::EndlessList(Service::Contacts),
                ErrorKind::Other,
                "the list from Google Contacts does not end",
            ),
            (
                GoogleError::UnexpectedAnswer {
                    service: Service::Contacts,
                    problem: "x",
                }
                .in_doubt(),
                ErrorKind::OutcomeUnknown,
                "Google Contacts did it, and answered something unexpected: x",
            ),
            (
                GoogleError::InvalidInput("x").in_doubt(),
                ErrorKind::Other,
                "not a usable request: x",
            ),
        ] {
            assert_eq!(error.kind(), kind);
            assert_eq!(error.to_string(), words);
            assert_eq!(error.status(), None);
            assert_eq!(error.retry_after(), None);
        }
        let paused = error(GmailError::Paused {
            retry_after: Duration::from_secs(9),
        });
        assert_eq!(paused.retry_after(), Some(Duration::from_secs(9)));
    }
}
