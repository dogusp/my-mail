//! Old mail in files, for bringing it into an account (ARCHITECTURE, "Bringing mail in").
//!
//! Whatever the files are, the import sees one kind of thing, a [`Source`]:
//!
//! | Files | What is special |
//! |---|---|
//! | `.mbox` | one file, one folder |
//! | `.eml` | one file, one message |
//! | Thunderbird | a folder `X.sbd` beside a file `X`; messages that were deleted and are still there are left out |
//! | Google Takeout | one file for everything; its folders are the labels in each message |
//! | Apple Mail | a folder `X.mbox` with a file `mbox` in it |
//! | `.ics`, `.vcf` | calendars and contacts ([`items`]) |
//! | Outlook (`.pst`) | read by a process of its own (`crates/pst-helper`) |
//!
//! 1. [`Source::open`] says whether my-mail knows the files.
//! 2. The first look ([`Source::look`]) goes through all of it once and hands over the folders and the messages as
//!    it finds them ([`Found`]); an [`Overview`] adds them up. Nothing of it is kept here, however much it is: the
//!    caller stores the [`Key`] of each message.
//! 3. The look ends with an [`Ended`]: the [`Record`] and the [`Losses`], one not without the other. The record is
//!    stored with the messages. After a restart, [`Source::resume`] goes on with it, and says when a file
//!    is not the one any more that was looked at.
//!    Calendars and contacts come out of the same look, as [`Found::Shelf`] and [`Found::Items`]; [`Source::read_item`] reads one.
//! 4. [`Source::read`] writes one message as it is to be sent, and says when it is from, and what is missing.
//!
//! **Nothing is ever written into the source**: every file is opened for reading only.
//!
//! **The files are a stranger's.** A link inside a folder is not followed, a name is only shown and never becomes a
//! path, two folders whose names look the same get a number, and every number and size has a limit. What is left out
//! is counted and named ([`LeftOut`]).
//!
//! **Nothing vanishes untold.** What a source sees and what becomes of it are counted apart, and compared at the end
//! ([`Account`]). What no source can see is not told: a message whose first line is destroyed in an mbox file is a part of
//! the one before it, and a file that ends early between two lines looks like a shorter one.
//!
//! **Gmail's own labels are in the language of the account**, and only some of them are known. Where my-mail is not
//! certain which label is deleted mail, it asks ([`Question`]); the answers go into [`Options::labels`], and the look is
//! taken again.
//!
//! No type here shows a name, an address or a path in its `Debug` output.

mod account;
mod archive;
mod damage;
mod error;
mod found;
mod header;
pub mod items;
#[cfg_attr(not(feature = "test-helpers"), allow(unreachable_pub))] // `fuzzing` shows it.
mod labels;
mod outlook;
mod record;
mod shelves;
mod source;
mod system;
mod tree;
#[cfg_attr(not(feature = "test-helpers"), allow(unreachable_pub))] // `fuzzing` shows it.
mod window;

pub use error::{OpenError, ReadError};
pub use found::{
    Account, Aside, AskedLabel, Ended, Entry, Folder, FolderId, Found, Given, GivenItem, Key,
    Labels, LeftOut, Loss, Losses, Means, Message, Overview, ParseKeyError, Question, Role,
    ShelfFound, State, Step, Sum, What, Why,
};
pub use my_mail_pst::LossKind;
pub use record::{Note, Record, Sign};
pub use shelves::ItemNow;
pub use source::{Kind, Look, Options, Source};

/// For the fuzz targets (`fuzz/`).
#[cfg(feature = "test-helpers")]
#[doc(hidden)]
pub mod fuzzing {
    pub use crate::labels::split;
    pub use crate::window::Window;
}
