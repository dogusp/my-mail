//! Signing and encrypting what we wrote.

use std::io::Write;

use my_mail_seal::protocol::{Locked, Unfit, Why};
use sequoia_openpgp as openpgp;
use sequoia_openpgp::armor::Kind;
use sequoia_openpgp::packet::{Literal, OnePassSig, Signature};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::serialize::Serialize;
use sequoia_openpgp::serialize::stream::{Armorer, Encryptor, Message, Signer};
use sequoia_openpgp::types::{DataFormat, HashAlgorithm, SymmetricAlgorithm};
use sequoia_openpgp::{Cert, Packet, PacketPile};

use super::{keys, policy};
use crate::smime::{reader, time};

/// Signs the content byte for byte, and gives the signature alone, as text.
pub(crate) fn sign(own: &Locked, now: i64, content: &[u8]) -> Result<Vec<u8>, Why> {
    let now = time(now).ok_or(Why::Unusable)?;
    let mut out = Vec::new();
    let text = Armorer::new(Message::new(&mut out)).kind(Kind::Signature);
    let text = text.build().map_err(|_| Why::Library)?;
    let signer = Signer::new(text, keys::signer(own, now)?)
        .and_then(|signer| signer.hash_algo(HashAlgorithm::SHA512))
        .map_err(|_| Why::Library)?;
    let mut signer = signer
        .creation_time(now)
        .detached()
        .build()
        .map_err(|_| Why::Library)?;
    signer.write_all(content).map_err(|_| Why::Library)?;
    signer.finalize().map_err(|_| Why::Library)?;
    Ok(out)
}

/// Encrypts for everybody, with AES-256, and puts our signature inside. It gets the newer lock only if all of them say
/// that they can read it, and it is not compressed: how small something gets can give away what is in it.
///
/// The signature does not say for whom it was made: that would show each of them the others, also those in Bcc.
pub(crate) fn seal(
    signature: Option<&[u8]>,
    readers: &[Vec<u8>],
    now: i64,
    content: &[u8],
) -> Result<Vec<u8>, Why> {
    let now = time(now).ok_or(Why::Unusable)?;
    let policy = policy();
    let read = |(at, one): (usize, &Vec<u8>)| {
        Cert::from_bytes(one).map_err(|_| reader(at, Unfit::Damaged))
    };
    let certs = readers.iter().enumerate().map(read);
    let certs = certs.collect::<Result<Vec<_>, _>>()?;
    let mut parts = Vec::new();
    for (at, cert) in certs.iter().enumerate() {
        // Everybody, or nobody: a message that one of them cannot read is not made.
        let valid = keys::in_order(cert, &certs, &policy, now).map_err(|why| reader(at, why))?;
        let usable = keys::usable(&valid, &certs, keys::is_for_mail);
        parts.extend(usable.map_err(|why| reader(at, why))?);
    }
    if parts.is_empty() {
        return Err(Why::Unusable);
    }
    let mut out = Vec::new();
    let text = Armorer::new(Message::new(&mut out)).kind(Kind::Message);
    let text = text.build().map_err(|_| Why::Library)?;
    let sealed = Encryptor::for_recipients(text, parts).symmetric_algo(SymmetricAlgorithm::AES256);
    let mut sealed = sealed.build().map_err(|_| Why::Library)?;
    let signature = signature.map(read_signature).transpose()?;
    inside(&mut sealed, signature, content).map_err(|_| Why::Library)?;
    sealed.finalize().map_err(|_| Why::Library)?;
    Ok(out)
}

/// What is encrypted: the content, between what announces its signature and the signature. The other way to sign, with
/// the signature before it, is not taken by every program.
fn inside(
    out: &mut Message<'_>,
    signature: Option<Signature>,
    content: &[u8],
) -> openpgp::Result<()> {
    if let Some(signature) = &signature {
        let mut announced = OnePassSig::try_from(signature)?;
        announced.set_last(true);
        Packet::from(announced).serialize(out)?;
    }
    let mut literal = Literal::new(DataFormat::Binary);
    literal.set_body(content.to_vec());
    Packet::from(literal).serialize(out)?;
    signature.map_or(Ok(()), |one| Packet::from(one).serialize(out))
}

/// Our own signature, and nothing beside it.
fn read_signature(packets: &[u8]) -> Result<Signature, Why> {
    let read = PacketPile::from_bytes(packets).map_err(|_| Why::Library)?;
    let mut all = read.into_children();
    match (all.next(), all.next()) {
        (Some(Packet::Signature(one)), None) => Ok(one),
        _ => Err(Why::Library),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_encrypted_for_nobody() {
        assert_eq!(seal(None, &[], 1, b"text"), Err(Why::Unusable));
        assert_eq!(read_signature(&[]), Err(Why::Library));
    }
}
