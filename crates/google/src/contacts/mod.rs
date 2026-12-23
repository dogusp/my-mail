//! Google's contacts (People API v1, <https://developers.google.com/people/api/rest>, read 2026-12-23).
//!
//! "Other contacts", which Google collects from mail, are not read: the approved screen "Written to, not
//! saved" shows whom the user wrote to from the mail on this computer, so the permission for them is not needed.
//! Pictures are neither read nor changed.

mod abilities;
mod card;
mod directory;
mod groups;
mod range;
mod record;
mod write;

pub use abilities::ContactAbilities;
pub use card::{ContactCard, ContactField, CustomField, Occasion, Related};
pub use directory::{DirectoryAnswer, DirectoryPerson};
pub use groups::{Group, Groups, MembershipAnswer};
pub use range::{ContactChange, ContactRound};
pub use record::ContactRecord;
pub use write::{ContactOutcome, SettledContact};

#[cfg(feature = "fuzzing")]
pub(crate) use record::parse as parse_contact;
