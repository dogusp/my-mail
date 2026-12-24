//! Plain files with a batch oplock: Windows keeps whoever opens such a file waiting, tells the holder, and lets them go on
//! when the holder has closed it. Asking for a file's attributes alone is not opening it.
#![allow(unsafe_code)]

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_OPLOCK_NOT_GRANTED, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Ioctl::FSCTL_REQUEST_BATCH_OPLOCK;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

pub(super) fn make(path: &Path) {
    std::fs::write(path, b"").unwrap();
}

pub(super) fn watch(path: &Path, opened: impl Fn(), is_over: &AtomicBool) {
    while !is_over.load(Ordering::SeqCst) {
        let mut options = OpenOptions::new();
        let options = options.read(true).custom_flags(FILE_FLAG_OVERLAPPED.0);
        let file = options.open(path).unwrap();
        let handle = HANDLE(file.as_raw_handle());
        // SAFETY: a plain system call.
        let event = unsafe { CreateEventW(None, true, false, None) }.unwrap();
        let mut request = OVERLAPPED {
            hEvent: event,
            ..OVERLAPPED::default()
        };
        // SAFETY: `file` is open, and `request` stays where it is until `GetOverlappedResult` says that it is over.
        let answer = unsafe {
            DeviceIoControl(
                handle,
                FSCTL_REQUEST_BATCH_OPLOCK,
                None,
                0,
                None,
                0,
                None,
                Some(&raw mut request),
            )
        };
        let code = answer.expect_err("it ends when somebody comes").code();
        if code == ERROR_IO_PENDING.to_hresult() {
            // SAFETY: both handles are open, and `request` is the one above; it is over after the last call.
            let is_told = unsafe {
                while WaitForSingleObject(event, 10) != WAIT_OBJECT_0 {
                    if is_over.load(Ordering::SeqCst) {
                        let _ = CancelIoEx(handle, Some(&raw const request));
                        break;
                    }
                }
                let mut length = 0;
                GetOverlappedResult(handle, &raw const request, &raw mut length, true).is_ok()
            };
            if is_told {
                opened();
            }
        } else {
            // Somebody has it open already.
            assert_eq!(code, ERROR_OPLOCK_NOT_GRANTED.to_hresult());
            opened();
            thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: ours, and nothing waits for it any more.
        unsafe { CloseHandle(event) }.unwrap();
    }
}
