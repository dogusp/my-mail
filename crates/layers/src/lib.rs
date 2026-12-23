//! From the bytes of a message to what is shown of it when something in it is signed or encrypted.
//!
//! `my-mail-mime` finds protected parts, `my-mail-seal` has them opened and checked, `my-mail-trust` knows whom to
//! believe. This crate puts them together, layer by layer, by the rules of RFC 9787:
//!
//! - **Only what lies around the whole message says something about the message** ([`Reader::message`]). A protected part
//!   among others gets a frame of its own and never a mark for the message ([`Reader::part`]). The one exception is a
//!   signed message to which a mailing list added its footer ([`Place::List`]).
//! - **What is shown is what was checked:** the content is read from the very bytes the signature was checked over, or
//!   that came out of the encryption, and from nothing else.
//! - **A signature outside of the encryption counts for nothing.** Anybody can sign what he cannot read.
//! - **Whatever was encrypted stays so:** [`Source`] remembers it, and [`Rules`] say what is not done with it.
//!
//! Text in the body that looks like OpenPGP is opened only when the person asks for it, alone, and a signature
//! there is never mentioned ([`Reader::inline`]).
//!
//! **Opening is one attempt.** The private key is asked for only once it is known that the message is for it, and used once.
//! Why a message did not open is not told apart ([`Closed::Damaged`]), and nothing is ever sent because of it.

#![allow(clippy::doc_markdown)] // OpenPGP is the name of a thing, not code.

mod inline;
mod keys;
mod layers;
mod reader;
mod shell;
mod source;

pub use inline::{Inline, inline_messages};
pub use keys::{Own, OwnKeys, OwnPgpKey, Unlock, Unlocked};
pub use layers::{Closed, Encryption, Layers, Mark, Place, Records, Rules, Signed, Unchecked};
pub use reader::Reader;
pub use source::Source;
