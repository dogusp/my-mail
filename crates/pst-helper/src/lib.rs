//! Outlook's data files, read in a process of their own (ARCHITECTURE, "Outlook files" and "The helper without
//! rights").
//!
//! A file somebody got from somewhere is a stranger's, and the reader (`crates/pst`) has to follow it into every
//! corner. So it runs in the program `my-mail-pst`, which can do nothing but read the one file it was handed,
//! compute, and answer.
//!
//! **In my-mail** ([`PstFile`]): the file is opened here, for reading only, and handed over. [`PstFile`] asks for
//! the folders, for the messages of a folder, and for one message after the other, which it writes where the caller
//! wants it. **Nothing the program says is believed**: lengths, numbers, order and names are checked (`check.rs`),
//! and what makes no sense ends it. What it says that can be true and is not (a wrong date, another text) cannot be
//! told from a wrong file, and does as little harm.
//!
//! **A program that ends is not the end of the file.** When it dies, breaks a rule or takes too long at a message,
//! that message is named ([`Error::Stopped`]) and the next call goes on with a new one. Where it ended after other
//! work, the message is tried once more first: it may not have been the one to blame.
//!
//! **In the program** ([`run`]): the reader, behind a small set of questions (`protocol.rs`, `serve.rs`).

#[cfg_attr(not(feature = "fuzzing"), allow(unreachable_pub))] // `fuzzing` shows it.
mod check;
mod error;
mod host;
mod pace;
#[cfg_attr(not(feature = "fuzzing"), allow(unreachable_pub))] // `fuzzing` shows it.
mod protocol;
#[cfg_attr(not(feature = "fuzzing"), allow(unreachable_pub))] // `fuzzing` shows it.
mod serve;

pub use error::{Cause, Error, Lie};
pub use host::{Item, List, Message, Options, PstFile, Thing};
pub use serve::run;

/// Both sides of the channel, for `fuzz/` and the helper of the tests.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing {
    pub use crate::check::{Content, Listing, Survey, Task, Thing};
    pub use crate::protocol::{Answer, Entry, MOST_ENTRIES, NotRead, NotWritten, Request};
    pub use crate::serve::Reader;
}
