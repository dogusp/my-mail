//! Keys: our own with their passphrase, and those of others.

use std::time::SystemTime;

use my_mail_seal::facts::PgpKey;
use my_mail_seal::pgp::{Fingerprint, Subkey};
use my_mail_seal::protocol::{Locked, Unfit, Why};
use sequoia_openpgp::cert::ValidCert;
use sequoia_openpgp::cert::amalgamation::ValidAmalgamation as _;
use sequoia_openpgp::cert::amalgamation::key::ValidErasedKeyAmalgamation;
use sequoia_openpgp::crypto::{KeyPair, Password, S2K};
use sequoia_openpgp::packet::Tag;
use sequoia_openpgp::packet::key::{
    PublicParts, SecretKeyMaterial, SecretParts, UnspecifiedParts, UnspecifiedRole,
};
use sequoia_openpgp::packet::{Key, Signature};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::policy::AsymmetricAlgorithm;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::{HashAlgorithm, RevocationStatus};
use sequoia_openpgp::{Cert, Error, KeyHandle, Packet, PacketPile};

use super::check::{About, is_policy, is_short, name, seconds};
use super::own::fits;
use super::policy;
use crate::library;
use crate::smime::time;

/// The most that trying a passphrase may take with Argon2, more than any program asks for: half a gigabyte (as a power of
/// two, in kilobytes), so often, and so many rows at once.
const ARGON_MEMORY: u8 = 19;
const ARGON_TIMES: u8 = 16;
const ARGON_ROWS: u8 = 16;
/// The most that is kept of what others wrote to take a key back, as nobody can check it without their keys.
const BY_OTHERS: usize = 16;

/// Our own key as it was stored.
pub(super) fn stored(own: &Locked) -> Result<Cert, Why> {
    Cert::from_bytes(&own.key[..]).map_err(|_| Why::Key)
}

/// Whether trying a passphrase this way takes a time and an amount of memory that a person would wait for.
pub(super) fn is_affordable(way: &S2K) -> bool {
    match way {
        S2K::Argon2 { t, p, m, .. } => *m <= ARGON_MEMORY && *t <= ARGON_TIMES && *p <= ARGON_ROWS,
        // The older ways have no more than 65 megabytes to go through. What nobody knows fails by itself.
        _ => true,
    }
}

/// Opens one part of a key with its passphrase. One that has none is refused: it would have lain on the disk in the open.
pub(super) fn unlocked(
    key: Key<SecretParts, UnspecifiedRole>,
    passphrase: &Password,
) -> Result<Key<SecretParts, UnspecifiedRole>, Why> {
    let SecretKeyMaterial::Encrypted(secret) = key.secret() else {
        return Err(Why::Key);
    };
    if !is_affordable(secret.s2k()) {
        return Err(Why::Key);
    }
    key.decrypt_secret(passphrase).map_err(|_| Why::Key)
}

pub(super) fn pair(key: Key<SecretParts, UnspecifiedRole>, own: &Locked) -> Result<KeyPair, Why> {
    let passphrase = Password::from(&own.passphrase[..]);
    unlocked(key, &passphrase)?
        .into_keypair()
        .map_err(|_| Why::Key)
}

/// The part of our key with this name, opened. It may have ended or been taken back: old mail is still for it.
pub(super) fn part(own: &Locked, part: &Fingerprint) -> Result<KeyPair, Why> {
    let cert = stored(own)?;
    let found = cert
        .keys()
        .secret()
        .find(|one| name(&one.key().fingerprint()).as_ref() == Some(part));
    pair(found.ok_or(Why::Key)?.key().clone(), own)
}

/// The part of our key that signs now, the newest if there are several, opened.
pub(super) fn signer(own: &Locked, now: SystemTime) -> Result<KeyPair, Why> {
    let cert = stored(own)?;
    let policy = policy();
    let valid = in_order(&cert, &[], &policy, now).map_err(Why::Signer)?;
    let mut parts: Vec<_> = usable(&valid, &[], signs)
        .map_err(Why::Signer)?
        .into_iter()
        .filter(|one| is_here(one.key()))
        .collect();
    parts.sort_by_key(|one| one.key().creation_time());
    // It can sign, but not here. That is no wrong passphrase.
    let newest = parts.pop().ok_or(Why::NoKey)?.key().clone();
    pair(newest.parts_into_secret().map_err(|_| Why::Key)?, own)
}

/// A key as it is now, if something new can be done with it at all. `others` may have taken it back in the owner's name.
pub(super) fn in_order<'a>(
    cert: &'a Cert,
    others: &[Cert],
    policy: &'a dyn sequoia_openpgp::policy::Policy,
    now: SystemTime,
) -> Result<ValidCert<'a>, Unfit> {
    let valid = cert.with_policy(policy, now).map_err(|error| {
        if is_policy(&error) {
            Unfit::Weak
        } else {
            Unfit::Damaged
        }
    })?;
    if About::new(cert, None, others, now).withdrawn.is_some() {
        return Err(Unfit::Withdrawn);
    }
    valid.alive().map_err(|error| ended(&error))?;
    Ok(valid)
}

/// The parts of a key that can do this now, or why there is none.
pub(super) fn usable<'a>(
    valid: &ValidCert<'a>,
    others: &[Cert],
    can: impl Fn(&ValidErasedKeyAmalgamation<'a, PublicParts>) -> bool,
) -> Result<Vec<ValidErasedKeyAmalgamation<'a, PublicParts>>, Unfit> {
    let mut why = Unfit::NotForThis;
    let mut found = Vec::new();
    for key in valid.keys().filter(|key| can(key)) {
        let about = About::new(valid.cert(), Some(key.key()), others, valid.time());
        if about.withdrawn.is_some() {
            why = Unfit::Withdrawn;
        } else if let Err(error) = key.alive() {
            why = ended(&error);
        } else if is_short(key.key()) {
            why = Unfit::Weak;
        } else if !key.key().pk_algo().is_supported() {
            why = Unfit::OtherKind;
        } else {
            found.push(key);
        }
    }
    if !found.is_empty() {
        return Ok(found);
    }
    // Sequoia's rules leave out what is far too short, as if it were not there.
    let is_left_out = |key: &Key<PublicParts, UnspecifiedRole>| {
        is_short(key)
            && !valid
                .keys()
                .any(|one| one.key().fingerprint() == key.fingerprint())
    };
    if why == Unfit::NotForThis && valid.cert().keys().any(|one| is_left_out(one.key())) {
        why = Unfit::Weak;
    }
    Err(why)
}

fn ended(error: &sequoia_openpgp::anyhow::Error) -> Unfit {
    match error.downcast_ref() {
        Some(Error::NotYetLive(_)) => Unfit::NotYet,
        _ => Unfit::Ended,
    }
}

/// Whether a part of a key signs content.
fn signs(key: &ValidErasedKeyAmalgamation<'_, PublicParts>) -> bool {
    key.for_signing()
}

/// Whether a message can be encrypted for a part of a key.
pub(super) fn is_for_mail(key: &ValidErasedKeyAmalgamation<'_, PublicParts>) -> bool {
    key.for_transport_encryption()
}

/// The places of the signatures on this key that count for it: its own, checked, and what somebody whom it names for that wrote to take
/// it back, which only his key can prove.
pub(crate) fn counts(key: &[u8]) -> Result<Vec<u32>, Why> {
    let cert = Cert::from_bytes(key).map_err(|_| Why::Damaged)?;
    let policy = policy();
    let revokers: Vec<_> = cert
        .revocation_keys(&policy)
        .map(|one| one.revoker().1.clone())
        .collect();
    let is_named = |one: &&Signature| {
        let by = one.get_issuers();
        by.iter()
            .any(|by| revokers.iter().any(|one| by.aliases(KeyHandle::from(one))))
    };
    let mut good: Vec<&Signature> = Vec::new();
    let mut by_others: Vec<&Signature> = Vec::new();
    let first = cert.primary_key();
    good.extend(first.self_signatures().chain(first.self_revocations()));
    by_others.extend(first.other_revocations().filter(is_named));
    for name in cert.userids() {
        good.extend(name.self_signatures().chain(name.self_revocations()));
    }
    for part in cert.keys().subkeys() {
        good.extend(part.self_signatures().chain(part.self_revocations()));
        by_others.extend(part.other_revocations().filter(is_named));
    }
    good.extend(by_others.into_iter().take(BY_OTHERS));

    let packets = PacketPile::from_bytes(key).map_err(|_| Why::Damaged)?;
    let signatures = packets.children().filter(|one| one.tag() == Tag::Signature);
    let is_good = |packet: &Packet| match packet {
        // Sequoia adds to what isn't signed in them.
        Packet::Signature(one) => good.iter().any(|good| good.normalized_eq(one)),
        _ => false,
    };
    let places = signatures.enumerate().filter(|(_, one)| is_good(one));
    places
        .map(|(place, _)| u32::try_from(place).map_err(|_| Why::TooLarge))
        .collect()
}

/// What each of these public keys says. `None` if it cannot be read.
pub(crate) fn look_at(keys: &[Vec<u8>], now: i64) -> Vec<Option<PgpKey>> {
    let read: Vec<_> = keys.iter().map(|key| Cert::from_bytes(key).ok()).collect();
    let all: Vec<_> = read.iter().flatten().cloned().collect();
    let look = |cert: Option<Cert>| describe(&cert?, &all, time(now)?, |_| true);
    read.into_iter().map(look).collect()
}

/// `others` may have taken it back in the owner's name. `has` says which of its parts can be used: of somebody else's key
/// all, of ours those whose secret is here.
fn describe(
    cert: &Cert,
    others: &[Cert],
    now: SystemTime,
    has: impl Fn(&sequoia_openpgp::Fingerprint) -> bool,
) -> Option<PgpKey> {
    let policy = policy();
    let about = About::new(cert, None, others, now);
    let valid = in_order(cert, others, &policy, now).ok();
    let can = |what: fn(&ValidErasedKeyAmalgamation<'_, PublicParts>) -> bool| {
        let parts = valid.as_ref().map(|valid| usable(valid, others, what));
        let parts = parts.and_then(Result::ok).unwrap_or_default();
        parts.iter().any(|one| has(&one.key().fingerprint()))
    };
    // Whatever a part was for by its last confirmation, also when that is long over. Without one, by its kind alone.
    let was_for_mail = |key: &Key<UnspecifiedParts, UnspecifiedRole>| {
        let known = cert.keys().with_policy(&policy, now);
        let known = known
            .into_iter()
            .find(|one| one.key().fingerprint() == key.fingerprint());
        key.pk_algo().for_encryption()
            && known
                .is_none_or(|one| one.for_transport_encryption() || one.for_storage_encryption())
    };
    let subkeys = cert.keys().filter_map(|one| {
        let key = one.key().parts_as_unspecified();
        let part = subkey(key)?;
        (was_for_mail(key) && has(&key.fingerprint())).then_some(part)
    });
    let (encrypts_until, said) = until(cert, now, &has);
    Some(PgpKey {
        name: name(&cert.fingerprint())?,
        names: about.names,
        addresses: about.addresses,
        made: seconds(cert.primary_key().key().creation_time()),
        ended: about.ended,
        withdrawn: about.withdrawn,
        signs: can(signs),
        encrypts: can(is_for_mail),
        encrypts_until,
        said,
        is_unclear: is_unclear(cert, now, &has),
        subkeys: subkeys.collect(),
    })
}

/// Until when messages can be encrypted for a key, in use or over, and when it said so.
fn until(
    cert: &Cert,
    now: SystemTime,
    has: impl Fn(&sequoia_openpgp::Fingerprint) -> bool,
) -> (Option<i64>, Option<i64>) {
    let policy = policy();
    let Ok(valid) = cert.with_policy(&policy, now) else {
        return (None, None);
    };
    let word = |one: &ValidErasedKeyAmalgamation<'_, PublicParts>| {
        let said = one.binding_signature().signature_creation_time();
        (one.key_expiration_time(), said)
    };
    let (end, said) = word(&valid.primary_key().into());
    let is_back = |status| matches!(status, RevocationStatus::Revoked(_));
    let parts = valid.keys().filter(|one| {
        is_for_mail(one) && has(&one.key().fingerprint()) && !is_back(one.revocation_status())
    });
    // The part that lasts longest; one without an end does so for ever.
    let last = parts
        .map(|one| word(&one))
        .max_by_key(|(end, _)| (end.is_none(), *end));
    let Some((last, its)) = last else {
        return (None, said.map(seconds));
    };
    let end = [end, last].into_iter().flatten().min();
    (end.map(seconds), said.max(its).map(seconds))
}

/// Whether a key said in the same second that it is over and that it is not, and nothing else decides it.
fn is_unclear(
    cert: &Cert,
    now: SystemTime,
    has: impl Fn(&sequoia_openpgp::Fingerprint) -> bool,
) -> bool {
    let policy = policy();
    let Ok(valid) = cert.with_policy(&policy, now) else {
        return false;
    };
    let first = valid.primary_key();
    // Its end stands with its first name, or in a signature over the key alone.
    let is_alive = |one: &Signature| one.key_alive(first.key(), now).is_ok();
    let with_name = valid
        .primary_userid()
        .is_ok_and(|name| says_both(name.binding_signature(), name.self_signatures(), is_alive));
    let alone = valid
        .direct_key_signature()
        .is_ok_and(|word| says_both(word, first.self_signatures(), is_alive));
    if with_name || alone {
        return true;
    }
    if first.alive().is_err() {
        return false;
    }
    let is_back = |status| matches!(status, RevocationStatus::Revoked(_));
    let parts = valid.keys().subkeys().filter(|one| {
        one.for_transport_encryption()
            && has(&one.key().fingerprint())
            && !is_back(one.revocation_status())
    });
    let mut is_one_unclear = false;
    for part in parts {
        let is_alive = |one: &Signature| one.key_alive(part.key(), now).is_ok();
        let word = part.binding_signature();
        if says_both(word, part.self_signatures(), is_alive) {
            is_one_unclear = true;
        } else if is_alive(word) {
            return false;
        }
    }
    is_one_unclear
}

/// Whether one of these signatures is of the same moment as the one that counts, and says the opposite.
fn says_both<'a>(
    word: &Signature,
    mut all: impl Iterator<Item = &'a Signature>,
    is_alive: impl Fn(&Signature) -> bool,
) -> bool {
    all.any(|one| {
        one.signature_creation_time() == word.signature_creation_time()
            && is_alive(one) != is_alive(word)
    })
}

/// What a part is called. `None` for one of a version nobody knows.
pub(super) fn subkey(key: &Key<UnspecifiedParts, UnspecifiedRole>) -> Option<Subkey> {
    Some(Subkey {
        name: name(&key.fingerprint())?,
        algorithm: key.pk_algo().into(),
    })
}

/// Whether the secret of a part was left out, because it is kept elsewhere: that is said where the way to it would stand.
pub(super) fn is_elsewhere(key: &Key<SecretParts, UnspecifiedRole>) -> bool {
    let SecretKeyMaterial::Encrypted(secret) = key.secret() else {
        return false;
    };
    matches!(secret.s2k(), S2K::Private { .. } | S2K::Unknown { .. })
}

/// Whether the secret of a part is here.
pub(super) fn is_here(key: &Key<PublicParts, UnspecifiedRole>) -> bool {
    let secret = key.clone().parts_into_secret();
    secret.is_ok_and(|key| !is_elsewhere(&key))
}

/// Looks at our own key, tries the passphrase on every part of it that is there, and gives the parts that are missing and the
/// public key.
pub(crate) fn look_at_own(own: &Locked, now: i64) -> Result<(PgpKey, Vec<Subkey>, Vec<u8>), Why> {
    let cert = stored(own)?;
    let passphrase = Password::from(&own.passphrase[..]);
    let mut here = Vec::new();
    for one in cert.keys().secret() {
        if is_elsewhere(one.key()) {
            continue;
        }
        let part = unlocked(one.key().clone(), &passphrase)?;
        // One of a kind that nothing can be done with is as good as none.
        if !part.pk_algo().is_supported() {
            continue;
        }
        if !fits(&part) {
            return Err(Why::Key);
        }
        here.push(part.fingerprint());
    }
    if here.is_empty() {
        return Err(Why::Key);
    }
    let is_missing = |key: &Key<PublicParts, UnspecifiedRole>| !here.contains(&key.fingerprint());
    let missing = cert.keys().filter(|one| is_missing(one.key()));
    let missing = missing.map(|one| subkey(one.key().parts_as_unspecified()));
    let missing = missing.collect::<Option<Vec<_>>>().ok_or(Why::Key)?;
    let public = cert.strip_secret_key_material();
    let now = time(now).ok_or(Why::Unusable)?;
    let mut key = describe(&public, &[], now, |name| here.contains(name)).ok_or(Why::Key)?;
    // Which of several parts others encrypt for is theirs to choose, and their programs may know kinds and hashes that ours
    // no longer takes. So one that is missing is enough.
    let mut theirs = policy();
    AsymmetricAlgorithm::variants().for_each(|kind| theirs.accept_asymmetric_algo(kind));
    theirs.accept_hash(HashAlgorithm::SHA1);
    let parts = public
        .keys()
        .with_policy(&theirs, now)
        .alive()
        .revoked(false);
    key.encrypts &= !parts
        .for_transport_encryption()
        .any(|one| is_missing(one.key()));
    let public = public.to_vec().map_err(|_| library())?;
    Ok((key, missing, public))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passphrase_does_not_take_all_the_time_and_memory_there_is() {
        let with = |t, p, m| {
            let salt = [1; 16];
            is_affordable(&S2K::Argon2 { salt, t, p, m })
        };
        // What the standard recommends where memory is short, and the most that is taken.
        assert!(with(3, 4, 16) && with(16, 16, 19));
        assert!(!with(17, 1, 10) && !with(1, 17, 10) && !with(1, 1, 20));
        assert!(is_affordable(&S2K::default()));
    }
}
