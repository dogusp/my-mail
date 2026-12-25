//! The database's directory and files: who owns them, their permissions, and no symbolic links.
//!
//! The mail cache is private. Directories the store creates are `0700` and the files it creates
//! `0600`. The store tightens only what is its own: the directories it created, the directory
//! named `my-mail` (its own data directory, which may predate this run), the database file and
//! SQLite's side files (`-wal`, `-shm`, `-journal`). A directory the caller merely pointed it at
//! (a test's temporary directory, a folder the user chose) keeps its mode: the store does not
//! change permissions it did not set. Tightening removes the group's and others' access only;
//! the owner's bits stay as they are, so a file the user made read-only stays read-only and is
//! reported as such.
//!
//! Two more rules keep the user's mail where the user put it:
//! - the directory and the database file must belong to the user running my-mail (the effective
//!   user id); otherwise [`StoreError::NotOwned`], and nothing is changed;
//! - the database file and its side files are never symbolic links: the database is opened with
//!   `O_NOFOLLOW` here and `SQLITE_OPEN_NOFOLLOW` by SQLite, and the side files are opened with
//!   `O_NOFOLLOW` too; a link is [`StoreError::SymbolicLink`]. A side file that is not a plain
//!   file, or belongs to someone else, is an error as well.
//!
//! Every check and change goes through one open descriptor (`fstat`, then `fchmod`), never by
//! path twice, so nothing can be swapped in between. That is how it is on Linux and macOS; what Windows has in place
//! of modes and owners is in `system/windows.rs`.
//!
//! The directory itself, and any on the way to it, may be a link (users move their home or data folders to
//! another disk that way). It is resolved once, when it is there ([`DataDirectory`]), and everything is
//! opened below the resolved one: SQLite's `SQLITE_OPEN_NOFOLLOW` refuses a link anywhere in a path, and a
//! link that is changed while my-mail runs does not part the database from its files. Errors keep
//! naming the path the store was given: the other one says where the user's disks are.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::paths::{Beside, DATA_DIRECTORY_NAME, DATABASE_FILE_NAME};
use crate::{StoreError, system};

/// The files SQLite keeps beside the database, by their suffix.
pub(crate) const SIDE_FILE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Where the store's files are.
#[derive(Debug, Clone)]
pub(crate) struct DataDirectory {
    /// Without a symbolic link in it: files are opened below this one.
    real: PathBuf,
    /// As the store was given it: what errors and [`Store::path`](crate::Store::path) name.
    given: PathBuf,
    /// The name of the database in it that this is about.
    file: &'static str,
}

impl DataDirectory {
    /// The directory `given`, which exists.
    pub(crate) fn resolve(given: &Path) -> Result<Self, StoreError> {
        Ok(Self {
            real: fs::canonicalize(given).map_err(|error| StoreError::from_io(given, error))?,
            given: given.to_path_buf(),
            file: DATABASE_FILE_NAME,
        })
    }

    /// What has this name in it, to be opened. Only for the folder of the keys, where every name is one of the store's
    /// ([`Beside::Keys`]).
    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.real.join(name)
    }

    /// A file or directory of the store's in it, to be opened.
    pub(crate) fn beside(&self, what: Beside) -> PathBuf {
        what.below(&self.real)
    }

    /// The database's name without its folder.
    pub(crate) fn file_name(&self) -> &'static str {
        self.file
    }

    /// The database, to be opened.
    pub(crate) fn database(&self) -> PathBuf {
        self.join(self.file)
    }

    /// The database, to be named.
    pub(crate) fn given_database(&self) -> PathBuf {
        self.given.join(self.file)
    }

    /// `error` with its path as the store was given it.
    pub(crate) fn name(&self, mut error: StoreError) -> StoreError {
        if let Some(path) = error.path_mut()
            && let Ok(rest) = path.strip_prefix(&self.real)
        {
            *path = if rest.as_os_str().is_empty() {
                self.given.clone()
            } else {
                self.given.join(rest)
            };
        }
        error
    }
}

/// Creates `directory` (and its missing parents, `0700` like it) and the database file in it,
/// checks who owns them, makes what is the store's own private, and says where they are.
///
/// Only before this process has the database open: on Unix, closing any descriptor of a file gives up the locks that the
/// process has on it, `SQLite`'s too.
pub(crate) fn prepare(directory: &Path) -> Result<DataDirectory, StoreError> {
    prepare_for(directory, DATABASE_FILE_NAME)
}

/// [`prepare`] for the database with this name.
pub(crate) fn prepare_for(
    directory: &Path,
    file: &'static str,
) -> Result<DataDirectory, StoreError> {
    let created = create_directory(directory)?;
    let data = DataDirectory {
        file,
        ..DataDirectory::resolve(directory)?
    };
    let is_ours = |name: &str| directory.file_name() == Some(name.as_ref());
    let own = created || is_ours(DATA_DIRECTORY_NAME) || is_ours(Beside::Keys.name());
    make_ready(&data, own).map_err(|error| data.name(error))?;
    Ok(data)
}

/// The work of [`prepare`] in the resolved directory, which is made private when it is the store's `own`.
fn make_ready(data: &DataDirectory, own: bool) -> Result<(), StoreError> {
    let directory = data.real.as_path();
    // Everything below is checked and changed through one open descriptor (`fstat`, `fchmod`),
    // never by path twice, so nothing can be swapped in between the check and the change.
    let opened =
        system::open_directory(directory).map_err(|error| StoreError::from_io(directory, error))?;
    let metadata = opened
        .metadata()
        .map_err(|error| StoreError::from_io(directory, error))?;
    require_owner(directory, &opened, &metadata)?;
    if own {
        system::tighten(&opened, &metadata)
            .map_err(|error| StoreError::from_io(directory, error))?;
    }
    drop(opened);

    let database = data.database();
    // Create the file ourselves, so it is born 0600 and never readable by others, not even for
    // the moment before SQLite would have set its mode. Opening for writing also tells a
    // read-only file apart before SQLite would quietly open it read-only. `O_NOFOLLOW` refuses a
    // symbolic link in its place.
    let file = system::open_or_create(&database).map_err(|error| refuse_link(&database, error))?;
    let file_metadata = file
        .metadata()
        .map_err(|error| StoreError::from_io(&database, error))?;
    require_owner(&database, &file, &file_metadata)?;
    system::tighten(&file, &file_metadata)
        .map_err(|error| StoreError::from_io(&database, error))?;
    drop(file);

    for suffix in SIDE_FILE_SUFFIXES {
        let side = side_file(&database, suffix);
        // Something that is not a file (a FIFO) does not hold the open up; it is refused below.
        let opened = match system::open_beside(&side) {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(refuse_link(&side, error)),
        };
        let side_metadata = opened
            .metadata()
            .map_err(|error| StoreError::from_io(&side, error))?;
        if !side_metadata.is_file() {
            return Err(StoreError::from_io(
                &side,
                io::Error::from(io::ErrorKind::InvalidInput),
            ));
        }
        require_owner(&side, &opened, &side_metadata)?;
        system::tighten(&opened, &side_metadata)
            .map_err(|error| StoreError::from_io(&side, error))?;
    }
    Ok(())
}

/// Creates `directory` and its missing parents for the user alone and says whether
/// `directory` itself was created now.
fn create_directory(directory: &Path) -> Result<bool, StoreError> {
    let existed = fs::metadata(directory).is_ok();
    system::create_directory(directory, true)
        .map_err(|error| StoreError::from_io(directory, error))?;
    Ok(!existed)
}

/// Fails unless `file` (at `path`, with its `metadata`) belongs to the user this process runs as.
pub(crate) fn require_owner(
    path: &Path,
    file: &fs::File,
    metadata: &fs::Metadata,
) -> Result<(), StoreError> {
    if system::is_own(file, metadata).map_err(|error| StoreError::from_io(path, error))? {
        Ok(())
    } else {
        Err(StoreError::NotOwned {
            path: path.to_path_buf(),
        })
    }
}

/// The error of opening `path`: a link in its place has one of its own.
pub(crate) fn refuse_link(path: &Path, error: io::Error) -> StoreError {
    if system::is_link(&error) {
        StoreError::SymbolicLink {
            path: path.to_path_buf(),
        }
    } else {
        StoreError::from_io(path, error)
    }
}

/// The path of the side file of `database` with `suffix`.
pub(crate) fn side_file(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_files::{
        assert_open, assert_private, folder_of_somebody_else, link_file, link_folder, open_up,
    };

    #[test]
    fn side_files_sit_beside_the_database() {
        let database = Path::new("/data/my-mail/mail.db");
        assert_eq!(
            side_file(database, "-wal"),
            PathBuf::from("/data/my-mail/mail.db-wal")
        );
        // By the names a removal goes by.
        for suffix in SIDE_FILE_SUFFIXES {
            let side = side_file(Path::new(DATABASE_FILE_NAME), suffix);
            assert!(
                Beside::ALL.iter().any(|one| side == Path::new(one.name)),
                "{suffix}"
            );
        }
    }

    #[test]
    fn a_file_where_the_directory_should_be_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("my-mail");
        fs::write(&directory, b"not a directory").unwrap();
        let error = prepare(&directory).unwrap_err();
        assert!(
            matches!(&error, StoreError::Io { path, .. } if *path == directory),
            "{error:?}"
        );
    }

    #[test]
    fn a_directory_where_the_database_should_be_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        let database = root.path().join(DATABASE_FILE_NAME);
        fs::create_dir(&database).unwrap();
        let error = prepare(root.path()).unwrap_err();
        assert!(
            matches!(&error, StoreError::Io { path, .. } if *path == database),
            "{error:?}"
        );
    }

    #[test]
    fn created_directories_are_private_and_a_given_one_keeps_its_mode() {
        let root = tempfile::tempdir().unwrap();
        open_up(root.path());
        let nested = root.path().join("a").join("b");
        prepare(&nested).unwrap();
        assert_private(&root.path().join("a"));
        assert_private(&nested);
        // Not ours: left alone.
        assert_open(root.path());

        // An existing directory that is not named my-mail is the caller's: left as it is.
        let given = root.path().join("chosen");
        fs::create_dir(&given).unwrap();
        open_up(&given);
        prepare(&given).unwrap();
        assert_open(&given);
        assert_private(&given.join(DATABASE_FILE_NAME));
    }

    #[test]
    fn an_existing_my_mail_directory_is_made_private() {
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join(DATA_DIRECTORY_NAME);
        fs::create_dir(&own).unwrap();
        open_up(&own);
        prepare(&own).unwrap();
        assert_private(&own);
    }

    #[test]
    fn a_symbolic_link_in_place_of_the_database_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere.db");
        fs::write(&elsewhere, b"").unwrap();
        open_up(&elsewhere);
        let directory = root.path().join("my-mail");
        fs::create_dir(&directory).unwrap();
        let database = directory.join(DATABASE_FILE_NAME);
        link_file(&elsewhere, &database).unwrap();
        let error = prepare(&directory).unwrap_err();
        assert!(
            matches!(&error, StoreError::SymbolicLink { path } if *path == database),
            "{error:?}"
        );
        // The link's target was not touched.
        assert_open(&elsewhere);

        // A dangling link is refused too, and nothing is created at its target.
        fs::remove_file(&database).unwrap();
        let target = root.path().join("not-there.db");
        link_file(&target, &database).unwrap();
        assert!(matches!(
            prepare(&directory),
            Err(StoreError::SymbolicLink { .. })
        ));
        assert!(!target.exists());
    }

    #[test]
    fn a_side_file_that_is_not_a_plain_file_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("my-mail");
        fs::create_dir(&directory).unwrap();
        let side = side_file(&directory.join(DATABASE_FILE_NAME), "-wal");
        #[cfg(unix)]
        {
            let made = std::process::Command::new("mkfifo").arg(&side).status();
            assert!(made.unwrap().success());
            // Opening a FIFO must not wait for a writer; it is refused.
            let error = prepare(&directory).unwrap_err();
            assert!(
                matches!(&error, StoreError::Io { path, .. } if *path == side),
                "{error:?}"
            );
            fs::remove_file(&side).unwrap();
        }
        fs::create_dir(&side).unwrap();
        assert!(prepare(&directory).is_err(), "a directory in its place");
    }

    #[test]
    fn a_symbolic_link_in_place_of_a_side_file_is_refused() {
        for suffix in SIDE_FILE_SUFFIXES {
            let root = tempfile::tempdir().unwrap();
            let directory = root.path().join("my-mail");
            fs::create_dir(&directory).unwrap();
            let target = root.path().join("target");
            fs::write(&target, b"").unwrap();
            open_up(&target);
            let side = side_file(&directory.join(DATABASE_FILE_NAME), suffix);
            link_file(&target, &side).unwrap();
            let error = prepare(&directory).unwrap_err();
            assert!(
                matches!(&error, StoreError::SymbolicLink { path } if *path == side),
                "{suffix}: {error:?}"
            );
            assert_open(&target);
        }
    }

    #[test]
    fn a_linked_directory_is_followed() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = root.path().join("my-mail");
        link_folder(&real, &link).unwrap();
        open_up(&real);
        let data = prepare(&link).unwrap();
        assert_eq!(data.given_database(), link.join(DATABASE_FILE_NAME));
        let real = fs::canonicalize(&real).unwrap();
        assert_eq!(data.database(), real.join(DATABASE_FILE_NAME));
        assert!(data.database().is_file());
        // Named my-mail, so it is the store's own.
        assert_private(&real);
    }

    #[test]
    fn errors_below_a_linked_directory_name_the_link() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = root.path().join("link");
        link_folder(&real, &link).unwrap();
        link_file(Path::new("elsewhere.db"), &real.join(DATABASE_FILE_NAME)).unwrap();
        let error = prepare(&link).unwrap_err();
        assert!(
            matches!(&error, StoreError::SymbolicLink { path } if *path == link.join("mail.db")),
            "{error:?}"
        );

        let data = DataDirectory::resolve(&link).unwrap();
        let named = |path: &Path| {
            let error = StoreError::from_io(path, io::Error::from(io::ErrorKind::NotFound));
            data.name(error).path().unwrap().to_path_buf()
        };
        assert_eq!(named(&data.real.clone()), link);
        assert_eq!(
            named(&data.beside(Beside::DraftFiles).join("a")),
            link.join("drafts/a")
        );
        assert_eq!(named(Path::new("/other")), Path::new("/other"));
        assert!(matches!(data.name(StoreError::Closed), StoreError::Closed));

        // A link that leads nowhere: the folder cannot be made.
        let dangling = root.path().join("dangling");
        link_folder(&root.path().join("none"), &dangling).unwrap();
        let error = prepare(&dangling).unwrap_err();
        assert_eq!(error.path(), Some(dangling.as_path()), "{error:?}");
        assert!(!root.path().join("none").exists());
    }

    #[test]
    fn side_files_are_made_private() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("my-mail");
        fs::create_dir(&directory).unwrap();
        let wal = side_file(&directory.join(DATABASE_FILE_NAME), "-wal");
        fs::write(&wal, b"").unwrap();
        open_up(&wal);
        prepare(&directory).unwrap();
        assert_private(&wal);
    }

    #[test]
    fn a_directory_of_another_user_is_refused() {
        // The check happens before anything is written, so nothing is created there.
        let Some(theirs) = folder_of_somebody_else() else {
            eprintln!("running as root: every directory is the user's own; skipped");
            return;
        };
        let error = prepare(&theirs).unwrap_err();
        assert!(
            matches!(&error, StoreError::NotOwned { path } if *path == theirs),
            "{error:?}"
        );
        assert!(!theirs.join(DATABASE_FILE_NAME).exists());
    }

    #[test]
    fn ownership_is_checked_against_the_effective_user() {
        let root = tempfile::tempdir().unwrap();
        let opened = system::open_directory(root.path()).unwrap();
        let metadata = opened.metadata().unwrap();
        assert!(require_owner(root.path(), &opened, &metadata).is_ok());
    }
}
