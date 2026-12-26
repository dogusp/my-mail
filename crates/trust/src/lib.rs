//! Whom to believe.
//!
//! `my-mail-seal` says what the mathematics says of a signature, and what is shown once every question is answered.
//! This crate has the answers that lie outside of the message:
//!
//! | | |
//! | --- | --- |
//! | [`Roots`] | Who is trusted for mail |
//! | [`Judge`], [`Certified`] | Whether that carries a certificate, and what is shown for it |
//! | [`Kept`] | What was looked up about certificates that were taken back |
//! | [`Lookup`] | Looks it up, **only when the person asks for it** |
//! | [`Headers`] | What a message says about itself inside, against what stands outside |
//! | [`certificates`] | Certificates in a file the person chose |
//!
//! For OpenPGP there is nobody to ask but the person:
//! [`Known::of`](my_mail_seal::verdict::Known::of) and [`Record`](my_mail_seal::verdict::Record).
//!
//! **Opening a message asks nobody anything.** [`Judge`] has no way to: the addresses in a certificate are its maker's, and
//! a request there would tell him that, when and where a message was opened. [`Lookup`] is another thing, for a button.
//! **What it brings is believed only as far as [`Judge::sift`] lets it through.**

#![allow(clippy::doc_markdown)] // OpenPGP is the name of a thing, not code.

mod headers;
mod judge;
mod kept;
mod lookup;
mod pem;
mod roots;
mod system;

pub use headers::{Field, Headers};
pub use judge::{Certified, Judge};
pub use kept::Kept;
pub use lookup::{Lookup, LookupError, News};
pub use pem::certificates;
pub use roots::Roots;
