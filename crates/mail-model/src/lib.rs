//! The plain types of my-mail: what an account, an identity and an address are.
//!
//! This crate owns the vocabulary the other crates share and nothing else: no I/O, no async, no
//! storage, no network. Its types check their own rules when they are made (a [`TenantId`] is
//! always a well-formed GUID, an [`EmailAddress`] always deliverable), so code that holds one does
//! not check again.
//!
//! The names leave room for what comes next: folders and messages arrive with milestone M2 as
//! `Folder`/`FolderId` and `Message`/`MessageId`, keyed under an [`AccountId`] the way an
//! [`Account`] is keyed by it here, and a sender or recipient with a name will be a `Mailbox` (a
//! name and an [`EmailAddress`], RFC 5322's term).

mod account;
mod address;
mod guid;
mod text;
mod time;

pub use account::{
    Account, AccountKind, AppRegistration, DisplayName, IdentityKey, MAX_DISPLAY_NAME_CHARS,
    NewAccount,
};
pub use address::{
    EmailAddress, MAX_ADDRESS_LEN, MAX_DOMAIN_LEN, MAX_LABEL_LEN, MAX_LOCAL_PART_LEN,
    ParseAddressError,
};
pub use guid::{AccountId, ClientId, ObjectId, ParseGuidError, TenantId};
pub use text::{is_bidi_control, is_default_ignorable};
pub use time::Timestamp;
