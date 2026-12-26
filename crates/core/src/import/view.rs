//! What the interface asks of imports and is told: numbers, kinds and names. The sentences are the interface's.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use my_mail_import::Means;
use my_mail_model::{AccountId, FolderId, FolderName, Timestamp};
use my_mail_store::{FileText, ImportId, ImportKind, ImportResult, ImportState};

pub use super::choice::ImportTick;
use super::losses::{ImportLossKind, ImportLossRow};
pub use super::wait::ImportReason;
use crate::accounts::{ParentWindow, TypedPassword};
use crate::reading::FileProblem;

/// What the user does. What does not belong to the step that is shown is ignored: it was pressed just before that changed.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportCommand {
    /// The page opened: tell its rows, now and as they change.
    Query,
    /// The page closed.
    Close,

    /// Look through these files, or this folder. Takes the place of a dialog that is open, unless that is just beginning an import.
    Take {
        /// What was chosen, or dropped.
        paths: Vec<PathBuf>,
        /// The folder of an account they were dropped on.
        into: Option<FolderId>,
    },
    /// "Continue" under the password of a file.
    Unlock(TypedPassword),
    /// What a label means.
    SetLabel {
        /// Its place in the list.
        index: usize,
        /// What it means.
        means: Means,
    },
    /// A folder of the source is to come in with all that is in it, or not.
    Want {
        /// Its number.
        folder: u32,
        /// Whether.
        is_wanted: bool,
    },
    /// The events of a calendar in the source are to come in, or the contacts of an address book, or not.
    WantShelf {
        /// Its number.
        shelf: u32,
        /// Whether.
        is_wanted: bool,
    },
    /// The account it goes to.
    Account(AccountId),
    /// The folder it goes into.
    Place(ImportPlace),
    /// The name of the new folder.
    Name(String),
    /// On to the next step.
    Continue,
    /// To the step before.
    Back,
    /// "Bring in", and "Try again" when the account did not let my-mail in.
    Start {
        /// The window the browser is opened for, if it comes to that.
        window: ParentWindow,
    },
    /// The dialog closed. What was being looked through is given up; an import that has begun goes on.
    Dismiss,

    /// Until [`GoOn`](Self::GoOn).
    Pause(ImportId),
    /// Go on, also when it waits for something that the user has seen to.
    GoOn(ImportId),
    /// "Stop here": what is in stays.
    Stop(ImportId),
    /// "New folder for the rest": the folder is gone at the server, and what still waits goes into a new one.
    NewFolder(ImportId),
    /// "Look through it again": the file is another one than it was. Opens the dialog with it; when that import begins, it takes the
    /// place of this one and goes into the same folder.
    LookAgain(ImportId),
    /// Take out again what came in. The user was asked.
    Remove(ImportId),
    /// The files are here now.
    ChooseAgain {
        /// The import.
        import: ImportId,
        /// Where.
        paths: Vec<PathBuf>,
    },
    /// "Enter password…": opens the dialog for it.
    AskPassword(ImportId),
    /// "Show", "Details": opens the dialog with the result.
    ShowResult(ImportId),
    /// The next of what is missing. Answered with [`ImportEvent::Losses`].
    Losses {
        /// The import.
        import: ImportId,
        /// After this one; 0 at first.
        after: i64,
    },
    /// Save the list of what is missing. Answered with [`ImportEvent::ListSaved`].
    SaveLosses {
        /// The import.
        import: ImportId,
        /// Where; the user agreed to replace what is there.
        to: PathBuf,
    },
}

impl fmt::Debug for ImportCommand {
    /// Without paths, names and passwords.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let import = |f: &mut fmt::Formatter<'_>, name, import: &ImportId| {
            f.debug_tuple(name).field(import).finish()
        };
        match self {
            Self::Query => f.write_str("Query"),
            Self::Close => f.write_str("Close"),
            Self::Take { paths, into } => f
                .debug_struct("Take")
                .field("paths", &paths.len())
                .field("into", into)
                .finish(),
            Self::Unlock(_) => f.write_str("Unlock"),
            Self::SetLabel { index, means } => f
                .debug_struct("SetLabel")
                .field("index", index)
                .field("means", means)
                .finish(),
            Self::Want { folder, is_wanted } => f
                .debug_struct("Want")
                .field("folder", folder)
                .field("is_wanted", is_wanted)
                .finish(),
            Self::WantShelf { shelf, is_wanted } => f
                .debug_struct("WantShelf")
                .field("shelf", shelf)
                .field("is_wanted", is_wanted)
                .finish(),
            Self::Account(account) => f.debug_tuple("Account").field(account).finish(),
            Self::Place(place) => f.debug_tuple("Place").field(place).finish(),
            Self::Name(_) => f.write_str("Name"),
            Self::Continue => f.write_str("Continue"),
            Self::Back => f.write_str("Back"),
            Self::Start { .. } => f.write_str("Start"),
            Self::Dismiss => f.write_str("Dismiss"),
            Self::Pause(id) => import(f, "Pause", id),
            Self::GoOn(id) => import(f, "GoOn", id),
            Self::Stop(id) => import(f, "Stop", id),
            Self::NewFolder(id) => import(f, "NewFolder", id),
            Self::LookAgain(id) => import(f, "LookAgain", id),
            Self::Remove(id) => import(f, "Remove", id),
            Self::ChooseAgain { import: id, .. } => import(f, "ChooseAgain", id),
            Self::AskPassword(id) => import(f, "AskPassword", id),
            Self::ShowResult(id) => import(f, "ShowResult", id),
            Self::Losses { import: id, .. } => import(f, "Losses", id),
            Self::SaveLosses { import: id, .. } => import(f, "SaveLosses", id),
        }
    }
}

/// Where in an account it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportPlace {
    /// Into a new folder at the top.
    New,
    /// Into this one.
    Folder(FolderId),
}

/// What the interface is told.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportEvent {
    /// The dialog, or that there is none.
    Dialog(Option<Box<ImportDialog>>),
    /// The rows of "Now and before", the newest first. Those of an account that is being removed are not among them.
    Rows(Vec<ImportRow>),
    /// An import that is seen has come a quarter further: for a screen reader.
    Quarter {
        /// Which import.
        import: ImportId,
        /// 1 to 4.
        quarter: u8,
    },
    /// What is missing.
    Losses {
        /// Of which import.
        import: ImportId,
        /// As it was asked for.
        after: i64,
        /// The next ones.
        rows: Vec<ImportLossRow>,
        /// There are no more.
        is_all: bool,
    },
    /// The list was saved, or not.
    ListSaved {
        /// Of which import.
        import: ImportId,
        /// Why not.
        result: Result<(), FileProblem>,
    },
    /// Something could not be read or written on this computer: what was asked for did not happen. Technical words.
    Failed(String),
}

impl ImportEvent {
    /// The event's name, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Dialog(_) => "Import.Dialog",
            Self::Rows(_) => "Import.Rows",
            Self::Quarter { .. } => "Import.Quarter",
            Self::Losses { .. } => "Import.Losses",
            Self::ListSaved { .. } => "Import.ListSaved",
            Self::Failed(_) => "Import.Failed",
        }
    }
}

/// The dialog, as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportDialog {
    /// The files are looked through.
    Looking {
        /// What they are called.
        name: FileText,
        /// For the second time, as the user said what the labels mean.
        is_again: bool,
        /// So much was gone through,
        done: u64,
        /// of so much; 0 while nobody knows.
        of: u64,
    },
    /// The file has a password.
    Password {
        /// What the file is called.
        name: FileText,
        /// The one that was given is not it.
        was_wrong: bool,
        /// One is being tried.
        is_checking: bool,
    },
    /// "What do these labels mean?"
    Labels {
        /// What the file is called.
        name: FileText,
        /// The labels, in an order that stays.
        rows: Vec<ImportLabelRow>,
        /// Whether these are all.
        are_all: bool,
    },
    /// "What is in …"
    What {
        /// What the source is called.
        name: FileText,
        /// All messages in it.
        messages: u64,
        /// Their size.
        bytes: u64,
        /// The date of the oldest and of the newest.
        first: Option<Timestamp>,
        /// The newest.
        last: Option<Timestamp>,
        /// How many messages come in.
        chosen: u64,
        /// The folders, each before those in it.
        folders: Vec<ImportFolderRow>,
        /// The calendars and address books. They stand below the folders.
        shelves: Vec<ImportShelfRow>,
        /// What is not brought in, by its kind.
        left_out: Vec<ImportLeftOut>,
        /// Whether there is the step before, with the labels.
        has_labels: bool,
        /// Whether there are more labels than could be asked about.
        has_more_labels: bool,
    },
    /// "Where to?"
    Where(Box<ImportWhere>),
    /// The account asks for the user's permission in the browser.
    Asking {
        /// The account.
        account: AccountId,
    },
    /// The account did not let my-mail bring mail in. Nothing has been brought in; everything that was chosen stays.
    NotAllowed {
        /// The account.
        account: AccountId,
        /// Technical words.
        details: String,
    },
    /// How an import ended.
    Result(Box<ImportRow>),
    /// It can't be opened.
    Refused {
        /// What it is called.
        name: FileText,
        /// Why.
        why: ImportRefusal,
        /// Technical words, if there are any.
        details: Option<String>,
    },
}

/// A label of Gmail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLabelRow {
    /// It, fit to be shown.
    pub label: FolderName,
    /// How many messages have it.
    pub count: u64,
    /// my-mail's guess.
    pub guess: Option<Means>,
    /// What it means now.
    pub means: Means,
}

/// A folder of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportFolderRow {
    /// Its number, for [`ImportCommand::Want`].
    pub folder: u32,
    /// Its name; empty for messages that are in no folder.
    pub name: FolderName,
    /// How deep it is.
    pub depth: usize,
    /// The messages in itself.
    pub messages: u64,
    /// How its tick stands.
    pub tick: ImportTick,
}

/// A calendar or an address book of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportShelfRow {
    /// Its number, for [`ImportCommand::WantShelf`].
    pub shelf: u32,
    /// Its name; empty when the source does not say one.
    pub name: FolderName,
    /// What is in it; never mail.
    pub kind: ImportKind,
    /// How many events or contacts.
    pub count: u64,
    /// Whether they come in.
    pub is_wanted: bool,
}

/// What is not brought in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportLeftOut {
    /// What.
    pub kind: ImportLossKind,
    /// How many; `None` when nobody can say.
    pub count: Option<u64>,
}

/// The step in which the user says where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportWhere {
    /// What the source is called.
    pub name: FileText,
    /// The accounts, in the user's order.
    pub accounts: Vec<ImportTarget>,
    /// The one that is chosen.
    pub account: Option<AccountId>,
    /// Where in it.
    pub place: ImportPlace,
    /// The name of the folder it goes into, a new one or not. Says nothing when no messages come in.
    pub folder: String,
    /// The name of the calendar and of the group of contacts that are made: that of the new folder, or as it would be. A number is added
    /// when there is one of that name.
    pub things: String,
    /// How many events come in.
    pub events: u64,
    /// How many contacts.
    pub contacts: u64,
    /// How many messages come in.
    pub messages: u64,
    /// Their size.
    pub bytes: u64,
    /// How many days it takes at least, when the provider takes only so much in a day.
    pub days: Option<u64>,
    /// Another program may go on changing the file: "Close Outlook first".
    pub is_outlook: bool,
    /// Why it cannot begin like this.
    pub trouble: Option<ImportTrouble>,
    /// It is just beginning.
    pub is_starting: bool,
}

/// An account it could go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportTarget {
    /// The account.
    pub account: AccountId,
    /// Whether it takes old mail.
    pub takes: TakesImports,
    /// Whether it takes events; `None` when none are chosen.
    pub events: Option<TakesThings>,
    /// Whether it takes contacts; `None` when none are chosen.
    pub contacts: Option<TakesThings>,
}

/// Whether an account takes events, or contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakesThings {
    /// It is being asked.
    Asking,
    /// Yes.
    Yes {
        /// Its server would write to the guests: meetings come in without them, and their names stand in the description.
        without_guests: bool,
        /// It has no groups: contacts go into its address book as they are, and there is no new group. Always `false` for events.
        without_groups: bool,
    },
    /// It has no place for them. The rest can come in all the same, and they are told as missing.
    No,
    /// It does, and the user is asked for a permission first.
    AsksFirst,
    /// It could not be asked now. It can begin all the same, and waits for that. Until it says so, nobody knows whether contacts get a group.
    NotNow,
}

/// Whether an account takes old mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakesImports {
    /// It is being asked.
    Asking,
    /// Yes.
    Yes {
        /// Its free room, if the server says so.
        room: Option<u64>,
        /// The bytes it takes in a day, if that is limited.
        a_day: Option<u64>,
        /// The user is asked for a permission first.
        asks_first: bool,
        /// What comes in can be taken out again. Where not, the server never says which message is the one it was given, and the user has to
        /// hear that before it begins.
        can_take_out: bool,
    },
    /// Its organisation or provider does not allow it; technical words.
    Blocked(String),
    /// It could not be asked now, for this reason.
    NotNow(ImportNotNow),
}

/// Why an account could not be asked whether it takes old mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportNotNow {
    /// There is no connection.
    Offline,
    /// The user has to sign in, or to unlock the keyring.
    SignIn,
    /// The server does not answer, or not as expected.
    NoAnswer,
}

/// Why an import cannot begin, or will not come to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportTrouble {
    /// Nothing is chosen.
    Nothing,
    /// The account has not that much room. It can begin all the same: the user can make room meanwhile.
    AccountFull {
        /// So much is free.
        free: u64,
    },
    /// Neither has the disk of this computer, on which my-mail keeps the list of all messages.
    DiskFull {
        /// So much is needed,
        needed: u64,
        /// and so much is free.
        free: u64,
    },
    /// The folder is not there any more.
    FolderGone,
}

/// Why files can't be brought in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImportRefusal {
    /// None of the files my-mail knows.
    Unknown,
    /// There is no mail in it, no event and no contact.
    Empty,
    /// Outlook's working copy of an account.
    WorkingCopy,
    /// Only an organisation's computers can open it.
    Protected,
    /// An Outlook file is brought in alone.
    OnlyAlone,
    /// It has to be unpacked first.
    Packed,
    /// Another program has it open.
    InUse,
    /// It is not there.
    Missing,
    /// It is damaged.
    Damaged,
    /// Another program changed it meanwhile.
    Changed,
    /// Outlook files can't be read on this computer.
    NotHere,
    /// It can't be read.
    Unreadable,
    /// The disk of this computer is full.
    NoRoom,
    /// my-mail could not write into its own data.
    Data,
}

/// Why it is not certain whether messages arrived, and how many for each reason. None of them was sent again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportUnsure {
    /// The account has one like it, but not exactly the same.
    pub alike: u64,
    /// The server did not answer, and does not show it.
    pub not_shown: u64,
    /// The server did not answer, and could not be asked afterwards.
    pub not_looked: u64,
}

/// The events or the contacts of an import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportThings {
    /// The calendar or the group they go into. Empty for contacts of an account that has no groups.
    pub name: String,
    /// It is there.
    pub is_there: bool,
    /// How many were chosen.
    pub chosen: u64,
    /// What became of them so far.
    pub result: ImportResult,
    /// Why the calendar or the group is still there after everything was taken out; `None` when it isn't, or as long as that is not over.
    pub stays: Option<ImportStays>,
}

/// Why the calendar or the group of an import stayed when what came in was taken out again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStays {
    /// Something is in it, or on its way there.
    InUse,
    /// It could not be deleted, or nobody knows whether it was.
    NotDeleted,
}

/// An import on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRow {
    /// Which.
    pub import: ImportId,
    /// What the source is called.
    pub name: FileText,
    /// The account it goes to.
    pub account: AccountId,
    /// The folder it goes into, if its name is known.
    pub folder: Option<String>,
    /// That folder, for "Open the folder". `None` as long as my-mail's own list of folders does not have it, or not any more: ask with
    /// [`ImportCommand::Query`] when the list changed.
    pub folder_id: Option<FolderId>,
    /// How it stands.
    pub state: ImportState,
    /// Why it waits, or why one that is queued does not begin. Something this version does not know is `None` as well.
    pub reason: Option<ImportReason>,
    /// When it goes on by itself.
    pub until: Option<Timestamp>,
    /// The one that has to end before.
    pub after: Option<FileText>,
    /// What becomes of the events; `None` when none were chosen.
    pub events: Option<ImportThings>,
    /// The same of the contacts.
    pub contacts: Option<ImportThings>,
    /// How many messages were chosen.
    pub messages: u64,
    /// What became of them so far.
    pub result: ImportResult,
    /// Why [`unsure`](ImportResult::unsure) are, once it has ended or waits.
    pub unsure: ImportUnsure,
    /// How long it will still take, when that can be said.
    pub left: Option<Duration>,
    /// How much is in the list of what is missing.
    pub losses: u64,
    /// Whether something of what came in can still be taken out: messages that the server's own answer named, events or contacts. The others stay
    /// ([`ImportResult::unnamed`]), and that is told.
    pub can_remove: bool,
    /// When it ended.
    pub ended: Option<Timestamp>,
}
