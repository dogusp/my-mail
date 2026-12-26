//! The outside of S/MIME messages, certificates and key files (RFC 5652, RFC 5083), in safe Rust and without any
//! cryptography: what OpenSSL gets was read strictly here before.
//!
//! An encrypted message has two parts: for each reader the message's key, encrypted for him, and the content,
//! encrypted with that key. my-mail opens them in two processes, so that the private key and the content are never
//! in the same one (ARCHITECTURE, "The helper without rights"). This crate stands in between, in my-mail itself:
//!
//! 1. [`Envelope::read`] reads the message strictly. What mail does not need is refused before any C code sees it.
//! 2. [`Envelope::for_owner`] picks **the one** entry that is meant for a certificate and gives it as a
//!    [`KeyHeader`]: for the process that has the private key. It is made of values that were checked one by one;
//!    not a byte of the message's own structure is left in it, nor anything that says who the entry was for.
//! 3. [`Envelope::content_header`] and [`Envelope::content`] are for the process that has no private key.
//!
//! Both headers write themselves as CMS again ([`KeyHeader::to_der`], [`ContentHeader::to_der`]) where the library
//! that computes needs that form.
//!
//! A signed message is read by [`Signed`]: no more signatures, certificates and hashes than mail has, and only over
//! plain content. The check itself (`my-mail-openssl-cms`) calls it, so nobody can forget it.
//!
//! A file with private keys is taken apart by [`KeyStore`], in the process that opens it.
//!
//! **A stranger wrote every value in here.** One of them may be the wrapped key of *another* message to the same
//! reader, taken from a copy. So for each message opened, the private key may be used once and for one entry, and
//! whoever uses this crate must not try a second one after a failure.

mod algorithm;
mod capabilities;
mod der;
mod envelope;
mod header;
mod identity;
mod key_file;
mod key_store;
mod owner;
mod purposes;
mod signed;

pub use algorithm::{Agreement, Cipher, Hash, KeyLength, Padding};
pub use capabilities::Capabilities;
pub use envelope::{Envelope, Pieces};
pub use header::{ContentHeader, KeyHeader, Seal, Way, wrapped_key};
pub use identity::Identity;
pub use key_file::check_key_file;
pub use key_store::{Bag, KeyStore, Part, Protected, bags, private_key_kind};
pub use owner::Owner;
pub use purposes::Purposes;
pub use signed::{Attributes, Digest, Signature, Signed, is_attributes};

/// Why a message is not opened. None of them says anything about a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refused {
    /// It cannot be read: cut off, altered, or never right.
    #[error("the message is damaged")]
    Damaged,
    /// It is something else in the same wrapping, a signed message for example.
    #[error("this is no encrypted message")]
    NotEncrypted,
    /// It was made for us, and is for other people than it should be.
    #[error("the message is for other people")]
    OtherReaders,
    /// It is something else in the same wrapping, or nobody signed it.
    #[error("this is no signed message")]
    NotSigned,
    /// Something is signed that is no mail, a timestamp for example.
    #[error("what is signed there is no mail")]
    NotMail,
    /// More readers, signatures or pieces of its content, or longer parts, than any mail has.
    #[error("the message has parts of a size no mail has")]
    TooLarge,
    /// It is encrypted in a way that my-mail does not read, because it is weak or because no mail program uses it.
    #[error("the message is encrypted in a way my-mail does not read")]
    Unsupported,
}
