//! The store's errors, and how the errors of the file system and of SQLite map onto them.

use std::error::Error as StdError;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use my_mail_model::{AccountId, DraftId, FolderId, LabelId, SortBy};
use rusqlite::{ErrorCode, ffi};

/// The underlying error of a file-system or database failure.
pub type Cause = Box<dyn StdError + Send + Sync + 'static>;

/// Everything that can go wrong in the store.
///
/// Errors about a file carry its path, for the interface to show ("move it aside"); the message
/// of an error never includes the path, so logging an error does not log where the user's files
/// are.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// Neither `XDG_DATA_HOME` nor `HOME` names an absolute directory, so there is nowhere to keep
    /// the database.
    #[error("no data directory: neither XDG_DATA_HOME nor HOME is set to an absolute path")]
    NoDataDirectory,

    /// The directory given for the database is not an absolute path.
    #[error("the database directory must be an absolute path")]
    RelativeDirectory {
        /// The directory as given.
        path: PathBuf,
    },

    /// The file or directory cannot be written: no permission, or a read-only file system.
    #[error("the mail database cannot be written: no permission, or a read-only file system")]
    ReadOnly {
        /// The file or directory that could not be written.
        path: PathBuf,
        /// What the operating system or SQLite said.
        #[source]
        source: Cause,
    },

    /// The directory or the database file belongs to another user. my-mail keeps the user's mail
    /// only in files the user owns, and does not change another user's files.
    #[error("the mail database's folder or file belongs to another user")]
    NotOwned {
        /// The directory or file.
        path: PathBuf,
    },

    /// The database file or one of SQLite's side files beside it is a symbolic link. my-mail does
    /// not follow one there: a link could send the user's mail into a file somebody else chose.
    #[error("the mail database or a file beside it is a symbolic link")]
    SymbolicLink {
        /// The link.
        path: PathBuf,
    },

    /// The disk, or the user's quota on it, is full.
    #[error("the disk is full")]
    DiskFull {
        /// The file that could not grow.
        path: PathBuf,
        /// What the operating system or SQLite said.
        #[source]
        source: Cause,
    },

    /// The file is not an SQLite database, or its content is damaged. Nothing was changed; moving
    /// the file aside lets my-mail start over (see [`StoreError::suggests_moving_aside`]).
    #[error("the mail database is damaged or is not a database")]
    Corrupt {
        /// The database file.
        path: PathBuf,
        /// What SQLite said.
        #[source]
        source: Cause,
    },

    /// The file is an SQLite database, but not my-mail's. Nothing was changed.
    #[error("the file is a database, but not my-mail's")]
    NotMyMail {
        /// The database file.
        path: PathBuf,
    },

    /// The database was written by a newer my-mail, whose schema this version does not know.
    /// Nothing was changed; the newer version can still open it.
    #[error(
        "the mail database is from a newer my-mail (schema {found}; this version knows up to {supported})"
    )]
    TooNew {
        /// The database file.
        path: PathBuf,
        /// The database's schema version.
        found: u32,
        /// The newest schema version this build knows.
        supported: u32,
    },

    /// my-mail was built with an SQLite of its system that is too old (`LIBSQLITE3_SYS_USE_PKG_CONFIG`), in place of the
    /// one it brings. The database was not opened.
    #[error("SQLite {found} is too old for my-mail, which needs 3.53 or later")]
    SqliteTooOld {
        /// The version there is.
        found: &'static str,
    },

    /// Another process held the database locked for longer than the store waits.
    #[error("the mail database is busy in another process")]
    Busy {
        /// The database file.
        path: PathBuf,
        /// What SQLite said.
        #[source]
        source: Cause,
    },

    /// A row holds a value my-mail never writes (edited by hand, or a bug).
    #[error("the mail database holds an invalid value in {table}.{column}")]
    InvalidRow {
        /// The database file.
        path: PathBuf,
        /// The table of the row.
        table: &'static str,
        /// The column holding the invalid value.
        column: &'static str,
    },

    /// Any other failure of the file system.
    #[error("the mail database's files cannot be used")]
    Io {
        /// The file or directory concerned.
        path: PathBuf,
        /// What the operating system said.
        #[source]
        source: io::Error,
    },

    /// Any other failure of SQLite.
    #[error("the mail database failed")]
    Sqlite {
        /// The database file.
        path: PathBuf,
        /// What SQLite said.
        #[source]
        source: rusqlite::Error,
    },

    /// The account being added is already there (the same directory and user, see
    /// [`IdentityKey`](my_mail_model::IdentityKey)).
    #[error("this account is already in my-mail")]
    AlreadyAdded {
        /// The account that is already there.
        existing: AccountId,
    },

    /// No account has this id (any more).
    #[error("there is no such account")]
    NotFound {
        /// The id that was asked for.
        id: AccountId,
    },

    /// The account is not reached through mail servers, so it cannot be given any.
    #[error("the account has no mail servers of its own")]
    NoMailServers {
        /// The account.
        id: AccountId,
    },

    /// Who signed in has another mailbox than the account's, so the account can't be reached that way. Nothing was changed.
    #[error("this is another mailbox than the account's")]
    AnotherMailbox {
        /// The account.
        id: AccountId,
    },

    /// The account would be another mailbox, and something of the one it is would be lost. Nothing was changed.
    #[error("something of the account's mailbox would be lost: {losses:?}")]
    MailboxNotDone {
        /// The account.
        id: AccountId,
        /// How much of what.
        losses: crate::Losses,
    },

    /// A calendar or contacts server was said to be the mail server, which somebody on the network named, and to be allowed into the user's
    /// own network, which that mail server is not.
    #[error("the calendar server would be trusted more than the mail server it was found by")]
    TrustedTooMuch {
        /// The account.
        id: AccountId,
    },

    /// The user's inbox was named as the folder for something else.
    #[error("the inbox cannot be the folder for something else")]
    InboxStaysInbox {
        /// The account.
        id: AccountId,
    },

    /// A parcel of this mail was sent, or may have been, so its trace is not given up. Nothing was changed.
    #[error("the mail may be out")]
    MayBeOut {
        /// The mail.
        draft: DraftId,
    },

    /// This mail to the guests of a meeting was thrown away, and what it says was settled in another way since. Nothing was changed.
    #[error("another mail says this already")]
    Overtaken {
        /// The mail.
        draft: DraftId,
    },

    /// The text of this draft is encrypted, and was asked for as if it could be read here.
    #[error("the draft is encrypted")]
    DraftIsSealed,

    /// A new order of the accounts does not name every account exactly once; the accounts
    /// changed since the list was read. Nothing was changed.
    #[error("the new order does not match the accounts")]
    OrderMismatch,

    /// No folder has this id (any more): it was removed on the server, or with its account.
    #[error("there is no such folder")]
    FolderNotFound {
        /// The id that was asked for.
        id: FolderId,
    },

    /// No label has this number (any more): it was deleted, or its account is not shown.
    #[error("there is no such label")]
    LabelNotFound {
        /// The number that was asked for.
        id: LabelId,
    },

    /// An account was to be reached by the user's own Google client, and what was said to be Gmail's folders has no "All Mail".
    #[error("the folders that were said to be Gmail's have no \"All Mail\"")]
    NoAllMail,

    /// A window of the message list was asked for with more rows than
    /// [`MAX_WINDOW`](crate::MAX_WINDOW).
    #[error("a window of the message list holds at most {max} rows; {asked} were asked for")]
    WindowTooLarge {
        /// The rows asked for.
        asked: usize,
        /// The most a window holds.
        max: usize,
    },

    /// A window of the message list was asked for from a row of a list sorted another way: a
    /// [`RowKey`](crate::RowKey) only places a row in a list with the sort it was read in.
    #[error("the row's position was read in a list sorted by {key:?}, not by {list:?}")]
    RowKeyMismatch {
        /// The sort the key was read in.
        key: SortBy,
        /// The sort of the list asked for.
        list: SortBy,
    },

    /// There is no such key, or no such form of it (any more).
    #[error("there is no such key")]
    KeyNotFound,

    /// A private key that isn't under a passphrase, as far as its form shows. It was not written.
    #[error("the private key is not under a passphrase")]
    KeyNotSealed,

    /// What was given can't be a key: too large, empty, not a public one where one belongs, or not the certificate it was
    /// named by; or it isn't for this address. Nothing was changed.
    #[error("this cannot be the key, or it is not for this address")]
    KeyUnfit,

    /// The key was changed since it was read. Nothing was changed now.
    #[error("the key was changed meanwhile")]
    KeyChanged,

    /// This key is here and can't be read any more. The others are not touched by that, and a backup of it brings it back.
    #[error("the key is damaged")]
    KeyDamaged(crate::KeyName),

    /// A file with keys was damaged once and is kept ([`KeyStore::damaged_files`](crate::KeyStore::damaged_files)); the key may
    /// be in it. Nothing was removed.
    #[error("the key may still be in a file that was kept")]
    KeyInDamagedFile,

    /// The store's thread could not be started.
    #[error("the store's thread could not be started")]
    Thread(#[source] io::Error),

    /// The store has been closed.
    #[error("the store is closed")]
    Closed,

    /// The store's thread failed while handling the request (a bug); the request may or may not
    /// have taken effect. The store goes on handling other requests.
    #[error("the store failed while handling the request")]
    Interrupted,
}

impl StoreError {
    /// The file or directory the error is about, if it is about one.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::RelativeDirectory { path }
            | Self::ReadOnly { path, .. }
            | Self::DiskFull { path, .. }
            | Self::Corrupt { path, .. }
            | Self::NotMyMail { path }
            | Self::TooNew { path, .. }
            | Self::Busy { path, .. }
            | Self::InvalidRow { path, .. }
            | Self::Io { path, .. }
            | Self::NotOwned { path }
            | Self::SymbolicLink { path }
            | Self::Sqlite { path, .. } => Some(path),
            Self::NoDataDirectory
            | Self::AlreadyAdded { .. }
            | Self::NotFound { .. }
            | Self::SqliteTooOld { .. }
            | Self::NoMailServers { .. }
            | Self::AnotherMailbox { .. }
            | Self::MailboxNotDone { .. }
            | Self::TrustedTooMuch { .. }
            | Self::InboxStaysInbox { .. }
            | Self::MayBeOut { .. }
            | Self::Overtaken { .. }
            | Self::DraftIsSealed
            | Self::OrderMismatch
            | Self::NoAllMail
            | Self::FolderNotFound { .. }
            | Self::LabelNotFound { .. }
            | Self::WindowTooLarge { .. }
            | Self::RowKeyMismatch { .. }
            | Self::KeyNotFound
            | Self::KeyNotSealed
            | Self::KeyUnfit
            | Self::KeyChanged
            | Self::KeyDamaged(_)
            | Self::KeyInDamagedFile
            | Self::Thread(_)
            | Self::Closed
            | Self::Interrupted => None,
        }
    }

    /// The same path, to be named otherwise.
    pub(crate) fn path_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            Self::RelativeDirectory { path }
            | Self::ReadOnly { path, .. }
            | Self::DiskFull { path, .. }
            | Self::Corrupt { path, .. }
            | Self::NotMyMail { path }
            | Self::TooNew { path, .. }
            | Self::Busy { path, .. }
            | Self::InvalidRow { path, .. }
            | Self::Io { path, .. }
            | Self::NotOwned { path }
            | Self::SymbolicLink { path }
            | Self::Sqlite { path, .. } => Some(path),
            Self::NoDataDirectory
            | Self::AlreadyAdded { .. }
            | Self::NotFound { .. }
            | Self::SqliteTooOld { .. }
            | Self::NoMailServers { .. }
            | Self::AnotherMailbox { .. }
            | Self::MailboxNotDone { .. }
            | Self::TrustedTooMuch { .. }
            | Self::InboxStaysInbox { .. }
            | Self::MayBeOut { .. }
            | Self::Overtaken { .. }
            | Self::DraftIsSealed
            | Self::OrderMismatch
            | Self::NoAllMail
            | Self::FolderNotFound { .. }
            | Self::LabelNotFound { .. }
            | Self::WindowTooLarge { .. }
            | Self::RowKeyMismatch { .. }
            | Self::KeyNotFound
            | Self::KeyNotSealed
            | Self::KeyUnfit
            | Self::KeyChanged
            | Self::KeyDamaged(_)
            | Self::KeyInDamagedFile
            | Self::Thread(_)
            | Self::Closed
            | Self::Interrupted => None,
        }
    }

    /// Whether the way out is to move the database file aside and start with a new one: the file
    /// is damaged, not a database, or another program's. my-mail never does that by itself; the
    /// interface offers it. A database from a newer my-mail is not one of these: the newer
    /// version still reads it.
    ///
    /// **Never for the database of the keys**: what is in it exists nowhere else. It mends itself at the next start as far as
    /// that can be done, and keeps the damaged file.
    #[must_use]
    pub fn suggests_moving_aside(&self) -> bool {
        matches!(
            self,
            Self::Corrupt { .. } | Self::NotMyMail { .. } | Self::InvalidRow { .. }
        ) && !self.is_about_keys()
    }

    /// Whether it is about the database of the keys, not the mail's.
    #[must_use]
    pub fn is_about_keys(&self) -> bool {
        self.path()
            .and_then(Path::file_name)
            .is_some_and(|name| name == crate::keys::FILE)
    }

    /// Maps a file-system error about `path`.
    pub(crate) fn from_io(path: &Path, error: io::Error) -> Self {
        let path = path.to_path_buf();
        match error.kind() {
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => Self::ReadOnly {
                path,
                source: Box::new(error),
            },
            _ if is_full(&error) => Self::DiskFull {
                path,
                source: Box::new(error),
            },
            _ => Self::Io {
                path,
                source: error,
            },
        }
    }

    /// Maps an SQLite error about the database at `path`.
    pub(crate) fn from_sqlite(path: &Path, error: rusqlite::Error) -> Self {
        Self::of_sqlite(path, error, has_no_room)
    }

    /// As [`Self::from_sqlite`]; `has_no_room` says whether nothing more can be written beside a file.
    fn of_sqlite(
        path: &Path,
        error: rusqlite::Error,
        has_no_room: impl FnOnce(&Path) -> bool,
    ) -> Self {
        let failed_to_write = error
            .sqlite_error()
            .is_some_and(|error| WRITES.contains(&error.extended_code.get()));
        let path = path.to_path_buf();
        match error.sqlite_error_code() {
            Some(ErrorCode::SystemIoFailure) if failed_to_write && has_no_room(&path) => {
                Self::DiskFull {
                    path,
                    source: Box::new(error),
                }
            }
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => Self::Corrupt {
                path,
                source: Box::new(error),
            },
            Some(ErrorCode::DiskFull) => Self::DiskFull {
                path,
                source: Box::new(error),
            },
            Some(ErrorCode::ReadOnly | ErrorCode::PermissionDenied) => Self::ReadOnly {
                path,
                source: Box::new(error),
            },
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Busy {
                path,
                source: Box::new(error),
            },
            _ => Self::Sqlite {
                path,
                source: error,
            },
        }
    }
}

/// The errors of SQLite for a write the system refused, without the system's reason.
const WRITES: [i32; 3] = [
    ffi::SQLITE_IOERR_WRITE,
    ffi::SQLITE_IOERR_FSYNC,
    ffi::SQLITE_IOERR_SHMSIZE,
];

/// How much is tried.
const ROOM: usize = 64 * 1024;

/// Whether nothing more can be written beside `file`. SQLite calls a disk full only where the system says so in one way: a user whose part of
/// it is used up gets an error like that of a broken disk. So a file is written, which has no name or goes when it is closed.
fn has_no_room(file: &Path) -> bool {
    let Some(directory) = file.parent() else {
        return false;
    };
    let written = tempfile::tempfile_in(directory).and_then(|mut file| {
        file.write_all(&vec![1; ROOM])?;
        // Some disks count only then.
        file.sync_all()
    });
    written.is_err_and(|error| is_full(&error))
}

fn is_full(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

#[cfg(test)]
mod tests {

    use super::*;

    fn sqlite(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    fn path() -> &'static Path {
        Path::new("/data/my-mail/mail.db")
    }

    #[test]
    fn file_system_errors_map_by_kind() {
        let cases = [
            (io::ErrorKind::PermissionDenied, "ReadOnly"),
            (io::ErrorKind::ReadOnlyFilesystem, "ReadOnly"),
            (io::ErrorKind::StorageFull, "DiskFull"),
            (io::ErrorKind::QuotaExceeded, "DiskFull"),
            (io::ErrorKind::NotFound, "Io"),
            (io::ErrorKind::IsADirectory, "Io"),
        ];
        for (kind, variant) in cases {
            let error = StoreError::from_io(path(), io::Error::from(kind));
            assert!(
                format!("{error:?}").starts_with(variant),
                "{kind:?}: {error:?}"
            );
            assert_eq!(error.path(), Some(path()));
            assert!(error.source().is_some());
        }
        // The numbers the system gives map the same way.
        for (errno, variant) in crate::test_files::REFUSALS {
            let error = StoreError::from_io(path(), io::Error::from_raw_os_error(errno));
            assert!(
                format!("{error:?}").starts_with(variant),
                "errno {errno}: {error:?}"
            );
        }
    }

    #[test]
    fn sqlite_errors_map_by_code() {
        let cases = [
            (ffi::SQLITE_NOTADB, "Corrupt"),
            (ffi::SQLITE_CORRUPT, "Corrupt"),
            (ffi::SQLITE_FULL, "DiskFull"),
            (ffi::SQLITE_READONLY, "ReadOnly"),
            (ffi::SQLITE_READONLY_DIRECTORY, "ReadOnly"),
            (ffi::SQLITE_PERM, "ReadOnly"),
            (ffi::SQLITE_BUSY, "Busy"),
            (ffi::SQLITE_LOCKED, "Busy"),
            (ffi::SQLITE_CANTOPEN, "Sqlite"),
            (ffi::SQLITE_IOERR, "Sqlite"),
        ];
        for (code, variant) in cases {
            let error = StoreError::from_sqlite(path(), sqlite(code));
            assert!(
                format!("{error:?}").starts_with(variant),
                "{code}: {error:?}"
            );
            assert_eq!(error.path(), Some(path()));
            assert!(error.source().is_some());
        }
        let other = StoreError::from_sqlite(path(), rusqlite::Error::QueryReturnedNoRows);
        assert!(matches!(other, StoreError::Sqlite { .. }));
    }

    #[test]
    fn a_write_that_fails_for_want_of_room_is_a_full_disk() {
        for code in WRITES {
            let map = |has_no_room| StoreError::of_sqlite(path(), sqlite(code), |_| has_no_room);
            assert!(matches!(map(true), StoreError::DiskFull { .. }), "{code}");
            assert!(matches!(map(false), StoreError::Sqlite { .. }), "{code}");
        }
        // Nobody looks after one that has nothing to do with writing.
        for code in [ffi::SQLITE_IOERR, ffi::SQLITE_IOERR_READ, ffi::SQLITE_BUSY] {
            StoreError::of_sqlite(path(), sqlite(code), |_| panic!("{code}"));
        }
    }

    #[test]
    fn looking_for_room_leaves_nothing_behind() {
        let directory = tempfile::tempdir().unwrap();
        assert!(!has_no_room(&directory.path().join("mail.db")));
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
        assert!(!has_no_room(&directory.path().join("missing/mail.db")));
        assert!(is_full(&io::ErrorKind::QuotaExceeded.into()));
        assert!(is_full(&io::ErrorKind::StorageFull.into()));
        assert!(!is_full(&io::ErrorKind::PermissionDenied.into()));
    }

    #[test]
    fn messages_never_contain_the_path() {
        let id = AccountId::random();
        let errors = [
            StoreError::NoDataDirectory,
            StoreError::RelativeDirectory {
                path: path().into(),
            },
            StoreError::from_io(path(), io::Error::from(io::ErrorKind::PermissionDenied)),
            StoreError::from_io(path(), io::Error::from(io::ErrorKind::StorageFull)),
            StoreError::from_io(path(), io::Error::from(io::ErrorKind::NotFound)),
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_NOTADB)),
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_BUSY)),
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_IOERR)),
            StoreError::NotMyMail {
                path: path().into(),
            },
            StoreError::TooNew {
                path: path().into(),
                found: 9,
                supported: 1,
            },
            StoreError::InvalidRow {
                path: path().into(),
                table: "accounts",
                column: "id",
            },
            StoreError::AlreadyAdded { existing: id },
            StoreError::NotFound { id },
            StoreError::OrderMismatch,
            StoreError::FolderNotFound {
                id: FolderId::from_raw(4).unwrap(),
            },
            StoreError::WindowTooLarge {
                asked: 5000,
                max: 1000,
            },
            StoreError::RowKeyMismatch {
                key: SortBy::Date,
                list: SortBy::Subject,
            },
            StoreError::NotOwned {
                path: path().into(),
            },
            StoreError::SymbolicLink {
                path: path().into(),
            },
            StoreError::Thread(io::Error::other("no threads")),
            StoreError::Closed,
            StoreError::Interrupted,
            StoreError::NoMailServers { id },
            StoreError::AnotherMailbox { id },
            StoreError::InboxStaysInbox { id },
            StoreError::SqliteTooOld { found: "3.52.0" },
            StoreError::NoAllMail,
            StoreError::LabelNotFound {
                id: LabelId::from_raw(4).unwrap(),
            },
        ];
        for error in &errors {
            let message = error.to_string();
            assert!(!message.contains("my-mail/mail.db"), "{message}");
            assert_ne!(message, "");
        }
        assert_eq!(
            errors[9].to_string(),
            "the mail database is from a newer my-mail (schema 9; this version knows up to 1)"
        );
        assert_eq!(
            errors[10].to_string(),
            "the mail database holds an invalid value in accounts.id"
        );
        assert_eq!(
            errors[15].to_string(),
            "a window of the message list holds at most 1000 rows; 5000 were asked for"
        );
        assert_eq!(
            errors[16].to_string(),
            "the row's position was read in a list sorted by Date, not by Subject"
        );
    }

    #[test]
    fn errors_without_a_file_have_no_path() {
        let id = AccountId::random();
        for error in [
            StoreError::NoDataDirectory,
            StoreError::AlreadyAdded { existing: id },
            StoreError::NotFound { id },
            StoreError::OrderMismatch,
            StoreError::FolderNotFound {
                id: FolderId::from_raw(4).unwrap(),
            },
            StoreError::LabelNotFound {
                id: LabelId::from_raw(4).unwrap(),
            },
            StoreError::WindowTooLarge {
                asked: 5000,
                max: 1000,
            },
            StoreError::RowKeyMismatch {
                key: SortBy::Date,
                list: SortBy::Subject,
            },
            StoreError::Thread(io::Error::other("x")),
            StoreError::Closed,
            StoreError::Interrupted,
        ] {
            assert_eq!(error.path(), None, "{error:?}");
            assert!(!error.suggests_moving_aside());
        }
    }

    #[test]
    fn only_unusable_files_suggest_moving_aside() {
        let aside = [
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_CORRUPT)),
            StoreError::NotMyMail {
                path: path().into(),
            },
            StoreError::InvalidRow {
                path: path().into(),
                table: "accounts",
                column: "id",
            },
        ];
        for error in aside {
            assert!(error.suggests_moving_aside(), "{error:?}");
        }
        let keep = [
            StoreError::TooNew {
                path: path().into(),
                found: 2,
                supported: 1,
            },
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_FULL)),
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_READONLY)),
            StoreError::from_sqlite(path(), sqlite(ffi::SQLITE_BUSY)),
            StoreError::RelativeDirectory {
                path: path().into(),
            },
            StoreError::NotOwned {
                path: path().into(),
            },
            StoreError::SymbolicLink {
                path: path().into(),
            },
        ];
        for error in keep {
            assert_eq!(error.path(), Some(path()), "{error:?}");
            assert!(!error.suggests_moving_aside(), "{error:?}");
        }
    }

    #[test]
    fn the_keys_are_never_moved_aside() {
        let keys = Path::new("/data/my-mail").join(crate::keys::FILE);
        for error in [
            StoreError::from_sqlite(&keys, sqlite(ffi::SQLITE_CORRUPT)),
            StoreError::NotMyMail { path: keys.clone() },
            StoreError::InvalidRow {
                path: keys,
                table: "own_keys",
                column: "id",
            },
        ] {
            assert!(
                error.is_about_keys() && !error.suggests_moving_aside(),
                "{error:?}"
            );
        }
        let damaged = StoreError::KeyDamaged(crate::KeyName::new(&[7; 32]).unwrap());
        assert!(!damaged.suggests_moving_aside() && !damaged.is_about_keys());
        assert!(!format!("{damaged} {damaged:?}").contains('7'));
    }

    #[test]
    fn errors_cross_threads() {
        fn assert_traits<T: Send + Sync + 'static + std::error::Error>() {}
        assert_traits::<StoreError>();
    }
}
