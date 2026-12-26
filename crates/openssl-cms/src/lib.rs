//! S/MIME with OpenSSL: what the helper program for encryption computes with.
//!
//! **Not for my-mail itself.** OpenSSL's reader of CMS has had faults that a received message could reach
//! (CVE-2025-15467, CVE-2026-63072). This crate belongs into a process without rights (`my-mail-confine`), and
//! what goes in is read strictly in safe Rust before (`my-mail-cms-envelope`).
//!
//! | | |
//! | --- | --- |
//! | [`PrivateKey::unlock`] | The message's key out of the one entry for us. For a process that never sees the content |
//! | [`open`] | The content, with that key. For a process that never sees a private key |
//! | [`encrypt`] | For certificates |
//! | [`PrivateKey::sign`], [`check`] | A signature, and who signed what |
//! | [`KeyFile`], [`PrivateKey::write_file`] | Key files of other programs, and backups |
//! | [`judge`] | The chain above a certificate, and whether it was taken back |
//!
//! There is no function that opens a message with a private key in one step, on purpose.
//!
//! **[`check`] judges no certificate.** For a signature it says whose key it fits, nothing more: [`judge`] says whether
//! that certificate can be trusted, and nobody here whether it belongs to the sender. [`encrypt`] refuses certificates
//! that are not for that, or not at that time, and does not look for a root either. Nothing here looks anything up.
//!
//! **The helper's `main` calls [`protect_memory`] first, and [`prepare_old_key_files`], before it locks itself in:** a system's OpenSSL reads its
//! settings from the disk at that moment, and could not any more afterwards.
//!
//! All `unsafe` is in `raw.rs`.

mod chain;
mod check;
mod encrypt;
mod key;
mod key_file;
mod open;
mod raw;

pub use chain::{Back, Chain, End, Link, Question, Taken, Use, Why, judge};
pub use check::{Checked, Content, KeyKind, Signer, State, check};
pub use encrypt::{Recipient, encrypt};
pub use key::{Certificate, Memory, PrivateKey, protect_memory};
pub use key_file::{FileKey, KeyFile, LeftOut, prepare_old_key_files};
pub use my_mail_cms_envelope::Digest;
pub use open::{Failed, Ticket, one_point, open};

/// Which OpenSSL this program really has, for example `OpenSSL 3.5.10 1 Dec 2026`.
#[must_use]
pub fn version() -> &'static str {
    openssl::version::version()
}

/// Why something could not be done. No text in it comes from a message or a key.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The private key cannot be read: a wrong passphrase, or not a key.
    #[error("the private key could not be opened")]
    Key,
    /// This is not a certificate.
    #[error("the certificate could not be read")]
    Certificate,
    /// The certificate of somebody a message is encrypted for cannot be used.
    #[error("the certificate of recipient {at} cannot be used: {why}")]
    Recipient {
        /// Which one, counted from 0.
        at: usize,
        /// Why.
        why: Unfit,
    },
    /// The certificate of the signer cannot be used.
    #[error("the certificate cannot sign mail: {0}")]
    Signer(Unfit),
    /// What was asked for does not fit together: a weak hash or an old cipher for something new, nobody to encrypt
    /// for, or a certificate of another key.
    #[error("this cannot be done with these keys and algorithms")]
    Unusable,
    /// The signed message cannot be read.
    #[error("the signed message is damaged")]
    Damaged,
    /// Something is signed that is no mail, a timestamp for example.
    #[error("what is signed there is no mail")]
    NotMail,
    /// More signatures or certificates than any mail has, or more than two gigabytes of content.
    #[error("the message has more in it than any mail")]
    TooLarge,
    /// OpenSSL could not do it. The reasons are its own words.
    #[error("OpenSSL: {0}")]
    Library(String),
}

/// Why a certificate cannot be used for what it was given for. A kind for each thing the interface can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unfit {
    /// Its key is too short.
    #[error("the key is too weak")]
    Weak,
    /// Its key is of a kind that cannot do it.
    #[error("the key is of another kind")]
    OtherKind,
    /// It says that its key is for something else than mail, a web server for example.
    #[error("the certificate is not for mail")]
    NotForMail,
    /// It is only for the other of the two: signing or encrypting. Many people have one certificate for each.
    #[error("the certificate is not for this use")]
    NotForThis,
    /// Its time is over.
    #[error("the certificate has expired")]
    Expired,
    /// Its time has not begun.
    #[error("the certificate is not valid yet")]
    NotYet,
}

impl Error {
    /// What OpenSSL says of the last failure. It is taken off its list, so no later call finds it there.
    fn library() -> Self {
        Self::of(&openssl::error::ErrorStack::get())
    }

    fn of(stack: &openssl::error::ErrorStack) -> Self {
        let reasons: Vec<_> = stack
            .errors()
            .iter()
            .map(|error| error.reason().unwrap_or("unknown reason"))
            .collect();
        Self::Library(reasons.join(", "))
    }
}
