//! Linux and macOS: modes, owners, and `O_NOFOLLOW`. macOS was not tried yet.

use std::fs::{DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
};
use std::path::Path;

/// The mode of directories my-mail creates.
const DIRECTORY_MODE: u32 = 0o700;
/// The mode of files my-mail creates.
const FILE_MODE: u32 = 0o600;

/// Makes `directory` for the user alone; with `parents` those that are missing too, and one that is there is fine.
pub(crate) fn create_directory(directory: &Path, parents: bool) -> io::Result<()> {
    DirBuilder::new()
        .recursive(parents)
        .mode(DIRECTORY_MODE)
        .create(directory)
}

/// Opens a directory, to look at it and to [`tighten`] it. A link to one is refused.
pub(crate) fn open_directory(directory: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
}

/// Opens a file for reading and writing, and makes it for the user alone when it is not there. A link is refused.
pub(crate) fn open_or_create(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(FILE_MODE)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Makes a file for the user alone, to be written. One that is there, or a link, is an error.
pub(crate) fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(path)
}

/// Opens a file for reading. A link is refused, and what is no file (a FIFO) does not hold the open up.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// The same for a file beside the database, which SQLite may be about to delete.
pub(crate) fn open_beside(path: &Path) -> io::Result<File> {
    open(path)
}

/// Whether one of the functions here failed because of a link in the file's place.
pub(crate) fn is_link(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ELOOP)
}

/// Whether it belongs to the user this process runs as.
#[allow(clippy::unnecessary_wraps)] // The same on every system.
pub(crate) fn is_own(_file: &File, metadata: &Metadata) -> io::Result<bool> {
    Ok(metadata.uid() == rustix::process::geteuid().as_raw())
}

/// Removes the group's and others' access to the open `file`, if it has any (`fchmod`).
pub(crate) fn tighten(file: &File, metadata: &Metadata) -> io::Result<()> {
    match private_mode(metadata.mode()) {
        Some(private) => file.set_permissions(Permissions::from_mode(private)),
        None => Ok(()),
    }
}

/// The mode `mode` becomes without the group's and others' bits, or `None` when it has none.
/// Only the owner's permission bits are kept; set-id and sticky bits mean nothing here.
fn private_mode(mode: u32) -> Option<u32> {
    (mode & 0o077 != 0).then_some(mode & 0o700)
}

/// Brings the names in `directory` to the disk: a new file's name is not there with the file.
pub(crate) fn flush_directory(directory: &Path) -> io::Result<()> {
    File::open(directory)?.sync_all()
}

/// See [`room`](super::room).
pub(super) fn room(directory: &Path) -> Option<u64> {
    let about = rustix::fs::statvfs(directory).ok()?;
    about.f_bavail.checked_mul(about.f_frsize)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn only_the_errors_of_links_are_links() {
        let root = tempfile::tempdir().unwrap();
        let (link, new) = (root.path().join("link"), root.path().join("new"));
        std::os::unix::fs::symlink(&new, &link).unwrap();
        assert!(is_link(&open(&link).unwrap_err()));
        assert!(is_link(&open_or_create(&link).unwrap_err()));
        assert!(create_new(&link).is_err());
        assert!(!new.exists(), "nothing was made behind it");
        assert!(!is_link(&open(&new).unwrap_err()));
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(root.path(), &link).unwrap();
        assert!(open_directory(&link).is_err());
    }

    #[test]
    fn a_pipe_does_not_hold_the_open_up() {
        let root = tempfile::tempdir().unwrap();
        let pipe = root.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert!(!open(&pipe).unwrap().metadata().unwrap().is_file());
    }

    #[test]
    fn the_room_is_that_of_a_disk_that_is_there() {
        let root = tempfile::tempdir().unwrap();
        assert!(room(root.path()).is_some());
        assert_eq!(room(&root.path().join("nowhere")), None);
    }
}
