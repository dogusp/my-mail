//! What an account allows my-mail beyond its mail, and asking for it when it is first used (`docs/DESIGN.md` §3.29, §3.37).
//!
//! Nobody signs in again for what they don't use: a permission is asked for once, in the browser, by
//! [`PermissionCommand::Allow`]. How that goes is told as a sign-in is: [`Event::SignIn`](crate::Event::SignIn) for an account
//! at Microsoft, [`Event::Adding`](crate::Event::Adding) for one at Google. When it worked, [`AccountPermissions`] comes
//! before the last of those.

use my_mail_model::AccountId;

use super::view::{ParentWindow, SignInAttempt};

/// Something my-mail does with a permission of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// Calendars and their events.
    Calendars,
    /// The user's contacts.
    Contacts,
    /// Automatic replies and rules.
    MailSettings,
    /// Calendars that colleagues share.
    SharedCalendars,
    /// Making, renaming and deleting calendars.
    OwnCalendars,
    /// The time zone and working hours that are set at the provider.
    CalendarSettings,
    /// Searching the organisation's directory.
    Directory,
    /// Bringing old mail in with its old date, which Microsoft takes only at its mail server.
    OldMail,
}

impl Permission {
    /// Every one.
    pub const ALL: [Self; 8] = [
        Self::Calendars,
        Self::Contacts,
        Self::MailSettings,
        Self::SharedCalendars,
        Self::OwnCalendars,
        Self::CalendarSettings,
        Self::Directory,
        Self::OldMail,
    ];
}

/// How it stands with one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionState {
    /// This account has no such thing, or it needs no permission from a provider: a personal account has no directory, and
    /// the calendars beside a mail server have their own page ([`Event::Beside`](crate::Event::Beside)).
    NotOffered,
    /// It has to be asked for in the browser ([`PermissionCommand::Allow`]).
    Needed,
    /// The account allowed it.
    Allowed,
}

/// What one account allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPermissions {
    /// The account.
    pub account: AccountId,
    /// In the order of [`Permission::ALL`].
    states: [PermissionState; 8],
}

impl AccountPermissions {
    /// How it stands with each, as `state` says.
    #[must_use]
    pub fn new(account: AccountId, state: impl FnMut(Permission) -> PermissionState) -> Self {
        Self {
            account,
            states: Permission::ALL.map(state),
        }
    }

    /// How it stands with `permission`.
    #[must_use]
    pub fn state(&self, permission: Permission) -> PermissionState {
        Permission::ALL
            .iter()
            .zip(self.states)
            .find_map(|(one, state)| (*one == permission).then_some(state))
            .unwrap_or(PermissionState::NotOffered)
    }
}

/// What the user does about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionCommand {
    /// Say what the account allows. Nothing is answered for one that is not in the list.
    Show {
        /// The account.
        account: AccountId,
    },
    /// Ask for one in the browser. When there is nothing to ask for, only
    /// [`Event::Permissions`](crate::Event::Permissions) answers, and no browser opens.
    Allow {
        /// The number of the sign-in: a new one.
        attempt: SignInAttempt,
        /// The account.
        account: AccountId,
        /// What for.
        permission: Permission,
        /// The window the browser is opened from.
        window: ParentWindow,
    },
    /// Bring no more old mail into this account at Microsoft: [`Permission::OldMail`] has to be asked for again. It ends the use here;
    /// Microsoft itself takes a single permission back only on its own page.
    ForgetOldMail {
        /// The account.
        account: AccountId,
    },
}
