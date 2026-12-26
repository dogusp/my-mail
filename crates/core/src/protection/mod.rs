//! What is shown of a message that is signed or encrypted.
//!
//! | Module | Owns |
//! | --- | --- |
//! | [`open`] | From a message's bytes to what is in it. Whoever shows a protected message asks here |
//! | [`opened`] | What came of it, as long as something shows it |
//! | [`marked`] | Whom the user always encrypts to, among the people of a mail that can't be encrypted |
//! | [`sealing`] | From what is written to a signed or encrypted message, and drafts that only their writer can open |
//! | [`say`] | From what `my-mail-layers` found to what is shown. No I/O |
//! | [`view`] | The values the interface gets |

#![allow(clippy::doc_markdown, reason = "GnuPG is a name")]

mod marked;
mod open;
mod opened;
mod say;
mod sealing;
#[cfg(test)]
mod tests;
mod view;

pub use marked::Marked;
#[cfg(test)]
pub(crate) use marked::OnlyMarks;
pub(crate) use marked::{marked_among, not_agreed};
pub(crate) use open::{
    Again, Asked, Coming, Opening, Opens, ToKeep, Trying, has_written, is_inside, too_large,
};
pub(crate) use opened::{Opened, People, SubjectInside};
pub use sealing::key_name;
pub(crate) use sealing::{
    NotProtected, OwnState, Protecting, Protects, Reading, Standing, Wish, WithoutKeys,
};
#[cfg(test)]
pub(crate) use sealing::{OwnSealed, Ready, Unsure};
pub use view::{
    CannotOpen, Doubt, EncryptionMark, FrameState, HowKnown, KeyChoice, LookedUp, NotKnown,
    ProtectedFrame, ProtectionDetails, ProtectionNotice, ProtectionView, SignatureMark, Signer,
};
