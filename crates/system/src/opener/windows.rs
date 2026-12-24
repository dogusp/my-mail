//! Windows' shell. It runs what a double click on the file, or a link anywhere else, would run.
#![allow(unsafe_code)] // Windows has no other way to its shell.

use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;

use url::Url;
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_NO_ASSOCIATION};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use super::OpenError;

pub(super) fn open_link(link: &Url) -> Result<(), OpenError> {
    open(link.as_str().encode_utf16().chain([0]).collect())
}

pub(super) fn open_file(path: &Path) -> Result<(), OpenError> {
    let path: Vec<u16> = path.as_os_str().encode_wide().collect();
    if path.contains(&0) {
        return Err(OpenError::Refused);
    }
    open(path.into_iter().chain([0]).collect())
}

/// On a thread of its own: extensions of the shell need COM as this thread, and no other, then has it.
fn open(what: Vec<u16>) -> Result<(), OpenError> {
    std::thread::Builder::new()
        .name("my-mail-open".to_owned())
        .spawn(move || execute(&what))
        .map_err(|_| OpenError::Refused)?
        .join()
        .unwrap_or(Err(OpenError::Refused))
}

/// `what` ends with a zero.
fn execute(what: &[u16]) -> Result<(), OpenError> {
    debug_assert_eq!(what.last(), Some(&0));
    // SAFETY: the thread is new and has no COM yet; what this starts is ended below when it succeeded.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let mut asked = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(size_of::<SHELLEXECUTEINFOW>()).unwrap_or(0),
        // Whole before this thread ends, and without a message of the shell's own: my-mail has its words for it.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(what.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..SHELLEXECUTEINFOW::default()
    };
    // SAFETY: the structure is whole, and both texts end with a zero and outlive the call.
    let done = unsafe { ShellExecuteExW(&raw mut asked) };
    if com.is_ok() {
        // SAFETY: once for the one above that succeeded, on the same thread.
        unsafe { CoUninitialize() };
    }
    done.map_err(|error| {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            OpenError::Dismissed
        } else if error.code() == ERROR_NO_ASSOCIATION.to_hresult() {
            OpenError::NoApplication
        } else {
            OpenError::Refused
        }
    })
}
