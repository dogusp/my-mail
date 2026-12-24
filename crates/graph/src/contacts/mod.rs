//! The user's contacts, and people of their organisation.
//!
//! - **Permission.** The user's own contacts need [`CONTACTS_PERMISSION`], on work and on personal accounts;
//!   the organisation's directory needs [`DIRECTORY_PERMISSION`], on work accounts only. Neither is among those
//!   my-mail signs in with so far.
//! - **Administrators.** Microsoft's permissions reference says `AdminConsentRequired: No` for both. What a person
//!   may agree to is still their organisation's decision, and Microsoft's own setting for new organisations ("Let
//!   Microsoft manage your consent settings") lets people agree to everything *except* a list that holds
//!   `Contacts.ReadWrite` beside `Mail.ReadWrite`, `Calendars.ReadWrite` and `MailboxSettings.ReadWrite`, but not
//!   `User.ReadBasic.All`. There an administrator has to agree before my-mail can be used at all
//!   (<https://learn.microsoft.com/entra/identity/enterprise-apps/manage-app-consent-policies>, read 2026-12-23).
//! - **Pictures** are never read, sent or named here, so one that is kept in a contact stays.

mod abilities;
mod card;
mod directory;
mod folders;
mod range;
mod record;
mod write;

#[cfg(test)]
pub(crate) use record::parse_contact;
#[cfg(feature = "fuzzing")]
pub(crate) use {directory::parse_person, range::parse_change};

pub use abilities::{ContactAbilities, ContactLimits};
pub use card::{ContactCard, ContactField, PostalAddress};
pub use directory::{DIRECTORY_PERMISSION, DirectoryAnswer, DirectoryPerson};
pub use folders::{ContactFolder, ContactFolderId, ContactPlace};
pub use range::{ContactChange, ContactDelta};
pub use record::{ContactId, ContactRecord};
pub use write::ContactOutcome;

/// The permission the user's contacts need. Asked for when an account's contacts are switched on.
pub const CONTACTS_PERMISSION: &str = "Contacts.ReadWrite";
