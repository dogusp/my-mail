//! What a signature comes to, and what a key says about itself.

use std::time::SystemTime;

use my_mail_cms_envelope::Digest;
use my_mail_seal::facts::{PgpSignature, PgpState, WhyWithdrawn, Withdrawn};
use my_mail_seal::pgp::{Fingerprint, KeyName};
use my_mail_seal::protocol::Why;
use sequoia_openpgp as openpgp;
use sequoia_openpgp::cert::ValidCert;
use sequoia_openpgp::cert::amalgamation::ValidAmalgamation as _;
use sequoia_openpgp::packet::Signature;
use sequoia_openpgp::packet::key::{PublicParts, UnspecifiedRole};
use sequoia_openpgp::packet::{Key, UserID};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::parse::stream::{
    DetachedVerifierBuilder, GoodChecksum, MessageLayer, MessageStructure, VerificationError,
    VerificationHelper, VerificationResult,
};
use sequoia_openpgp::types::{
    HashAlgorithm, PublicKeyAlgorithm, RevocationStatus, RevocationType, SignatureType,
};
use sequoia_openpgp::{Cert, KeyHandle};

use super::policy;
use crate::smime::time;

/// The most signatures of one message.
pub(super) const SIGNATURES: usize = 32;
/// The shortest key of the older kinds that proves anything.
const BITS: usize = 2048;

/// The keys that may have signed.
pub(super) struct Signers {
    pub(super) keys: Vec<Cert>,
    /// Our own keys.
    readers: Vec<Fingerprint>,
    now: SystemTime,
}

impl Signers {
    /// One that cannot be read is nobody's: the others still serve. **Copies of one key are put together:** what any of them says
    /// counts, or whoever sends an older one along would undo that the key was taken back.
    pub(super) fn new(keys: &[Vec<u8>], readers: Vec<Fingerprint>, now: SystemTime) -> Self {
        Self {
            keys: one_of_each(keys.iter().filter_map(|key| Cert::from_bytes(key).ok())),
            readers,
            now,
        }
    }
}

/// The keys in their order, all copies of one as one.
pub(super) fn one_of_each(keys: impl Iterator<Item = Cert>) -> Vec<Cert> {
    let mut found: Vec<Cert> = Vec::new();
    for key in keys {
        match found
            .iter_mut()
            .find(|one| one.fingerprint() == key.fingerprint())
        {
            // It fails for two different keys alone.
            Some(known) => {
                *known = known
                    .clone()
                    .merge_public(key)
                    .unwrap_or_else(|_| known.clone());
            }
            None => found.push(key),
        }
    }
    found
}

/// Checks signatures that stand beside the content.
pub(crate) fn check(
    signatures: &[u8],
    keys: &[Vec<u8>],
    readers: Vec<Fingerprint>,
    now: i64,
    content: &[u8],
) -> Result<Vec<PgpSignature>, Why> {
    let now = time(now).ok_or(Why::Unusable)?;
    beside(signatures, Signers::new(keys, readers, now), content)
}

pub(super) fn beside(
    signatures: &[u8],
    signers: Signers,
    content: &[u8],
) -> Result<Vec<PgpSignature>, Why> {
    let now = signers.now;
    let policy = policy();
    let checker = Checker {
        signers,
        found: Vec::new(),
    };
    let builder = DetachedVerifierBuilder::from_bytes(signatures).map_err(|_| Why::Damaged)?;
    let verifier = builder.with_policy(&policy, now, checker);
    let mut verifier = verifier.map_err(|_| Why::Damaged)?;
    verifier.verify_bytes(content).map_err(|_| Why::Damaged)?;
    let found = verifier.into_helper().found;
    if found.is_empty() {
        return Err(Why::Damaged);
    }
    Ok(found)
}

struct Checker {
    signers: Signers,
    found: Vec<PgpSignature>,
}

impl VerificationHelper for Checker {
    fn get_certs(&mut self, _: &[KeyHandle]) -> openpgp::Result<Vec<Cert>> {
        Ok(self.signers.keys.clone())
    }

    fn check(&mut self, structure: MessageStructure<'_>) -> openpgp::Result<()> {
        self.found = Inquiry::new(&self.signers).all(structure, &[])?;
        Ok(())
    }
}

/// Goes through what Sequoia says of each signature.
pub(super) struct Inquiry<'a> {
    signers: &'a Signers,
}

impl<'a> Inquiry<'a> {
    pub(super) fn new(signers: &'a Signers) -> Self {
        Self { signers }
    }

    /// All but those of `left_out`.
    pub(super) fn all(
        &self,
        structure: MessageStructure<'_>,
        left_out: &[Signature],
    ) -> openpgp::Result<Vec<PgpSignature>> {
        let mut found = Vec::new();
        for layer in structure {
            let MessageLayer::SignatureGroup { results } = layer else {
                continue;
            };
            if found.len() + results.len() > SIGNATURES {
                return Err(openpgp::Error::ManipulatedMessage.into());
            }
            let is_meant = |one: &&VerificationResult<'_>| {
                signature(one).is_none_or(|one| !left_out.contains(one))
            };
            found.extend(results.iter().filter(is_meant).map(|one| self.one(one)));
        }
        Ok(found)
    }

    fn one(&self, result: &VerificationResult<'_>) -> PgpSignature {
        match result {
            Ok(GoodChecksum { sig, ka }) => {
                let state = fits(sig.hash_algo(), ka.key(), self.is_for_others(sig));
                self.facts(state, sig, Some((ka.cert(), ka.key())))
            }
            Err(VerificationError::MissingKey { sig }) => {
                self.facts(PgpState::UnknownKey, sig, None)
            }
            Err(VerificationError::UnboundKey { sig, cert, error }) => {
                let state = if is_policy(error) {
                    PgpState::TooWeak
                } else {
                    PgpState::UnfitKey
                };
                self.facts(
                    state,
                    sig,
                    Some((cert, cert.primary_key().key().role_as_unspecified())),
                )
            }
            Err(VerificationError::BadKey { sig, ka, .. }) => {
                self.facts(PgpState::UnfitKey, sig, Some((ka.cert(), ka.key())))
            }
            Err(VerificationError::BadSignature { sig, ka, error }) => {
                self.facts(why_bad(error), sig, Some((ka.cert(), ka.key())))
            }
            Err(VerificationError::MalformedSignature { sig, .. }) => {
                self.facts(PgpState::Unsupported, sig, None)
            }
            Err(_) => PgpSignature {
                state: PgpState::Unsupported,
                key: None,
                named: None,
                digest: None,
                is_of_text: false,
                claimed_time: None,
                addresses: Vec::new(),
                withdrawn: None,
                ended: None,
            },
        }
    }

    /// Whether it says who it was made for, and names no key of ours.
    fn is_for_others(&self, signature: &Signature) -> bool {
        let mut named = signature.intended_recipients().peekable();
        let is_ours = |one: &openpgp::Fingerprint| {
            name(one).is_some_and(|one| self.signers.readers.contains(&one))
        };
        named.peek().is_some() && !named.any(is_ours)
    }

    fn facts(
        &self,
        state: PgpState,
        signature: &Signature,
        signer: Option<(&Cert, &Key<PublicParts, UnspecifiedRole>)>,
    ) -> PgpSignature {
        let made = signature.signature_creation_time();
        let mut facts = PgpSignature {
            state,
            key: signer.and_then(|(cert, _)| name(&cert.fingerprint())),
            named: issuer(signature),
            digest: digest(signature.hash_algo()),
            is_of_text: signature.typ() == SignatureType::Text,
            claimed_time: made.map(seconds),
            addresses: Vec::new(),
            withdrawn: None,
            ended: None,
        };
        if let Some((cert, key)) = signer {
            let about = About::new(cert, Some(key), &self.signers.keys, self.signers.now);
            facts.addresses = about.addresses;
            facts.withdrawn = about.withdrawn;
            facts.ended = about.ended;
        }
        facts
    }
}

/// The signature that a result is about.
fn signature<'a>(result: &'a VerificationResult<'a>) -> Option<&'a Signature> {
    match result {
        Ok(GoodChecksum { sig, .. })
        | Err(
            VerificationError::MalformedSignature { sig, .. }
            | VerificationError::MissingKey { sig }
            | VerificationError::UnboundKey { sig, .. }
            | VerificationError::BadKey { sig, .. }
            | VerificationError::BadSignature { sig, .. },
        ) => Some(sig),
        Err(_) => None,
    }
}

/// What a signature is worth that fits its content.
fn fits(
    hash: HashAlgorithm,
    key: &Key<PublicParts, UnspecifiedRole>,
    is_for_others: bool,
) -> PgpState {
    if is_weak(hash) || is_short(key) {
        PgpState::TooWeak
    } else if is_for_others {
        PgpState::ForOthers
    } else {
        PgpState::Fits
    }
}

/// What a key says about itself, by what is known now.
pub(super) struct About {
    pub(super) names: Vec<String>,
    pub(super) addresses: Vec<String>,
    pub(super) withdrawn: Option<Withdrawn>,
    pub(super) ended: Option<i64>,
}

impl About {
    /// About a key as a whole, and the one part of it that is meant. Somebody among `others` may have taken it back in
    /// the owner's name.
    pub(super) fn new(
        cert: &Cert,
        part: Option<&Key<PublicParts, UnspecifiedRole>>,
        others: &[Cert],
        now: SystemTime,
    ) -> Self {
        let policy = policy();
        // The worst counts, whether the whole was taken back or the part.
        let mut withdrawn: Vec<_> = taken_back(&cert.revocation_status(&policy, now)).collect();
        let mut ended = None;
        let (mut names, mut addresses) = (Vec::new(), Vec::new());
        let is_meant = |key: &Fingerprint| {
            let part = part.and_then(|part| name(&part.fingerprint()));
            Some(*key) == part || Some(*key) == name(&cert.fingerprint())
        };
        withdrawn.extend(by_named(cert, &is_meant, others));
        if let Ok(valid) = cert.with_policy(&policy, now) {
            for user in own_names(&valid) {
                names.push(String::from_utf8_lossy(user.value()).into_owned());
                addresses.extend(user.email().ok().flatten().map(ToOwned::to_owned));
            }
            for key in valid.keys() {
                if name(&key.key().fingerprint()).is_some_and(|key| is_meant(&key)) {
                    withdrawn.extend(taken_back(&key.revocation_status()));
                    let end = key.key_expiration_time().map(seconds);
                    ended = [ended, end].into_iter().flatten().min();
                }
            }
        }
        Self {
            names,
            addresses,
            withdrawn: worst(withdrawn),
            ended,
        }
    }
}

/// The names that the key itself confirms and has not taken back.
fn own_names<'a>(valid: &ValidCert<'a>) -> impl Iterator<Item = &'a UserID> {
    valid.userids().filter_map(|one| {
        let is_back = matches!(one.revocation_status(), RevocationStatus::Revoked(_));
        (!is_back).then(|| one.userid())
    })
}

fn taken_back(status: &RevocationStatus<'_>) -> impl Iterator<Item = Withdrawn> + use<> {
    let own = match status {
        RevocationStatus::Revoked(signatures) => signatures.iter().map(|one| reason(one)).collect(),
        // `by_named` looks at these: Sequoia says it of everything that anybody attached.
        RevocationStatus::CouldBe(_) | RevocationStatus::NotAsFarAsWeKnow => Vec::new(),
    };
    own.into_iter()
}

fn reason(revocation: &Signature) -> Withdrawn {
    let is_retired = revocation
        .reason_for_revocation()
        .is_some_and(|(why, _)| why.revocation_type() == RevocationType::Soft);
    Withdrawn {
        when: revocation.signature_creation_time().map(seconds),
        why: if is_retired {
            WhyWithdrawn::Retired
        } else {
            WhyWithdrawn::Unsafe
        },
    }
}

/// The worst reason counts, and of those the first time.
fn worst(all: Vec<Withdrawn>) -> Option<Withdrawn> {
    let rank = |why| match why {
        // Certificates alone have the other.
        WhyWithdrawn::Unsafe | WhyWithdrawn::Other => 0,
        WhyWithdrawn::Unchecked => 1,
        WhyWithdrawn::Retired => 2,
    };
    all.into_iter().min_by_key(|one| (rank(one.why), one.when))
}

/// What somebody took back whom the owner named for that in the key. It is checked if his key is among `others`; if not,
/// that is said. What anybody else attached counts for nothing.
fn by_named(
    cert: &Cert,
    is_meant: &dyn Fn(&Fingerprint) -> bool,
    others: &[Cert],
) -> Vec<Withdrawn> {
    let policy = policy();
    let named: Vec<_> = cert
        .revocation_keys(&policy)
        .map(|one| one.revoker().1)
        .collect();
    let primary = cert.primary_key().key();
    let judge = |revocation: &Signature, fits: &dyn Fn(&Cert) -> bool| {
        let by: Vec<_> = named
            .iter()
            .filter(|&&one| {
                let issuers = revocation.get_issuers();
                issuers
                    .iter()
                    .any(|issuer| issuer.aliases(KeyHandle::from(one)))
            })
            .collect();
        if by.is_empty() {
            return None;
        }
        let known: Vec<_> = others
            .iter()
            .filter(|other| by.iter().any(|&&one| *one == other.fingerprint()))
            .collect();
        if known.is_empty() {
            let why = WhyWithdrawn::Unchecked;
            return Some(Withdrawn {
                why,
                ..reason(revocation)
            });
        }
        known.into_iter().any(fits).then(|| reason(revocation))
    };
    let whole = cert.primary_key();
    let whole = whole.other_revocations().filter_map(|one| {
        judge(one, &|by| {
            let key = by.primary_key().key();
            one.verify_primary_key_revocation(key, primary).is_ok()
        })
    });
    let mut found: Vec<_> = whole.collect();
    for part in cert.keys().subkeys() {
        let key = part.key();
        if !name(&key.fingerprint()).is_some_and(|key| is_meant(&key)) {
            continue;
        }
        found.extend(part.other_revocations().filter_map(|one| {
            judge(one, &|by| {
                let by = by.primary_key().key();
                one.verify_subkey_revocation(by, primary, key).is_ok()
            })
        }));
    }
    found
}

fn why_bad(error: &openpgp::anyhow::Error) -> PgpState {
    use openpgp::Error;
    match error.downcast_ref() {
        Some(Error::Expired(_) | Error::NotYetLive(_)) => PgpState::OutOfTime,
        Some(Error::PolicyViolation(..)) => PgpState::TooWeak,
        Some(
            Error::UnsupportedHashAlgorithm(_)
            | Error::UnsupportedPublicKeyAlgorithm(_)
            | Error::UnsupportedEllipticCurve(_)
            | Error::UnsupportedSignatureType(_),
        ) => PgpState::Unsupported,
        _ => PgpState::Wrong,
    }
}

pub(super) fn is_policy(error: &openpgp::anyhow::Error) -> bool {
    matches!(
        error.downcast_ref(),
        Some(openpgp::Error::PolicyViolation(..))
    )
}

/// Hashes that can be forged, also in a signature that says it is old. Sequoia's rules refuse them too, by dates of its
/// own; this does not depend on those.
fn is_weak(hash: HashAlgorithm) -> bool {
    matches!(
        hash,
        HashAlgorithm::MD5 | HashAlgorithm::SHA1 | HashAlgorithm::RipeMD
    )
}

/// Whether a key of one of the older kinds is too short.
pub(super) fn is_short(key: &Key<PublicParts, UnspecifiedRole>) -> bool {
    #[allow(deprecated)] // Old mail has them.
    let is_old = matches!(
        key.pk_algo(),
        PublicKeyAlgorithm::RSAEncryptSign
            | PublicKeyAlgorithm::RSASign
            | PublicKeyAlgorithm::RSAEncrypt
            | PublicKeyAlgorithm::DSA
    );
    is_old && key.mpis().bits().is_none_or(|bits| bits < BITS)
}

fn digest(hash: HashAlgorithm) -> Option<Digest> {
    match hash {
        HashAlgorithm::MD5 => Some(Digest::Md5),
        HashAlgorithm::SHA1 => Some(Digest::Sha1),
        HashAlgorithm::SHA224 => Some(Digest::Sha224),
        HashAlgorithm::SHA256 => Some(Digest::Sha256),
        HashAlgorithm::SHA384 => Some(Digest::Sha384),
        HashAlgorithm::SHA512 => Some(Digest::Sha512),
        _ => None,
    }
}

/// The key a signature names, by its whole name if it has that.
fn issuer(signature: &Signature) -> Option<KeyName> {
    let named = signature.get_issuers();
    let whole = named.iter().find_map(|one| match one {
        KeyHandle::Fingerprint(full) => name(full).map(KeyName::Full),
        KeyHandle::KeyID(_) => None,
    });
    whole.or_else(|| {
        named.iter().find_map(|one| match one {
            KeyHandle::KeyID(short) => short.as_bytes().try_into().ok().map(KeyName::Short),
            KeyHandle::Fingerprint(_) => None,
        })
    })
}

/// A fingerprint as my-mail has it, if it is of a version it knows.
pub(super) fn name(fingerprint: &openpgp::Fingerprint) -> Option<Fingerprint> {
    match fingerprint {
        openpgp::Fingerprint::V4(bytes) => Some(Fingerprint::V4(*bytes)),
        openpgp::Fingerprint::V6(bytes) => Some(Fingerprint::V6(*bytes)),
        _ => None,
    }
}

pub(super) fn seconds(time: SystemTime) -> i64 {
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use openpgp::packet::key::Key4;

    use super::*;

    #[test]
    fn a_hash_that_can_be_forged_is_weak() {
        use HashAlgorithm::{MD5, RipeMD, SHA1, SHA224, SHA256, SHA512};
        assert!([MD5, SHA1, RipeMD].into_iter().all(is_weak));
        assert!(![SHA224, SHA256, SHA512].into_iter().any(is_weak));
    }

    /// Sequoia has the same bound for now; ours stays when theirs moves.
    #[test]
    fn a_key_is_long_enough_from_2048_bits_on() {
        let short = |first: u8| {
            let mut number = [0xff; 256];
            number[0] = first;
            is_short(
                &Key4::import_public_rsa(&[1, 0, 1], &number, None)
                    .unwrap()
                    .into(),
            )
        };
        assert!(!short(0x80));
        assert!(short(0x7f));
        let curve = Key4::<_, openpgp::packet::key::UnspecifiedRole>::generate_x25519().unwrap();
        let curve = Key::from(curve).parts_into_public();
        assert!(!is_short(&curve));
        let long = Key4::import_public_rsa(&[1, 0, 1], &[0xff; 256], None);
        let less = Key4::import_public_rsa(&[1, 0, 1], &[0xff; 255], None);
        let (long, less) = (long.unwrap().into(), less.unwrap().into());
        let hash = HashAlgorithm::SHA256;
        assert_eq!(fits(hash, &long, false), PgpState::Fits);
        assert_eq!(fits(hash, &long, true), PgpState::ForOthers);
        assert_eq!(fits(hash, &less, false), PgpState::TooWeak);
        assert_eq!(fits(HashAlgorithm::SHA1, &long, true), PgpState::TooWeak);
    }
}
