//! What the interface asks of saving mail as files, and is told: numbers, kinds and names. The sentences are the interface's.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use my_mail_model::{AccountId, CalendarId, Day, FolderId, FolderName, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_store::{ExportId, ExportKind, ExportShelfState, ExportState};

use crate::accounts::ParentWindow;
use crate::import::ImportTick;
use crate::import::wait::GoesOn;
use crate::reading::FileProblem;

/// What the user does. What does not belong to the step that is shown is ignored: it was pressed just before that changed.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportCommand {
    /// The page opened: tell its rows, now and as they change.
    Query,
    /// The page closed.
    Close,

    /// "Save mail…": opens the dialog, for mail alone.
    Open,
    /// "Save…": opens the dialog for mail, calendars and contacts. What stands below the folders comes with [`ExportEvent::Shelves`].
    OpenAll,
    /// Whose mail.
    Account(AccountId),
    /// A folder is to be saved with all that is in it, or not.
    Want {
        /// Which.
        folder: FolderId,
        /// Whether.
        is_wanted: bool,
    },
    /// All folders, or none.
    WantAll(bool),
    /// A calendar is to be saved, or not.
    WantCalendar {
        /// Which.
        calendar: CalendarId,
        /// Whether.
        is_wanted: bool,
    },
    /// The contacts of the account are to be saved, or not.
    WantContacts(bool),
    /// From this day on; `None`: from the beginning.
    First(Option<Day>),
    /// To this day, and with it; `None`: all there is until now.
    Last(Option<Day>),
    /// What files are made.
    Kind(ExportKind),
    /// The folder on this computer in which they are to be. The export makes one of its own in there.
    Place(PathBuf),
    /// On to the second step.
    Continue,
    /// Back to the first one.
    Back,
    /// "Save".
    Start,
    /// The dialog closed. An export that has begun goes on.
    Dismiss,

    /// Until [`GoOn`](Self::GoOn).
    Pause(ExportId),
    /// Go on, also when it waits for something that the user has seen to.
    GoOn(ExportId),
    /// "Stop here": the files that are written stay.
    Stop(ExportId),
    /// "Open the folder": shows the files in the user's file manager.
    OpenPlace {
        /// Of this export.
        export: ExportId,
        /// Over this window.
        window: ParentWindow,
    },
    /// "Show": opens the dialog with what could not be saved.
    ShowResult(ExportId),
    /// The next messages that could not be saved. Answered with [`ExportEvent::Losses`].
    Losses {
        /// Of this export.
        export: ExportId,
        /// After this one; 0 at first.
        after: i64,
    },
    /// The next things that are not in the files of calendars and contacts. Answered with [`ExportEvent::ThingLosses`].
    ThingLosses {
        /// Of this export.
        export: ExportId,
        /// After this one; 0 at first.
        after: i64,
    },
}

impl fmt::Debug for ExportCommand {
    /// Without paths.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let with = |f: &mut fmt::Formatter<'_>, name, value: &dyn fmt::Debug| {
            f.debug_tuple(name).field(value).finish()
        };
        match self {
            Self::Query => f.write_str("Query"),
            Self::Close => f.write_str("Close"),
            Self::Open => f.write_str("Open"),
            Self::OpenAll => f.write_str("OpenAll"),
            Self::WantCalendar {
                calendar,
                is_wanted,
            } => with(f, "WantCalendar", &(calendar, is_wanted)),
            Self::WantContacts(is_wanted) => with(f, "WantContacts", is_wanted),
            Self::Account(account) => with(f, "Account", account),
            Self::Want { folder, is_wanted } => with(f, "Want", &(folder, is_wanted)),
            Self::WantAll(is_wanted) => with(f, "WantAll", is_wanted),
            Self::First(day) => with(f, "First", day),
            Self::Last(day) => with(f, "Last", day),
            Self::Kind(kind) => with(f, "Kind", kind),
            Self::Place(_) => f.write_str("Place"),
            Self::Continue => f.write_str("Continue"),
            Self::Back => f.write_str("Back"),
            Self::Start => f.write_str("Start"),
            Self::Dismiss => f.write_str("Dismiss"),
            Self::Pause(id) => with(f, "Pause", id),
            Self::GoOn(id) => with(f, "GoOn", id),
            Self::Stop(id) => with(f, "Stop", id),
            Self::OpenPlace { export, .. } => with(f, "OpenPlace", export),
            Self::ShowResult(id) => with(f, "ShowResult", id),
            Self::Losses { export, after } => with(f, "Losses", &(export, after)),
            Self::ThingLosses { export, after } => with(f, "ThingLosses", &(export, after)),
        }
    }
}

/// What the interface is told.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportEvent {
    /// The dialog, or that there is none.
    Dialog(Option<Box<ExportDialog>>),
    /// The rows of "Now and before", the newest first. Those of an account that is being removed are not among them.
    Rows(Vec<ExportRow>),
    /// An export that is seen has come a quarter further: for a screen reader.
    Quarter {
        /// Which.
        export: ExportId,
        /// 1 to 4.
        quarter: u8,
    },
    /// Messages that could not be saved.
    Losses {
        /// Of this export.
        export: ExportId,
        /// As it was asked for.
        after: i64,
        /// The next ones.
        rows: Vec<ExportLossRow>,
        /// There are no more.
        is_all: bool,
    },
    /// The calendars and contacts of the account in the first step, below its folders, and whether each is saved. Empty where there are none,
    /// or the dialog is for mail alone.
    Shelves(Vec<ExportShelfTick>),
    /// How far the calendars and contacts of the rows are; an export without any is not named.
    ShelfRows(Vec<ExportShelfRow>),
    /// What is not in the files of calendars and contacts.
    ThingLosses {
        /// Of this export.
        export: ExportId,
        /// As it was asked for.
        after: i64,
        /// The next ones.
        rows: Vec<ExportThingLossRow>,
        /// There are no more.
        is_all: bool,
    },
    /// The folder of an export could not be shown.
    NotOpened {
        /// It is not there any more.
        is_gone: bool,
    },
    /// Something could not be read or written on this computer: what was asked for did not happen. Technical words.
    Failed(String),
}

impl ExportEvent {
    /// The event's name, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Dialog(_) => "Export.Dialog",
            Self::Rows(_) => "Export.Rows",
            Self::Quarter { .. } => "Export.Quarter",
            Self::Losses { .. } => "Export.Losses",
            Self::NotOpened { .. } => "Export.NotOpened",
            Self::Shelves(_) => "Export.Shelves",
            Self::ShelfRows(_) => "Export.ShelfRows",
            Self::ThingLosses { .. } => "Export.ThingLosses",
            Self::Failed(_) => "Export.Failed",
        }
    }
}

/// The dialog, as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportDialog {
    /// "Save as files": what.
    What(ExportWhat),
    /// "As what?"
    As(ExportAs),
    /// What could not be saved.
    Result(ExportRow),
}

/// The first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportWhat {
    /// The accounts, in the user's order.
    pub accounts: Vec<AccountId>,
    /// Whose mail.
    pub account: AccountId,
    /// The folders, each before those in it.
    pub folders: Vec<ExportFolderRow>,
    /// How all of them stand together.
    pub all: ImportTick,
    /// The first day, if not from the beginning.
    pub first: Option<Day>,
    /// The last day, if not up to now.
    pub last: Option<Day>,
    /// How much that is; `None` while it is being counted.
    pub sum: Option<ExportSum>,
    /// my-mail does not know yet what all is in the folders that are chosen: their list is still being fetched. It cannot go on before.
    pub is_incomplete: bool,
}

/// How much is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExportSum {
    /// So many messages.
    pub messages: u64,
    /// Their size, about.
    pub bytes: u64,
}

/// A folder in the first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFolderRow {
    /// Which.
    pub folder: FolderId,
    /// Its name.
    pub name: FolderName,
    /// How deep it is.
    pub depth: usize,
    /// The messages in itself, in the time that is chosen.
    pub messages: u64,
    /// How its tick stands.
    pub tick: ImportTick,
}

/// The second step.
#[derive(Clone, PartialEq, Eq)]
pub struct ExportAs {
    /// What files are made.
    pub kind: ExportKind,
    /// Where, if that is known.
    pub place: Option<PathBuf>,
    /// How much.
    pub sum: ExportSum,
    /// Why it cannot begin like this.
    pub trouble: Option<ExportTrouble>,
    /// It is just beginning.
    pub is_starting: bool,
}

impl fmt::Debug for ExportAs {
    /// Without the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportAs")
            .field("kind", &self.kind)
            .field("has_place", &self.place.is_some())
            .field("sum", &self.sum)
            .field("trouble", &self.trouble)
            .field("is_starting", &self.is_starting)
            .finish()
    }
}

/// Why an export cannot begin.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportTrouble {
    /// No place is chosen.
    NoPlace,
    /// It has not that much room.
    NoRoom {
        /// So much is needed,
        needed: u64,
        /// and so much is free.
        free: u64,
    },
    /// Nothing can be written there.
    Place(FileProblem),
}

/// Why an export stands still.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportReason {
    /// No connection.
    Offline,
    /// The account has to sign in again.
    SignIn,
    /// The organisation or the provider does not let my-mail in.
    Blocked,
    /// The server has no time.
    Busy,
    /// The server refuses one message after the other.
    Refusing,
    /// The folder the files are in is not there: a disk was taken out, or somebody moved it.
    PlaceGone,
    /// Its disk is full.
    PlaceFull,
    /// Nothing can be written there any more.
    PlaceClosed,
}

impl ExportReason {
    const ALL: [Self; 8] = [
        Self::Offline,
        Self::SignIn,
        Self::Blocked,
        Self::Busy,
        Self::Refusing,
        Self::PlaceGone,
        Self::PlaceFull,
        Self::PlaceClosed,
    ];

    /// As it is stored. Never changed.
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::SignIn => "sign_in",
            Self::Blocked => "blocked",
            Self::Busy => "busy",
            Self::Refusing => "refusing",
            Self::PlaceGone => "place_gone",
            Self::PlaceFull => "place_full",
            Self::PlaceClosed => "place_closed",
        }
    }

    pub(super) fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|own| own.code() == code)
    }

    /// What brings it on. The places are looked at again by themselves: a disk that was put in again is no work for the user.
    pub(super) const fn goes_on(self) -> GoesOn {
        match self {
            Self::Offline => GoesOn::Connection,
            Self::Busy | Self::PlaceGone | Self::PlaceFull => GoesOn::Time,
            Self::SignIn => GoesOn::SignIn,
            Self::Blocked | Self::Refusing | Self::PlaceClosed => GoesOn::User,
        }
    }

    /// What a server's error means for all messages; `None` when it is about the one.
    pub(super) const fn of(kind: ErrorKind) -> Option<Self> {
        Some(match kind {
            ErrorKind::Offline | ErrorKind::NotSecure | ErrorKind::PrivateServer => Self::Offline,
            ErrorKind::Throttled
            | ErrorKind::ServiceUnavailable
            | ErrorKind::QuotaExceeded
            | ErrorKind::Cancelled => Self::Busy,
            ErrorKind::SignInAgain => Self::SignIn,
            ErrorKind::PermissionMissing
            | ErrorKind::BlockedByAdmin
            | ErrorKind::ApiDisabled
            | ErrorKind::MailboxUnavailable
            | ErrorKind::Unsupported => Self::Blocked,
            _ => return None,
        })
    }
}

/// An export on the page.
#[derive(Clone, PartialEq, Eq)]
pub struct ExportRow {
    /// Which.
    pub export: ExportId,
    /// Whose mail.
    pub account: AccountId,
    /// What files.
    pub kind: ExportKind,
    /// The folder they are in, for "Open the folder".
    pub place: PathBuf,
    /// How it stands.
    pub state: ExportState,
    /// Why it waits, or why one that is queued does not begin. Something this version does not know is `None` as well.
    pub reason: Option<ExportReason>,
    /// When it goes on by itself.
    pub until: Option<Timestamp>,
    /// The export that comes before it.
    pub after: Option<ExportId>,
    /// How many messages were chosen.
    pub chosen: u64,
    /// How many are in the files.
    pub written: u64,
    /// How many could not be saved.
    pub failed: u64,
    /// How long it will take, if that can be said.
    pub left: Option<Duration>,
    /// When it ended.
    pub ended: Option<Timestamp>,
}

impl fmt::Debug for ExportRow {
    /// Without the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportRow")
            .field("export", &self.export)
            .field("account", &self.account)
            .field("kind", &self.kind)
            .field("state", &self.state)
            .field("reason", &self.reason)
            .field("until", &self.until)
            .field("after", &self.after)
            .field("chosen", &self.chosen)
            .field("written", &self.written)
            .field("failed", &self.failed)
            .field("left", &self.left)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

/// A calendar, or the contacts, in the first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportShelfTick {
    /// The calendar; `None` for the contacts.
    pub calendar: Option<CalendarId>,
    /// Its name; empty for contacts, and for a calendar that has none.
    pub name: String,
    /// Whether it is saved.
    pub is_wanted: bool,
}

/// A calendar, or the contacts, of an export on the page.
#[derive(Clone, PartialEq, Eq)]
pub struct ExportShelfRow {
    /// Of this export.
    pub export: ExportId,
    /// Its number there.
    pub shelf: i64,
    /// Whether it is the contacts.
    pub is_contacts: bool,
    /// The calendar's name when it was chosen.
    pub name: String,
    /// How far it is. One that still waits in an export that was stopped is not saved.
    pub state: ExportShelfState,
    /// Why there is no file of it.
    pub why: Option<ExportLoss>,
    /// How many events or contacts are in its file.
    pub items: u64,
    /// How many could not be read, and are not in it.
    pub unreadable: u64,
    /// How many other things are not in it.
    pub losses: u64,
}

impl fmt::Debug for ExportShelfRow {
    /// Without the name, which can be a person's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportShelfRow")
            .field("export", &self.export)
            .field("shelf", &self.shelf)
            .field("is_contacts", &self.is_contacts)
            .field("state", &self.state)
            .field("why", &self.why)
            .field("items", &self.items)
            .field("unreadable", &self.unreadable)
            .field("losses", &self.losses)
            .finish_non_exhaustive()
    }
}

macro_rules! thing_losses {
    ($($(#[$doc:meta])* $kind:ident = $code:literal,)+) => {
        /// What is not in the file of a calendar, or of the contacts.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum ExportThingLoss {
            $($(#[$doc])* $kind,)+
            /// Something this version has no word for.
            Something,
        }

        impl ExportThingLoss {
            /// As it is stored. Never changed.
            pub(super) const fn code(self) -> &'static str {
                match self {
                    $(Self::$kind => $code,)+
                    Self::Something => "something",
                }
            }

            pub(super) fn from_code(code: &str) -> Self {
                match code {
                    $($code => Self::$kind,)+
                    _ => Self::Something,
                }
            }

            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$kind,)+ Self::Something];
        }
    };
}

thing_losses! {
    /// A file attached to an event, by its name.
    File = "file",
    /// A reminder of an event that comes by mail.
    MailReminder = "mail_reminder",
    /// So many people of an event nobody can tell who they are.
    People = "people",
    /// The user's answer to an invitation.
    Answer = "answer",
    /// The time zone of an event: it stands in the user's own.
    Zone = "zone",
    /// How an event repeats: only its first time is in the file.
    Repeats = "repeats",
    /// So many times of a series that were called off and stand in the file as if they took place.
    CalledOff = "called_off",
    /// Something else, by the name the server has for it.
    Detail = "detail",
    /// The pictures of the contacts.
    Pictures = "pictures",
    /// A group nobody is in, by its name.
    EmptyGroup = "empty_group",
    /// A field of a contact the user made up, by its name.
    OwnField = "own_field",
    /// So many address books are in one file: which contact was in which is not.
    Books = "books",
    /// An address book was deleted before it was read to its end.
    BookGone = "book_gone",
    /// So many changes the user made that the server does not have yet.
    Unsent = "unsent",
}

/// Something that is not in the file of a calendar, or of the contacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportThingLossRow {
    /// Its number, to go on from.
    pub id: i64,
    /// Of this one of the export's.
    pub shelf: i64,
    /// The event or the contact; `None` for something of the whole file.
    pub title: Option<String>,
    /// What.
    pub what: ExportThingLoss,
    /// Its name.
    pub name: Option<String>,
    /// How many.
    pub count: Option<u64>,
}

/// Why a message is not in the files, or why there is no file of a calendar or of the contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExportLoss {
    /// It was deleted before its turn came.
    Gone,
    /// The connection was too slow for it.
    TooSlow,
    /// It is larger than any message my-mail takes, or than the disk takes.
    TooLarge,
    /// The server does not give it.
    Refused,
    /// A calendar that is on this computer only: the server does not have it yet.
    NotSent,
    /// Something this version has no word for.
    Something,
}

impl ExportLoss {
    /// As it is stored. Never changed. One that is gone is known to the store itself.
    pub(super) const fn code(self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::TooSlow => "too_slow",
            Self::TooLarge => "too_large",
            Self::Refused => "refused",
            Self::NotSent => "not_sent",
            Self::Something => "something",
        }
    }

    pub(super) fn from_code(code: Option<&str>) -> Self {
        match code {
            None | Some("gone") => Self::Gone,
            Some("too_slow") => Self::TooSlow,
            Some("too_large") => Self::TooLarge,
            Some("refused") => Self::Refused,
            Some("not_sent") => Self::NotSent,
            Some(_) => Self::Something,
        }
    }
}

/// A message that could not be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportLossRow {
    /// Its number, to go on from.
    pub id: i64,
    /// The folder it was in, if that is still there.
    pub folder: Option<FolderName>,
    /// When it came.
    pub date: Timestamp,
    /// What it is about, if my-mail still has it.
    pub subject: Option<String>,
    /// Why.
    pub why: ExportLoss,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_stored_comes_back() {
        for reason in ExportReason::ALL {
            assert_eq!(ExportReason::from_code(reason.code()), Some(reason));
        }
        assert_eq!(ExportReason::from_code("of a newer my-mail"), None);
        for loss in [
            ExportLoss::Gone,
            ExportLoss::TooSlow,
            ExportLoss::TooLarge,
            ExportLoss::Refused,
            ExportLoss::NotSent,
            ExportLoss::Something,
        ] {
            let code = (loss != ExportLoss::Gone).then(|| loss.code());
            assert_eq!(ExportLoss::from_code(code), loss);
        }
        assert_eq!(ExportLoss::from_code(Some("newer")), ExportLoss::Something);
        assert_eq!(ExportLoss::from_code(Some("gone")), ExportLoss::Gone);
        for loss in ExportThingLoss::ALL {
            assert_eq!(ExportThingLoss::from_code(loss.code()), *loss);
        }
    }

    #[test]
    fn no_path_is_in_a_log() {
        let place = PathBuf::from("/home/alex/secret");
        let seen = ExportAs {
            kind: ExportKind::Eml,
            place: Some(place.clone()),
            sum: ExportSum::default(),
            trouble: None,
            is_starting: false,
        };
        let row = ExportRow {
            export: ExportId::new(1),
            account: AccountId::random(),
            kind: ExportKind::Mbox,
            place: place.clone(),
            state: ExportState::Done,
            reason: None,
            until: None,
            after: None,
            chosen: 1,
            written: 1,
            failed: 0,
            left: None,
            ended: None,
        };
        let all = format!("{:?}{seen:?}{row:?}", ExportCommand::Place(place));
        assert!(!all.contains("secret"), "{all}");
    }
}
