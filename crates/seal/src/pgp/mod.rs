//! The outside of OpenPGP (RFC 9580), in safe Rust and without any cryptography: what Sequoia gets was read
//! strictly here before.
//!
//! | | |
//! | --- | --- |
//! | [`Message`] | An encrypted message: [picks](Message::pick) the one entry for us and writes everything anew |
//! | [`Signatures`] | Signatures that stand beside what they sign |
//! | [`PublicKeys`], [`SecretKey`] | Key files. A private key is never taken for a public one |
//!
//! Text that is signed inside the body ("clear signed") is not read at all: nobody could say which part of what a
//! person sees was signed.

mod armour;
mod keys;
mod message;
mod packets;
mod signatures;

pub(crate) use keys::name_of;
pub use keys::{Fingerprint, KeyName, PublicKeys, SecretKey, kind_name};
pub use message::{Aead, Cipher, Entry, KeyHeader, Lock, Message, Pick, Subkey, Values};
pub use signatures::Signatures;

/// Why something in OpenPGP is not read. None of them says anything about a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refused {
    /// It cannot be read: cut off, altered, or never right.
    #[error("this is damaged")]
    Damaged,
    /// It is OpenPGP, but not what was looked for.
    #[error("this is something else")]
    SomethingElse,
    /// It was made for us, and is for other people than it should be.
    #[error("the message is for other people")]
    OtherReaders,
    /// More, or longer, than any mail has.
    #[error("this has parts of a size no mail has")]
    TooLarge,
    /// Made in a way that my-mail does not read.
    #[error("this was made in a way my-mail does not read")]
    Unsupported,
    /// Encrypted in the way only GnuPG has, which never became a standard.
    #[error("the message was made in a way only GnuPG reads")]
    OnlyGnuPg,
    /// Encrypted without anything that would show an alteration. Whoever alters such a message can make it send
    /// its own text away, so it is not opened (EFAIL).
    #[error("nothing in the message would show that it was altered")]
    NoIntegrity,
    /// It opens with a passphrase that both sides know, not with a key.
    #[error("the message is encrypted with a passphrase, not for a key")]
    Passphrase,
}
