//! The process of the engine that reads a message: that it is locked in, and its end.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod here;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod here;
#[cfg(windows)]
#[path = "windows.rs"]
mod here;

/// Checks that `pid` is a page's process in the engine's sandbox, as the system tells it, and ends it.
pub(crate) fn end(pid: &str) {
    here::end(pid.parse().expect("the number of a process"));
}
