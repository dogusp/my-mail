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
//! path twice, so nothing can be swapped in between.
//!
//! The directory itself, and any on the way to it, may be a link (users move their home or data folders to
//! another disk that way). It is resolved once, when it is there ([`DataDirectory`]), and everything is
//! opened below the resolved one: SQLite's `SQLITE_OPEN_NOFOLLOW` refuses a link anywhere in a path, and a
//! link that is changed while my-mail runs does not part the database from its files. Errors keep
//! naming the path the store was given: the other one says where the user's disks are.

use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::StoreError;
use crate::paths::{DATA_DIRECTORY_NAME, DATABASE_FILE_NAME};

/// The mode of directories my-mail creates.
pub(crate) const DIRECTORY_MODE: u32 = 0o700;

/// The mode of files my-mail creates.
pub(crate) const FILE_MODE: u32 = 0o600;

/// The files SQLite keeps beside the database, by their suffix.
pub(crate) const SIDE_FILE_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Where the store's files are.
#[derive(Debug, Clone)]
pub(crate) struct DataDirectory {
    /// Without a symbolic link in it: files are opened below this one.
    real: PathBuf,
    /// As the store was given it: what errors and [`Store::path`](crate::Store::path) name.
    given: PathBuf,
}

impl DataDirectory {
    /// The directory `given`, which exists.
    pub(crate) fn resolve(given: &Path) -> Result<Self, StoreError> {
        Ok(Self {
            real: fs::canonicalize(given).map_err(|error| StoreError::from_io(given, error))?,
            given: given.to_path_buf(),
        })
    }

    /// The file or directory `name` in it, to be opened.
    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.real.join(name)
    }

    /// The database, to be opened.
    pub(crate) fn database(&self) -> PathBuf {
        self.join(DATABASE_FILE_NAME)
    }

    /// The database, to be named.
    pub(crate) fn given_database(&self) -> PathBuf {
        self.given.join(DATABASE_FILE_NAME)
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
pub(crate) fn prepare(directory: &Path) -> Result<DataDirectory, StoreError> {
    let created = create_directory(directory)?;
    let data = DataDirectory::resolve(directory)?;
    let own = created || directory.file_name() == Some(DATA_DIRECTORY_NAME.as_ref());
    make_ready(&data.real, own).map_err(|error| data.name(error))?;
    Ok(data)
}

/// The work of [`prepare`] in the resolved `directory`, which is made private when it is the store's `own`.
fn make_ready(directory: &Path, own: bool) -> Result<(), StoreError> {
    // Everything below is checked and changed through one open descriptor (`fstat`, `fchmod`),
    // never by path twice, so nothing can be swapped in between the check and the change.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
        .map_err(|error| StoreError::from_io(directory, error))?;
    let metadata = opened
        .metadata()
        .map_err(|error| StoreError::from_io(directory, error))?;
    require_owner(directory, &metadata)?;
    if own {
        tighten(&opened, metadata.mode()).map_err(|error| StoreError::from_io(directory, error))?;
    }
    drop(opened);

    let database = directory.join(DATABASE_FILE_NAME);
    // Create the file ourselves, so it is born 0600 and never readable by others, not even for
    // the moment before SQLite would have set its mode. Opening for writing also tells a
    // read-only file apart before SQLite would quietly open it read-only. `O_NOFOLLOW` refuses a
    // symbolic link in its place.
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(FILE_MODE)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&database)
        .map_err(|error| refuse_link(&database, error))?;
    let file_metadata = file
        .metadata()
        .map_err(|error| StoreError::from_io(&database, error))?;
    require_owner(&database, &file_metadata)?;
    tighten(&file, file_metadata.mode()).map_err(|error| StoreError::from_io(&database, error))?;
    drop(file);

    for suffix in SIDE_FILE_SUFFIXES {
        let side = side_file(&database, suffix);
        // `O_NONBLOCK`: something that is not a file (a FIFO) must not hold the open up; it is
        // refused below.
        let opened = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&side)
        {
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
        require_owner(&side, &side_metadata)?;
        tighten(&opened, side_metadata.mode())
            .map_err(|error| StoreError::from_io(&side, error))?;
    }
    Ok(())
}

/// Creates `directory` and its missing parents with [`DIRECTORY_MODE`] and says whether
/// `directory` itself was created now.
fn create_directory(directory: &Path) -> Result<bool, StoreError> {
    let existed = fs::metadata(directory).is_ok();
    DirBuilder::new()
        .recursive(true)
        .mode(DIRECTORY_MODE)
        .create(directory)
        .map_err(|error| StoreError::from_io(directory, error))?;
    Ok(!existed)
}

/// Fails unless `metadata` (of `path`) belongs to the user this process runs as.
pub(crate) fn require_owner(path: &Path, metadata: &fs::Metadata) -> Result<(), StoreError> {
    if metadata.uid() == rustix::process::geteuid().as_raw() {
        Ok(())
    } else {
        Err(StoreError::NotOwned {
            path: path.to_path_buf(),
        })
    }
}

/// `ELOOP` from an `O_NOFOLLOW` open means the path is a symbolic link.
pub(crate) fn refuse_link(path: &Path, error: io::Error) -> StoreError {
    if error.raw_os_error() == Some(libc::ELOOP) {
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

/// Removes the group's and others' access to the open `file`, whose current mode is `mode`, if
/// it has any (`fchmod`).
pub(crate) fn tighten(file: &fs::File, mode: u32) -> io::Result<()> {
    match private_mode(mode) {
        Some(private) => file.set_permissions(Permissions::from_mode(private)),
        None => Ok(()),
    }
}

/// The mode `mode` becomes without the group's and others' bits, or `None` when it has none.
/// Only the owner's permission bits are kept; set-id and sticky bits mean nothing here.
fn private_mode(mode: u32) -> Option<u32> {
    (mode & 0o077 != 0).then_some(mode & 0o700)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn private_modes_keep_only_the_owners_bits() {
        assert_eq!(private_mode(0o100_644), Some(0o600));
        assert_eq!(private_mode(0o040_755), Some(0o700));
        assert_eq!(private_mode(0o104_755), Some(0o700));
        assert_eq!(private_mode(0o100_400), None);
        assert_eq!(private_mode(0o100_600), None);
        assert_eq!(private_mode(0o040_700), None);
        assert_eq!(private_mode(0o100_404), Some(0o400));
        assert_eq!(private_mode(0o100_001), Some(0o000));
    }

    #[test]
    fn side_files_sit_beside_the_database() {
        let database = Path::new("/data/my-mail/mail.db");
        assert_eq!(
            side_file(database, "-wal"),
            PathBuf::from("/data/my-mail/mail.db-wal")
        );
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
        set_mode(root.path(), 0o755);
        let nested = root.path().join("a").join("b");
        prepare(&nested).unwrap();
        assert_eq!(mode(&root.path().join("a")), 0o700, "created parent");
        assert_eq!(mode(&nested), 0o700, "created directory");
        assert_eq!(mode(root.path()), 0o755, "not ours: left alone");

        // An existing directory that is not named my-mail is the caller's: left as it is.
        let given = root.path().join("chosen");
        fs::create_dir(&given).unwrap();
        set_mode(&given, 0o750);
        prepare(&given).unwrap();
        assert_eq!(mode(&given), 0o750);
        assert_eq!(mode(&given.join(DATABASE_FILE_NAME)), FILE_MODE);
    }

    #[test]
    fn an_existing_my_mail_directory_is_made_private() {
        let root = tempfile::tempdir().unwrap();
        let own = root.path().join(DATA_DIRECTORY_NAME);
        fs::create_dir(&own).unwrap();
        set_mode(&own, 0o755);
        prepare(&own).unwrap();
        assert_eq!(mode(&own), 0o700);
    }

    #[test]
    fn a_symbolic_link_in_place_of_the_database_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere.db");
        fs::write(&elsewhere, b"").unwrap();
        set_mode(&elsewhere, 0o644);
        let directory = root.path().join("my-mail");
        fs::create_dir(&directory).unwrap();
        let database = directory.join(DATABASE_FILE_NAME);
        symlink(&elsewhere, &database).unwrap();
        let error = prepare(&directory).unwrap_err();
        assert!(
            matches!(&error, StoreError::SymbolicLink { path } if *path == database),
            "{error:?}"
        );
        assert_eq!(mode(&elsewhere), 0o644, "the link's target was not touched");

        // A dangling link is refused too, and nothing is created at its target.
        fs::remove_file(&database).unwrap();
        let target = root.path().join("not-there.db");
        symlink(&target, &database).unwrap();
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
        let made = std::process::Command::new("mkfifo")
            .arg(&side)
            .status()
            .unwrap();
        assert!(made.success());
        // Opening a FIFO must not wait for a writer; it is refused.
        let error = prepare(&directory).unwrap_err();
        assert!(
            matches!(&error, StoreError::Io { path, .. } if *path == side),
            "{error:?}"
        );
        fs::remove_file(&side).unwrap();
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
            set_mode(&target, 0o644);
            let side = side_file(&directory.join(DATABASE_FILE_NAME), suffix);
            symlink(&target, &side).unwrap();
            let error = prepare(&directory).unwrap_err();
            assert!(
                matches!(&error, StoreError::SymbolicLink { path } if *path == side),
                "{suffix}: {error:?}"
            );
            assert_eq!(mode(&target), 0o644, "{suffix}: the target was not touched");
        }
    }

    #[test]
    fn a_linked_directory_is_followed() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = root.path().join("my-mail");
        symlink(&real, &link).unwrap();
        set_mode(&real, 0o755);
        let data = prepare(&link).unwrap();
        assert_eq!(data.given_database(), link.join(DATABASE_FILE_NAME));
        let real = fs::canonicalize(&real).unwrap();
        assert_eq!(data.database(), real.join(DATABASE_FILE_NAME));
        assert!(data.database().is_file());
        assert_eq!(
            mode(&real),
            0o700,
            "named my-mail, so it is the store's own"
        );
    }

    #[test]
    fn errors_below_a_linked_directory_name_the_link() {
        let root = tempfile::tempdir().unwrap();
        let real = root.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = root.path().join("link");
        symlink(&real, &link).unwrap();
        symlink("elsewhere.db", real.join(DATABASE_FILE_NAME)).unwrap();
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
        assert_eq!(named(&data.join("")), link);
        assert_eq!(named(&data.join("drafts").join("a")), link.join("drafts/a"));
        assert_eq!(named(Path::new("/other")), Path::new("/other"));
        assert!(matches!(data.name(StoreError::Closed), StoreError::Closed));

        // A link that leads nowhere: the folder cannot be made.
        let dangling = root.path().join("dangling");
        symlink(root.path().join("none"), &dangling).unwrap();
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
        set_mode(&wal, 0o664);
        prepare(&directory).unwrap();
        assert_eq!(mode(&wal), 0o600);
    }

    #[test]
    fn a_directory_of_another_user_is_refused() {
        // `/` belongs to root; for anyone else it is another user's directory. The check happens
        // before anything is written, so nothing is created there.
        if rustix::process::geteuid().is_root() {
            eprintln!("running as root: every directory is the user's own; skipped");
            return;
        }
        let error = prepare(Path::new("/")).unwrap_err();
        assert!(
            matches!(&error, StoreError::NotOwned { path } if path == Path::new("/")),
            "{error:?}"
        );
        assert!(!Path::new("/mail.db").exists());
    }

    #[test]
    fn ownership_is_checked_against_the_effective_user() {
        let root = tempfile::tempdir().unwrap();
        let metadata = fs::metadata(root.path()).unwrap();
        assert!(require_owner(root.path(), &metadata).is_ok());
    }
}
