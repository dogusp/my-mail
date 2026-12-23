//! Keys and certificates.

use std::fmt;

use my_mail_cms_envelope::{Digest, KeyHeader, Purposes, check_key_file};
use openssl::hash::MessageDigest;
use openssl::pkey::{Id, PKey, Private};
use openssl::x509::X509;

use crate::open::{self, Ticket};
use crate::{Error, Unfit, raw};

/// Whether OpenSSL's memory for keys is kept out of the swap space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// It is.
    Locked,
    /// It is a separate piece of memory with a fence around it, but the system did not let it be locked.
    Unlocked,
    /// There is none. Keys are in ordinary memory.
    None,
}

/// Sets up a piece of memory for private keys, before the first key is read: locked, left out of dumps, and with
/// pages around it that cannot be touched. Later calls change nothing and say the same.
pub fn protect_memory() -> Memory {
    static MEMORY: std::sync::OnceLock<Memory> = std::sync::OnceLock::new();
    *MEMORY.get_or_init(raw::protect_memory)
}

/// A certificate. Nothing about it has been judged.
#[derive(Clone)]
pub struct Certificate(pub(crate) X509);

impl fmt::Debug for Certificate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Certificate(..)")
    }
}

impl Certificate {
    /// Reads one (DER).
    ///
    /// # Errors
    /// [`Error::Certificate`].
    pub fn read(der: &[u8]) -> Result<Self, Error> {
        X509::from_der(der)
            .map(Self)
            .map_err(|_| Error::Certificate)
    }

    /// As DER.
    ///
    /// # Errors
    /// [`Error::Library`].
    pub fn to_der(&self) -> Result<Vec<u8>, Error> {
        self.0.to_der().map_err(|_| Error::Certificate)
    }
}

/// A private key, in memory that is [protected](protect_memory) and wiped.
pub struct PrivateKey(pub(crate) PKey<Private>);

impl fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PrivateKey(..)")
    }
}

impl PrivateKey {
    /// Opens an encrypted private key (PKCS #8, DER) with its passphrase, of at most 1024 bytes.
    ///
    /// # Errors
    /// [`Error::Key`], whatever the reason: a wrong passphrase and a damaged key cannot be told apart for certain.
    /// Also for a key whose passphrase would take too long to try ([`check_key_file`]).
    pub fn read(encrypted: &[u8], passphrase: &[u8]) -> Result<Self, Error> {
        check_key_file(encrypted).map_err(|_| Error::Key)?;
        protect_memory();
        let mut fitted = false;
        let key = PKey::private_key_from_pkcs8_callback(encrypted, |room| {
            // The room is OpenSSL's, which wipes it. No passphrase is cut. OpenSSL takes every way to say "no" for
            // an empty one and goes on with it, so what comes out of that is not used below.
            let Some(room) = room.get_mut(..passphrase.len()) else {
                return Ok(0);
            };
            room.copy_from_slice(passphrase);
            fitted = true;
            Ok(passphrase.len())
        });
        match key {
            Ok(key) if fitted => Ok(Self(key)),
            _ => {
                let _ = Error::library();
                Err(Error::Key)
            }
        }
    }

    /// Takes the message's key out of the one entry that is for this private key, and wraps it for one use.
    ///
    /// **It never fails, and nobody can tell from the ticket that something did not fit,** not even with the ticket
    /// open before him: it holds a key of the right length then too, always the same one for the same entry.
    /// Otherwise whoever writes a message could learn something from how this answers, up to the message's key of an
    /// old message (Bleichenbacher). The key is used up: every message, and every attempt, needs it read anew.
    ///
    /// # Errors
    /// [`Error::Library`] only when there are no random numbers.
    pub fn unlock(self, header: &KeyHeader) -> Result<Ticket, Error> {
        open::unlock(&self.0, header)
    }

    /// Signs content as it is, byte for byte, and gives the signature alone (CMS, DER), with the certificate, those
    /// above it, the time, and what my-mail can read.
    ///
    /// Only for what we have written ourselves: whoever signs a stranger's bytes signs what the stranger wants.
    ///
    /// # Errors
    /// [`Error::Unusable`] if the certificate is not the one of this key, or for a hash that is too weak;
    /// [`Error::Signer`] if its certificate says that it is not for that; and [`Error::Library`].
    pub fn sign(
        &self,
        content: &[u8],
        certificate: &Certificate,
        above: &[Certificate],
        digest: Digest,
    ) -> Result<Vec<u8>, Error> {
        let public = certificate.0.public_key().map_err(|_| Error::Unusable)?;
        if !self.0.public_eq(&public) {
            let _ = Error::library();
            return Err(Error::Unusable);
        }
        let digest = match digest {
            Digest::Sha256 => MessageDigest::sha256(),
            Digest::Sha384 => MessageDigest::sha384(),
            Digest::Sha512 => MessageDigest::sha512(),
            Digest::Md5 | Digest::Sha1 | Digest::Sha224 => return Err(Error::Unusable),
        };
        let purposes = Purposes::of_certificate(&certificate.to_der()?);
        let purposes = purposes.map_err(|_| Error::Certificate)?;
        if !purposes.for_mail() {
            return Err(Error::Signer(Unfit::NotForMail));
        }
        if !purposes.signs() {
            return Err(Error::Signer(Unfit::NotForThis));
        }
        let above: Vec<_> = above.iter().map(|one| &*one.0).collect();
        raw::sign(content, &self.0, &certificate.0, &above, digest)
    }

    /// Whether it is an RSA key; otherwise it is on a curve.
    #[must_use]
    pub fn is_rsa(&self) -> bool {
        self.0.id() == Id::RSA
    }
}
