//! Files and folders that are the user's alone, and files that came from somebody else.

#[cfg(unix)]
#[path = "private/unix.rs"]
mod here;
#[cfg(windows)]
#[path = "private/windows.rs"]
mod here;

/// The mark of a file from the internet: Linux has none.
#[cfg(target_os = "macos")]
#[path = "private/quarantine.rs"]
mod mark;
#[cfg(windows)]
#[path = "private/zone.rs"]
mod mark;

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Who may read a new file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readers {
    /// The user alone.
    User,
    /// Whoever the user lets read their files: for what they save themselves.
    AsUsual,
}

/// Makes `folder`, and those above it that are missing, for the user alone. One that is there stays as it is.
///
/// # Errors
///
/// When it cannot be made.
pub fn create_folder(folder: &Path) -> io::Result<()> {
    here::create_folder(folder, true)
}

/// Makes `folder`, which must not be there yet, for the user alone.
///
/// # Errors
///
/// When it is there, or cannot be made.
pub fn create_new_folder(folder: &Path) -> io::Result<()> {
    here::create_folder(folder, false)
}

/// Takes `folder` away from everybody but the user.
///
/// # Errors
///
/// When it is not the user's.
pub fn close_folder(folder: &Path) -> io::Result<()> {
    here::close_folder(folder)
}

/// Whether the open file or folder belongs to the user, or to the administrators, among whom the user then is.
///
/// # Errors
///
/// When the system doesn't say.
#[cfg(windows)]
pub fn is_the_users(file: &File) -> io::Result<bool> {
    here::is_the_users(file)
}

/// Whether nobody but the user and the system itself may do anything with the open file or folder.
///
/// # Errors
///
/// When the system doesn't say.
#[cfg(windows)]
pub fn is_closed(file: &File) -> io::Result<bool> {
    here::is_closed(file)
}

/// Takes the open file or folder away from everybody but the user, and all in a folder that has no rights of its own.
///
/// # Errors
///
/// When it is not the user's.
#[cfg(windows)]
pub fn close(file: &File) -> io::Result<()> {
    here::close(file)
}

/// Opens a file with `options`; if that makes it, it is for `readers`.
///
/// # Errors
///
/// When it cannot be opened.
pub fn open(path: &Path, options: &mut OpenOptions, readers: Readers) -> io::Result<File> {
    here::open(path, options, readers)
}

/// Flushes the names in `folder` to the disk, where the system lets a program do that.
///
/// # Errors
///
/// When it fails.
pub fn flush_folder(folder: &Path) -> io::Result<()> {
    here::flush_folder(folder)
}

/// Makes a file one that nobody writes to.
///
/// # Errors
///
/// When it is not the user's.
pub fn read_only(path: &Path) -> io::Result<()> {
    here::read_only(path)
}

/// Notes on a file that it came from the internet, so that the system asks before it runs anything in it and Office opens
/// it in its protected view. A disk that keeps no such note, a memory stick's for example, is no reason not to save.
pub fn mark_from_the_internet(path: &Path) {
    #[cfg(any(windows, target_os = "macos"))]
    if let Err(error) = mark::set(path) {
        tracing::debug!(kind = ?error.kind(), "a file could not be marked as from the internet");
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{ErrorKind, Write as _};

    use super::*;

    #[test]
    fn folders_and_files_are_made_once() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("a").join("b");
        assert!(
            create_new_folder(&folder).is_err(),
            "what is above is missing"
        );
        create_folder(&folder).unwrap();
        create_folder(&folder).unwrap();
        close_folder(&folder).unwrap();
        let again = create_new_folder(&folder).unwrap_err();
        assert_eq!(again.kind(), ErrorKind::AlreadyExists);
        flush_folder(&folder).unwrap();
        assert!(flush_folder(&place.path().join("none")).is_err());

        let path = folder.join("file");
        for readers in [Readers::User, Readers::AsUsual] {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            let mut file = open(&path, &mut options, readers).unwrap();
            file.write_all(b"text").unwrap();
            drop(file);
            assert_eq!(fs::read(&path).unwrap(), b"text");
            fs::remove_file(&path).unwrap();
        }
    }

    #[test]
    fn a_file_to_be_read_only_is_not_written_and_can_be_removed() {
        let place = tempfile::tempdir().unwrap();
        let path = place.path().join("copy.txt");
        fs::write(&path, "text").unwrap();
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_hours(400_000);
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(day).unwrap();
        drop(file);
        mark_from_the_internet(&path);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), day);
        assert_eq!(fs::read(&path).unwrap(), b"text");
        read_only(&path).unwrap();
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        fs::remove_dir_all(place.path()).unwrap();
        // Nothing to mark is no harm.
        mark_from_the_internet(&path);
    }

    #[cfg(unix)]
    #[test]
    fn others_are_kept_out() {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

        let place = tempfile::tempdir().unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
        let folder = place.path().join("a").join("b");
        create_folder(&folder).unwrap();
        assert_eq!(
            (mode(&place.path().join("a")), mode(&folder)),
            (0o700, 0o700)
        );
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        close_folder(&folder).unwrap();
        assert_eq!(mode(&folder), 0o700);
        let file = folder.join("file");
        let mut options = OpenOptions::new();
        open(&file, options.write(true).create(true), Readers::User).unwrap();
        assert_eq!(mode(&file), 0o600);
        read_only(&file).unwrap();
        assert_eq!(mode(&file), 0o400);
    }
}
