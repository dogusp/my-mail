//! Where the calendars and contacts come from that are saved: the account's servers, which have all of them. What is stored here is some years
//! of a calendar only. A trait, as the tests bring one of their own that fails at will.

use std::time::Duration;

use my_mail_model::{AccountId, EmailAddress, RemoteId};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{CalendarError, CalendarReading, SavedEvents};
use my_mail_provider::contacts::{ContactError, ContactReading, SavedContacts};
use my_mail_provider::gmail::AnyTokens;
use my_mail_store::{Store, StoreError};
use tokio::sync::watch;

use crate::accounts::tokens::Mailboxes;
use crate::calendar::clients::{CalendarClients, NoCalendars};
use crate::contacts::clients::{ContactClients, NoContacts};
pub(crate) use crate::import::Answer;
use crate::mail::Mailbox;

/// What is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Thing {
    /// A calendar.
    Calendar {
        /// Its id at the server.
        id: RemoteId,
        /// It is the user's, and no colleague's.
        is_own: bool,
    },
    /// An address book.
    Contacts(RemoteId),
}

/// Some of it.
#[derive(Debug)]
pub(crate) enum Portion {
    /// Of a calendar.
    Events(SavedEvents),
    /// Of an address book.
    Contacts(SavedContacts),
}

/// Why something could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unread {
    /// What that means.
    pub(crate) kind: ErrorKind,
    /// When the server wants to be asked again.
    pub(crate) after: Option<Duration>,
}

impl From<ErrorKind> for Unread {
    fn from(kind: ErrorKind) -> Self {
        Self { kind, after: None }
    }
}

/// The accounts, as places calendars and contacts come from.
pub(crate) trait Things: Send + Sync + 'static {
    /// Begins to read a thing of `account`.
    fn read(
        &self,
        account: AccountId,
        thing: Thing,
    ) -> Answer<'_, Result<Box<dyn Reading>, Unread>>;
}

/// A thing that is being read from its beginning to its end.
pub(crate) trait Reading: Send {
    /// The next portion; `None` when there are no more. After an error the same one comes when it is asked again.
    fn next(&mut self) -> Answer<'_, Result<Option<Portion>, Unread>>;
}

fn unread(error: &dyn std::error::Error, kind: ErrorKind, after: Option<Duration>) -> Unread {
    tracing::debug!(%error, "a calendar or an address book that is to be saved could not be read");
    Unread { kind, after }
}

impl From<StoreError> for Unread {
    fn from(error: StoreError) -> Self {
        unread(&error, ErrorKind::ServiceUnavailable, None)
    }
}

impl From<CalendarError> for Unread {
    fn from(error: CalendarError) -> Self {
        unread(&error, error.underlying_kind(), error.retry_after())
    }
}

impl From<ContactError> for Unread {
    fn from(error: ContactError) -> Self {
        unread(&error, error.underlying_kind(), error.retry_after())
    }
}

impl From<NoCalendars> for Unread {
    fn from(why: NoCalendars) -> Self {
        let kind = match why {
            NoCalendars::Nowhere => ErrorKind::Unsupported,
            NoCalendars::KeyringLocked | NoCalendars::SignInAgain => ErrorKind::SignInAgain,
            NoCalendars::Changing => ErrorKind::Cancelled,
            NoCalendars::Other(_) => ErrorKind::ServiceUnavailable,
        };
        unread(&why, kind, None)
    }
}

impl From<NoContacts> for Unread {
    fn from(why: NoContacts) -> Self {
        let kind = match why {
            NoContacts::Nowhere => ErrorKind::Unsupported,
            NoContacts::NotAllowed => ErrorKind::PermissionMissing,
            NoContacts::KeyringLocked | NoContacts::SignInAgain => ErrorKind::SignInAgain,
            NoContacts::Changing => ErrorKind::Cancelled,
            NoContacts::Other(_) => ErrorKind::ServiceUnavailable,
        };
        unread(&why, kind, None)
    }
}

/// The real ones.
pub(crate) struct RealThings<M> {
    pub(crate) store: Store,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) calendars: CalendarClients<M>,
    pub(crate) contacts: ContactClients<M>,
}

impl<M: Mailbox> RealThings<M> {
    async fn begin(&self, account: AccountId, thing: Thing) -> Result<Box<dyn Reading>, Unread> {
        let mailbox = {
            let all = self.mailboxes.borrow();
            let own = all.iter().find(|(own, _)| *own == account);
            // Not here now: it is being removed, or signed in to again.
            own.ok_or(ErrorKind::Cancelled)?.1.clone()
        };
        Ok(match thing {
            Thing::Calendar { id, is_own } => {
                let client = self.calendars.make(account, &mailbox).await?;
                let whose = if is_own {
                    self.address(account).await?
                } else {
                    None
                };
                Box::new(client.read_whole(&id, whose.as_ref())?)
            }
            Thing::Contacts(place) => {
                let client = self.contacts.make(account, &mailbox).await?;
                Box::new(client.read_whole(&place))
            }
        })
    }

    async fn address(&self, account: AccountId) -> Result<Option<EmailAddress>, Unread> {
        let all = self.store.accounts().await?;
        let own = all.into_iter().find(|own| own.id == account);
        Ok(own.map(|own| own.address))
    }
}

impl<M: Mailbox> Things for RealThings<M> {
    fn read(
        &self,
        account: AccountId,
        thing: Thing,
    ) -> Answer<'_, Result<Box<dyn Reading>, Unread>> {
        Box::pin(self.begin(account, thing))
    }
}

impl<M: Mailbox> Reading for CalendarReading<M, AnyTokens> {
    fn next(&mut self) -> Answer<'_, Result<Option<Portion>, Unread>> {
        Box::pin(async move { Ok(Self::next(self).await?.map(Portion::Events)) })
    }
}

impl<M: Mailbox> Reading for ContactReading<M, AnyTokens> {
    fn next(&mut self) -> Answer<'_, Result<Option<Portion>, Unread>> {
        Box::pin(async move { Ok(Self::next(self).await?.map(Portion::Contacts)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_nobody_can_look_is_told_apart() {
        let other = || Box::new(std::io::Error::other("x"));
        for (why, kind) in [
            (NoCalendars::Nowhere, ErrorKind::Unsupported),
            (NoCalendars::KeyringLocked, ErrorKind::SignInAgain),
            (NoCalendars::SignInAgain, ErrorKind::SignInAgain),
            (NoCalendars::Changing, ErrorKind::Cancelled),
            (NoCalendars::Other(other()), ErrorKind::ServiceUnavailable),
        ] {
            assert_eq!(Unread::from(why), kind.into());
        }
        for (why, kind) in [
            (NoContacts::Nowhere, ErrorKind::Unsupported),
            (NoContacts::NotAllowed, ErrorKind::PermissionMissing),
            (NoContacts::KeyringLocked, ErrorKind::SignInAgain),
            (NoContacts::SignInAgain, ErrorKind::SignInAgain),
            (NoContacts::Changing, ErrorKind::Cancelled),
            (NoContacts::Other(other()), ErrorKind::ServiceUnavailable),
        ] {
            assert_eq!(Unread::from(why), kind.into());
        }
    }
}
