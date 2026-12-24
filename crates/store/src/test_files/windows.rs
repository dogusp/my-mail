//! Lists of rights, the read-only attribute and Windows' links.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{OpenOptionsExt as _, symlink_dir, symlink_file};
use std::path::{Path, PathBuf};

/// `ERROR_ACCESS_DENIED`.
pub(super) const NOT_ALLOWED: i32 = 5;
/// `ERROR_WRITE_PROTECT`.
pub(super) const READ_ONLY_DISK: i32 = 19;
/// `ERROR_DISK_FULL`.
pub(super) const DISK_FULL: i32 = 112;
/// `ERROR_DISK_QUOTA_EXCEEDED`.
pub(super) const QUOTA_FULL: i32 = 1295;

/// Without it no folder is opened (`FILE_FLAG_BACKUP_SEMANTICS`).
const OPEN_FOLDER: u32 = 0x0200_0000;

fn opened(path: &Path) -> File {
    let mut options = OpenOptions::new();
    let options = options.read(true).custom_flags(OPEN_FOLDER);
    options.open(path).unwrap()
}

#[track_caller]
pub(super) fn assert_private(path: &Path) {
    let is_closed = my_mail_system::private::is_closed(&opened(path)).unwrap();
    assert!(is_closed, "others may read {}", path.display());
}

#[track_caller]
pub(super) fn assert_open(path: &Path) {
    let is_closed = my_mail_system::private::is_closed(&opened(path)).unwrap();
    assert!(!is_closed, "{} was closed", path.display());
}

/// By everybody's own number, as their name is in the system's language.
pub(super) fn open_up(path: &Path) {
    let mut icacls = std::process::Command::new("icacls");
    let done = icacls.arg(path).args(["/grant", "*S-1-1-0:(M)"]).output();
    assert!(done.unwrap().status.success());
    assert_open(path);
}

fn set_read_only(path: &Path, is_read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(is_read_only);
    fs::set_permissions(path, permissions).unwrap();
}

pub(super) fn forbid_writing(path: &Path) {
    set_read_only(path, true);
}

pub(super) fn allow_writing(path: &Path) {
    set_read_only(path, false);
}

pub(super) fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    symlink_file(target, link)
}

pub(super) fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    symlink_dir(target, link)
}

pub(super) fn remove_folder_link(link: &Path) -> io::Result<()> {
    fs::remove_dir(link)
}

/// Windows' own folder belongs to its installer, whoever the user is.
pub(super) fn folder_of_somebody_else() -> Option<PathBuf> {
    std::env::var_os("SystemRoot").map(PathBuf::from)
}

pub(super) fn die() -> ! {
    std::process::abort()
}
