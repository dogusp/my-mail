//! What the tests ask of files that each system says in its own way. The integration tests have it through `tests/common`.

// Not every test program needs all of it.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use std::io;
use std::path::{Path, PathBuf};

#[cfg_attr(unix, path = "test_files/unix.rs")]
#[cfg_attr(windows, path = "test_files/windows.rs")]
mod here;

/// The system's own numbers for: not allowed, a disk that is read-only, a full disk and a full quota; and the variant of
/// `StoreError` each becomes.
pub const REFUSALS: [(i32, &str); 4] = [
    (here::NOT_ALLOWED, "ReadOnly"),
    (here::READ_ONLY_DISK, "ReadOnly"),
    (here::DISK_FULL, "DiskFull"),
    (here::QUOTA_FULL, "DiskFull"),
];

/// Only the user has any right to the file or folder.
#[track_caller]
pub fn assert_private(path: &Path) {
    here::assert_private(path);
}

/// It is as [`open_up`] left it.
#[track_caller]
pub fn assert_open(path: &Path) {
    here::assert_open(path);
}

/// Lets everybody read and write a file or folder.
pub fn open_up(path: &Path) {
    here::open_up(path);
}

/// Lets nobody write to a file, or make anything in a folder. See [`can_forbid`].
pub fn forbid_writing(path: &Path) {
    here::forbid_writing(path);
}

/// The other way round.
pub fn allow_writing(path: &Path) {
    here::allow_writing(path);
}

/// Whether [`forbid_writing`] still holds for it.
pub fn is_forbidden(path: &Path) -> bool {
    std::fs::metadata(path).unwrap().permissions().readonly()
}

/// Whether [`forbid_writing`] keeps this process out of `path`: not root, and on Windows not out of a folder. Tests that
/// need it end here otherwise.
pub fn can_forbid(path: &Path) -> bool {
    forbid_writing(path);
    let refused = if path.is_dir() {
        std::fs::write(path.join("probe"), b"").is_err()
    } else {
        std::fs::OpenOptions::new().write(true).open(path).is_err()
    };
    allow_writing(path);
    if !refused {
        std::fs::remove_file(path.join("probe")).ok();
        eprintln!("nothing can be made read-only here; the case cannot be made");
    }
    refused
}

/// Makes `link` lead to the file `target`. On Windows only an administrator or a developer may.
pub fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    here::link_file(target, link)
}

/// The same for a folder.
pub fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    here::link_folder(target, link)
}

/// Takes the link to a folder away.
pub fn remove_folder_link(link: &Path) -> io::Result<()> {
    here::remove_folder_link(link)
}

/// A folder that is there and not this user's; none when everything is.
pub fn folder_of_somebody_else() -> Option<PathBuf> {
    here::folder_of_somebody_else()
}

/// Ends this process at once, as the system does: nothing is cleaned up.
pub fn die() -> ! {
    here::die()
}
