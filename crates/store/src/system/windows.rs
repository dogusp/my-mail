//! Windows. **Not tried yet**: it compiles, and never ran.
//!
//! There are no modes. The database is in the user's own profile, whose rights keep other users out and are handed
//! down to everything made in it, so nothing is set here. **Whose a directory is, is not checked:** my-mail in a folder
//! outside the profile is as private as that folder.

use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::Path;

/// Opens the link itself and not what it leads to (`FILE_FLAG_OPEN_REPARSE_POINT`).
const OPEN_LINK: u32 = 0x0020_0000;
/// Without it no directory is opened (`FILE_FLAG_BACKUP_SEMANTICS`).
const OPEN_DIRECTORY: u32 = 0x0200_0000;
/// "The operation was stopped on a symbolic link" (`ERROR_STOPPED_ON_SYMLINK`).
const STOPPED_ON_LINK: i32 = 681;

/// Makes `directory`; with `parents` those that are missing too, and one that is there is fine.
pub(crate) fn create_directory(directory: &Path, parents: bool) -> io::Result<()> {
    DirBuilder::new().recursive(parents).create(directory)
}

/// Opens a directory, to look at it. A link to one, a junction too, is refused.
pub(crate) fn open_directory(directory: &Path) -> io::Result<File> {
    let opened = not_a_link(
        OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_LINK | OPEN_DIRECTORY)
            .open(directory)?,
    )?;
    if opened.metadata()?.is_dir() {
        Ok(opened)
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

/// Opens a file for reading and writing, and makes it when it is not there. A link is refused.
pub(crate) fn open_or_create(path: &Path) -> io::Result<File> {
    not_a_link(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(OPEN_LINK)
            .open(path)?,
    )
}

/// Makes a file, to be written. One that is there, or a link, is an error.
pub(crate) fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Opens a file for reading. A link is refused.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    not_a_link(
        OpenOptions::new()
            .read(true)
            .custom_flags(OPEN_LINK)
            .open(path)?,
    )
}

/// `file`, unless it is a link that was opened itself. Asked of the open file, so nothing is swapped in between.
fn not_a_link(file: File) -> io::Result<File> {
    if file.metadata()?.is_symlink() {
        Err(io::Error::from_raw_os_error(STOPPED_ON_LINK))
    } else {
        Ok(file)
    }
}

/// Whether one of the functions here failed because of a link in the file's place.
pub(crate) fn is_link(error: &io::Error) -> bool {
    error.raw_os_error() == Some(STOPPED_ON_LINK)
}

/// Always: see the top of this file.
pub(crate) fn is_own(_metadata: &Metadata) -> bool {
    true
}

/// Nothing: see the top of this file.
#[allow(clippy::unnecessary_wraps)] // The same on every system.
pub(crate) fn tighten(_file: &File, _metadata: &Metadata) -> io::Result<()> {
    Ok(())
}

/// Nothing but a look whether it is there. A directory opened for reading cannot be flushed here; NTFS writes names to
/// its own log, in their order, and SQLite flushes no directory on Windows either.
pub(crate) fn flush_directory(directory: &Path) -> io::Result<()> {
    fs::metadata(directory).map(|_| ())
}

/// See [`room`](super::room).
pub(super) fn room(directory: &Path) -> Option<u64> {
    fs4::available_space(directory).ok()
}
