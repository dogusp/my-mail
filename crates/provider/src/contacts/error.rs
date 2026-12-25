//! What can go wrong with contacts, at any provider.

use std::time::Duration;

use my_mail_dav::DavError;
use my_mail_google::GoogleError;
use my_mail_graph::GraphError;
use my_mail_model::ContactField;

use crate::calendar::CalendarError;
use crate::error::ErrorKind;

/// Something that is not done, whoever the provider is. **Nothing was sent.**
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ContactRefusal {
    /// The server cannot keep this as it is wished: a kind of email address, a birthday without its year.
    #[error("the server cannot keep this: {0:?}")]
    Unsupported(ContactField),
    /// A contact holds only so many of a kind there.
    #[error("a contact holds no more than {most} of these: {field:?}")]
    TooMany {
        /// Which.
        field: ContactField,
        /// How many of the kind there are too many of.
        most: usize,
    },
    /// This is no email address.
    #[error("this is no email address")]
    NotAnAddress,
    /// This was not read whole, and writing it would lose the rest: read the contact by itself first
    /// ([`Contacts::contact`](crate::contacts::Contacts::contact)).
    #[error("this was not read whole: {0:?}")]
    NotReadWhole(ContactField),
    /// It would have neither a name nor an address or a number.
    #[error("a contact needs a name, an address or a number")]
    Nobody,
    /// A group that is a name is there as long as somebody is in it.
    #[error("a group needs somebody in it here")]
    EmptyGroup,
    /// The server has none of this: groups of this kind, favourites, a directory.
    #[error("the server has no {0}")]
    NoSuchThing(&'static str),
    /// What was kept of it cannot be read, or belongs to something else: read the address book again.
    #[error("what was kept of this cannot be read")]
    Kept,
    /// It makes no sense, which is a mistake of the caller.
    #[error("{0}")]
    Invalid(&'static str),
}

/// An error of contacts. `Display` can be logged and shown under "Details".
#[derive(Debug, thiserror::Error)]
pub enum ContactError {
    /// The provider's.
    #[error(transparent)]
    Provider(CalendarError),
    /// The directory was not opened. The permission is asked for when it is used the first time; an account that granted it
    /// already belongs to an organisation that does not allow this.
    #[error("the directory needs a permission ({0})")]
    DirectoryClosed(#[source] GraphError),
    /// Whether a contact was made is not known yet: the server shows new ones only after a while. The same call finds out then.
    #[error("whether this was made is not known for another {} s", retry_after.as_secs())]
    NotKnownYet {
        /// After so long.
        retry_after: Duration,
    },
    /// Nothing was sent.
    #[error(transparent)]
    Refused(#[from] ContactRefusal),
}

impl From<GraphError> for ContactError {
    fn from(error: GraphError) -> Self {
        Self::Provider(error.into())
    }
}

impl From<GoogleError> for ContactError {
    fn from(error: GoogleError) -> Self {
        Self::Provider(error.into())
    }
}

impl From<DavError> for ContactError {
    fn from(error: DavError) -> Self {
        Self::Provider(error.into())
    }
}

impl ContactError {
    /// What is done about it. After [`ErrorKind::OutcomeUnknown`] the same call is made again, as
    /// [`Attempt::Again`](crate::contacts::Attempt::Again).
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Provider(error) => error.kind(),
            Self::DirectoryClosed(_) => ErrorKind::PermissionMissing,
            Self::NotKnownYet { .. } => ErrorKind::OutcomeUnknown,
            Self::Refused(
                ContactRefusal::Unsupported(_)
                | ContactRefusal::TooMany { .. }
                | ContactRefusal::EmptyGroup
                | ContactRefusal::NoSuchThing(_),
            ) => ErrorKind::Unsupported,
            Self::Refused(_) => ErrorKind::Other,
        }
    }

    /// As [`Self::kind`], but for an unknown outcome the kind of what went wrong underneath, where it is known: what the user is
    /// told, and never that nothing was done.
    #[must_use]
    pub fn underlying_kind(&self) -> ErrorKind {
        match self {
            Self::Provider(error) => error.underlying_kind(),
            _ => self.kind(),
        }
    }

    /// Whether the server answered about this very call: [`CalendarError::is_about_the_call`]. That something is not known yet is no
    /// such answer: it comes for as long as the server takes to show what is new.
    #[must_use]
    pub fn is_about_the_call(&self) -> bool {
        match self {
            Self::Provider(error) => error.is_about_the_call(),
            Self::DirectoryClosed(_) | Self::NotKnownYet { .. } => false,
            Self::Refused(_) => true,
        }
    }

    /// Whether the keyring stayed locked, so that there was nothing to sign in with.
    #[must_use]
    pub fn is_keyring_locked(&self) -> bool {
        matches!(self, Self::Provider(error) if error.is_keyring_locked())
    }

    /// Why nothing was sent, when that is so.
    #[must_use]
    pub const fn refusal(&self) -> Option<ContactRefusal> {
        match self {
            Self::Refused(refusal) => Some(*refusal),
            _ => None,
        }
    }

    /// How long to wait before the next try, when that is known.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Provider(error) => error.retry_after(),
            Self::NotKnownYet { retry_after } => Some(*retry_after),
            _ => None,
        }
    }

    /// The claims the next sign-in has to ask for, which only Microsoft's Conditional Access has.
    #[must_use]
    pub fn claims(&self) -> Option<&str> {
        match self {
            Self::Provider(error) => error.claims(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contact_that_is_not_shown_yet_is_waited_for_without_end() {
        let retry_after = Duration::from_secs(60);
        assert!(!ContactError::NotKnownYet { retry_after }.is_about_the_call());
        assert!(!ContactError::from(DavError::Server(502)).is_about_the_call());
        assert!(ContactError::from(DavError::Full).is_about_the_call());
        assert!(ContactError::from(ContactRefusal::Nobody).is_about_the_call());
    }

    #[test]
    fn a_kind_means_what_it_means_with_mail() {
        let wait = Duration::from_secs(30);
        for (error, kind, retry_after) in [
            (
                ContactError::from(DavError::Busy {
                    retry_after: Some(wait),
                }),
                ErrorKind::Throttled,
                Some(wait),
            ),
            (
                ContactError::NotKnownYet { retry_after: wait },
                ErrorKind::OutcomeUnknown,
                Some(wait),
            ),
            (
                ContactError::DirectoryClosed(GraphError::CheckAgain),
                ErrorKind::PermissionMissing,
                None,
            ),
            (
                ContactRefusal::NoSuchThing("favourites").into(),
                ErrorKind::Unsupported,
                None,
            ),
            (ContactRefusal::Kept.into(), ErrorKind::Other, None),
        ] {
            assert_eq!(error.kind(), kind, "{error}");
            assert_eq!(error.underlying_kind(), kind);
            assert_eq!(error.retry_after(), retry_after);
            assert!(!error.is_keyring_locked() && error.claims().is_none());
        }
        let refused = ContactError::from(ContactRefusal::Nobody);
        assert_eq!(refused.refusal(), Some(ContactRefusal::Nobody));
        assert_eq!(ContactError::from(DavError::NotFound).refusal(), None);
    }
}
