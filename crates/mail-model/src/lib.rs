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
//!
//! What differs from provider to provider is said by values, not by the provider's name: who an account is
//! ([`Identity`]), what its mail, calendars and contacts can do ([`Capabilities`], [`CalendarAbilities`],
//! [`ContactAbilities`]), and its servers with whoever named them ([`MailServers`], [`Origin`]).

mod account;
mod action;
mod address;
mod calendar;
mod capabilities;
mod card;
#[cfg(test)]
mod card_stored_tests;
mod contact;
mod cut;
mod day;
mod event;
mod event_call;
mod event_files;
mod file_name;
mod folder;
mod guid;
mod identity;
mod ids;
mod internet;
mod internet_id;
mod list;
mod marks;
mod meeting_service;
mod message;
mod moving;
mod permissions;
mod remote;
mod repeats;
mod rule;
mod seen;
mod servers;
pub mod stored;
mod taken;
mod text;
mod time;
mod wished;
mod work_times;
mod zone_names;

pub use account::{
    Account, AccountKind, AppRegistration, DisplayName, IdentityKey, MAX_DISPLAY_NAME_CHARS,
    NewAccess, NewAccount,
};
pub use action::{
    ActionKind, CategoryColour, CategoryName, FailureReason, FlagChange, FlagDates,
    MAX_CATEGORY_CHARS, MailAction,
};
pub use address::{
    EmailAddress, MAX_ADDRESS_LEN, MAX_DOMAIN_LEN, MAX_LABEL_LEN, MAX_LOCAL_PART_LEN,
    ParseAddressError, address_key, address_spellings,
};
pub use calendar::{
    Answer, AttendeeKind, CalendarAbilities, CalendarRights, Clock, EventTime, Invitations,
    LocalTime, OccurrenceKey, ParseOccurrenceError, Privacy, RemoteCalendar, Rgb, ShowAs,
};
pub use capabilities::{Capabilities, MailAccess, Sending, SentCopy, SyncScope, Tags};
pub use card::{
    ContactCall, ContactCard, ContactChat, ContactDay, ContactEmail, ContactField, ContactMore,
    ContactNews, ContactOutcome, ContactPage, ContactPhone, ContactPlaceRecord, ContactPostal,
    ContactRecord, ContactRights, ContactSaved, ContactWish, ContactWork, DirectoryAnswer,
    DirectoryPerson, GroupKey, GroupMember, GroupRecord, Member, PersonName, StoredContact,
};
pub use contact::{Birthday, ContactAbilities, ContactGroups, ContactLabel, ContactLimits};
pub use cut::{
    CutLosses, CutPart, CutPlan, CutSince, CutStart, LinkLoss, LostAnswer, LostChange, SinceCut,
    WholeLosses, WholeStart,
};
pub use day::Day;
pub use event::{
    CalendarHabits, CalendarRecord, Changeable, CountedBy, Description, EventDraft, EventField,
    EventKind, EventNews, EventOutcome, EventRecord, EventSaved, EventWish, Invited, Invitee, Kept,
    MAX_PLACE_CHARS, NewItemKey, OccurrenceRow, OccurrenceTime, Online, PlaceName, Reminder,
    ReminderAt, Reminders, Reply, StoredEvent, Telling, TellingChoice, Told,
};
pub use event_call::{EventCall, EventSeen, EventWork};
pub use event_files::{EventFile, FileAt, FilesWish, MAX_EVENT_FILE_BYTES, NewEventFile, SeenFile};
pub use file_name::{MAX_FILE_NAME_LEN, SafeFileName};
pub use folder::{
    ConfirmFolderError, ConfirmedFolders, CountShown, Folder, FolderName, FolderRole,
    MAX_FOLDER_NAME_CHARS, RemoteFolder, TreeRow, folder_tree,
};
pub use guid::{AccountId, ClientId, ObjectId, ParseGuidError, TenantId};
pub use identity::{
    GoogleSubject, Identity, IdentityProvider, MAX_GOOGLE_SUBJECT_LEN, MAX_LOGIN_LEN,
    MAX_SERVER_NAME_LEN, MailboxLogin, ParseIdentityError,
};
pub use ids::{
    CalendarId, ContactGroupId, ContactId, ContactPlaceId, ConversationId, DeltaCursor, DeltaLink,
    DraftId, EventId, FolderId, ItemChangeId, LabelId, MAX_DELTA_LINK_LEN, MAX_SERVER_ID_LEN,
    MessageId, ParseIdError, RuleId, ServerId, StepId,
};
pub use internet::is_public_address;
pub use internet_id::{
    InternetId, MAX_INTERNET_ID_LEN, MAX_REFERENCES, MAX_REFERENCES_LEN, References,
};
pub use list::{
    ConversationKey, ConversationPlace, Grouping, ListFilter, ListScope, ListView, SortBy,
};
pub use marks::{Marks, Place, Places, SNOOZED, Whereabouts};
pub use meeting_service::{MeetingService, meeting_service};
pub use message::{
    CONVERSATION_PARTICIPANTS, ClaimedAddress, Classification, ConversationSummary, FlagStatus,
    HIDDEN_SUBJECT, Importance, MAX_CLAIMED_ADDRESS_CHARS, MAX_PREVIEW_CHARS, MAX_RECIPIENTS,
    MAX_SUBJECT_CHARS, Mailbox, MeetingMessage, MessagePatch, MessageProtection, MessageSummary,
    Preview, RemoteMessage, SUMMARY_RECIPIENTS, Subject,
};
pub use moving::{
    CalendarCall, CalendarOutcome, CalendarWork, MoveCall, MoveLosses, MoveMails, MoveOutcome,
    MovePlan, MoveStart, Moved,
};
pub use permissions::{MAX_PERMISSION_LEN, Permissions};
pub use remote::{
    ChangeOutcome, ItemChange, ItemVersion, MAX_ITEM_VERSION_LEN, MAX_REMOTE_ID_LEN, RemoteId,
};
pub use repeats::{
    RepeatEnd, RepeatOn, RepeatProblem, RepeatRule, Repeats, ShortMonths, Weekday, Weekdays,
    WhichWeek,
};
pub use rule::{
    MAX_RULE_TEXT_CHARS, Rule, RuleAction, RuleFolder, RuleLine, RuleLock, RuleMailKind,
    RulePerson, RulePrivacy, RuleTest, RuleToMe, rule_address, rule_address_read, rule_text,
};
pub use seen::{OwnFields, Seen};
pub use servers::{
    DavOrigin, DavServer, DavServers, Encryption, MAX_DAV_ADDRESS_LEN, MailServer, MailServers,
    Origin,
};
pub use stored::StoredError;
pub use taken::{ActsFor, CameByMail, MAX_CAME, TakenBy};
pub use text::{is_bidi_control, is_default_ignorable};
pub use time::Timestamp;
pub use wished::{Counting, StillSays, WaitingWork, carried_kind};
pub use work_times::WorkTimes;
pub use zone_names::{IANA_OF_WINDOWS, WINDOWS_OF_IANA, iana_zone, windows_zone};
