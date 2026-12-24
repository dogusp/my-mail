//! What differs between the systems about files: who else may read them, links in their place, flushing a directory,
//! and the room on a disk. One file for each kind of system, all with the same functions; everything else of the store
//! is the same everywhere. ARCHITECTURE §6 says what each keeps.
//!
//! Replacing a file is not here: [`my_mail_system::replace`] puts the new one in the place of the old in one step on
//! every system. Nor is a lock against a second my-mail: two may open the database (SQLite keeps them apart), and that only
//! one runs is for the app to see to.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{
    create_directory, create_new, flush_directory, is_link, is_own, open, open_beside,
    open_directory, open_or_create, tighten,
};
#[cfg(windows)]
pub(crate) use windows::{
    create_directory, create_new, flush_directory, is_link, is_own, open, open_beside,
    open_directory, open_or_create, tighten,
};

use std::path::Path;

/// The bytes this user can still write to the disk `directory` is on; `None` when that cannot be found out.
#[must_use]
pub fn room(directory: &Path) -> Option<u64> {
    #[cfg(unix)]
    use unix as own;
    #[cfg(windows)]
    use windows as own;
    own::room(directory)
}
