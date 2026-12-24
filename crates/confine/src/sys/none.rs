//! Every system without a file of its own: **there is no lock, so every start is refused** and nothing runs without one.

use std::fs::File;
use std::io;
use std::process::ExitStatus;

use super::{Ended, Files, Handles};
use crate::wire::Hello;
use crate::{Died, Refusal, Step};

const NO_LOCK: Refusal = Refusal {
    step: Step::System,
    code: 0,
};

pub(crate) fn ready() -> Result<(), Refusal> {
    Err(NO_LOCK)
}

pub(crate) fn fits(_: &File) -> io::Result<bool> {
    Ok(false)
}

pub(crate) fn reopen(_: &File) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

/// No secret is kept out of the swap space, and `Secret::is_locked` says so.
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
    Err(NO_LOCK)
}

pub(crate) fn lock(_: &Hello, _: &File) -> Result<Files, Refusal> {
    Err(NO_LOCK)
}
