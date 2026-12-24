//! Modes, symbolic links and signals.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

pub(super) const NOT_ALLOWED: i32 = libc::EACCES;
pub(super) const READ_ONLY_DISK: i32 = libc::EROFS;
pub(super) const DISK_FULL: i32 = libc::ENOSPC;
pub(super) const QUOTA_FULL: i32 = libc::EDQUOT;

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// `folder` for a folder, `file` for a file.
fn one_of(path: &Path, folder: u32, file: u32) -> u32 {
    if path.is_dir() { folder } else { file }
}

fn set_mode(path: &Path, folder: u32, file: u32) {
    let mode = one_of(path, folder, file);
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

#[track_caller]
pub(super) fn assert_private(path: &Path) {
    let (mode, expected) = (mode(path), one_of(path, 0o700, 0o600));
    assert_eq!(mode, expected, "{mode:o} of {}", path.display());
}

#[track_caller]
pub(super) fn assert_open(path: &Path) {
    let (mode, expected) = (mode(path), one_of(path, 0o777, 0o666));
    assert_eq!(mode, expected, "{mode:o} of {}", path.display());
}

pub(super) fn open_up(path: &Path) {
    set_mode(path, 0o777, 0o666);
}

pub(super) fn forbid_writing(path: &Path) {
    set_mode(path, 0o500, 0o400);
}

pub(super) fn allow_writing(path: &Path) {
    set_mode(path, 0o700, 0o600);
}

pub(super) fn link_file(target: &Path, link: &Path) -> io::Result<()> {
    symlink(target, link)
}

pub(super) fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    symlink(target, link)
}

pub(super) fn remove_folder_link(link: &Path) -> io::Result<()> {
    fs::remove_file(link)
}

pub(super) fn folder_of_somebody_else() -> Option<PathBuf> {
    (!rustix::process::geteuid().is_root()).then(|| "/".into())
}

/// Killed, so that no core dump is left behind.
pub(super) fn die() -> ! {
    let own = rustix::process::getpid();
    rustix::process::kill_process(own, rustix::process::Signal::KILL).unwrap();
    unreachable!("the process was killed")
}
