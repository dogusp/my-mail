//! Signed and encrypted mail, S/MIME and OpenPGP, as far as my-mail itself has to do with it: everything but
//! computing.
//!
//! What computes is a program of its own without rights, `my-mail-seal` (`crates/seal-helper`), and this crate
//! links no cryptography. It has six parts:
//!
//! | | |
//! | --- | --- |
//! | [`pgp`] | Reads the outside of OpenPGP strictly and writes it anew. For S/MIME that is `my-mail-cms-envelope` |
//! | [`Seals`] | Asks the helper: a new process for each step |
//! | [`own`] | Our own keys: made, brought in, renewed, taken back, backed up |
//! | [`passphrase`] | Those that are easy to guess |
//! | [`facts`] | What it found out |
//! | [`verdict`] | What is shown for it, once every open question is answered |
//!
//! # Opening a message
//!
//! 1. [`pgp::Message::read`] and [`pick`](pgp::Message::pick) find **the one** entry for us, or say why not. Only then
//!    is the private key fetched.
//! 2. [`Seals::open_pgp`] has one process take the message's key out of that entry, and another open the content with
//!    it. The private key and what came by mail are never in the same one.
//!
//! **If it does not open, that is the end:** the reason is not known, no other entry and no other key is tried, and
//! nothing is ever sent because a message was opened or not: no receipt, no answer, no lookup of anything it names.
//! A stranger may have put the wrapped key of an *older* message into it, and any of these could tell him what came out.

#![allow(clippy::doc_markdown)] // OpenPGP and GnuPG are names of things, not code.

mod client;
pub mod facts;
pub mod own;
pub mod passphrase;
pub mod pgp;
pub mod protocol;
pub mod verdict;

pub use client::{Error, Failure, OpenedPgp, OwnPgp, OwnSmime, Seals, Signers, SmimeChecked};

/// The largest message that is opened or checked, in bytes.
pub const MESSAGE: usize = 160 * 1024 * 1024;
/// How deep signed and encrypted parts may lie in each other. Whoever goes through them counts.
pub const LAYERS: usize = 4;
