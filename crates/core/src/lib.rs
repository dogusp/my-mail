//! The core of my-mail: the facade the interface talks to.
//!
//! The interface (the `cxx-qt` bridge in `app/`) never calls into the core's parts directly. It
//! starts a [`Core`], sends it [`Command`]s through a [`CommandSender`] and receives [`Event`]s
//! from an [`Events`] stream. The core owns its own Tokio runtime, so all I/O runs on the core's
//! threads and never on the interface's thread (`docs/ARCHITECTURE.md`, §4).
//!
//! ```
//! use my_mail_core::{Command, Core, CoreConfig, Event};
//!
//! let (core, mut events) = Core::start(CoreConfig::default())?;
//! core.commands().send(Command::QueryStatus)?;
//! // The first event is always the status the core started with.
//! assert!(matches!(events.blocking_recv(), Some(Event::Status(_))));
//! core.shutdown()?;
//! # Ok::<(), my_mail_core::CoreError>(())
//! ```
//!
//! Accounts are added by signing in through the browser, signed in again, ordered and removed
//! with Undo through commands; the core answers with the list and the sign-in's state
//! ([`Event::Accounts`], [`Event::SignIn`]) and keeps every account's access tokens fresh
//! (`docs/ARCHITECTURE.md` §5, "Accounts in the core").
//!
//! Every account's mail is kept in the local database by a sync engine of its own. The interface
//! shows what is stored: it opens a list and reads it in windows ([`MailCommand`]), and hears
//! what changed ([`MailEvent`]; `docs/ARCHITECTURE.md` §9.4).
//!
//! A message is read through [`ReadingCommand`]s and [`ReadingEvent`]s: its body made safe, its
//! attachments, its invitation (`docs/ARCHITECTURE.md` §9.8).
//!
//! A mail is written and sent through [`writing::WritingCommand`]s and [`writing::WritingEvent`]s
//! (`docs/ARCHITECTURE.md` §9.12).
//!
//! What the calendar's views show, where everything stands in them and what can be done with an event is in [`calendar`].
//!
//! What the user chose about the window (pane widths, density, …) is a [`Settings`], changed with
//! [`Command::ChangeSetting`] and kept in a file of the user's.
//!
//! The core also tells the interface how to look ([`Appearance`]): the user's theme choice
//! resolved against the desktop's preferences, which it reads from the freedesktop Settings
//! portal. This crate knows nothing about Qt or pixels; it builds and tests without a display.

mod accent;
mod accounts;
mod agenda;
mod app;
mod appearance;
pub mod calendar;
mod chooser;
mod command;
pub mod commands;
pub mod contacts;
mod driver;
mod error;
mod event;
mod export;
mod facts;
mod import;
pub mod keys;
mod label_tree;
mod licences;
mod mail;
mod notify;
pub mod palette;
pub mod protection;
mod reading;
mod removal;
mod replies;
mod rules;
mod runtime;
mod search;
mod settings;
mod signals;
mod status;
mod storage;
#[cfg(test)]
mod test_files;
#[cfg(test)]
mod test_server;
pub mod times;
mod words;
pub mod writing;

pub use accent::{AccentBase, AccentColour, AccentTokens, Rgb};
pub use accounts::{
    AccountAction, AccountChange, AccountPage, AccountPermissions, AccountSummary, AccountsConfig,
    AccountsError, AccountsProblem, AddingCommand, AddingState, Beside, BesideCommand, BesideKind,
    BesideProblem, BesideState, Bus, CheckFailure, CheckStep, CheckSteps, ClientProblem,
    ConfirmServers, FieldProblems, GoogleProblem, KeyringState, Leaving, LeftOut, LocalProblem,
    MailServerNames, PageServers, ParentWindow, PasswordCard, Permission, PermissionCommand,
    PermissionState, RegistrationProblems, RemovalFacts, ServerFields, ServerName, ServerTrouble,
    SignInAttempt, SignInFailure, SignInState, SignInTarget, TypedPassword, TypedServers,
    check_registration, initials,
};
#[cfg(feature = "test-endpoints")]
pub use accounts::{TestGoogle, TestServers};
pub use agenda::{
    AccountTrouble, Agenda, AgendaCommand, AgendaDay, AgendaEvent, AgendaRow, AsOf, Countdown,
    EventDetails, EventKey, EventPhase, Known, LinkText, MeetingService, MonthDay, Participant,
    Place, RepeatPattern, Repeats, Trouble, Upcoming,
};
pub use app::{
    AppCommand, AppConfig, AppEvent, AppPage, NewVersion, Package, Started, Stopped, Task,
    TaughtKey, crash_file, default_state_directory, file_link, months_since, released,
};
pub use appearance::{
    Appearance, AppearanceReader, AppearanceSource, ColorScheme, Contrast, ContrastTheme, Look,
    Motion, SystemAppearance,
};
pub use chooser::{Chosen, FileChoice};
pub use command::{Command, CommandSender};
pub use error::CoreError;
pub use event::{Event, Events, QuitReason};
pub use export::{
    ExportAs, ExportCommand, ExportDialog, ExportEvent, ExportFolderRow, ExportLoss, ExportLossRow,
    ExportReason, ExportRow, ExportShelfRow, ExportShelfTick, ExportSum, ExportThingLoss,
    ExportThingLossRow, ExportTrouble, ExportWhat,
};
pub use facts::{Reach, SystemFacts, SystemNetwork, SystemTeller, system_facts};
pub use import::{
    ImportCommand, ImportDialog, ImportEvent, ImportFolderRow, ImportLabelRow, ImportLeftOut,
    ImportLossKind, ImportLossRow, ImportNotNow, ImportPlace, ImportReason, ImportRefusal,
    ImportRow, ImportShelfRow, ImportStays, ImportTarget, ImportThings, ImportTick, ImportTrouble,
    ImportUnsure, ImportWhere, TakesImports, TakesThings,
};
pub use licences::{Licence, licences};
pub use mail::{
    AccountCategories, ActionCommand, ActionDone, ActionEvent, ActionFailed, ActionUndone,
    Category, CategoryProblem, FolderProblem, MOST_DRAGGED, NamedFolder, Question, QuestionId,
    QuestionKind, Selection, SelectionFacts, UndoHistory, WaitingChanges,
};
pub use mail::{
    AccountFolders, AccountSync, ConversationAnswer, FavouriteFolder, Favourites, FolderRow,
    ListChange, ListClosed, ListId, ListState, ListUpdate, MailCommand, MailConfig, MailEvent,
    WindowAnswer, WindowProblem,
};
pub use my_mail_discover::{
    AddressProblem, Help, Problem as ServerProblem, Provider, SignIn as ServerSignIn,
    Step as HelpStep, Way,
};
pub use notify::{Activation, NotifyCommand, NotifyEvent};
pub use reading::{
    ANSWER_DELAY, AllowedSender, AnswerByMail, AnswerProgress, AttachedFile, Attachments,
    Availability, BodyState, BusyTime, CalendarOffer, CalendarProgress, CalendarTrouble,
    EventThere, FileId, FileKind, FileProblem, FileState, Folded, GuestAnswer, HtmlBody,
    Invitation, InvitationCalendar, InvitationNote, InvitationState, InvitationTime, MAX_AHEAD,
    MAX_LINKS, MAX_SOURCE_BYTES, MessageSource, PaneId, Problem, ProblemReason, Quote, ReadMessage,
    ReadingCommand, ReadingConfig, ReadingEvent, ReadingTarget, RemotePictures, Shown, TextBody,
    TextLink, is_from_file,
};
#[cfg(windows)]
pub use removal::Alone;
pub use removal::{HELD_WHILE_IT_RUNS, made_in_the_folder};
pub use replies::{
    LocalMinute, Narrowed, Outside, ReminderOf, RepliesCommand, RepliesEvent, RepliesForm,
    RepliesMistake, RepliesMode, RepliesOn, RepliesPage, RepliesState, Zone,
};
pub use rules::{
    RuleChecked, RuleFound, RuleHome, RuleLike, RuleMistake, RuleRow, RulesCommand, RulesEvent,
    RulesPage, RulesState,
};
pub use runtime::{Core, CoreConfig, MAX_WORKER_THREADS};
pub use search::{
    Choices, ChoicesOf, DateRange, FilterValue, InsideEncrypted, MAX_ROWS, ResultKey, ResultRow,
    SearchCommand, SearchEvent, SearchFilter, SearchId, SearchMarks, SearchRequest, SearchResults,
    ServerMessage, ServerSearch, SetFilter, clear_filter, filters_set, mail_from,
    searches_for_anything, set_filter, utf16_marks,
};
pub use settings::{
    AccentPreference, AfterRemoving, ContactSort, Density, KeepOffline, MarkRead, MotionPreference,
    NotificationContent, ParseThemePreferenceError, SettingChange, Settings, SpellingLanguages,
    TEXT_SIZE_STEP, TEXT_SIZES, ThemePreference, WindowSize, default_settings_directory,
};
pub use status::{Phase, Status};
pub use storage::{StorageCommand, StorageEvent};

/// The types the commands and events carry, and what configures sign-in and the sync, from the
/// crates that define them, so the interface needs no other dependency.
pub use jiff::tz::TimeZone;
pub use label_tree::{NestedLabel, nest};
pub use my_mail_auth::{AuthConfig, IdentityPlatform, OUR_CLIENT_ID, RetryPolicy};
#[cfg(windows)]
pub use my_mail_auth::{WhichSecrets, remove_all_secrets};
pub use my_mail_compose::{MailLink, Recipient};
pub use my_mail_graph::{GraphConfig, GraphEndpoint};
pub use my_mail_import::Means as LabelMeans;
pub use my_mail_model::{
    AccountId, AccountKind, ActionKind, CalendarId, Capabilities, CategoryColour, CategoryName,
    ClaimedAddress, Classification, ConversationId, ConversationKey, ConversationSummary,
    CountShown, Day, DisplayName, EmailAddress, Encryption, FailureReason, FlagChange, FlagDates,
    FlagStatus, FolderId, FolderName, FolderRole, Grouping, HIDDEN_SUBJECT, Importance, ListFilter,
    ListScope, ListView, MailAction, Mailbox, MessageId, MessageProtection, MessageSummary,
    OccurrenceTime, SafeFileName, SentCopy, ServerId, SortBy, StepId, Subject, Tags, Timestamp,
    address_key, is_bidi_control,
};
pub use my_mail_model::{
    LabelId, Rule, RuleAction, RuleFolder, RuleId, RuleLine, RuleLock, RuleMailKind, RulePerson,
    RulePrivacy, RuleTest, RuleToMe,
};
pub use my_mail_pictures::Picture;
pub use my_mail_provider::{RuleObstacle, RulesAt};
pub use my_mail_sanitize::{Link, RemoteContent, Sanitized};
pub use my_mail_search::{DateOrder, Field as SearchField, Snippet, Weekday};
/// Its name in my-mail's folder.
pub use my_mail_store::DATABASE_FILE_NAME;
pub use my_mail_store::RuleProblem;
pub use my_mail_store::SentCopies;
pub use my_mail_store::{
    CalendarAnswer, CalendarTime, ConversationRow, ConversationWindow, ExportId, ExportKind,
    ExportShelfState, ExportState, FavouriteCounts, FileText, HistoryStep, ImportId, ImportKind,
    ImportResult, ImportState, InvitationAnswer, ListRow, LongWait, Losses, MAX_WINDOW, PaneRow,
    RowKey, StoreError, Window, WindowStart, default_data_directory, has_our_database,
    mark_our_database,
};
pub use my_mail_store::{
    FolderOfResults, FoundMessage, FoundPerson, MAX_FOUND, MAX_RECENT, SearchOrder,
};
pub use my_mail_sync::{Activity, Backoff, FirstLoad, ProblemKind, SyncConfig, SyncStatus};
pub use words::{
    CATEGORY_COLOURS, category_colour, category_colour_id, drag_text, drop_text, message_count,
    question_words,
};

/// The version of my-mail, shared by every crate of the workspace.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the project lives: its source, its issues, its releases.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The product's name as the user sees it.
pub const APP_NAME: &str = "my-mail";
