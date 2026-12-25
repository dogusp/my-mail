//! A name that is given only when it is free, on Linux and macOS.

use std::fs;
use std::io;
use std::path::Path;

use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // The disk, or an old kernel, does not know the wish.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => look_first(from, to),
        renamed => Ok(renamed?),
    }
}

fn look_first(from: &Path, to: &Path) -> io::Result<()> {
    // A link that leads nowhere has the name too.
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_it_takes_two_steps_a_name_that_is_taken_is_left_alone_too() {
        let place = tempfile::tempdir().unwrap();
        let at = |name: &str| place.path().join(name);
        let (new, old, nowhere) = (at("new"), at("old"), at("nowhere"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        std::os::unix::fs::symlink(at("gone"), &nowhere).unwrap();
        for taken in [&old, &nowhere] {
            for refused in [look_first(&new, taken), rename(&new, taken)] {
                assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            }
        }
        assert_eq!(fs::read(&old).unwrap(), b"old");
        look_first(&new, &at("free")).unwrap();
        assert_eq!(fs::read(at("free")).unwrap(), b"new");
        assert!(!new.exists());
    }
}
