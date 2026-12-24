//! Seatbelt: the system is asked what the process may do. `sandbox_check` is in no header of Apple's; Chromium and `WebKit`
//! ask the same way.
#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int};

unsafe extern "C" {
    fn sandbox_check(pid: libc::pid_t, operation: *const c_char, filter: c_int, ...) -> c_int;
}

/// Asks about the operation as such, or about being in a sandbox at all.
const NO_FILTER: c_int = 0;
/// Asks about the path that follows.
const PATH: c_int = 1;

pub(super) fn end(pid: i32) {
    let said = std::process::Command::new("/bin/ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let command = String::from_utf8_lossy(&said.stdout);
    assert!(
        command.contains("--type=renderer"),
        "not a page's process: {command:?}"
    );
    // A file that this process reads.
    let file = std::fs::canonicalize(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let file = CString::new(file.into_os_string().into_encoded_bytes()).unwrap();
    // SAFETY: the texts end with a zero and outlive the calls; a filter by path takes one text more, the others nothing.
    let [is_in, no_file, no_network] = unsafe {
        let own = libc::getpid();
        let is_refused = |pid, operation: &std::ffi::CStr| {
            sandbox_check(pid, operation.as_ptr(), PATH, file.as_ptr()) != 0
        };
        assert!(!is_refused(own, c"file-read-data"), "the question is wrong");
        [
            sandbox_check(pid, std::ptr::null(), NO_FILTER) == 1,
            is_refused(pid, c"file-read-data"),
            sandbox_check(pid, c"network-outbound".as_ptr(), NO_FILTER) != 0,
        ]
    };
    assert!(is_in, "in no sandbox");
    assert!(no_file, "reads the user's files");
    assert!(no_network, "reaches the network");
    // SAFETY: a plain system call; the process is the engine's own, as just checked.
    let killed = unsafe { libc::kill(pid, libc::SIGKILL) };
    assert_eq!(killed, 0);
}
