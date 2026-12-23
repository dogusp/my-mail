//! The plain types of my-mail: accounts, identities and addresses; folders, messages and the
//! message list.
//!
//! This crate owns the vocabulary the other crates share and nothing else: no I/O, no async, no
//! storage, no network. Its types check their own rules when they are made (a [`TenantId`] is
//! always a well-formed GUID, an [`EmailAddress`] always deliverable, a [`ServerId`] always
//! visible ASCII), so code that holds one does not check again. Text that comes from a server or a
//! message is cleaned for showing when it is made ([`Subject`], [`Preview`], [`FolderName`],
//! [`ClaimedAddress`], [`DisplayName`]), and types that carry personal text never show it in
//! their `Debug` output.
//!
//! Folders and messages are keyed under an [`AccountId`] the way an [`Account`] is keyed by it:
//! [`Folder`] and [`MessageSummary`] are what my-mail holds, [`RemoteFolder`] and
//! [`RemoteMessage`] what a server says before my-mail files it, and [`ListView`] what the message
//! list asks the store for.

mod account;
mod action;
mod address;
mod day;
mod file_name;
mod folder;
mod guid;
mod ids;
mod internet;
mod list;
mod message;
mod text;
mod time;

pub use account::{
    Account, AccountKind, AppRegistration, DisplayName, IdentityKey, MAX_DISPLAY_NAME_CHARS,
    NewAccount,
};
pub use action::{
    ActionKind, CategoryColour, CategoryName, FailureReason, FlagChange, FlagDates,
    MAX_CATEGORY_CHARS, MailAction,
};
pub use address::{
    EmailAddress, MAX_ADDRESS_LEN, MAX_DOMAIN_LEN, MAX_LABEL_LEN, MAX_LOCAL_PART_LEN,
    ParseAddressError,
};
pub use day::Day;
pub use file_name::{MAX_FILE_NAME_LEN, SafeFileName};
pub use folder::{
    CountShown, Folder, FolderName, FolderRole, MAX_FOLDER_NAME_CHARS, RemoteFolder, TreeRow,
    folder_tree,
};
pub use guid::{AccountId, ClientId, ObjectId, ParseGuidError, TenantId};
pub use ids::{
    ConversationId, DeltaCursor, DeltaLink, DraftId, FolderId, MAX_DELTA_LINK_LEN,
    MAX_SERVER_ID_LEN, MessageId, ParseIdError, ServerId, StepId,
};
pub use internet::is_public_address;
pub use list::{ConversationKey, Grouping, ListFilter, ListScope, ListView, SortBy};
pub use message::{
    CONVERSATION_PARTICIPANTS, ClaimedAddress, Classification, ConversationSummary, FlagStatus,
    Importance, MAX_CLAIMED_ADDRESS_CHARS, MAX_PREVIEW_CHARS, MAX_RECIPIENTS, MAX_SUBJECT_CHARS,
    Mailbox, MeetingMessage, MessagePatch, MessageSummary, Preview, RemoteMessage,
    SUMMARY_RECIPIENTS, Subject,
};
pub use text::{is_bidi_control, is_default_ignorable};
pub use time::Timestamp;
