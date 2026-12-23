//! Opening an encrypted message in two steps, in two processes.

use std::fmt;

use my_mail_cms_envelope::{Agreement, ContentHeader, KeyHeader, Way, wrapped_key};
use openssl::aes::{AesKey, wrap_key};
use openssl::bn::BigNumContext;
use openssl::ec::{EcGroupRef, EcPoint, PointConversionForm};
use openssl::pkey::{PKey, Private};
use openssl::rand::rand_bytes;
use openssl::sha::Sha256;
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, raw};

/// The key that the message's key is wrapped with.
const ONCE: usize = 32;
/// Room for the longest wrapped key.
const WRAPPED: usize = 40;

/// A message's key, wrapped with another that was made for this one time. Both together open the message, so it is
/// as secret as the message, and it is always equally long.
pub struct Ticket(Box<[u8; Self::LENGTH]>);

impl Ticket {
    /// Its length in bytes.
    pub const LENGTH: usize = ONCE + WRAPPED;

    /// To be sent to the other process.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; Self::LENGTH] {
        &self.0
    }
}

impl From<&[u8; Self::LENGTH]> for Ticket {
    fn from(bytes: &[u8; Self::LENGTH]) -> Self {
        Self(Box::new(*bytes))
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Ticket(..)")
    }
}

/// The message was not opened. There is one reason for everything, and it is not known which: the message is damaged
/// or altered, or its key was for somebody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the encrypted message could not be opened")]
pub struct Failed;

pub(crate) fn unlock(key: &PKey<Private>, header: &KeyHeader) -> Result<Ticket, Error> {
    let mut ticket = Ticket(Box::new([0; Ticket::LENGTH]));
    // What is not written over stays random and looks like the rest.
    rand_bytes(&mut *ticket.0).map_err(|_| Error::library())?;
    let (once, place) = ticket.0.split_at_mut(ONCE);
    // From here on there is only one way to write it. What cannot be read keeps its own, and never fits.
    let header_der = one_form(key, header).unwrap_or_else(|| header.clone());
    let header_der = header_der.to_der().unwrap_or_default();

    // The key it holds if the entry does not fit. OpenSSL has something like it for RSA (implicit rejection), but
    // with a random length, and what had a wrong length failed visibly. It is computed every time.
    let length = header.length.bytes();
    let instead = instead(key, &header_der)?;
    let once_key = AesKey::new_encrypt(once).map_err(|_| Error::Unusable)?;
    wrap_key(
        &once_key,
        None,
        &mut place[..length + 8],
        &instead[..length],
    )
    .map_err(|_| Error::Unusable)?;

    let message = raw::rewrap(&header_der, key, once);
    let wrapped = message.as_deref().and_then(|message| wrapped_key(message));
    if let Some(wrapped) = wrapped.filter(|key| key.len() == length + 8) {
        place[..wrapped.len()].copy_from_slice(wrapped);
    }
    Ok(ticket)
}

/// The same entry as everybody writes it who means the same. **Two ways to write one entry would tell whether it fits:**
/// both give the message's key if it does, and if not, two different ones of [`instead`].
fn one_form(own: &PKey<Private>, header: &KeyHeader) -> Option<KeyHeader> {
    let way = match &header.way {
        Way::Rsa { padding, key } => {
            let start = key.iter().position(|&byte| byte != 0)?;
            let number = &key[start..];
            let zeros = own.size().checked_sub(number.len())?;
            Way::Rsa {
                padding: *padding,
                key: [&vec![0; zeros][..], number].concat(),
            }
        }
        Way::Curve {
            agreement,
            point,
            shared,
            key,
        } => Way::Curve {
            agreement: Agreement {
                // Another name for the same, on every curve there is here.
                cofactor: false,
                ..*agreement
            },
            point: one_point(own.ec_key().ok()?.group(), point)?,
            shared: shared.clone(),
            key: key.clone(),
        },
    };
    Some(KeyHeader {
        length: header.length,
        way,
    })
}

/// The one of the two points with this distance from the axis that has an even height, written in full: both give the
/// same shared key. `None` if this is no point on the curve.
#[must_use]
pub fn one_point(curve: &EcGroupRef, point: &[u8]) -> Option<Vec<u8>> {
    let mut numbers = BigNumContext::new().ok()?;
    let read = EcPoint::from_bytes(curve, point, &mut numbers).ok()?;
    let short = PointConversionForm::COMPRESSED;
    let mut short = read.to_bytes(curve, short, &mut numbers).ok()?;
    *short.first_mut()? = 2;
    let even = EcPoint::from_bytes(curve, &short, &mut numbers).ok()?;
    let long = PointConversionForm::UNCOMPRESSED;
    even.to_bytes(curve, long, &mut numbers).ok()
}

/// A key that nobody can foresee and nobody can tell from a real one. The same entry gives the same, or asking twice
/// would show that it is none.
fn instead(key: &PKey<Private>, header: &[u8]) -> Result<Zeroizing<[u8; 32]>, Error> {
    let own = Zeroizing::new(key.private_key_to_der().map_err(|_| Error::library())?);
    let mut hash = Sha256::new();
    hash.update(b"my-mail: no key fits this entry");
    // Its length keeps the two parts from running into each other.
    hash.update(&(own.len() as u64).to_be_bytes());
    hash.update(&own);
    hash.update(header);
    Ok(Zeroizing::new(hash.finish()))
}

/// Opens the content of a message, all of it at once: nothing is given before the end was seen, and with GCM before
/// it is sure that nothing was altered.
///
/// With CBC an altered message **cannot be told** from a good one, and a wrong key gives rubbish once in 256 times.
/// So what comes out is a stranger's bytes like any other, whoever the message was encrypted for.
///
/// # Errors
/// [`Failed`], for every reason.
pub fn open(
    header: &ContentHeader,
    ticket: &Ticket,
    content: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Failed> {
    let (once, wrapped) = ticket.0.split_at(ONCE);
    let wrapped = wrapped
        .get(..header.cipher.key_length().bytes() + 8)
        .ok_or(Failed)?;
    let message = header.to_der(wrapped).map_err(|_| Failed)?;
    raw::decrypt(&message, once, content).ok_or(Failed)
}
