//! Encrypting a message.

use std::cmp::Ordering;
use std::time::SystemTime;

use my_mail_cms_envelope::{Cipher, Purposes};
use openssl::asn1::{Asn1Time, Asn1TimeRef};
use openssl::nid::Nid;
use openssl::pkey::Id;

use crate::{Certificate, Error, Unfit, raw};

/// Somebody a message is encrypted for.
#[derive(Debug, Clone)]
pub struct Recipient {
    /// His certificate. Whether it is really his was judged before.
    pub certificate: Certificate,
    /// Encrypt the key for him with OAEP: only if he has said that he can read it. Without meaning for a key on a
    /// curve.
    pub oaep: bool,
}

/// The shortest RSA key that is encrypted for.
const RSA_BITS: u32 = 2048;

impl Recipient {
    /// Why his certificate cannot be used, if so.
    fn check(&self, now: &Asn1TimeRef) -> Result<(), Unfit> {
        let certificate = &self.certificate.0;
        let key = certificate.public_key().map_err(|_| Unfit::OtherKind)?;
        let der = certificate.to_der().map_err(|_| Unfit::OtherKind)?;
        let purposes = Purposes::of_certificate(&der).map_err(|_| Unfit::NotForMail)?;
        let allowed = match key.id() {
            Id::RSA if key.bits() < RSA_BITS => return Err(Unfit::Weak),
            Id::RSA => purposes.wraps_keys(),
            Id::EC => {
                let curves = [Nid::X9_62_PRIME256V1, Nid::SECP384R1, Nid::SECP521R1];
                let curve = key.ec_key().ok().and_then(|key| key.group().curve_name());
                if !curve.is_some_and(|curve| curves.contains(&curve)) {
                    return Err(Unfit::OtherKind);
                }
                purposes.agrees_on_keys()
            }
            _ => return Err(Unfit::OtherKind),
        };
        if !purposes.for_mail() {
            return Err(Unfit::NotForMail);
        }
        if !allowed {
            return Err(Unfit::NotForThis);
        }
        // A time that cannot be compared is neither before nor after.
        if !matches!(
            certificate.not_before().compare(now),
            Ok(Ordering::Less | Ordering::Equal)
        ) {
            return Err(Unfit::NotYet);
        }
        if !matches!(
            certificate.not_after().compare(now),
            Ok(Ordering::Greater | Ordering::Equal)
        ) {
            return Err(Unfit::Expired);
        }
        Ok(())
    }
}

/// Encrypts content for all of these, ourselves among them if we want to read it again (CMS, DER).
///
/// Every one of them can see who the others are; whoever must not be seen gets a message of his own.
///
/// `now` is what the certificates' dates are compared with.
///
/// # Errors
/// [`Error::Recipient`] for the first certificate that is not for encrypting mail, is not valid now, or has a key
/// that is too weak; [`Error::Unusable`] if there is nobody, and for an old cipher; [`Error::TooLarge`];
/// [`Error::Library`].
pub fn encrypt(
    content: &[u8],
    recipients: &[Recipient],
    cipher: Cipher,
    now: SystemTime,
) -> Result<Vec<u8>, Error> {
    use openssl::symm::Cipher as Library;
    let cipher = match cipher {
        Cipher::Aes128Cbc => Library::aes_128_cbc(),
        Cipher::Aes192Cbc => Library::aes_192_cbc(),
        Cipher::Aes256Cbc => Library::aes_256_cbc(),
        Cipher::Aes128Gcm => Library::aes_128_gcm(),
        Cipher::Aes192Gcm => Library::aes_192_gcm(),
        Cipher::Aes256Gcm => Library::aes_256_gcm(),
        Cipher::TripleDesCbc => return Err(Error::Unusable),
    };
    if recipients.is_empty() {
        return Err(Error::Unusable);
    }
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| Asn1Time::from_unix(since.as_secs().try_into().ok()?).ok())
        .ok_or(Error::Unusable)?;
    for (at, recipient) in recipients.iter().enumerate() {
        let checked = recipient.check(&now);
        if let Err(why) = checked {
            // What OpenSSL noted while a key was looked at.
            let _ = Error::library();
            return Err(Error::Recipient { at, why });
        }
    }
    raw::encrypt(content, recipients, cipher)
}
