//! Who may do what, on Windows: the user's identifier, and rights written in Windows' own short form (SDDL).
#![allow(unsafe_code)] // Rights and identifiers are bare pointers to Windows.

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

/// A set of rights, for what is made.
pub(crate) struct Rights(Freed);

impl Rights {
    pub(crate) fn new(text: &str) -> io::Result<Self> {
        let mut made = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the text ends with a zero, and both outlive the call.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(text),
                SDDL_REVISION_1,
                &raw mut made,
                None,
            )
        }?;
        Ok(Self(Freed(made.0)))
    }

    pub(crate) fn descriptor(&self) -> PSECURITY_DESCRIPTOR {
        PSECURITY_DESCRIPTOR(self.0.0)
    }

    /// For the calls that make something. They point into `self`, which must outlive their use.
    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}

/// Something Windows made that is freed with `LocalFree`.
pub(crate) struct Freed(pub(crate) *mut c_void);

impl Drop for Freed {
    fn drop(&mut self) {
        // SAFETY: Windows made it with `LocalAlloc`, as the calls that gave it say, and nothing else frees it.
        unsafe { LocalFree(Some(HLOCAL(self.0))) };
    }
}

/// A security identifier as text.
///
/// # Safety
///
/// `sid` must point to one.
pub(crate) unsafe fn text_of(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller's word for `sid`; the pointer outlives the call.
    unsafe { ConvertSidToStringSidW(sid, &raw mut text) }?;
    let _freed = Freed(text.0.cast());
    // SAFETY: Windows gave a text that ends with a zero, freed only after this.
    unsafe { text.to_string() }.map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Who may do what by `descriptor`, in the short form.
///
/// # Safety
///
/// `descriptor` must be whole.
pub(crate) unsafe fn told(descriptor: PSECURITY_DESCRIPTOR) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller's word for the descriptor; the place outlives the call.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &raw mut text,
            None,
        )
    }?;
    let _freed = Freed(text.0.cast());
    // SAFETY: Windows gave a text that ends with a zero, freed only after this.
    unsafe { text.to_string() }.map_err(|_| io::ErrorKind::InvalidData.into())
}

/// The user this process runs for.
pub(crate) fn this_user() -> io::Result<String> {
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            // SAFETY: it was opened below and is closed only here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let mut token = HANDLE::default();
    // SAFETY: the process's own handle needs no closing, and the new one's place outlives the call.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) }?;
    let token = Token(token);
    let mut length = 0;
    // SAFETY: with no room it only says how much it needs, which is the error it gives.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &raw mut length) };
    // In numbers of eight bytes, so that the structure at its start is aligned.
    let mut room = vec![0_u64; (length as usize).div_ceil(8)];
    if (length as usize) < size_of::<TOKEN_USER>() {
        return Err(io::Error::last_os_error());
    }
    let start = room.as_mut_ptr().cast::<c_void>();
    // SAFETY: the room is as large as Windows said.
    unsafe { GetTokenInformation(token.0, TokenUser, Some(start), length, &raw mut length) }?;
    // SAFETY: the call succeeded, so the structure is at the start of the room, which is large enough and aligned. The
    // identifier it points to is in the room as well.
    unsafe { text_of((*start.cast::<TOKEN_USER>()).User.Sid) }
}
