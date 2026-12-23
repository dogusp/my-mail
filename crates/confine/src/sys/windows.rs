//! Windows: **not written yet.** Every start is refused, so nothing runs without a lock.
//!
//! What belongs here (ports.md, P1 and P3), none of it tried: `begin` and `lock` have little to do, because Windows
//! takes the rights away from outside, when the process is made. That is an `AppContainer` without capabilities (no
//! network, no files of the user), a job object (memory, one process, ended with my-mail), a list of the handles
//! that are inherited, no Win32k calls and no dynamic code. It needs `unsafe` calls through `windows-sys`.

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
    Path::new("C:\\")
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
