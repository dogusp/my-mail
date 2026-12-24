//! Windows, which has no modes: a folder of my-mail's gets rights for the user and for the system itself, as `0700` leaves
//! a folder to the user and root, and hands them down to all that is made in it. What its parent gives to others is not
//! taken over. A file is as private as its folder.
#![allow(unsafe_code)] // Rights are bare pointers to Windows.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::path::Path;

use windows::Win32::Security::Authorization::{SE_FILE_OBJECT, SetNamedSecurityInfoW};
use windows::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
};
use windows::Win32::Storage::FileSystem::CreateDirectoryW;
use windows::core::{BOOL, HSTRING};

use super::Readers;
use crate::rights::{Rights, this_user};

/// All rights, for what is in it as well, for the user and the system; P: nothing comes from above.
fn of_the_user() -> io::Result<Rights> {
    let user = this_user()?;
    Rights::new(&format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)"))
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
    let rights = of_the_user()?;
    let attributes = rights.attributes();
    // The full form, so that the length of a path has no limit.
    let path = HSTRING::from(std::path::absolute(folder)?.as_path());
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
    let rights = of_the_user()?;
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
    let path = HSTRING::from(std::path::absolute(folder)?.as_path());
    // SAFETY: the path ends with a zero, and the list is in the rights, which outlive the call.
    unsafe {
        SetNamedSecurityInfoW(
            &path,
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
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::PSECURITY_DESCRIPTOR;
    use windows::core::PWSTR;

    use super::*;
    use crate::rights::Freed;

    /// Whom the list of `path` names, one text for each entry, and whether it takes from above.
    fn list(path: &Path) -> (bool, Vec<String>) {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let mut text = PWSTR::null();
        // SAFETY: the path ends with a zero, all places outlive the calls, and Windows made what the second one reads.
        unsafe {
            GetNamedSecurityInfoW(
                &HSTRING::from(path),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                &raw mut descriptor,
            )
            .ok()
            .unwrap();
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &raw mut text,
                None,
            )
            .unwrap();
        }
        let _freed = (Freed(descriptor.0), Freed(text.0.cast()));
        // SAFETY: a text that ends with a zero, freed only after this.
        let text = unsafe { text.to_string() }.unwrap();
        let (flags, entries) = text.split_once('(').unwrap();
        let entries = entries.trim_end_matches(')').split(")(");
        (
            flags.contains('P'),
            entries
                .map(|entry| entry.rsplit(';').next().unwrap().to_owned())
                .collect(),
        )
    }

    #[test]
    fn others_are_kept_out() {
        let place = tempfile::tempdir().unwrap();
        let user = this_user().unwrap();
        let only_ours = |path: &Path| {
            let (_, names) = list(path);
            assert!(names.contains(&user), "{names:?}");
            assert!(
                names.iter().all(|name| *name == user || name == "SY"),
                "{names:?}"
            );
        };
        let folder = place.path().join("a").join("b");
        create_folder(&folder, true).unwrap();
        for made in [&place.path().join("a"), &folder] {
            assert!(list(made).0, "nothing comes from above");
            only_ours(made);
        }
        // One that was there before.
        let open = place.path().join("open");
        fs::create_dir(&open).unwrap();
        close_folder(&open).unwrap();
        only_ours(&open);
        assert!(list(&open).0, "nothing comes from above");
        assert!(close_folder(&place.path().join("none")).is_err());

        for made in [&folder, &open] {
            let file = made.join("file");
            fs::write(&file, "text").unwrap();
            assert!(close_folder(&file).is_err(), "no folder");
            only_ours(&file);
        }
    }
}
