//! The calendars and address books of the accounts, as places events and contacts from files go to. A trait, as the tests bring accounts
//! of their own.
//!
//! Nothing is written here. What comes in is a waiting change like the user's own, and the engines of calendars and contacts send it: here
//! is only what an account can take, and a word to its engine that something waits.

use std::fmt::Display;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use my_mail_model::{
    AccountId, CalendarAbilities, CalendarHabits, ContactAbilities, ContactPlaceRecord, RemoteId,
};
use my_mail_provider::ErrorKind;
use my_mail_store::{ImportKind, Store, StoreError};
use tokio::sync::{mpsc, watch};

use super::way::Fault;
use crate::accounts::tokens::Mailboxes;
use crate::calendar;
use crate::calendar::clients::{CalendarClients, NoCalendars};
use crate::contacts;
use crate::contacts::clients::{ContactClients, NoContacts};
use crate::mail::Mailbox;

/// An answer that takes a while.
pub(crate) type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Whether an account takes events, or contacts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Takes<T> {
    /// It does, in this way.
    Yes(T),
    /// The user has to allow it in the browser first.
    Permission,
    /// It has no place for them.
    Never,
    /// It could not be asked.
    NotNow(Fault),
}

/// An account that takes events.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CalendarHome {
    /// What its calendars can do.
    pub(crate) can: CalendarAbilities,
    /// What they do in their own way.
    pub(crate) habits: CalendarHabits,
    /// Every calendar it has, with its name.
    pub(crate) calendars: Vec<(RemoteId, String)>,
}

/// An account that takes contacts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ContactHome {
    /// What its contacts can do.
    pub(crate) can: ContactAbilities,
    /// The address book new ones go into.
    pub(crate) place: RemoteId,
}

/// The accounts, as places events and contacts can go to.
pub(crate) trait Homes: Send + Sync + 'static {
    /// Whether `account` takes events.
    fn calendars(&self, account: AccountId) -> Answer<'_, Takes<CalendarHome>>;

    /// Whether it takes contacts.
    fn contacts(&self, account: AccountId) -> Answer<'_, Takes<ContactHome>>;

    /// Whether nothing at all is in a calendar.
    fn is_empty<'a>(
        &'a self,
        account: AccountId,
        calendar: &'a RemoteId,
    ) -> Answer<'a, Result<bool, Fault>>;

    /// Changes of events, or of contacts, were stored for `account`.
    fn changed(&self, account: AccountId, kind: ImportKind);

    /// Nothing became of them for long: calendars, or address books, are read again, as one could be gone.
    fn look_again(&self, kind: ImportKind);
}

/// The user's accounts.
pub(crate) struct RealHomes<M> {
    pub(crate) store: Store,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) calendars: CalendarClients<M>,
    pub(crate) contacts: ContactClients<M>,
    /// Who sends the changes.
    pub(crate) calendar: mpsc::UnboundedSender<calendar::Input>,
    pub(crate) people: mpsc::UnboundedSender<contacts::Input>,
}

fn fault(error: &dyn Display, kind: ErrorKind, after: Option<Duration>) -> Fault {
    tracing::debug!(%error, "an account did not say what it takes");
    Fault { kind, after }
}

fn unread(error: &StoreError) -> Fault {
    fault(error, ErrorKind::ServiceUnavailable, None)
}

impl From<NoCalendars> for Takes<CalendarHome> {
    fn from(why: NoCalendars) -> Self {
        Self::NotNow(match &why {
            NoCalendars::Nowhere => return Self::Never,
            NoCalendars::KeyringLocked | NoCalendars::SignInAgain => ErrorKind::SignInAgain.into(),
            NoCalendars::Changing => ErrorKind::Cancelled.into(),
            NoCalendars::Other(_) => fault(&why, ErrorKind::ServiceUnavailable, None),
        })
    }
}

impl From<NoContacts> for Takes<ContactHome> {
    fn from(why: NoContacts) -> Self {
        Self::NotNow(match &why {
            NoContacts::Nowhere => return Self::Never,
            NoContacts::NotAllowed => return Self::Permission,
            NoContacts::KeyringLocked | NoContacts::SignInAgain => ErrorKind::SignInAgain.into(),
            NoContacts::Changing => ErrorKind::Cancelled.into(),
            NoContacts::Other(_) => fault(&why, ErrorKind::ServiceUnavailable, None),
        })
    }
}

/// The address book new contacts go into: the main one, if anything can be added to it.
fn best(places: impl IntoIterator<Item = ContactPlaceRecord>) -> Option<RemoteId> {
    let places = places.into_iter().filter(|place| place.rights.add);
    let best = places.reduce(|best, place| {
        if place.is_main && !best.is_main {
            place
        } else {
            best
        }
    });
    best.map(|place| place.id)
}

impl<M: Mailbox> RealHomes<M> {
    fn mailbox(&self, account: AccountId) -> Result<M, Fault> {
        let all = self.mailboxes.borrow();
        let own = all.iter().find(|(own, _)| *own == account);
        // Not here now: it is being removed, or signed in to again.
        Ok(own.ok_or(ErrorKind::Cancelled)?.1.clone())
    }

    async fn events(&self, account: AccountId) -> Result<Takes<CalendarHome>, Fault> {
        let mailbox = self.mailbox(account)?;
        let client = match self.calendars.make(account, &mailbox).await {
            Ok(client) => client,
            Err(why) => return Ok(why.into()),
        };
        let asked = async {
            let can = client.abilities().await?;
            let list = client.calendars(&[]).await?;
            Ok::<_, my_mail_provider::calendar::CalendarError>((can, list))
        };
        let (can, list) = match asked.await {
            Ok(answer) => answer,
            // Switched off by the organisation, or by who runs the server.
            Err(error) if error.kind() == ErrorKind::Unsupported => return Ok(Takes::Never),
            Err(error) => return Err(fault(&error, error.underlying_kind(), error.retry_after())),
        };
        if !can.new_calendars {
            return Ok(Takes::Never);
        }
        let there = list.calendars.into_iter().map(|own| own.calendar);
        let mut calendars: Vec<_> = there.map(|own| (own.id, own.name)).collect();
        // One the server leaves out of its list is not taken for the new one.
        let stored = self.store.calendars().await;
        let stored = stored.map_err(|error| unread(&error))?.into_iter();
        for own in stored.filter(|own| own.account == account) {
            let own = own.record.calendar;
            if !calendars.iter().any(|(id, _)| *id == own.id) {
                calendars.push((own.id, own.name));
            }
        }
        Ok(Takes::Yes(CalendarHome {
            can,
            habits: client.habits(),
            calendars,
        }))
    }

    async fn persons(&self, account: AccountId) -> Result<Takes<ContactHome>, Fault> {
        let mailbox = self.mailbox(account)?;
        let client = match self.contacts.make(account, &mailbox).await {
            Ok(client) => client,
            Err(why) => return Ok(why.into()),
        };
        let can = client.abilities();
        let stored = self.store.contact_places().await;
        let stored = stored.map_err(|error| unread(&error))?.into_iter();
        let own = stored.filter(|own| own.account == account);
        if let Some(place) = best(own.map(|own| own.record)) {
            return Ok(Takes::Yes(ContactHome { can, place }));
        }
        let there = client.places(&[]).await;
        let there =
            there.map_err(|error| fault(&error, error.underlying_kind(), error.retry_after()))?;
        Ok(match best(there.places) {
            // It is on its way into the store.
            Some(_) => Takes::NotNow(ErrorKind::ServiceUnavailable.into()),
            None => Takes::Never,
        })
    }
}

impl<M: Mailbox> Homes for RealHomes<M> {
    fn calendars(&self, account: AccountId) -> Answer<'_, Takes<CalendarHome>> {
        Box::pin(async move {
            let asked = self.events(account).await;
            asked.unwrap_or_else(Takes::NotNow)
        })
    }

    fn contacts(&self, account: AccountId) -> Answer<'_, Takes<ContactHome>> {
        Box::pin(async move {
            let asked = self.persons(account).await;
            asked.unwrap_or_else(Takes::NotNow)
        })
    }

    fn is_empty<'a>(
        &'a self,
        account: AccountId,
        calendar: &'a RemoteId,
    ) -> Answer<'a, Result<bool, Fault>> {
        Box::pin(async move {
            let mailbox = self.mailbox(account)?;
            let client = self.calendars.make(account, &mailbox).await;
            let client = client.map_err(|why| match why.into() {
                Takes::NotNow(fault) => fault,
                _ => ErrorKind::PermissionMissing.into(),
            })?;
            match client.has_events(calendar).await {
                Ok(has_events) => Ok(!has_events),
                Err(error) => Err(fault(&error, error.underlying_kind(), error.retry_after())),
            }
        })
    }

    fn changed(&self, account: AccountId, kind: ImportKind) {
        // A hub that is over needs to hear nothing: what waits is stored.
        match kind {
            ImportKind::Contacts => {
                let _ = self.people.send(contacts::Input::Imported(account));
            }
            _ => {
                let _ = self.calendar.send(calendar::Input::Imported(account));
            }
        }
    }

    fn look_again(&self, kind: ImportKind) {
        if kind == ImportKind::Contacts {
            let again = contacts::ContactsCommand::Refresh;
            let _ = self.people.send(contacts::Input::Command(again));
        } else {
            let again = calendar::CalendarCommand::Refresh;
            let _ = self.calendar.send(calendar::Input::Command(again));
        }
    }
}
