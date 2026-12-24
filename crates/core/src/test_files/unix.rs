//! Modes and symbolic links.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;

fn mode(permissions: &Permissions) -> u32 {
    permissions.mode() & 0o777
}

#[track_caller]
pub(super) fn assert_mode(path: &Path, expected: u32) {
    assert_eq!(mode(&fs::metadata(path).unwrap().permissions()), expected);
}

pub(super) fn is_read_only(permissions: &Permissions) -> bool {
    mode(permissions) == 0o400
}

#[track_caller]
pub(super) fn assert_no_program(path: &Path) {
    assert_eq!(mode(&fs::metadata(path).unwrap().permissions()) & 0o111, 0);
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
