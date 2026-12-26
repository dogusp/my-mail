//! my-mail's local database: SQLite, its schema and migrations, behind an async API.
//!
//! This crate owns everything my-mail keeps on disk in its database (`$XDG_DATA_HOME/my-mail/
//! mail.db`): where the file lives, its permissions, the connection's settings, the numbered
//! migrations of its schema, and the queries. Today that is the accounts (milestone M1), and the
//! folders, the message list, where each sync stands and the folder pane's favourites and collapsed
//! rows (M2), what the user changes until the server has it (M4), and the search index (M6).
//! No readable secret is ever stored here: refresh tokens belong to the system keyring, and so do the passphrases of our own
//! keys, which are here only sealed. **The keys have a small database of their own** beside the mail's, [`KeyStore`].
//!
//! [`Store`] is the whole interface to the mail: open it, then call its async methods from any task.
//!
//! ```no_run
//! # async fn example(new_account: my_mail_model::NewAccount) -> Result<(), my_mail_store::StoreError> {
//! use my_mail_store::{Store, StoreError};
//!
//! let store = Store::open_default().await?;
//! match store.add_account(new_account).await {
//!     Ok(account) => println!("added {}", account.label()),
//!     Err(StoreError::AlreadyAdded { existing }) => println!("already there as {existing}"),
//!     Err(other) => return Err(other),
//! }
//! store.close().await
//! # }
//! ```

mod accounts;
mod actions;
mod address;
mod agenda;
mod answers;
mod bodies;
mod calendars;
mod contacts;
mod contents;
mod database;
mod dav_servers;
mod db;
mod draft_answers;
mod draft_copies;
mod draft_files;
mod draft_rows;
mod entries;
mod error;
mod export_shelves;
mod exports;
mod files;
mod folders;
mod ids;
mod imports;
mod keys;
mod labels;
mod list;
mod losses;
mod mailbox;
mod mailbox_sync;
mod mark;
mod meeting_orders;
mod messages;
#[cfg(test)]
mod migration_tests;
mod missing;
mod opened_texts;
mod own_client;
mod pane;
mod parcels;
mod paths;
mod protected;
mod providers;
mod replies;
mod roles;
mod rules;
mod schema;
mod sealed_drafts;
mod search;
mod sent_copies;
mod space;
mod store;
mod sync;
mod system;
#[cfg(test)]
mod test_files;
#[cfg(test)]
mod testing;
mod threads;
mod withheld;
mod writing;

pub use actions::{
    Acted, Answer, CategoryProblem, CategoryResult, CategoryTask, CategoryWork, Chosen,
    ChosenFacts, Deletion, DeletionResult, DeletionWork, FolderProblem, FolderResult, FolderTask,
    FolderWork, HISTORY, HistoryStep, ListedCategory, LongWait, MessageWork, MessagesReport,
    NewParent, RemoteCategory, SeenIn, Send, SenderResult, SenderWork, Sent, StepDone, StepFailure,
    Stopped, Touched, Undone, Work, can_try_again,
};
pub use agenda::{
    CalendarAnswer, CalendarEntry, CalendarFacts, CalendarPerson, CalendarTime, KeptAgenda,
    KeptSeries,
};
pub use answers::{InvitationAnswer, PendingAnswer};
pub use bodies::{
    AttachmentKind, AttachmentRecord, BlockedSender, BodyKind, BodyRevision, ConversationPart,
    Keeping, KeptBody, MessageToRead, PictureSender,
};
pub use calendars::{
    AskedItem, BOTH_STAY, CALENDAR_GONE, CHANGED_ELSEWHERE, CalendarContents, CalendarDeletion,
    CalendarLook, CalendarMonth, CalendarPage, CalendarView, CalendarWindow, Counted,
    EventDraftRow, EventName, EventOfUid, EventSearch, EventSight, EventSigns, EventsAhead,
    EventsFound, EventsOfUid, Exchanged, FATE_UNKNOWN, FoundBy, FoundEvent, FoundEvents, GONE,
    ItemCall, ItemEnd, ItemNotice, ItemOutcome, ItemState, ItemToAsk, ItemsAdded, KEPT_LOST,
    LOSES_SOMETHING, LateTold, LetGone, MAX_LOOKS, MAX_REMEMBERED, MOST_PARTS, MOST_REMEMBERED,
    MOST_TRIES, MeetingByMail, MissingMeetings, MonthDay, MonthSpan, NewItemChange, NextEvent,
    OpenEvent, ReminderMark, SeriesInPart, ShownCalendar, ToCount, ToRead, ToldGuests, UsedPlace,
    ViewRow, ViewSpan, WHICH_OCCURRENCE, WOULD_COME_BACK, WaitingItem, Waits, WindowId, WindowWish,
    would_come_back,
};
pub use contacts::{
    ContactAccount, ContactCounts, ContactOrder, ContactPage, ContactPlace, ContactRow,
    ContactStands, ContactToRead, ContactsOf, FileFrom, Lately, MessageWith, OpenContact,
    OpenGroup, PLACE_GONE, SameBy, ShownGroup, SuggestedContact, Twins, fields_changed_elsewhere,
};
pub use dav_servers::{DavDeclined, MovedServers};
pub use draft_answers::DraftAnswer;
pub use draft_copies::{DraftBefore, DraftCopy, DraftCopyState, NewDraftCopy, SeenDraftCopy};
pub use draft_files::{Copied, CopyError};
pub use draft_rows::{DraftListing, DraftToList, ListedDraft};
pub use error::{Cause, StoreError};
pub use export_shelves::{
    ExportShelf, ExportShelfLoss, ExportShelfState, MAX_SHELF_LOSSES, SavedShelf, ShelfLoss,
};
pub use exports::{
    Export, ExportChoice, ExportFile, ExportId, ExportItem, ExportKind, ExportOutcome, ExportPlace,
    ExportState, ExportSums,
};
pub use folders::{FolderChange, FolderPage, FoldersApplied};
pub use ids::{MailFacts, Renumbered};
pub use imports::{
    AskedImport, FileText, FolderState, Import, ImportFolder, ImportId, ImportItem, ImportKind,
    ImportLook, ImportLoss, ImportOutcome, ImportPlan, ImportPut, ImportResult, ImportShelf,
    ImportState, ImportSums, ImportTarget, ImportThing, ImportToAsk, ImportWait, ItemInAccount,
    ItemToAdd, ItemToLookFor, LossAbout, LossToAdd, MAX_LOSSES, MadeThing, RemovedAs, RemovedItem,
    TargetState, ThingSent, ThingStep,
};
pub use keys::{
    AddedKey, AskPassphrase, BesideForm, CompanyId, DamagedFile, FormId, Kept, KeyAddress,
    KeyChoices, KeyEntryId, KeyForm, KeyKind, KeyName, KeyPart, KeyRef, KeySource, KeyStore,
    KeyWithdrawal, KeyWord, MAX_KEY, NewOwnKey, NewPassphrase, NewPeerKey, NotAKeyAddress, OwnKey,
    OwnKeyId, OwnKeyWork, PeerKey, PeerKeyMark, PeerRecord, RemovedPeer, StoredForm, StrangersKey,
    TrustedCompany, UnfinishedKey, UnprovenKey, WhyWithdrawn,
};
pub use labels::Label;
pub use list::{
    AccountCounts, ConversationRow, ConversationWindow, FavouriteCounts, FolderCounts, ListRow,
    MAX_WINDOW, RowKey, Window, WindowStart,
};
pub use losses::NotOnServer;
pub use mailbox::Losses;
pub use mailbox_sync::{MailboxApplied, MailboxChange, MailboxPage};
pub use mark::{has_our_database, mark_our_database};
pub use meeting_orders::{
    MeetingReply, MeetingTake, MeetingTaken, NewMeetingOrder, NewMeetingReply, NewMeetingTake,
};
pub use messages::{MessageChange, MessagePage, MessagesApplied};
pub use missing::MissingMessage;
pub use opened_texts::OpenedTexts;
pub use own_client::{
    FolderAtGmail, IdsAtGmail, NotYet, OwnClient, OwnClientNeeds, OwnClientResult,
};
pub use pane::{Collapsed, PaneRow};
pub use parcels::{
    CopyState, LaidBehind, NewBytes, NewParcel, ParcelBytes, ParcelEnd, ParcelRow, ParcelState,
    Protection, SentCopy, SentEnd,
};
pub use paths::{
    BESIDE_THE_DATABASE, DATA_DIRECTORY_NAME, DATABASE_FILE_NAME, default_data_directory,
};
pub use protected::OpenedNote;
pub use replies::KeptReplies;
pub use rules::{
    KeptRule, RuleAccount, RuleDoes, RuleLook, RuleMail, RuleProblem, RuleRun, RuleSaved, RuleSent,
    RuleStamp, RuleWork, ServerRule, mail_actions,
};
pub use schema::{APPLICATION_ID, SCHEMA_VERSION};
pub use sealed_drafts::{DraftText, DraftWriting, DraftWritten, FileCopy, SealedFrom};
pub use search::{
    FolderOfResults, FoundMessage, FoundPerson, MAX_FOUND, MAX_RECENT, MailQuery, SNIPPET_CHARS,
    SearchOrder, Searched,
};
pub use sent_copies::{PostTakes, SentCopies};
pub use space::ToFetch;
pub use store::{PURGE_CHUNK, Store};
pub use sync::SyncState;
pub use system::room;
pub use threads::MailNames;
pub use withheld::Withheld;
pub use writing::{
    Agreed, DraftFile, DraftRow, HiddenFate, HiddenPeople, KnownPerson, NewDraft, NewDraftFile,
    Origin, OutboxRow, ServerCopy, Signature, SignatureChoice,
};
