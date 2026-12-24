//! Attributes, the mark of the internet and Windows' links.

use std::fs::{self, Permissions};
use std::io;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::path::Path;

#[track_caller]
pub(super) fn assert_mode(path: &Path, _mode: u32) {
    assert!(path.exists());
}

pub(super) fn is_read_only(permissions: &Permissions) -> bool {
    permissions.readonly()
}

#[track_caller]
pub(super) fn assert_no_program(path: &Path) {
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    assert!(fs::read_to_string(mark).unwrap().contains("ZoneId=3"));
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
