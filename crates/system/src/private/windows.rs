//! Windows, which has no modes: a folder of my-mail's gets rights for the user and for the system itself, as `0700` leaves
//! a folder to the user and root, and hands them down to all that is made in it. What its parent gives to others is not
//! taken over. A file is as private as its folder.
#![allow(unsafe_code)] // Rights are bare pointers to Windows.

use std::collections::BTreeSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::Authorization::{
    GetSecurityInfo, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW,
};
use windows::core::{BOOL, HSTRING};

use super::Readers;
use crate::full_path::full_path;
use crate::rights::{Freed, Rights, text_of, this_user};

/// The administrators' group: Windows gives it what an administrator makes.
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// All rights for the user and the system, in a folder for what is in it as well; P: nothing comes from above.
fn of_the_user(is_folder: bool) -> io::Result<Rights> {
    let user = this_user()?;
    let handed_down = if is_folder { "OICI" } else { "" };
    Rights::new(&format!(
        "D:P(A;{handed_down};FA;;;{user})(A;{handed_down};FA;;;SY)"
    ))
}

pub(super) fn create_folder(folder: &Path, parents: bool) -> io::Result<()> {
    if parents {
        if folder.is_dir() {
            return Ok(());
        }
        if let Some(above) = folder
            .parent()
            .filter(|above| !above.as_os_str().is_empty())
        {
            create_folder(above, true)?;
        }
    }
    // A drive or a share cannot be made; the usual call has the usual error for that.
    if folder.parent().is_none() {
        return DirBuilder::new().create(folder);
    }
    let rights = of_the_user(true)?;
    let attributes = rights.attributes();
    let path = full_path(folder)?;
    // SAFETY: the path ends with a zero, and the attributes and the rights they name outlive the call, which copies them.
    let made = unsafe { CreateDirectoryW(&path, Some(&raw const attributes)) };
    match made.map_err(io::Error::from) {
        // Another one made it meanwhile.
        Err(error)
            if parents && error.kind() == io::ErrorKind::AlreadyExists && folder.is_dir() =>
        {
            Ok(())
        }
        made => made,
    }
}

pub(super) fn close_folder(folder: &Path) -> io::Result<()> {
    if !fs::metadata(folder)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    set_rights(&full_path(folder)?, true)
}

/// The list of who may do what in `rights`, which it points into.
fn list_of(rights: &Rights) -> io::Result<*const ACL> {
    let (mut present, mut by_default) = (BOOL::default(), BOOL::default());
    let mut list: *mut ACL = std::ptr::null_mut();
    // SAFETY: the rights are whole, and all three places outlive the call.
    unsafe {
        GetSecurityDescriptorDacl(
            rights.descriptor(),
            &raw mut present,
            &raw mut list,
            &raw mut by_default,
        )
    }?;
    // A list that is missing would let everybody in.
    if !present.as_bool() || list.is_null() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(list)
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

/// See [`is_the_users`](super::is_the_users).
pub(super) fn is_the_users(file: &File) -> io::Result<bool> {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the file is open, and both places outlive the call.
    unsafe {
        GetSecurityInfo(
            handle(file),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&raw mut owner),
            None,
            None,
            None,
            Some(&raw mut descriptor),
        )
    }
    .ok()?;
    let _freed = Freed(descriptor.0);
    if owner.is_invalid() {
        return Ok(false);
    }
    // SAFETY: it points into the descriptor, which is freed only after this.
    let owner = unsafe { text_of(owner) }?;
    Ok(owner == ADMINISTRATORS || owner == this_user()?)
}

/// Who may do what, in Windows' short form.
fn told(file: &File) -> io::Result<String> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the file is open, and the place outlives the call.
    unsafe {
        GetSecurityInfo(
            handle(file),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&raw mut descriptor),
        )
    }
    .ok()?;
    let _freed = Freed(descriptor.0);
    // SAFETY: Windows made it, and it is freed only after this.
    unsafe { crate::rights::told(descriptor) }
}

/// Whom a list in the short form names; `None` when an entry does anything but allow.
fn allowed(list: &str) -> Option<BTreeSet<&str>> {
    let (_, entries) = list.split_once('(')?;
    let entries = entries.strip_suffix(')')?.split(")(");
    entries
        .map(|entry| {
            let whom = entry.rsplit(';').next()?;
            entry.starts_with("A;").then_some(whom)
        })
        .collect()
}

/// `ask` again while the rights change under it: Windows asks how long a list is and then for the list, and when another
/// my-mail closes the same file in between, the room is too small.
fn settled<T>(ask: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut left = 20;
    loop {
        match ask() {
            Err(error)
                if left > 0
                    && error.raw_os_error() == Some(ERROR_INSUFFICIENT_BUFFER.0.cast_signed()) =>
            {
                left -= 1;
                std::thread::yield_now();
            }
            answer => return answer,
        }
    }
}

/// See [`is_closed`](super::is_closed).
pub(super) fn is_closed(file: &File) -> io::Result<bool> {
    let ours = of_the_user(true)?;
    // SAFETY: they are whole, and outlive the call.
    let ours = unsafe { crate::rights::told(ours.descriptor()) }?;
    let list = settled(|| told(file))?;
    // What comes from above changes with it, so a folder must take nothing from there.
    let keeps_its_own = list
        .split('(')
        .next()
        .is_some_and(|flags| flags.contains('P'));
    if file.metadata()?.is_dir() && !keeps_its_own {
        return Ok(false);
    }
    Ok(allowed(&list).is_some_and(|whom| allowed(&ours) == Some(whom)))
}

/// See [`close`](super::close).
pub(super) fn close(file: &File) -> io::Result<()> {
    // By its name: only then does Windows' documentation say for certain that what is in a folder changes with it.
    let (name, is_folder) = (name_of(file)?, file.metadata()?.is_dir());
    settled(|| set_rights(&name, is_folder))
}

/// The full name of an open file or folder, links on the way to it resolved.
fn name_of(file: &File) -> io::Result<HSTRING> {
    let mut name = vec![0; 512];
    loop {
        // SAFETY: the file is open, and the room outlives the call.
        let length =
            unsafe { GetFinalPathNameByHandleW(handle(file), &mut name, FILE_NAME_NORMALIZED) };
        match length as usize {
            0 => return Err(io::Error::last_os_error()),
            // Without the zero at its end; with it, when the room was too small.
            length if length < name.len() => return Ok(HSTRING::from_wide(&name[..length])),
            length => name.resize(length + 1, 0),
        }
    }
}

/// Gives the file or folder at `path` the user's rights, and none from above.
fn set_rights(path: &HSTRING, is_folder: bool) -> io::Result<()> {
    let rights = of_the_user(is_folder)?;
    let list = list_of(&rights)?;
    // SAFETY: the path ends with a zero, and the list is in the rights, which outlive the call.
    unsafe {
        SetNamedSecurityInfoW(
            path,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(list),
            None,
        )
    }
    .ok()?;
    Ok(())
}

/// The rights come from the folder; what the user saves elsewhere has those of the place they chose.
pub(super) fn open(path: &Path, options: &mut OpenOptions, _readers: Readers) -> io::Result<File> {
    options.open(path)
}

/// Nothing but a look whether it is there: a folder opened for reading cannot be flushed, and NTFS keeps a log of names.
pub(super) fn flush_folder(folder: &Path) -> io::Result<()> {
    fs::metadata(folder).map(drop)
}

pub(super) fn read_only(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt as _;

    use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    use super::*;

    fn opened(path: &Path) -> File {
        let mut options = OpenOptions::new();
        let options = options
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0);
        options.open(path).unwrap()
    }

    /// Lets everybody read `path`, as somebody could have chosen in its properties.
    fn open_up(path: &Path) {
        let mut icacls = std::process::Command::new("icacls");
        let done = icacls.arg(path).args(["/grant", "*S-1-1-0:(R)"]).output();
        assert!(done.unwrap().status.success());
        assert!(!is_closed(&opened(path)).unwrap());
    }

    #[test]
    fn others_are_kept_out() {
        let place = tempfile::tempdir().unwrap();
        let closed = |path: &Path| is_closed(&opened(path)).unwrap();
        let folder = place.path().join("a").join("b");
        create_folder(&folder, true).unwrap();
        assert!(closed(&place.path().join("a")) && closed(&folder));
        // One that was there before.
        let open = place.path().join("open");
        fs::create_dir(&open).unwrap();
        assert!(!closed(&open), "it takes from above");
        close_folder(&open).unwrap();
        assert!(closed(&open));
        assert!(close_folder(&place.path().join("none")).is_err());

        for made in [&folder, &open] {
            let file = made.join("file");
            fs::write(&file, "text").unwrap();
            assert!(close_folder(&file).is_err(), "no folder");
            assert!(closed(&file), "as its folder");
        }
    }

    #[test]
    fn what_was_opened_to_everybody_is_closed_again() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("folder");
        create_folder(&folder, true).unwrap();
        let file = folder.join("file");
        fs::write(&file, "text").unwrap();
        for path in [&folder, &file] {
            open_up(path);
            let opened = opened(path);
            close(&opened).unwrap();
            assert!(is_closed(&opened).unwrap());
        }
        assert_eq!(fs::read(&file).unwrap(), b"text");
        fs::write(&file, "still the user's").unwrap();
    }

    #[test]
    fn what_the_user_makes_is_theirs_and_windows_is_not() {
        let place = tempfile::tempdir().unwrap();
        assert!(is_the_users(&opened(place.path())).unwrap());
        let system = std::env::var_os("SystemRoot").unwrap();
        assert!(!is_the_users(&opened(Path::new(&system))).unwrap());
    }

    /// Longer than Windows takes without the mark: 248 characters for a folder, 260 for a file.
    #[test]
    fn a_long_path_is_made_closed_and_measured() {
        let place = tempfile::tempdir().unwrap();
        let folder = (0..4).fold(place.path().to_owned(), |path, _| {
            path.join("a".repeat(100))
        });
        create_folder(&folder, true).unwrap();
        close_folder(&folder).unwrap();
        fs::write(folder.join("file"), "text").unwrap();
        close(&opened(&folder.join("file"))).unwrap();
        assert!(crate::disk::room(&folder).is_some());
    }

    #[test]
    fn many_at_once_close_the_same() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("file");
        fs::write(&file, "text").unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let file = opened(&file);
                        close(&file).unwrap();
                        is_closed(&file).unwrap();
                    }
                });
            }
        });
    }

    #[test]
    fn only_a_list_that_allows_is_read() {
        let of = |list| allowed(list).map(Vec::from_iter);
        assert_eq!(
            of("D:P(A;OICI;FA;;;S-1-5-21-7)(A;OICI;FA;;;SY)"),
            Some(vec!["S-1-5-21-7", "SY"])
        );
        assert_eq!(of("D:AI(A;ID;FA;;;SY)(D;;FA;;;WD)"), None);
        assert_eq!(of("D:NO_ACCESS_CONTROL"), None);
        assert_eq!(of("D:P"), None);
    }
}
