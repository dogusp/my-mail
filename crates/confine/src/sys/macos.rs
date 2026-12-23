//! macOS, and every system without a file of its own: **not written yet.** Every start is refused, so nothing runs
//! without a lock.
//!
//! What belongs here (ports.md, P1 and P4), none of it tried: the App Sandbox entitlement on the helper, if a program
//! signed ad hoc may have it; otherwise `sandbox_init` in `lock`. Limits on memory (`RLIMIT_AS` is not enforced
//! there), on files and processes, and the watch for the end of my-mail by `kqueue`.

use std::fs::File;
use std::io;
use std::path::Path;
use std::process::ExitStatus;

use super::{Ended, Files, Handles};
use crate::wire::Hello;
use crate::{Died, Refusal, Step};

const NOT_YET: Refusal = Refusal {
    step: Step::System,
    code: 0,
};

pub(crate) fn ready() -> Result<(), Refusal> {
    Err(NOT_YET)
}

pub(crate) fn folder() -> &'static Path {
    Path::new("/")
}

pub(crate) fn fits(_: &File) -> io::Result<bool> {
    Ok(false)
}

pub(crate) fn reopen(_: &File) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Not written yet either: no secret is kept out of the swap space, and `Secret::is_locked` says so.
pub(crate) fn keep(_: &[u8]) -> bool {
    false
}

pub(crate) fn let_go(_: &[u8]) {}

pub(crate) fn page() -> usize {
    4096
}

pub(crate) fn ended(status: ExitStatus) -> Ended {
    Ended::So(Died::Code(status.code().unwrap_or(-1)))
}

pub(crate) fn begin() -> Result<Handles, Refusal> {
    Err(NOT_YET)
}

pub(crate) fn lock(_: &Hello, _: &File) -> Result<Files, Refusal> {
    Err(NOT_YET)
}
