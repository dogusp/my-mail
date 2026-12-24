//! FIFOs: whoever opens one for reading waits until somebody writes, and only then can it be opened for writing at once.
#![allow(unsafe_code)]

use std::ffi::CString;
use std::fs::OpenOptions;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

pub(super) fn make(path: &Path) {
    let _ = std::fs::remove_file(path);
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a valid NUL-terminated path for the duration of the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    let error = std::io::Error::last_os_error();
    assert_eq!(made, 0, "mkfifo {}: {error}", path.display());
}

pub(super) fn watch(path: &Path, opened: impl Fn(), is_over: &AtomicBool) {
    while !is_over.load(Ordering::SeqCst) {
        let mut options = OpenOptions::new();
        let options = options.write(true).custom_flags(libc::O_NONBLOCK);
        if let Ok(writer) = options.open(path) {
            opened();
            // The reader finds the end of the file.
            drop(writer);
        }
        thread::sleep(Duration::from_millis(2));
    }
}
