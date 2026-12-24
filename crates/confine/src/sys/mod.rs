//! What each system does its own way: making a process, locking it in, and telling how it ended.
//!
//! One file or folder for each system, all with the same functions:
//!
//! | Function | Called in | What it does |
//! | --- | --- | --- |
//! | `ready` | my-mail | says at once if this system has no way to lock a helper in |
//! | `fits` | my-mail | whether a file can be handed over: a plain file, open for reading only |
//! | `reopen` | my-mail | the same file, opened anew with a reading place of its own |
//! | `start`, `joined`, `Child` | my-mail | makes the process with its channel, ends it, and says how it ended |
//! | `page`, `keep`, `let_go` | both | the size of a page, and keeping some out of the swap space or not any more |
//! | `begin` | the helper | closes what it inherited and takes the channel, before anything is read |
//! | `lock` | the helper | takes its rights away, for good, and tries whether they are gone |
//!
//! On Linux and macOS the helper takes its rights away itself, so making the process is the same there (`child.rs`), and
//! so are the small parts of a lock (`unix.rs`). Windows sets most of it from outside, when the process is made. Any other
//! system refuses every start (`none.rs`).

use std::fs::File;
use std::io;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as system;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as system;

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod none;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
use none as system;

#[cfg(not(target_os = "windows"))]
mod child;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use child as process;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use system as process;
#[cfg(not(target_os = "windows"))]
use system::ended;

pub(crate) use process::{Child, FromHelper, ToHelper, joined, start};
pub(crate) use system::{begin, fits, keep, let_go, lock, page, ready, reopen};

/// A helper that runs, and the two ends of its channel.
pub(crate) struct Started {
    pub(crate) child: Child,
    pub(crate) input: ToHelper,
    pub(crate) output: FromHelper,
}

/// Why there is no process.
#[derive(Debug)]
pub(crate) enum NotStarted {
    /// The program is not there, or cannot be run.
    Io(io::Error),
    /// It could not be locked in.
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    // Elsewhere the helper says so itself.
    Refused(crate::Refusal),
}

impl From<io::Error> for NotStarted {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<crate::Refusal> for NotStarted {
    fn from(refusal: crate::Refusal) -> Self {
        Self::Refused(refusal)
    }
}

/// Whether the helper is kept from files and the network a second time, by the system's own access control. The
/// first time is the list of system calls: opening a file or a connection is not on it. (On Windows: the container is
/// the one, and the token that is allowed nothing the other. A helper has both there, or doesn't start. On macOS the first
/// is that no number for an open file or a connection is left, and the second one is the sandbox, which on its own would
/// still allow a connection.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Files {
    /// Files and network (Linux 6.7 and later, and Windows).
    Twice {
        /// The version of Landlock; 0 on Windows.
        version: u8,
    },
    /// Files, not the network (Linux 5.13 to 6.6, and macOS).
    Partly {
        /// The version of Landlock; 0 on macOS.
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
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "macos", target_os = "windows")),
        allow(dead_code)
    )]
    Exhausted,
    /// By the system, for a forbidden call.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    // Elsewhere such a call only fails.
    Forbidden,
}
