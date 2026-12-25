//! Opening a colleague's calendar by their address (`docs/DESIGN.md` §3.27, "Open a shared calendar…"), at a work or school account
//! of Microsoft's. The hub asks the server and stores what came ([`super::hub`]); here is what it is asked and answers.
//!
//! **The permission for it is asked for only then.** The hub sends nothing before the account gave it, and never opens the browser by
//! itself: the interface does, once the user pressed "Open". Whose calendar it is hears of nothing.
//!
//! A calendar that a colleague shares and the user accepted elsewhere, or that is shared at another provider, comes into the account's own
//! list without any of this.

use std::fmt;

use my_mail_model::{
    Account, AccountId, CalendarId, CalendarRecord, DisplayName, EmailAddress, address_key,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::CalendarError;

use crate::agenda::Trouble;

/// What the user does about colleagues' calendars.
#[derive(Clone, PartialEq, Eq)]
pub enum SharedAct {
    /// Say at which accounts such a calendar can be opened. Answered with [`SharedAnswer::Accounts`].
    Offered,
    /// Open one. Answered once the server said what is shared, or didn't for a minute. One at a time: a newer one, or
    /// [`SharedAct::Stop`], ends it, and then nothing answers.
    Open {
        /// By this account.
        account: AccountId,
        /// Whose.
        who: EmailAddress,
        /// Their name as it was suggested, for where the server says none; may be empty.
        name: String,
        /// The user was told that they share only when they are busy ([`SharedAnswer::OnlyBusy`]), and wants to see that.
        only_busy: bool,
    },
    /// The user doesn't wait for it any more: nothing is opened. Nothing answers.
    Stop,
    /// Take back what [`SharedAnswer::Opened`] said. Where the calendar took the place of another, that one is there again.
    TakeBack {
        /// The calendar that was opened.
        calendar: CalendarId,
    },
}

impl fmt::Debug for SharedAct {
    /// Without names and addresses.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offered => formatter.write_str("Offered"),
            Self::Open {
                account, only_busy, ..
            } => write!(formatter, "Open({account:?}, {only_busy})"),
            Self::Stop => formatter.write_str("Stop"),
            Self::TakeBack { calendar } => write!(formatter, "TakeBack({calendar:?})"),
        }
    }
}

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedAnswer {
    /// The accounts at which one can be opened, in the user's order.
    Accounts(Vec<SharingAccount>),
    /// Nothing was asked: the account has to give the permission first
    /// ([`Permission::SharedCalendars`](crate::Permission::SharedCalendars)). The same once more, after that sign-in ended well.
    NeedsPermission,
    /// This calendar is in the list already. It is shown now.
    InList(CalendarId),
    /// It is in the list now, and is being read.
    Opened(OpenedCalendar),
    /// They share only when they are busy. Nothing was opened: the same with [`SharedAct::Open::only_busy`] does it.
    OnlyBusy,
    /// They share nothing with the user, or there is nobody by that address. The server doesn't say which.
    NotShared,
    /// It is taken back.
    TakenBack,
    /// It can't be done, and nothing was.
    Cannot(SharedCannot),
}

/// An account at which a colleague's calendar can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharingAccount {
    /// Which.
    pub account: AccountId,
    /// The permission will be asked for in the browser first.
    pub needs_permission: bool,
}

/// A colleague's calendar that was just opened.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenedCalendar {
    /// Which.
    pub calendar: CalendarId,
    /// What it is called: their name, or their address where nobody knows it.
    pub name: String,
    /// The user may change what is in it, and not only read.
    pub can_change: bool,
    /// It took the place of the one there was of the same person, which had more or less of them.
    pub replaces: bool,
}

impl fmt::Debug for OpenedCalendar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenedCalendar")
            .field("calendar", &self.calendar)
            .field("can_change", &self.can_change)
            .field("replaces", &self.replaces)
            .finish_non_exhaustive()
    }
}

/// Why a colleague's calendar can't be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SharedCannot {
    /// The account has no such thing.
    NotOffered,
    /// There is no connection.
    Offline,
    /// The account has to be signed in again.
    SignInAgain,
    /// The keyring is locked.
    KeyringLocked,
    /// The organisation doesn't allow it.
    Forbidden,
    /// The server is busy, fails, or answers something that makes no sense.
    NoAnswer,
    /// Something in the calendar that is there of them is not at the server yet, so it can't be replaced.
    HasChanges,
    /// The account or the calendar is not there any more.
    Gone,
    /// The database could not be written.
    NotWritten,
}

impl SharedCannot {
    /// What an answer means that is no answer about the calendar.
    pub(super) fn of(error: &CalendarError) -> Self {
        if error.is_keyring_locked() {
            return Self::KeyringLocked;
        }
        match error.underlying_kind() {
            ErrorKind::SignInAgain => Self::SignInAgain,
            ErrorKind::Offline => Self::Offline,
            ErrorKind::BlockedByAdmin | ErrorKind::AccessDenied => Self::Forbidden,
            ErrorKind::Unsupported => Self::NotOffered,
            _ => Self::NoAnswer,
        }
    }

    /// The same for an account whose calendars nobody can look into.
    pub(super) const fn of_trouble(trouble: Option<Trouble>) -> Self {
        match trouble {
            Some(Trouble::Offline) => Self::Offline,
            Some(Trouble::SignInAgain) => Self::SignInAgain,
            Some(Trouble::KeyringLocked) => Self::KeyringLocked,
            Some(Trouble::NoCalendar) => Self::NotOffered,
            Some(Trouble::Forbidden) => Self::Forbidden,
            Some(Trouble::NoAnswer) | None => Self::NoAnswer,
        }
    }
}

/// Whether a colleague's calendar can be opened at this account.
pub(super) fn offers(account: &Account) -> bool {
    account.kind().opens_shared_calendars()
}

/// Whether both are the same mailbox at Microsoft, where capitals never count.
pub(super) fn is_same(one: &EmailAddress, other: &EmailAddress) -> bool {
    address_key(one.as_str()) == address_key(other.as_str())
}

/// Gives the calendar of `who` a better name than their address, when somebody has one: `suggested` by the interface, or the one it had
/// `before`. A name that looks like an address could be taken for another one, and is none.
pub(super) fn named(
    mut record: CalendarRecord,
    who: &EmailAddress,
    suggested: &str,
    before: Option<&str>,
) -> CalendarRecord {
    let is_address = |name: &str| address_key(name) == address_key(who.as_str());
    if is_address(&record.calendar.name) {
        let suggested = DisplayName::new(suggested);
        let is_name = !suggested.is_empty() && !suggested.looks_like_address();
        let name = is_name.then_some(suggested.as_str()).or(before);
        if let Some(name) = name {
            name.clone_into(&mut record.calendar.name);
        }
    }
    record
}

#[cfg(test)]
mod tests {
    use my_mail_model::{AppRegistration, Identity, IdentityKey, NewAccount, Timestamp};
    use my_mail_provider::calendar::Refusal;

    use super::super::tests::shown::calendar;
    use super::*;

    fn address(text: &str) -> EmailAddress {
        text.parse().unwrap()
    }

    #[test]
    fn the_same_mailbox_is_known_in_capitals_too() {
        let lena = address("lena@example.org");
        assert!(is_same(&lena, &address("Lena@Example.org")));
        assert!(!is_same(&lena, &address("lena@example.com")));
        assert!(!is_same(&lena, &address("le.na@example.org")));
    }

    #[test]
    fn a_calendar_is_called_by_the_best_name_there_is() {
        let who = address("lena@example.org");
        let name = |server: &str, suggested: &str, before: Option<&str>| {
            let mut record = calendar(1, AccountId::random(), None).record;
            server.clone_into(&mut record.calendar.name);
            named(record, &who, suggested, before).calendar.name
        };
        // The server knows best.
        assert_eq!(name("Lena Vogt", "Lena", Some("L.")), "Lena Vogt");
        assert_eq!(name("Lena@example.org", "Lena V.", None), "Lena V.");
        assert_eq!(name("lena@example.org", " \n", Some("L.")), "L.");
        let address = "lena@example.org";
        assert_eq!(name(address, "", None), address);
        // Nobody else's address stands there.
        assert_eq!(name(address, "ben@example.org", None), address);
        assert_eq!(name(address, "Lena\u{202e}\nVogt", None).lines().count(), 1);
    }

    #[test]
    fn only_work_accounts_of_microsofts_offer_it() {
        let account = |tenant: &str| {
            let key = IdentityKey {
                tenant_id: tenant.parse().unwrap(),
                object_id: "00000000-0000-0000-0000-000000000001".parse().unwrap(),
            };
            let new = NewAccount::microsoft(
                key,
                address("me@example.com"),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            );
            Account {
                id: AccountId::random(),
                identity: new.identity,
                address: new.address,
                display_name: new.display_name,
                registration: new.registration,
                access: new.access.access(),
                added_at: Timestamp::from_unix_millis(0),
                position: 0,
                removal_pending: false,
            }
        };
        assert!(offers(&account("00000000-0000-0000-0000-0000000000aa")));
        // Microsoft's own directory of personal accounts.
        assert!(!offers(&account("9188040d-6c67-4c5b-b112-36a304b66dad")));
        let google = Account {
            identity: Identity::Google("100000000000000000001".parse().unwrap()),
            ..account("00000000-0000-0000-0000-0000000000aa")
        };
        assert!(!offers(&google));
    }

    #[test]
    fn trouble_is_said_as_what_it_is() {
        for (refusal, why) in [
            (Refusal::NotOffered, SharedCannot::NotOffered),
            (Refusal::NotShared, SharedCannot::Forbidden),
            (Refusal::Kept, SharedCannot::NoAnswer),
        ] {
            assert_eq!(SharedCannot::of(&refusal.into()), why);
        }
        for (trouble, why) in [
            (Some(Trouble::Offline), SharedCannot::Offline),
            (Some(Trouble::SignInAgain), SharedCannot::SignInAgain),
            (Some(Trouble::KeyringLocked), SharedCannot::KeyringLocked),
            (Some(Trouble::NoCalendar), SharedCannot::NotOffered),
            (Some(Trouble::Forbidden), SharedCannot::Forbidden),
            (Some(Trouble::NoAnswer), SharedCannot::NoAnswer),
            (None, SharedCannot::NoAnswer),
        ] {
            assert_eq!(SharedCannot::of_trouble(trouble), why);
        }
    }

    #[test]
    fn a_log_says_nobody() {
        let open = SharedAct::Open {
            account: AccountId::random(),
            who: address("lena@example.org"),
            name: "Lena Vogt".to_owned(),
            only_busy: false,
        };
        let opened = SharedAnswer::Opened(OpenedCalendar {
            calendar: CalendarId::from_raw(7).unwrap(),
            name: "Lena Vogt".to_owned(),
            can_change: false,
            replaces: false,
        });
        let shown = format!("{open:?} {opened:?}");
        assert!(!shown.to_lowercase().contains("lena"), "{shown}");
    }
}
