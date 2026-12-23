//! What differs between the systems: opening a file so that nothing else than a file is opened, and storing a path
//! that need not be text.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use std::fs::{File, Metadata};
use std::io;
use std::path::{Component, Path};

#[cfg(unix)]
use unix as own;
#[cfg(windows)]
use windows as own;

pub(crate) use own::{from_units, name, units};

/// Opens a plain file for reading. The person chose it, so it may be a link.
///
/// # Errors
/// [`InvalidInput`](io::ErrorKind::InvalidInput) when it is something else than a file, and what the system says.
pub(crate) fn open_chosen(path: &Path) -> io::Result<(File, Metadata)> {
    plain(own::open(path, true)?)
}

/// Opens a file in a folder the person chose. Nothing on the way to it may be a link: the folder can come out of an
/// archive somebody sent, and a link in it can lead to anything on this computer.
///
/// # Errors
/// As [`open_chosen`]; a link is `InvalidInput`.
pub(crate) fn open_inside(root: &Path, inside: &Path) -> io::Result<(File, Metadata)> {
    let mut path = root.to_owned();
    for part in inside.components() {
        let Component::Normal(part) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        path.push(part);
        if std::fs::symlink_metadata(&path)?.is_symlink() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    plain(own::open(&path, false)?)
}

fn plain(file: File) -> io::Result<(File, Metadata)> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok((file, metadata))
}
