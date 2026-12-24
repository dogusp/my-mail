//! The room on a disk.
#![allow(unsafe_code)] // Windows says it only through a place in memory.

use std::path::Path;

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::HSTRING;

/// The bytes this user can still write to the disk `folder` is on; `None` when there is no such folder, or Windows doesn't
/// say.
#[must_use]
pub fn room(folder: &Path) -> Option<u64> {
    let mut room = 0;
    let path = HSTRING::from(std::path::absolute(folder).ok()?.as_path());
    // SAFETY: the path ends with a zero, and the place outlives the call.
    unsafe { GetDiskFreeSpaceExW(&path, Some(&raw mut room), None, None) }.ok()?;
    Some(room)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_is_that_of_a_folder_that_is_there() {
        let place = tempfile::tempdir().unwrap();
        assert!(room(place.path()).is_some_and(|bytes| bytes > 0));
        assert_eq!(room(&place.path().join("nowhere")), None);
    }
}
