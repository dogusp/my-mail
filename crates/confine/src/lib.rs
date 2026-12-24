//! A helper process without rights, for work on bytes that a stranger sent: encryption and Outlook's files
//! (ARCHITECTURE, "The helper without rights").
//!
//! The helper is a small program of its own. It has no network, opens no file, starts no process, has a limit on
//! its memory, and is ended when it takes too long. All it can do is read what it is given, compute, and answer.
//! If there is a fault in a parser or in a C library, that is all an attacker gets.
//!
//! **In my-mail** ([`Helper`]): [`Helper::start`] starts a [`Program`] under [`Limits`], [`Helper::job`] gives it
//! one job, and [`Job::next`] hands over the answers one by one, content streamed in both directions. Whatever
//! the helper does, the caller gets an [`Error`] in time: it never waits for good, and no process stays behind.
//! What the helper says is not trusted: sizes, order and form are checked, and an answer is only as true as the
//! helper is honest.
//!
//! **In the helper** ([`helper::run`]): the process locks itself in before it reads a word of a request, and only
//! then is the program's own code ([`helper::Serve`]) called.
//!
//! **It fails closed.** Where a system cannot lock the helper in, nothing is done, and [`Error::NotConfined`]
//! says what is missing. Linux, macOS and Windows have their locks; on any other system every start is refused.
//! What each system does **not** promise stands at the top of its file (`sys/linux/mod.rs`, `sys/macos/mod.rs`,
//! `sys/windows/mod.rs`).
//!
//! Nothing secret is in the arguments, in the environment or in the log: requests travel through a pipe, the
//! environment is empty, and no type here shows content in its `Debug` output.

mod error;
pub mod helper;
mod host;
mod limits;
mod secret;
mod sys;
mod wire;

pub use error::{Died, Error, Lie, Place, Refusal, Source, Step};
pub use host::{Event, Helper, Job, Program};
pub use limits::Limits;
pub use secret::Secret;
pub use sys::Files;
pub use wire::Confinement;

/// Both readers of the channel without a process, for `fuzz/`.
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing {
    pub use crate::helper::fuzzing::serve;
    pub use crate::host::fuzzing::{Outcome, listen};
}
