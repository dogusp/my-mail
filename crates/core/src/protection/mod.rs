//! What is shown of a message that is signed or encrypted.
//!
//! | Module | Owns |
//! | --- | --- |
//! | [`say`] | From what `my-mail-layers` found to what is shown. No I/O |
//! | [`view`] | The values the interface gets |

#![allow(clippy::doc_markdown, reason = "GnuPG is a name")]

mod say;
#[cfg(test)]
mod tests;
mod view;

pub use view::{
    CannotOpen, Doubt, EncryptionMark, HowKnown, LookedUp, NotKnown, ProtectionNotice,
    SignatureMark,
};
