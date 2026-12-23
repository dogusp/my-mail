//! The outside of a signed message (RFC 5652, section 5), read before OpenSSL sees it.

use serde::{Deserialize, Serialize};

use crate::Refused;
use crate::der::{Element, OCTETS, OID, Reader, SEQUENCE, SET, context, plain_context};
use crate::envelope::{DATA, Pieces};

const SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];
const CONTENT_TYPE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x03];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x04];

/// The most hashes a message may name. The whole content goes through each of them.
const DIGESTS: usize = 8;
const SIGNERS: usize = 32;
/// Also of lists of revoked certificates.
const CERTIFICATES: usize = 100;
const ATTRIBUTES: usize = 100;
/// The longest certificate, and the longest list of signed attributes.
const LONG: usize = 64 * 1024;
/// The longest list of attributes that are not signed: a timestamp with its certificates.
const UNSIGNED: usize = 1024 * 1024;
/// The longest signature: one with an RSA key of 8192 bits.
const SIGNATURE: usize = 1024;

/// A hash function, as far as signatures use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Digest {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
}

const fn rsa(last: u8) -> [u8; 9] {
    [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, last]
}
const fn sha2(last: u8) -> [u8; 9] {
    [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, last]
}

/// Every hash by its own name, and by the name of a signature with it, which some programs write instead.
const DIGEST_NAMES: [(Digest, &[u8]); 12] = [
    (
        Digest::Md5,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05],
    ),
    (Digest::Md5, &rsa(4)),
    (Digest::Sha1, &[0x2b, 0x0e, 0x03, 0x02, 0x1a]),
    (Digest::Sha1, &rsa(5)),
    (Digest::Sha224, &sha2(4)),
    (Digest::Sha224, &rsa(14)),
    (Digest::Sha256, &sha2(1)),
    (Digest::Sha256, &rsa(11)),
    (Digest::Sha384, &sha2(2)),
    (Digest::Sha384, &rsa(12)),
    (Digest::Sha512, &sha2(3)),
    (Digest::Sha512, &rsa(13)),
];

/// The ways to sign: RSA alone, with a hash, and PSS; ECDSA with a hash, and by the name of the key; Ed25519, Ed448.
const SIGNATURES: [&[u8]; 16] = [
    &rsa(1),
    &rsa(4),
    &rsa(5),
    &rsa(10),
    &rsa(11),
    &rsa(12),
    &rsa(13),
    &rsa(14),
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01],
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x01],
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x01],
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02],
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03],
    &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04],
    &[0x2b, 0x65, 0x70],
    &[0x2b, 0x65, 0x71],
];

/// What stands beside a signature and is signed instead of the content, with the content's hash in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attributes {
    /// The content itself was signed.
    Missing,
    /// They say once each what mail has to say: that this is plain content, and its hash.
    Right,
    /// They do not, or say it is something else, a timestamp for example.
    Wrong,
}

/// One signature, before anything was computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Signature {
    /// The hash of the content, or `None` for one my-mail does not know.
    pub digest: Option<Digest>,
    /// Whether my-mail knows the way it was signed.
    pub is_known: bool,
    /// Its attributes.
    pub attributes: Attributes,
}

/// A signed message that was read and not checked.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Signed<'a> {
    /// The content, if it is in the message.
    pub content: Option<Pieces<'a>>,
    /// Every signature, in the order of the message. There is at least one.
    pub signatures: Vec<Signature>,
}

impl<'a> Signed<'a> {
    /// Reads a message as it stands in the mail after base64 is taken off (BER or DER).
    ///
    /// # Errors
    /// [`Refused::NotSigned`] for something else, or if nobody signed; [`Refused::NotMail`] if what is signed is no plain
    /// content; [`Refused::Damaged`], [`Refused::TooLarge`].
    pub fn read(message: &'a [u8]) -> Result<Self, Refused> {
        let mut outer = Reader::new(message).expect(SEQUENCE)?.inside();
        if outer.expect(OID)?.body != SIGNED {
            return Err(Refused::NotSigned);
        }
        let mut inner = outer.expect(context(0))?.inside();
        outer.end()?;
        let mut fields = inner.expect(SEQUENCE)?.inside();
        inner.end()?;

        fields.expect(crate::der::INTEGER)?;
        for digest in list(fields.expect(SET)?, DIGESTS)? {
            // Unknown ones may be there for somebody else's signature.
            digest.inside().expect(OID)?;
        }
        let mut content = fields.expect(SEQUENCE)?.inside();
        if content.expect(OID)?.body != DATA {
            return Err(Refused::NotMail);
        }
        let text = content
            .maybe(context(0))?
            .map(|text| {
                let mut text = text.inside();
                let pieces = Pieces::of(text.next()?.ok_or(Refused::Damaged)?, OCTETS)?;
                text.end()?;
                Ok::<_, Refused>(pieces)
            })
            .transpose()?;
        content.end()?;
        for tag in [context(0), context(1)] {
            if let Some(all) = fields.maybe(tag)? {
                let all = list(all, CERTIFICATES)?;
                if tag == context(0) && all.iter().any(|one| one.whole.len() > LONG) {
                    return Err(Refused::TooLarge);
                }
            }
        }
        let signatures = list(fields.expect(SET)?, SIGNERS)?
            .into_iter()
            .map(signature)
            .collect::<Result<Vec<_>, _>>()?;
        fields.end()?;
        if signatures.is_empty() {
            return Err(Refused::NotSigned);
        }
        Ok(Self {
            content: text,
            signatures,
        })
    }
}

/// The values in another, if they are not more than this.
fn list(all: Element<'_>, most: usize) -> Result<Vec<Element<'_>>, Refused> {
    let mut found = Vec::new();
    let mut rest = all.inside();
    while let Some(one) = rest.next()? {
        if found.len() == most {
            return Err(Refused::TooLarge);
        }
        found.push(one);
    }
    Ok(found)
}

fn signature(one: Element<'_>) -> Result<Signature, Refused> {
    if !one.is(SEQUENCE) {
        return Err(Refused::Damaged);
    }
    let mut fields = one.inside();
    fields.expect(crate::der::INTEGER)?;
    let name = fields.next()?.ok_or(Refused::Damaged)?;
    if !name.is(SEQUENCE) && !name.is(plain_context(0)) {
        return Err(Refused::Damaged);
    }
    let digest = fields.expect(SEQUENCE)?.inside().expect(OID)?.body;
    let attributes = match fields.maybe(context(0))? {
        None => Attributes::Missing,
        Some(all) if all.whole.len() > LONG => return Err(Refused::TooLarge),
        Some(all) => {
            let all = list(all, ATTRIBUTES)?;
            let is_data =
                the_one(&all, CONTENT_TYPE)?.is_some_and(|one| one.is(OID) && one.body == DATA);
            let has_hash = the_one(&all, MESSAGE_DIGEST)?.is_some_and(|one| one.is(OCTETS));
            if is_data && has_hash {
                Attributes::Right
            } else {
                Attributes::Wrong
            }
        }
    };
    let way = fields.expect(SEQUENCE)?.inside().expect(OID)?.body;
    if fields.expect(OCTETS)?.body.len() > SIGNATURE {
        return Err(Refused::TooLarge);
    }
    if let Some(all) = fields.maybe(context(1))? {
        if all.whole.len() > UNSIGNED {
            return Err(Refused::TooLarge);
        }
        list(all, ATTRIBUTES)?;
    }
    fields.end()?;
    Ok(Signature {
        digest: DIGEST_NAMES
            .iter()
            .find(|(_, name)| *name == digest)
            .map(|(digest, _)| *digest),
        is_known: SIGNATURES.contains(&way),
        attributes,
    })
}

/// The value of the attribute with this name, if there is exactly one of both.
fn the_one<'a>(all: &[Element<'a>], name: &[u8]) -> Result<Option<Element<'a>>, Refused> {
    let mut found = None;
    for one in all {
        let mut parts = one.inside();
        if parts.expect(OID)?.body != name {
            continue;
        }
        let values = list(parts.expect(SET)?, ATTRIBUTES)?;
        parts.end()?;
        match (&values[..], found) {
            ([value], None) => found = Some(*value),
            _ => return Ok(None),
        }
    }
    Ok(found)
}

/// Whether content is in truth the attributes of a signature.
///
/// A signature is made over the content or over its attributes, and nothing in it says which. So who has a message
/// with attributes can take them out and pass them on as the content of one without: the signature fits, and the
/// signer never wrote such a message.
#[must_use]
pub fn is_attributes(content: &[u8]) -> bool {
    let mut reader = Reader::new(content);
    let Ok(all) = reader.expect(SET) else {
        return false;
    };
    let mut all = all.inside();
    while let Ok(Some(one)) = all.next() {
        if one.is(SEQUENCE)
            && one
                .inside()
                .expect(OID)
                .is_ok_and(|name| [CONTENT_TYPE, MESSAGE_DIGEST].contains(&name.body))
        {
            return true;
        }
    }
    false
}
