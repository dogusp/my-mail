//! Checking signatures.

use std::fmt;

use my_mail_cms_envelope::{Attributes, Capabilities, Digest, Signature};
use openssl::pkey::Id;

use crate::{Certificate, Error, raw};

/// What is signed.
#[derive(Clone, Copy)]
pub enum Content<'a> {
    /// It stands beside the signature: exactly these bytes.
    Beside(&'a [u8]),
    /// It is in the same message.
    Inside,
}

impl fmt::Debug for Content<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Beside(_) => "Beside(..)",
            Self::Inside => "Inside",
        })
    }
}

/// What a key can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum KeyKind {
    Rsa,
    Curve,
    Edwards,
    /// Any other.
    Other,
}

impl KeyKind {
    fn of(id: Id) -> Self {
        match id {
            Id::RSA | Id::RSA_PSS => Self::Rsa,
            Id::EC => Self::Curve,
            Id::ED25519 | Id::ED448 => Self::Edwards,
            _ => Self::Other,
        }
    }
}

/// What came out for one signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The signature is of this key and of this content. Whether the key can be trusted is another question.
    Fits,
    /// The signature is of this key, but the content is not what was signed.
    OtherContent,
    /// The signature does not fit the key, or cannot be computed at all. For [`Digest::Sha1`] and [`Digest::Md5`]
    /// it can mean only that this system forbids them to its library (Fedora does with SHA-1). So look at
    /// [`Signer::digest`] first, and call such a signature too old, not altered.
    Wrong,
    /// It was made with a hash or in a way that my-mail does not know. Nothing was computed.
    Unsupported,
    /// The certificate it names is neither in the message nor among those that were given.
    NoCertificate,
}

/// One signature.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Signer {
    /// Whether it is right.
    pub state: State,
    /// Whose key it was checked with.
    pub certificate: Option<Certificate>,
    /// The kind of that key, and its length in bits.
    pub key: Option<(KeyKind, u32)>,
    /// How the content was hashed, or `None` for a hash my-mail does not know; that is never [`State::Fits`].
    pub digest: Option<Digest>,
    /// Whether the content itself was signed, without the time or anything else beside it. Mail programs do not do
    /// that, though they may. Then nothing says that it was signed as mail.
    pub is_bare: bool,
    /// When it was made, in seconds since 1970, **as the signer says**.
    pub claimed_time: Option<i64>,
    /// What the signer can read, as he says.
    pub capabilities: Capabilities,
}

/// A signed message that was checked.
#[non_exhaustive]
pub struct Checked {
    /// Every signature, in the order of the message. There is at least one.
    pub signers: Vec<Signer>,
    /// Every certificate in the message, also of nobody in particular.
    pub certificates: Vec<Certificate>,
    /// The content if it was [inside](Content::Inside). It is there whatever came out for the signatures.
    pub content: Option<Vec<u8>>,
}

impl fmt::Debug for Checked {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Checked")
            .field("signers", &self.signers)
            .finish_non_exhaustive()
    }
}

/// Checks every signature of a message (CMS, BER or DER), each for itself. `known` are certificates that may be
/// missing in it. It is read strictly in safe Rust first ([`my_mail_cms_envelope::Signed`]).
///
/// # Errors
/// [`Error::Damaged`] if it is no signed message, has no signature, or has the content in two places;
/// [`Error::NotMail`] if something else than plain content is signed, a timestamp for example;
/// [`Error::TooLarge`]; [`Error::Library`].
pub fn check(
    message: &[u8],
    content: Content<'_>,
    known: &[Certificate],
) -> Result<Checked, Error> {
    raw::check(message, content, known)
}

/// What is read from OpenSSL's own structure of a signature.
pub(crate) struct Facts {
    pub(crate) certificate: Option<openssl::x509::X509>,
    pub(crate) claimed_time: Option<i64>,
    pub(crate) capabilities: Option<Vec<u8>>,
}

impl Facts {
    pub(crate) fn with(self, state: State, read: Signature) -> Signer {
        let key = self
            .certificate
            .as_ref()
            .and_then(|one| one.public_key().ok());
        Signer {
            state,
            certificate: self.certificate.map(Certificate),
            key: key.map(|key| (KeyKind::of(key.id()), key.bits())),
            digest: read.digest,
            is_bare: read.attributes == Attributes::Missing,
            claimed_time: self.claimed_time,
            capabilities: self
                .capabilities
                .map_or_else(Capabilities::default, |list| Capabilities::read(&list)),
        }
    }
}
