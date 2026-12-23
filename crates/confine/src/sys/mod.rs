//! What each system does its own way: locking a process in, and telling how one ended.
//!
//! One file for each system, all with the same functions:
//!
//! | Function | Called in | What it does |
//! | --- | --- | --- |
//! | `ready` | my-mail | says at once if this system has no way to lock a helper in |
//! | `fits` | my-mail | whether a file can be handed over: a plain file, open for reading only |
//! | `reopen` | my-mail | the same file, opened anew with a reading place of its own |
//! | `folder` | my-mail | the folder a helper runs in, one that always exists |
//! | `ended` | my-mail | how a helper ended |
//! | `page`, `keep`, `let_go` | both | the size of a page, and keeping some out of the swap space or not any more |
//! | `begin` | the helper | closes what it inherited and takes the channel, before anything is read |
//! | `lock` | the helper | takes its rights away, for good |
//!
//! Windows sets most of this from outside, when the process is made (an `AppContainer`, a job object). `ready` and
//! the starting in `host/process.rs` are the places for it.

use std::fs::File;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{begin, ended, fits, folder, keep, let_go, lock, page, ready, reopen};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub(crate) use windows::{begin, ended, fits, folder, keep, let_go, lock, page, ready, reopen};

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod macos;
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub(crate) use macos::{begin, ended, fits, folder, keep, let_go, lock, page, ready, reopen};

/// Whether the helper is kept from files and the network a second time, by the system's own access control. The
/// first time is the list of system calls: opening a file or a connection is not on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Files {
    /// Files and network (Linux 6.7 and later).
    Twice {
        /// The version of Landlock.
        version: u8,
    },
    /// Files, not the network (Linux 5.13 to 6.6).
    Partly {
        /// The version of Landlock.
        version: u8,
    },
    /// No: this kernel has no Landlock, or it is switched off. The list of system calls stands alone.
    Once,
}

/// What a helper was given when it was started.
pub(crate) struct Handles {
    /// From my-mail.
    pub(crate) input: File,
    /// To my-mail.
    pub(crate) output: File,
    /// The file that was handed over, or nothing of use.
    pub(crate) file: File,
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// In this way.
    So(crate::Died),
    /// By the system, for its processor time.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // No other system says so yet.
    Exhausted,
    /// By the system, for a forbidden call.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // No other system says so yet.
    Forbidden,
}
