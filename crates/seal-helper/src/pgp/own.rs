//! Our own keys: making one, bringing one in, renewing it, taking it back, and its passphrase.

use std::time::SystemTime;

use my_mail_confine::Secret;
use my_mail_seal::pgp::Subkey;
use my_mail_seal::protocol::{Locked, PgpChange, PgpOwn, Why, Withdraw};
use sequoia_openpgp::cert::amalgamation::ValidAmalgamation as _;
use sequoia_openpgp::cert::amalgamation::key::ValidErasedKeyAmalgamation;
use sequoia_openpgp::cert::{CertBuilder, CertRevocationBuilder, CipherSuite};
use sequoia_openpgp::crypto::{Decryptor as _, KeyPair, Password, S2K, SessionKey, Signer as _};
use sequoia_openpgp::packet::key::{
    KeyRole, PublicParts, SecretKeyMaterial, SecretParts, UnspecifiedRole,
};
use sequoia_openpgp::packet::signature::SignatureBuilder;
use sequoia_openpgp::packet::{Key, Signature, UserID};
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::{
    AEADAlgorithm, Features, HashAlgorithm, ReasonForRevocation, RevocationStatus, SignatureType,
    SymmetricAlgorithm,
};
use sequoia_openpgp::{Cert, Packet, Profile};

use super::check::name;
use super::keys::{is_affordable, is_elsewhere, pair, stored, unlocked};
use super::policy;
use crate::smime::time;

/// A part of a key with its secret.
type Part = Key<SecretParts, UnspecifiedRole>;
/// A part as it is now.
type Now<'a> = ValidErasedKeyAmalgamation<'a, PublicParts>;

/// How a private key lies under its passphrase.
#[derive(Clone, Copy)]
enum Form {
    /// For ourselves: Argon2, which needs much memory for every try, and a seal around it (RFC 9580).
    Ours,
    /// For a file that other programs read: the way every one of them knows (RFC 4880).
    ForOthers,
}

/// Makes a key: Ed25519 to vouch for its parts, a part to sign and one to be encrypted for, the latter with X25519.
///
/// It is of version 4, and says that it reads the older lock only: it goes to other programs with its backup, and
/// GnuPG knows neither the newer keys nor the newer lock.
pub(crate) fn make(
    name: &str,
    address: &str,
    passphrase: &Secret,
    now: i64,
    until: i64,
) -> Result<PgpOwn, Why> {
    let (Some(now), Some(until)) = (time(now), time(until)) else {
        return Err(Why::Unusable);
    };
    let life = until
        .duration_since(now)
        .ok()
        .filter(|life| !life.is_zero());
    let builder = CertBuilder::new()
        .set_profile(Profile::RFC4880)
        .and_then(|builder| builder.set_features(Features::empty().set_seipdv1()))
        .map_err(|_| Why::Library)?;
    let (cert, _) = builder
        .set_cipher_suite(CipherSuite::Cv25519)
        .set_creation_time(now)
        .set_validity_period(life.ok_or(Why::Unusable)?)
        .add_userid(user(name, address)?)
        .add_signing_subkey()
        .add_transport_encryption_subkey()
        .generate()
        .map_err(|_| Why::Library)?;
    let parts = cert.keys().secret().map(|one| one.key().clone()).collect();
    finish(cert, parts, Vec::new(), passphrase, Form::Ours)
}

/// The name on the key: `Mara Vogel <mara@example.org>`. What would make something else of it is left out of the name.
fn user(name: &str, address: &str) -> Result<UserID, Why> {
    let plain = name.replace(['<', '>', '(', ')', '@', '"', '\\'], " ");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let with = |name: &str| UserID::from_address(name, None, address);
    with(name)
        .or_else(|_| with(&plain))
        .or_else(|_| UserID::from_address(None, None, address))
        .map_err(|_| Why::Unusable)
}

/// Takes a key out of a file. Its passphrase there may be none, and some of its parts of kinds nobody uses any more.
pub(crate) fn take(own: &Locked, passphrase: &Secret, now: i64) -> Result<PgpOwn, Why> {
    time(now).ok_or(Why::Unusable)?;
    let cert = stored(own).map_err(|_| Why::BadFile)?;
    let old = Password::from(&own.passphrase[..]);
    let (mut parts, mut left_out) = (Vec::new(), Vec::new());
    for one in cert.keys().secret() {
        let key = one.key().clone();
        if is_elsewhere(&key) {
            continue;
        }
        if !key.pk_algo().is_supported() {
            left_out.extend(name(&key.fingerprint()).map(|name| Subkey {
                name,
                algorithm: key.pk_algo().into(),
            }));
            continue;
        }
        let open = match key.secret() {
            SecretKeyMaterial::Unencrypted(_) => key,
            SecretKeyMaterial::Encrypted(one) if !is_affordable(one.s2k()) => {
                return Err(Why::TooLarge);
            }
            SecretKeyMaterial::Encrypted(_) => unlocked(key, &old)?,
        };
        if !fits(&open) {
            return Err(Why::BadFile);
        }
        parts.push(open);
    }
    if parts.is_empty() {
        return Err(if left_out.is_empty() {
            Why::NoKey
        } else {
            Why::Unusable
        });
    }
    finish(cert, parts, left_out, passphrase, Form::Ours)
}

/// Changes a key of our own.
pub(crate) fn change(own: &Locked, change: &PgpChange, now: i64) -> Result<PgpOwn, Why> {
    let now = time(now).ok_or(Why::Unusable)?;
    let cert = stored(own)?;
    let old = Password::from(&own.passphrase[..]);
    let mut parts = Vec::new();
    for one in cert.keys().secret() {
        let key = one.key().clone();
        if !is_elsewhere(&key) {
            parts.push(unlocked(key, &old)?);
        }
    }
    let (cert, new, form) = match change {
        PgpChange::Passphrase {
            passphrase,
            is_for_others,
        } => {
            let form = if *is_for_others {
                Form::ForOthers
            } else {
                Form::Ours
            };
            (cert, passphrase, form)
        }
        PgpChange::Until(until) => {
            let until = time(*until).ok_or(Why::Unusable)?;
            (renew(cert, own, until, now)?, &own.passphrase, Form::Ours)
        }
        PgpChange::Withdraw(why) => (withdraw(cert, own, *why, now)?, &own.passphrase, Form::Ours),
    };
    finish(cert, parts, Vec::new(), new, form)
}

/// Gives the key a new end, and with it those of its parts that had one of their own: all that are in use, and of those
/// that are over the newest for each use. An older one was replaced, and stays over.
fn renew(cert: Cert, own: &Locked, until: SystemTime, now: SystemTime) -> Result<Cert, Why> {
    let policy = policy();
    let mut signatures = Vec::new();
    {
        let valid = cert.with_policy(&policy, now).map_err(|_| Why::Unusable)?;
        let is_back = matches!(valid.revocation_status(), RevocationStatus::Revoked(_));
        if until <= now || is_back || is_newer(&cert, now) {
            return Err(Why::Unusable);
        }
        let mut primary = primary(&cert, own)?;
        let made = cert.primary_key().key().creation_time();
        if let Ok(direct) = valid.direct_key_signature() {
            let first = cert.primary_key().key();
            let signed = lasting(direct, made, until, now)?.sign_direct_key(&mut primary, first);
            signatures.push(signed.map_err(|_| Why::Library)?);
        }
        for user in valid.userids().revoked(false) {
            let word = lasting(user.binding_signature(), made, until, now)?;
            let first = cert.primary_key().key();
            let signed = word.sign_userid_binding(&mut primary, first, user.userid());
            signatures.push(signed.map_err(|_| Why::Library)?);
        }
        let parts = || valid.keys().subkeys().map(Now::from);
        let is_here = |one: &Now<'_>| {
            one.key().has_secret()
                && !matches!(one.revocation_status(), RevocationStatus::Revoked(_))
        };
        let newest = |is_signing: bool| {
            let is_for = |one: &Now<'_>| {
                if is_signing {
                    one.for_signing()
                } else {
                    one.for_transport_encryption()
                }
            };
            parts()
                .filter(|one| is_for(one) && is_here(one))
                .max_by_key(|one| one.key().creation_time())
                .map(|one| one.key().fingerprint())
        };
        let newest = [newest(true), newest(false)];
        for one in parts() {
            let name = Some(one.key().fingerprint());
            let is_meant = one.key_expiration_time().is_some()
                && is_here(&one)
                && (one.alive().is_ok() || newest.contains(&name));
            if !is_meant {
                continue;
            }
            // A part that signs has to say itself that it belongs to the key.
            let speaks = one.for_signing() || one.for_certification() || one.for_authentication();
            let mut word = lasting(
                one.binding_signature(),
                one.key().creation_time(),
                until,
                now,
            )?;
            let first = cert.primary_key().key();
            let subkey = one.key().role_as_subordinate();
            if speaks {
                let key = one.key().clone().parts_into_secret();
                let mut part = pair(key.map_err(|_| Why::Library)?, own)?;
                let own_word = SignatureBuilder::new(SignatureType::PrimaryKeyBinding)
                    .set_signature_creation_time(now)
                    .and_then(|word| word.sign_primary_key_binding(&mut part, first, subkey))
                    .and_then(|signed| word.set_embedded_signature(signed));
                word = own_word.map_err(|_| Why::Library)?;
            }
            let signed = word.sign_subkey_binding(&mut primary, first, subkey);
            signatures.push(signed.map_err(|_| Why::Library)?);
        }
    }
    with(cert, signatures)
}

/// Whether the key has said something of itself that is as new as this or newer, because the clock was put back. What it
/// says now would not count beside it; and of two words of the same second nobody could say which does.
fn is_newer(cert: &Cert, now: SystemTime) -> bool {
    let of_keys = cert.keys().flat_map(|one| one.self_signatures());
    let of_users = cert.userids().flat_map(|one| one.self_signatures());
    let is_new = |one: &Signature| {
        one.signature_creation_time()
            .is_some_and(|then| then >= now)
    };
    of_keys.chain(of_users).any(is_new)
}

/// What the key says of itself or a part made at `made`, once more, with a new end.
///
/// Sequoia has a way of its own for this, which takes the time from the clock. What takes a moment is then dated later
/// than the time that everything else goes by, and does not count yet.
fn lasting(
    before: &Signature,
    made: SystemTime,
    until: SystemTime,
    now: SystemTime,
) -> Result<SignatureBuilder, Why> {
    let life = until.duration_since(made).map_err(|_| Why::Unusable)?;
    SignatureBuilder::from(before.clone())
        .set_signature_creation_time(now)
        .and_then(|word| word.set_key_validity_period(life))
        .map_err(|_| Why::Library)
}

/// Takes the key back in its own name. It still opens old mail.
fn withdraw(cert: Cert, own: &Locked, why: Withdraw, now: SystemTime) -> Result<Cert, Why> {
    let (code, words) = match why {
        Withdraw::Unsafe => (
            ReasonForRevocation::KeyCompromised,
            "Somebody else may have this key",
        ),
        Withdraw::Replaced => (ReasonForRevocation::KeySuperseded, "There is a new key"),
        Withdraw::Unused => (
            ReasonForRevocation::KeyRetired,
            "This key is no longer used",
        ),
    };
    let mut primary = primary(&cert, own)?;
    let word = CertRevocationBuilder::new()
        .set_signature_creation_time(now)
        .and_then(|builder| builder.set_reason_for_revocation(code, words.as_bytes()))
        .and_then(|builder| builder.build(&mut primary, &cert, None));
    let word = word.map_err(|_| Why::Library)?;
    with(cert, vec![word])
}

fn with(cert: Cert, signatures: Vec<Signature>) -> Result<Cert, Why> {
    let made = cert.insert_packets(signatures).map_err(|_| Why::Library)?;
    Ok(made.0)
}

/// The part that vouches for the others, opened. [`Why::NoKey`] if it is kept elsewhere.
fn primary(cert: &Cert, own: &Locked) -> Result<KeyPair, Why> {
    // The seal around its secret covers that it is the first part, which only the list of all still knows of it.
    let first = cert.fingerprint();
    let mut parts = cert.keys().secret();
    let key = parts.find(|one| one.key().fingerprint() == first);
    let key = key.ok_or(Why::NoKey)?.key().clone();
    if is_elsewhere(&key) {
        return Err(Why::NoKey);
    }
    pair(key, own)
}

/// Whether the secret of an open part is the one of its public half. If it is not, the first thing it signs can give
/// it away: whoever altered the file could not read it, and would learn it so (Klima and Rosa, 2001).
pub(super) fn fits(key: &Part) -> bool {
    let is_for_signing = key.pk_algo().for_signing();
    let public = key.parts_as_public().clone();
    let Ok(mut pair) = key.clone().into_keypair() else {
        return false;
    };
    if is_for_signing {
        let (hash, digest) = (HashAlgorithm::SHA256, [7; 32]);
        let signed = pair.sign(hash, &digest);
        return signed.is_ok_and(|signed| public.verify(&signed, hash, &digest).is_ok());
    }
    let secret = SessionKey::from(vec![7; 32]);
    let opened = public
        .encrypt(&secret)
        .and_then(|sent| pair.decrypt(&sent, Some(secret.len())));
    opened.is_ok_and(|opened| opened == secret)
}

/// Writes the key with these parts, opened, under a passphrase.
fn finish(
    cert: Cert,
    parts: Vec<Part>,
    left_out: Vec<Subkey>,
    passphrase: &Secret,
    form: Form,
) -> Result<PgpOwn, Why> {
    if passphrase.is_empty() {
        return Err(Why::Unusable);
    }
    let passphrase = Password::from(&passphrase[..]);
    let primary = cert.fingerprint();
    let mut is_whole = false;
    let mut packets: Vec<Packet> = Vec::new();
    for part in parts {
        packets.push(if part.fingerprint() == primary {
            is_whole = true;
            locked(part.role_into_primary(), &passphrase, form)?.into()
        } else {
            locked(part.role_into_subordinate(), &passphrase, form)?.into()
        });
    }
    let public = cert.strip_secret_key_material();
    let (cert, _) = public.insert_packets(packets).map_err(|_| Why::Library)?;
    // A part without its secret says so, or the file would be half a private and half a public key.
    let secret = cert.as_tsk().emit_secret_key_stubs(true).to_vec();
    Ok(PgpOwn {
        secret: secret.map_err(|_| Why::Library)?.into(),
        left_out,
        is_whole,
    })
}

fn locked<R: KeyRole>(
    key: Key<SecretParts, R>,
    passphrase: &Password,
    form: Form,
) -> Result<Key<SecretParts, R>, Why> {
    let (way, seal) = match form {
        // The fuzz target would do nothing but wait.
        Form::Ours if cfg!(feature = "fuzzing") => (S2K::argon2(1, 1, 3), Some(AEADAlgorithm::OCB)),
        Form::Ours => (S2K::argon2_defaults(), Some(AEADAlgorithm::OCB)),
        Form::ForOthers => (S2K::iterated_defaults(), None),
    };
    let way = way.map_err(|_| Why::Library)?;
    let (public, secret) = key.take_secret();
    let SecretKeyMaterial::Unencrypted(secret) = secret else {
        return Err(Why::Library);
    };
    let cipher = SymmetricAlgorithm::AES256;
    let secret = secret.encrypt_with(&public, way, cipher, seal, passphrase);
    let secret = secret.map_err(|_| Why::Library)?;
    Ok(public.add_secret(secret.into()).0)
}
