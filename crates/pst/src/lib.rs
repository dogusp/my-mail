//! Reading Outlook's data files (.pst, .ost): what is in one, and its messages as they travelled
//! (ARCHITECTURE, "Outlook files").
//!
//! [`Pst`] opens anything that can be read and sought in, says which folders there are and how much is in them
//! ([`Contents`]), names the messages of a folder one after the other from any place on ([`Entry`]), and writes one
//! as an internet message ([`Pst::write_message`]). [`Written`] tells what was kept as it came and what was made
//! again, and names everything that was lost. Appointments and contacts are written as calendar and address files
//! ([`Pst::write_item`]).
//!
//! It follows Microsoft's open description of the format, [MS-PST], and those of what is inside ([MS-OXPROPS],
//! [MS-OXCMSG], [MS-OXRTFCP], [MS-OXRTFEX], [MS-OXOSMIME]), and libpff's description of the layout with pages of
//! 4096 bytes, which Microsoft's does not have.
//!
//! **Only reading.** The file is never changed.
//!
//! **The file is a stranger's.** A place in it is used only when what stands there says that it belongs there, so
//! nothing can lead in a circle; every depth, number and size has a limit; and work and memory are bounded by the
//! size of the file, whatever it says. Where the work that is allowed ends, the answer says so
//! ([`Step::Pause`], [`Contents::is_complete`], [`MessageError::TooLarge`]), never that there is nothing more. Damage takes away what is damaged and nothing else.
//!
//! No type here shows a name, an address, a subject or text in its `Debug` output. Everything is synchronous and
//! reads while it works: call it on a blocking thread, or in a process of its own.

mod compose;
mod entry_id;
mod error;
mod folders;
mod ids;
mod kinds;
mod ltp;
#[cfg(test)]
#[path = "../tests/maker/mod.rs"]
mod maker;
mod names;
mod ndb;
mod output;
mod pst;
mod rtf;
mod text;
mod time;

pub use compose::{Body, Header, Loss, LossKind, Written};
pub use error::{Damage, MessageError, PstError, is_in_use};
pub use folders::{Contents, Entry, Folder, LeftOut, Role, Step};
pub use ids::{FolderId, MessageId};
pub use kinds::{FolderKind, ItemKind};
pub use output::{Output, Patch};
pub use pst::{About, Limits, MAX_ITEM_BYTES, Options, Pst, WrittenItem};
