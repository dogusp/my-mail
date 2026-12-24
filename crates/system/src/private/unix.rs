//! Linux and macOS: modes.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use super::Readers;

pub(super) fn create_folder(folder: &Path, parents: bool) -> io::Result<()> {
    DirBuilder::new()
        .recursive(parents)
        .mode(0o700)
        .create(folder)
}

pub(super) fn close_folder(folder: &Path) -> io::Result<()> {
    fs::set_permissions(folder, Permissions::from_mode(0o700))
}

pub(super) fn open(path: &Path, options: &mut OpenOptions, readers: Readers) -> io::Result<File> {
    options
        .mode(match readers {
            Readers::User => 0o600,
            // Less what the user's umask takes away.
            Readers::AsUsual => 0o666,
        })
        .open(path)
}

pub(super) fn flush_folder(folder: &Path) -> io::Result<()> {
    File::open(folder)?.sync_all()
}

pub(super) fn read_only(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(0o400))
}
