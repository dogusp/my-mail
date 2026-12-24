//! What the tests ask of files that each system says in its own way.

use std::io;
use std::path::Path;

#[cfg_attr(unix, path = "test_files/unix.rs")]
#[cfg_attr(windows, path = "test_files/windows.rs")]
mod here;
#[cfg(windows)]
pub(crate) use here::held_for_a_moment;

/// The file or folder has this mode, for the user alone. On Windows it is there: its rights are tested where they are
/// set, in `my-mail-system`.
#[track_caller]
pub(crate) fn assert_mode(path: &Path, mode: u32) {
    here::assert_mode(path, mode);
}

/// The file cannot be changed.
pub(crate) fn is_read_only(permissions: &std::fs::Permissions) -> bool {
    here::is_read_only(permissions)
}

/// The system does not start the file as a program, or asks before it does.
#[track_caller]
pub(crate) fn assert_no_program(path: &Path) {
    here::assert_no_program(path);
}

/// Makes `link` lead to the file `target`. On Windows only an administrator or a developer may.
pub(crate) fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    here::link_file(target, link)
}

/// The same for a folder.
pub(crate) fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    here::link_folder(target, link)
}

/// Takes the link to a folder away.
pub(crate) fn remove_folder_link(link: &Path) -> io::Result<()> {
    here::remove_folder_link(link)
}
