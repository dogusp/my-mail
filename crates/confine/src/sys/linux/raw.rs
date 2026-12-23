//! The system calls that have no safe function anywhere.
#![allow(unsafe_code)]

use std::io;

/// Closes every file, socket and pipe from number `first` on.
///
/// Only [`begin`](super::begin) calls it, as the first thing of the process and before it has opened anything:
/// what is closed was left open by my-mail or by a library in it, and nothing here knows its number.
pub(super) fn close_from(first: u32) -> io::Result<()> {
    // SAFETY: the call takes three numbers and touches no memory. No value in this process owns one of the
    // numbers from `first` on: the standard handles are below, and `helper::run` asks its caller to have
    // nothing open. (The system call and not glibc's function: glibc has one only since 2.34.)
    let result = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            libc::c_long::from(first),
            libc::c_long::from(u32::MAX),
            0 as libc::c_long,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Keeps these pages out of the swap space, if the system allows it. They have to be whole.
pub(crate) fn keep(pages: &[u8]) -> bool {
    // SAFETY: the range is that of a slice, so it is mapped. The call reads and changes nothing in it.
    unsafe { rustix::mm::mlock(pages.as_ptr().cast_mut().cast(), pages.len()) }.is_ok()
}

/// The opposite of [`keep`], for the same pages.
pub(crate) fn let_go(pages: &[u8]) {
    // SAFETY: as above. It fails only for memory that is not mapped, and changes nothing then.
    let _ = unsafe { rustix::mm::munlock(pages.as_ptr().cast_mut().cast(), pages.len()) };
}

/// Ends the process at once, from any thread. Nothing registered for the end of the program runs, because the
/// main thread may be in the middle of anything.
pub(super) fn leave() -> ! {
    // SAFETY: takes a number and does not return. Nothing in memory is used after it.
    unsafe { libc::_exit(0) }
}
