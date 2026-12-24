//! The four calls of the Credential Manager, and all of this crate's `unsafe`.
//!
//! `CredReadW`, `CredWriteW`, `CredDeleteW`, `CredEnumerateW`
//! (<https://learn.microsoft.com/en-us/windows/win32/api/wincred/>).

#![allow(unsafe_code)]

use std::io;
use std::ptr;

use secrecy::zeroize::{Zeroize as _, Zeroizing};
use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
use windows_sys::Win32::Security::Credentials::{
    CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
    CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW,
};

use super::pieces::{Entries, MAX_ENTRY};

const _: () = assert!(CRED_MAX_CREDENTIAL_BLOB_SIZE as usize == MAX_ENTRY);

/// The longest label: Windows takes 512 units for the name of a user (`CRED_MAX_USERNAME_LENGTH`).
const MAX_LABEL: usize = 512;

/// The user's Credential Manager.
pub(super) struct Manager;

/// `text` as Windows takes it. A NUL inside would end it early, and so name another entry.
fn wide(text: &str) -> io::Result<Vec<u16>> {
    if text.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(text.encode_utf16().chain([0]).collect())
}

/// The last error, or `None` when it says that there is no such entry.
fn unless_missing() -> io::Result<()> {
    let error = io::Error::last_os_error();
    if error.raw_os_error() == i32::try_from(ERROR_NOT_FOUND).ok() {
        Ok(())
    } else {
        Err(error)
    }
}

impl Entries for Manager {
    type Error = io::Error;

    fn read(&self, name: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        let name = wide(name)?;
        let mut found: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `name` ends in a NUL and lives through the call; `found` is written only on success.
        if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut found) } == 0 {
            return unless_missing().map(|()| None);
        }
        // SAFETY: on success `found` is one valid credential that is ours until `CredFree`. Its blob is
        // `CredentialBlobSize` bytes in the same block, or null when it has none. Nobody else has the block, so it can be
        // wiped before it is given back, and nothing of it is used afterwards.
        unsafe {
            let credential = &*found;
            let size = credential.CredentialBlobSize as usize;
            let content = if credential.CredentialBlob.is_null() || size == 0 {
                Vec::new()
            } else {
                let blob = std::slice::from_raw_parts_mut(credential.CredentialBlob, size);
                let content = blob.to_vec();
                blob.zeroize();
                content
            };
            CredFree(found.cast());
            Ok(Some(Zeroizing::new(content)))
        }
    }

    fn write(&self, name: &str, label: &str, content: &[u8]) -> io::Result<()> {
        let mut name = wide(name)?;
        let mut label: Vec<u16> = label.encode_utf16().filter(|unit| *unit != 0).collect();
        label.truncate(MAX_LABEL);
        label.push(0);
        // Windows only reads it, but asks for a pointer that could be written through.
        let mut content = Zeroizing::new(content.to_vec());
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlobSize: u32::try_from(content.len())
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            CredentialBlob: content.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: label.as_mut_ptr(),
            ..CREDENTIALW::default()
        };
        // SAFETY: every pointer in `credential` is null or leads to a buffer above that lives through the call; the texts
        // end in a NUL, and the size is the blob's.
        if unsafe { CredWriteW(&raw const credential, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn delete(&self, name: &str) -> io::Result<()> {
        let name = wide(name)?;
        // SAFETY: `name` ends in a NUL and lives through the call.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            return unless_missing();
        }
        Ok(())
    }

    fn starting_with(&self, start: &str) -> io::Result<Vec<String>> {
        // A star counts at the end alone.
        let filter = wide(&format!("{start}*"))?;
        let mut count = 0;
        let mut found: *mut *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: `filter` ends in a NUL and lives through the call; `count` and `found` are written only on success.
        if unsafe { CredEnumerateW(filter.as_ptr(), 0, &raw mut count, &raw mut found) } == 0 {
            return unless_missing().map(|()| Vec::new());
        }
        let mut names = Vec::new();
        // SAFETY: on success `found` is an array of `count` pointers to valid credentials, all in one block that is ours
        // until `CredFree`. A target name ends in a NUL, so counting up to it stays inside, and it is copied before the
        // block goes. The blobs come along and are wiped, as in `read`.
        unsafe {
            for credential in std::slice::from_raw_parts(found, count as usize) {
                let credential = &**credential;
                if !credential.CredentialBlob.is_null() {
                    let size = credential.CredentialBlobSize as usize;
                    std::slice::from_raw_parts_mut(credential.CredentialBlob, size).zeroize();
                }
                if credential.Type != CRED_TYPE_GENERIC || credential.TargetName.is_null() {
                    continue;
                }
                let name = credential.TargetName;
                let mut length = 0;
                while *name.add(length) != 0 {
                    length += 1;
                }
                let name = std::slice::from_raw_parts(name, length);
                names.push(String::from_utf16_lossy(name));
            }
            CredFree(found.cast());
        }
        // Only what is certainly meant: these are deleted.
        names.retain(|name| name.starts_with(start));
        Ok(names)
    }
}
