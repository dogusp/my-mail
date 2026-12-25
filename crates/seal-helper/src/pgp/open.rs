//! Opening an encrypted message in two steps, in two processes.

use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};

use my_mail_confine::Secret;
use my_mail_openssl_cms::one_point;
use my_mail_seal::LAYERS;
use my_mail_seal::facts::PgpSignature;
use my_mail_seal::pgp::{Cipher, Entry, Fingerprint, KeyHeader, Lock, Values};
use my_mail_seal::protocol::{Locked, PGP_TICKET, Why};
use openssl::ec::EcGroup;
use openssl::nid::Nid;
use sequoia_openpgp as openpgp;
use sequoia_openpgp::crypto::mpi::{Ciphertext, MPI, PublicKey};
use sequoia_openpgp::crypto::{Decryptor as _, KeyPair, SessionKey};
use sequoia_openpgp::packet::{PKESK, SKESK, Signature};
use sequoia_openpgp::parse::stream::{
    self, DecryptionHelper, DecryptorBuilder, MessageStructure, VerificationHelper,
};
use sequoia_openpgp::parse::{PacketParser, Parse};
use sequoia_openpgp::serialize::{MarshalInto, Serialize as _};
use sequoia_openpgp::types::{Curve, HashAlgorithm, SymmetricAlgorithm};
use sequoia_openpgp::{Cert, KeyHandle, Packet};
use zeroize::Zeroizing;

use super::check::{Inquiry, SIGNATURES, Signers, beside};
use super::{keys, policy};
use crate::library;
use crate::smime::time;

/// The most that comes out of one message.
const CONTENT: usize = 512 * 1024 * 1024;
/// How many times larger than the message its content may be, by compression.
const GROWTH: usize = 100;
/// What a small message may always grow to.
const SMALL: usize = 10 * 1024 * 1024;

/// Takes the message's key out of the one entry.
///
/// **It never says that something did not fit.** The ticket holds a key then too, always the same one for the same
/// entry, for the cipher every program uses. Otherwise whoever writes a message could learn from the answers, up to the
/// key of an old message (Bleichenbacher).
///
/// One thing can be seen by who has the ticket: a key for *another* cipher than AES-256 did fit. That takes an entry
/// whose filling, cipher, length and check sum are all right, which nobody hits who does not know what is in it.
pub(crate) fn unlock(own: &Locked, part: &Fingerprint, header: &KeyHeader) -> Result<Secret, Why> {
    ticket(&mut keys::part(own, part)?, header)
}

fn ticket(pair: &mut KeyPair, header: &KeyHeader) -> Result<Secret, Why> {
    // From here on there is only one way to write it. What cannot be read keeps its own, and never fits.
    let once = one_form(pair, header);
    let header = once.as_ref().unwrap_or(header);
    // Computed every time, and first.
    let mut ticket = instead(pair, header)?;
    if let Some((cipher, key)) = message_key(pair, header) {
        ticket[1..].fill(0);
        ticket[0] = cipher.number();
        ticket[1..=key.len()].copy_from_slice(&key);
    }
    Ok(ticket)
}

/// The same entry as everybody writes it who means the same. **Two ways to write one entry would tell whether it fits:**
/// both give the message's key if it does, and if not, two different ones of [`instead`].
fn one_form(pair: &KeyPair, header: &KeyHeader) -> Option<KeyHeader> {
    let values = match &header.entry.values {
        Values::Rsa(number) => {
            let start = number.iter().position(|&byte| byte != 0)?;
            Values::Rsa(number[start..].to_vec())
        }
        Values::Ecdh { point, key } => {
            let PublicKey::ECDH { curve, .. } = pair.public().mpis() else {
                return None;
            };
            Values::Ecdh {
                point: match curve {
                    Curve::Cv25519 => one_number(point)?,
                    _ => one_point(&*EcGroup::from_curve_name(named(curve)?).ok()?, point)?,
                },
                key: key.clone(),
            }
        }
        // With these the point as it is written goes into the key.
        openly => openly.clone(),
    };
    Some(KeyHeader {
        entry: Entry {
            to: header.entry.to,
            values,
        },
        lock: header.lock,
    })
}

fn named(curve: &Curve) -> Option<Nid> {
    match curve {
        Curve::NistP256 => Some(Nid::X9_62_PRIME256V1),
        Curve::NistP384 => Some(Nid::SECP384R1),
        Curve::NistP521 => Some(Nid::SECP521R1),
        Curve::BrainpoolP256 => Some(Nid::BRAINPOOL_P256R1),
        Curve::BrainpoolP384 => Some(Nid::BRAINPOOL_P384R1),
        Curve::BrainpoolP512 => Some(Nid::BRAINPOOL_P512R1),
        _ => None,
    }
}

/// The same for X25519, where a point is one number, the lowest byte first: its last bit does not count, and from
/// 2^255 - 19 on the numbers begin anew.
fn one_number(point: &[u8]) -> Option<Vec<u8>> {
    let mut number: [u8; 32] = point.strip_prefix(&[0x40])?.try_into().ok()?;
    number[31] &= 0x7f;
    if number[0] >= 0xed && number[1..31] == [0xff; 30] && number[31] == 0x7f {
        let small = number[0] - 0xed;
        number = [0; 32];
        number[0] = small;
    }
    Some([&[0x40][..], &number].concat())
}

/// The cipher and the key in the entry, if it is for this private key.
fn message_key(pair: &mut KeyPair, header: &KeyHeader) -> Option<(Cipher, SessionKey)> {
    let mpi = |bytes: &[u8]| MPI::new(bytes);
    let entry = match &header.entry.values {
        Values::Rsa(number) => Ciphertext::RSA { c: mpi(number) },
        Values::Ecdh { point, key } => Ciphertext::ECDH {
            e: mpi(point),
            key: key.clone().into(),
        },
        Values::X25519 { point, key, .. } => Ciphertext::X25519 {
            e: Box::new(point.as_slice().try_into().ok()?),
            key: key.clone().into(),
        },
        Values::X448 { point, key, .. } => Ciphertext::X448 {
            e: Box::new(point.as_slice().try_into().ok()?),
            key: key.clone().into(),
        },
    };
    // Not `PKESK::decrypt`: that takes for granted that what comes out has a length, and OpenSSL answers a wrong RSA
    // entry with something of any length, also none. The library may trip over other things a stranger writes; that
    // is no answer either.
    let plain = unless_it_trips(|| pair.decrypt(&entry, None).ok())?;
    let mut key = &plain[..];
    if matches!(header.entry.values, Values::Rsa(_) | Values::Ecdh { .. }) {
        let (rest, sum) = key.split_last_chunk::<2>()?;
        key = rest;
        if header.lock == Lock::V1 {
            key = key.get(1..)?;
        }
        let real = key
            .iter()
            .fold(0_u16, |sum, &byte| sum.wrapping_add(byte.into()));
        if real != u16::from_be_bytes(*sum) {
            return None;
        }
    }
    let cipher = match header.cipher() {
        Some(cipher) => cipher,
        None => Cipher::numbered(*plain.first()?)?,
    };
    (key.len() == cipher.key_length()).then(|| (cipher, key.into()))
}

/// What the library answers; nothing also when it panics, or that would show which entries do not fit.
fn unless_it_trips<T>(ask: impl FnOnce() -> Option<T>) -> Option<T> {
    catch_unwind(AssertUnwindSafe(ask)).ok().flatten()
}

/// A ticket that nobody can foresee and nobody can tell from a real one. The same entry gives the same, or asking twice
/// would show that it is none.
fn instead(pair: &KeyPair, header: &KeyHeader) -> Result<Secret, Why> {
    let own = pair.secret().map(MarshalInto::to_vec);
    let own = Zeroizing::new(own.map_err(|_| library())?);
    let hash = HashAlgorithm::SHA256.context().map_err(|_| library())?;
    let mut hash = hash.for_digest();
    hash.update(b"my-mail: no key fits this entry");
    // Its length keeps the two parts from running into each other.
    hash.update(&(own.len() as u64).to_be_bytes());
    hash.update(&own);
    // Not for whom the message says it is, nor by which kind of seal or cipher it is locked: the same key fits then
    // too. Only what decides whether an entry fits, and that is besides its values how long its key has to be.
    let length = header.cipher().map_or(0, Cipher::key_length);
    let (point, key) = match &header.entry.values {
        Values::Rsa(number) => (&number[..], &[][..]),
        Values::Ecdh { point, key }
        | Values::X25519 { point, key, .. }
        | Values::X448 { point, key, .. } => (&point[..], &key[..]),
    };
    hash.update(&[header.entry.values.algorithm()]);
    hash.update(&(length as u64).to_be_bytes());
    hash.update(&(point.len() as u64).to_be_bytes());
    hash.update(point);
    hash.update(key);
    let cipher = header.cipher().unwrap_or(Cipher::Aes256);
    let mut ticket = Secret::zeros(PGP_TICKET);
    hash.digest(&mut ticket[1..]).map_err(|_| library())?;
    ticket[0] = cipher.number();
    ticket[1 + cipher.key_length()..].fill(0);
    Ok(ticket)
}

/// Opens a message, and looks at every signature in it. Nothing is given before its end was seen and it is sure that
/// nothing was altered. `None` for every reason.
pub(crate) fn open(
    ticket: &Secret,
    signers: &[Vec<u8>],
    readers: Vec<Fingerprint>,
    now: i64,
    message: &[u8],
) -> Option<(Vec<u8>, Cipher, Vec<PgpSignature>)> {
    let (&number, key) = ticket.split_first()?;
    let cipher = Cipher::numbered(number)?;
    let key = key.get(..cipher.key_length())?;
    let now = time(now)?;
    let policy = policy();
    let helper = Opener {
        signers: Signers::new(signers, readers, now),
        key: Some((cipher, key.into())),
        signatures: Vec::new(),
        before: Vec::new(),
        has_begun: false,
    };
    let opened = DecryptorBuilder::from_bytes(message).ok()?;
    let mut opened = opened.with_policy(&policy, now, helper).ok()?;
    let room = CONTENT.min(message.len().saturating_mul(GROWTH).max(SMALL));
    let text = whole(&mut opened, room, stream::Decryptor::message_processed)?;
    let Opener {
        signers,
        signatures,
        before,
        ..
    } = opened.into_helper();
    if before.is_empty() {
        return Some((text, cipher, signatures));
    }
    let mut packets = Vec::new();
    for one in before {
        Packet::from(one).serialize(&mut packets).ok()?;
    }
    let mut found = beside(&packets, signers, &text).ok()?;
    found.extend(signatures);
    (found.len() <= SIGNATURES).then_some((text, cipher, found))
}

/// Everything there is to read, if it is no more than there is room for. Sequoia gives the beginning of a long message
/// before it has seen the end, so the end alone does not say that all of it was checked: `is_checked` does.
fn whole<R: Read>(
    from: &mut R,
    room: usize,
    is_checked: impl FnOnce(&R) -> bool,
) -> Option<Vec<u8>> {
    // In pieces: one row that grows would take twice its size for a moment.
    let (mut pieces, mut length) = (Vec::new(), 0);
    loop {
        let mut piece = Vec::new();
        let read = from.by_ref().take(1024 * 1024).read_to_end(&mut piece);
        length += read.ok()?;
        if length > room {
            return None;
        }
        if piece.is_empty() {
            return is_checked(from).then(|| pieces.concat());
        }
        pieces.push(piece);
    }
}

/// Gives Sequoia the message's key, once, and takes down who signed.
struct Opener {
    signers: Signers,
    key: Option<(Cipher, SessionKey)>,
    signatures: Vec<PgpSignature>,
    /// Signatures that stand before the content without having been announced, as old programs write them and others
    /// still read them. Sequoia finds them wrong, because it has no hash for them; they are checked like those beside
    /// the content.
    before: Vec<Signature>,
    has_begun: bool,
}

impl VerificationHelper for Opener {
    fn inspect(&mut self, at: &PacketParser<'_>) -> openpgp::Result<()> {
        match &at.packet {
            Packet::Signature(one) if !self.has_begun => {
                if self.before.len() == SIGNATURES {
                    return Err(openpgp::Error::ManipulatedMessage.into());
                }
                self.before.push(one.clone());
            }
            Packet::Literal(_) => self.has_begun = true,
            _ => {}
        }
        Ok(())
    }

    fn get_certs(&mut self, _: &[KeyHandle]) -> openpgp::Result<Vec<Cert>> {
        Ok(self.signers.keys.clone())
    }

    fn check(&mut self, structure: MessageStructure<'_>) -> openpgp::Result<()> {
        if structure.iter().count() > LAYERS {
            return Err(openpgp::Error::ManipulatedMessage.into());
        }
        self.signatures = Inquiry::new(&self.signers).all(structure, &self.before)?;
        Ok(())
    }
}

impl DecryptionHelper for Opener {
    fn decrypt(
        &mut self,
        entries: &[PKESK],
        _: &[SKESK],
        _: Option<SymmetricAlgorithm>,
        open: &mut dyn FnMut(Option<SymmetricAlgorithm>, &SessionKey) -> bool,
    ) -> openpgp::Result<Option<Cert>> {
        // It is asked again for a message inside this one, and that gets nothing.
        let (cipher, key) = self.key.take().ok_or(openpgp::Error::ManipulatedMessage)?;
        // The second kind of lock says the cipher itself, and then it may not be said twice.
        let is_said = matches!(entries.first(), Some(PKESK::V6(_)));
        open((!is_said).then(|| cipher.number().into()), &key);
        // Whether a signature is for us is looked at in `check`, for every way it can come.
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
