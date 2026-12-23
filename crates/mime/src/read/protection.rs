//! Parts that are signed or encrypted (RFC 1847, 3156, 8551): where the signed bytes and the signature
//! are. Checking and opening them is somebody else's work.

use std::fmt;

use super::{Mime, Part, PartPath, ReadError};
use crate::media_type::MediaType;

/// The longest text of the part that says which version of `OpenPGP` follows.
const MAX_VERSION: u64 = 1000;
const PGP_ENCRYPTED: &str = "application/pgp-encrypted";

/// Whose signatures and encryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// S/MIME.
    Smime,
    /// `OpenPGP` (PGP/MIME).
    OpenPgp,
}

/// What an `application/pkcs7-mime` part says it holds. It is a claim: what is in it decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SmimeKind {
    /// Encrypted.
    Enveloped,
    /// Encrypted, and safe against changes (AES-GCM).
    AuthEnveloped,
    /// Signed, with the text inside the signature.
    Signed,
    /// Certificates only.
    Certificates,
    /// Compressed.
    Compressed,
    /// It does not say.
    Unknown,
}

/// The part a signature is made over.
///
/// It can only be read [on its own](Self::read), from the bytes the signature covers. So nothing beside it
/// is taken for signed, and nothing around it changes how it reads.
#[derive(Clone, Copy)]
pub struct SignedPart<'m>(Part<'m>);

impl fmt::Debug for SignedPart<'_> {
    /// The size only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "SignedPart({} bytes)", self.raw().len())
    }
}

impl<'m> SignedPart<'m> {
    /// The bytes that are signed, header and body.
    #[must_use]
    pub fn raw(&self) -> &'m [u8] {
        self.0.raw()
    }

    /// Its number in the message.
    #[must_use]
    pub fn path(&self) -> Option<&'m PartPath> {
        self.0.path()
    }

    /// Reads these bytes and nothing else. The numbers of the parts in the result begin anew.
    ///
    /// # Errors
    /// When too much is signed or encrypted in each other.
    pub fn read(&self) -> Result<Mime, ReadError> {
        self.0.outside().read_inside(self.raw().to_vec())
    }
}

/// A part that is signed or encrypted.
#[derive(Debug, Clone, Copy)]
pub enum Protection<'m> {
    /// A part and a signature beside it. The signature is made over [`Part::raw`] of `signed`, with
    /// CRLF at the end of every line ([`CrlfWriter`](crate::CrlfWriter)).
    Signed {
        /// Whose.
        scheme: Scheme,
        /// What is signed.
        signed: SignedPart<'m>,
        /// The signature.
        signature: Part<'m>,
        /// The hash the message names (`micalg`).
        hash: Option<&'m str>,
    },
    /// An `OpenPGP` message. What was encrypted is read with [`Mime::read_inside`].
    PgpEncrypted {
        /// The part with it.
        data: Part<'m>,
    },
    /// A CMS message (`smime.p7m`). What it holds is read with [`Mime::read_inside`].
    Smime {
        /// What it says it is.
        kind: SmimeKind,
        /// The part with it.
        data: Part<'m>,
    },
}

impl<'m> Protection<'m> {
    /// Only what is built exactly as the standards say counts: where a signature would be over
    /// guessed bytes, there is none.
    pub(super) fn of(part: Part<'m>) -> Option<Self> {
        let media_type = part.media_type();
        let is_clear = |part: Part<'_>| !part.is_damaged() && !part.is_cut();
        if !is_clear(part) {
            return None;
        }
        if is_pkcs7_mime(&media_type) {
            let kind = part.parameter("smime-type").unwrap_or_default();
            let kind = match kind.to_ascii_lowercase().as_str() {
                "enveloped-data" => SmimeKind::Enveloped,
                "authenveloped-data" => SmimeKind::AuthEnveloped,
                "signed-data" => SmimeKind::Signed,
                "certs-only" => SmimeKind::Certificates,
                "compressed-data" => SmimeKind::Compressed,
                _ => SmimeKind::Unknown,
            };
            return Some(Self::Smime { kind, data: part });
        }
        let mut children = part.children();
        let (Some(first), Some(second), None) = (children.next(), children.next(), children.next())
        else {
            return None;
        };
        if !is_clear(first) || !is_clear(second) {
            return None;
        }
        match media_type.as_str() {
            "multipart/signed" => {
                let scheme = signature_scheme(second.media_type().as_str())?;
                // Which protocol it is says the multipart too, and both have to say the same.
                let is_same = part
                    .parameter("protocol")
                    .is_none_or(|own| signature_scheme(&own.to_ascii_lowercase()) == Some(scheme));
                is_same.then_some(Self::Signed {
                    scheme,
                    signed: SignedPart(first),
                    signature: second,
                    hash: part.parameter("micalg"),
                })
            }
            "multipart/encrypted" => {
                let is_pgp = part
                    .parameter("protocol")
                    .is_none_or(|own| own.eq_ignore_ascii_case(PGP_ENCRYPTED));
                (is_pgp && is_version(first)).then_some(Self::PgpEncrypted { data: second })
            }
            _ => None,
        }
    }
}

fn is_pkcs7_mime(media_type: &MediaType) -> bool {
    matches!(
        media_type.as_str(),
        "application/pkcs7-mime" | "application/x-pkcs7-mime"
    )
}

fn signature_scheme(media_type: &str) -> Option<Scheme> {
    match media_type {
        "application/pgp-signature" => Some(Scheme::OpenPgp),
        "application/pkcs7-signature" | "application/x-pkcs7-signature" => Some(Scheme::Smime),
        _ => None,
    }
}

/// Whether a part says `Version: 1` and nothing that its reader would not see.
fn is_version(part: Part<'_>) -> bool {
    part.media_type().as_str() == PGP_ENCRYPTED
        && part.decoded_len() <= MAX_VERSION
        && part
            .decode()
            .trim_ascii()
            .eq_ignore_ascii_case(b"version: 1")
}
