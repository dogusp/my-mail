//! Windows, over `my_mail_system::private`: a folder or file of the store's own has rights for the user and the system
//! itself and takes none from above, as `0700` and `0600` leave them to the user and root.
//!
//! SQLite makes the files beside the database itself, with the rights of the folder: as the folder is the store's own they
//! are private from the start, and `prepare` closes those it finds.

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::Path;

use my_mail_system::{private, replace};

/// Opens the link itself and not what it leads to (`FILE_FLAG_OPEN_REPARSE_POINT`).
const OPEN_LINK: u32 = 0x0020_0000;
/// Without it no directory is opened (`FILE_FLAG_BACKUP_SEMANTICS`).
const OPEN_DIRECTORY: u32 = 0x0200_0000;
/// Others may read (`FILE_SHARE_READ`).
const SHARE_READ: u32 = 1;
/// Others may write (`FILE_SHARE_WRITE`).
const SHARE_WRITE: u32 = 2;
/// "The operation was stopped on a symbolic link" (`ERROR_STOPPED_ON_SYMLINK`).
const STOPPED_ON_LINK: i32 = 681;

/// Makes `directory` for the user alone; with `parents` those that are missing too, and one that is there is fine.
pub(crate) fn create_directory(directory: &Path, parents: bool) -> io::Result<()> {
    if parents {
        private::create_folder(directory)
    } else {
        private::create_new_folder(directory)
    }
}

/// Opens a directory, to look at it and to [`tighten`] it. A link to one, a junction too, is refused.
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

/// Opens a file for reading and writing, and makes it when it is not there. A link is refused. It is for the
/// user alone once it was [`tighten`]ed: Windows gives it the rights of its folder first.
pub(crate) fn open_or_create(path: &Path) -> io::Result<File> {
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(OPEN_LINK)
        .open(path);
    match opened {
        Ok(file) => not_a_link(file),
        // Windows says of a directory only that access is denied, as of a file that is read-only.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied && path.is_dir() => {
            Err(io::ErrorKind::IsADirectory.into())
        }
        Err(error) => Err(error),
    }
}

/// Makes a file, to be written, as private as its folder, which is the store's own. One that is there, or a link, is an error.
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

/// The same for a file beside the database, which nobody can delete meanwhile; SQLite tries again then. With the usual
/// open it could: Windows then keeps the name until we close the file, and another connection takes the journal of a
/// change that is done for one that was cut off, and undoes the change.
pub(crate) fn open_beside(path: &Path) -> io::Result<File> {
    // It is being deleted right now, or a virus scanner looks at it.
    let opened = replace::while_held(path, || {
        OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ | SHARE_WRITE)
            .custom_flags(OPEN_LINK)
            .open(path)
    });
    not_a_link(opened?)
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

/// Whether it belongs to the user this process runs as, or to the administrators, among whom the user then is.
pub(crate) fn is_own(file: &File, _metadata: &Metadata) -> io::Result<bool> {
    private::is_the_users(file)
}

/// Removes others' access to the open `file`, if they have any. Asked first: for a folder it goes through all that is in
/// it, which takes its time with many messages.
pub(crate) fn tighten(file: &File, _metadata: &Metadata) -> io::Result<()> {
    if private::is_closed(file)? {
        Ok(())
    } else {
        private::close(file)
    }
}

/// Nothing but a look whether it is there. A directory opened for reading cannot be flushed here; NTFS writes names to
/// its own log, in their order, and SQLite flushes no directory on Windows either.
pub(crate) fn flush_directory(directory: &Path) -> io::Result<()> {
    private::flush_folder(directory)
}

/// See [`room`](super::room).
pub(super) fn room(directory: &Path) -> Option<u64> {
    my_mail_system::disk::room(directory)
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::*;

    /// SQLite deletes the journal to say that a change is done. While somebody looks at the journal it has to wait; were the
    /// name still there afterwards, the next connection would undo the change.
    #[test]
    fn looking_at_a_journal_does_not_undo_what_is_done() {
        let place = tempfile::tempdir().unwrap();
        let database = place.path().join("mail.db");
        let writer = Connection::open(&database).unwrap();
        writer
            .execute_batch(
                "CREATE TABLE t (x); INSERT INTO t VALUES (1); BEGIN; UPDATE t SET x = 2;",
            )
            .unwrap();
        writer.cache_flush().unwrap();
        let journal = place.path().join("mail.db-journal");
        let looked_at = open_beside(&journal).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                drop(looked_at);
            });
            writer.execute_batch("COMMIT").unwrap();
        });
        assert!(!journal.exists());
        assert_eq!(
            open_beside(&journal).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let other = Connection::open(&database).unwrap();
        let x: i64 = other
            .query_row("SELECT x FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(x, 2);
    }
}
