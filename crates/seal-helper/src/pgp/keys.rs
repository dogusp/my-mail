//! Keys: our own with their passphrase, and those of others.

use std::time::SystemTime;

use my_mail_seal::facts::PgpKey;
use my_mail_seal::pgp::{Fingerprint, Subkey};
use my_mail_seal::protocol::{Locked, Unfit, Why};
use sequoia_openpgp::cert::ValidCert;
use sequoia_openpgp::cert::amalgamation::key::ValidErasedKeyAmalgamation;
use sequoia_openpgp::crypto::{KeyPair, Password, S2K};
use sequoia_openpgp::packet::Key;
use sequoia_openpgp::packet::key::{
    PublicParts, SecretKeyMaterial, SecretParts, UnspecifiedParts, UnspecifiedRole,
};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::{Cert, Error};

use super::check::{About, is_policy, is_short, name, seconds};
use super::own::fits;
use super::policy;
use crate::smime::time;

/// The most that trying a passphrase may take with Argon2, more than any program asks for: half a gigabyte (as a power of
/// two, in kilobytes), so often, and so many rows at once.
const ARGON_MEMORY: u8 = 19;
const ARGON_TIMES: u8 = 16;
const ARGON_ROWS: u8 = 16;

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
        .filter(|one| one.key().has_secret())
        .collect();
    parts.sort_by_key(|one| one.key().creation_time());
    let newest = parts.pop().ok_or(Why::Key)?.key().clone();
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

/// What each of these public keys says. `None` if it cannot be read.
pub(crate) fn look_at(keys: &[Vec<u8>], now: i64) -> Vec<Option<PgpKey>> {
    let read: Vec<_> = keys.iter().map(|key| Cert::from_bytes(key).ok()).collect();
    let all: Vec<_> = read.iter().flatten().cloned().collect();
    let look = |cert: Option<Cert>| describe(&cert?, &all, time(now)?);
    read.into_iter().map(look).collect()
}

/// `others` may have taken it back in the owner's name.
fn describe(cert: &Cert, others: &[Cert], now: SystemTime) -> Option<PgpKey> {
    let policy = policy();
    let about = About::new(cert, None, others, now);
    let valid = in_order(cert, others, &policy, now).ok();
    let can = |what: fn(&ValidErasedKeyAmalgamation<'_, PublicParts>) -> bool| {
        valid
            .as_ref()
            .is_some_and(|valid| usable(valid, others, what).is_ok())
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
        let part = Subkey {
            name: name(&key.fingerprint())?,
            algorithm: key.pk_algo().into(),
        };
        was_for_mail(key).then_some(part)
    });
    Some(PgpKey {
        name: name(&cert.fingerprint())?,
        names: about.names,
        addresses: about.addresses,
        made: seconds(cert.primary_key().key().creation_time()),
        ended: about.ended,
        withdrawn: about.withdrawn,
        signs: can(signs),
        encrypts: can(is_for_mail),
        subkeys: subkeys.collect(),
    })
}

/// Whether the secret of a part was left out, because it is kept elsewhere: that is said where the way to it would stand.
pub(super) fn is_elsewhere(key: &Key<SecretParts, UnspecifiedRole>) -> bool {
    let SecretKeyMaterial::Encrypted(secret) = key.secret() else {
        return false;
    };
    matches!(secret.s2k(), S2K::Private { .. } | S2K::Unknown { .. })
}

/// Looks at our own key, tries the passphrase on every part of it that is there, and gives the public key.
pub(crate) fn look_at_own(own: &Locked, now: i64) -> Result<(PgpKey, Vec<u8>), Why> {
    let cert = stored(own)?;
    let passphrase = Password::from(&own.passphrase[..]);
    let mut opened = 0;
    for one in cert.keys().secret() {
        if is_elsewhere(one.key()) {
            continue;
        }
        let part = unlocked(one.key().clone(), &passphrase)?;
        if part.pk_algo().is_supported() && !fits(&part) {
            return Err(Why::Key);
        }
        opened += 1;
    }
    if opened == 0 {
        return Err(Why::Key);
    }
    let public = cert.strip_secret_key_material();
    let key = describe(&public, &[], time(now).ok_or(Why::Unusable)?).ok_or(Why::Key)?;
    let public = public.to_vec().map_err(|_| Why::Library)?;
    Ok((key, public))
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
