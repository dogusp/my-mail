//! People with keys that are made here and forgotten afterwards, and the real program.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used, clippy::doc_markdown)]

use std::io::Write;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use my_mail_seal::facts::PgpKey;
use my_mail_seal::pgp::{Fingerprint, Message as Read, Pick, PublicKeys, SecretKey};
use my_mail_seal::protocol::Locked;
use my_mail_seal::{Error, OpenedPgp, OwnPgp, Seals, Signers};
use sequoia_openpgp::cert::prelude::*;
use sequoia_openpgp::packet::Key;
use sequoia_openpgp::packet::key::{PublicParts, UnspecifiedRole};
use sequoia_openpgp::packet::signature::SignatureBuilder;
use sequoia_openpgp::policy::StandardPolicy;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::serialize::stream::{
    Compressor, Encryptor, LiteralWriter, Message, Recipient, Signer,
};
use sequoia_openpgp::types::{
    CompressionAlgorithm, Features, HashAlgorithm, KeyFlags, SignatureType, SymmetricAlgorithm,
};
use sequoia_openpgp::{Cert, Profile};

pub const PASSPHRASE: &str = "a passphrase of the tests";
pub const TEXT: &[u8] = b"Content-Type: text/plain\r\n\r\nSee you at nine.\r\n";
pub static POLICY: LazyLock<StandardPolicy> = LazyLock::new(StandardPolicy::new);

pub fn seals() -> Seals {
    Seals::at(env!("CARGO_BIN_EXE_my-mail-seal"))
}

/// Now, in whole seconds as OpenPGP has them.
pub fn now() -> SystemTime {
    let since = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
    SystemTime::UNIX_EPOCH + Duration::from_secs(since)
}

pub fn days(count: u64) -> Duration {
    Duration::from_secs(count * 24 * 60 * 60)
}

/// Runs a test that may not take longer than this, whatever hangs.
pub fn within(seconds: u64, test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime
        .block_on(async { tokio::time::timeout(Duration::from_secs(seconds), test).await })
        .unwrap();
}

/// What a key says it can read that knows only the older lock.
fn older() -> Features {
    Features::empty().set_seipdv1()
}

pub fn builder(name: &str) -> CertBuilder<'static> {
    let address = format!("{name} <{}@example.org>", name.to_lowercase());
    CertBuilder::new()
        .add_userid(address)
        .set_features(older())
        .unwrap()
        .set_creation_time(now() - days(100))
        .add_signing_subkey()
        .add_transport_encryption_subkey()
}

/// Somebody with a key, in the open: the tests need it so to make things my-mail never makes.
#[derive(Clone)]
pub struct Person(pub Cert);

impl Person {
    pub fn new(name: &str) -> Self {
        Self::made(builder(name))
    }

    pub fn with(name: &str, suite: CipherSuite, profile: Profile) -> Self {
        // Sequoia's own keys of the older kind read the newer lock already; those of others do not.
        let features = if profile == Profile::RFC9580 {
            Features::sequoia()
        } else {
            older()
        };
        let made = builder(name).set_profile(profile).unwrap();
        let made = made.set_features(features).unwrap();
        Self::made(made.set_cipher_suite(suite))
    }

    pub fn made(builder: CertBuilder<'_>) -> Self {
        Self(builder.generate().unwrap().0)
    }

    pub fn public(&self) -> PublicKeys {
        everybody(&[self])
    }

    pub fn name(&self) -> Fingerprint {
        name(&self.0.fingerprint())
    }

    /// The key as it would be stored: under a passphrase.
    pub fn stored(&self) -> Vec<u8> {
        let mut locked = Vec::new();
        for key in self.0.keys().secret() {
            let is_first = key.primary();
            let key = key.key().clone();
            let key = key.encrypt_secret(&PASSPHRASE.into()).unwrap();
            locked.push(if is_first {
                sequoia_openpgp::Packet::from(key.role_into_primary())
            } else {
                key.role_into_subordinate().into()
            });
        }
        let cert = self.0.clone().insert_packets(locked).unwrap().0;
        cert.as_tsk().to_vec().unwrap()
    }

    pub fn locked(&self) -> Locked {
        locked(&self.stored(), PASSPHRASE)
    }

    pub async fn look(&self) -> PgpKey {
        let looked = seals().look_at(&self.public(), now()).await.unwrap();
        looked.into_iter().next().unwrap().unwrap()
    }

    fn part(&self, is_it: impl Fn(&KeyFlags) -> bool) -> &Key<PublicParts, UnspecifiedRole> {
        let mut keys = self.0.keys().subkeys();
        let found = keys.find(|key| {
            let mut own = key.self_signatures();
            own.any(|one| one.key_flags().is_some_and(|flags| is_it(&flags)))
        });
        found.unwrap().key().role_as_unspecified()
    }

    /// The part it is encrypted for, whatever has become of it.
    pub fn encrypts_for(&self) -> Recipient<'_> {
        let features = self.0.with_policy(&*POLICY, None);
        let features = features.ok().and_then(|valid| valid.features());
        let key = self.part(KeyFlags::for_transport_encryption);
        let name = key.key_handle();
        Recipient::new(features, name, key)
    }

    /// The part that signs, whatever has become of it.
    pub fn pair(&self) -> sequoia_openpgp::crypto::KeyPair {
        let key = self.part(KeyFlags::for_signing).clone();
        key.parts_into_secret().unwrap().into_keypair().unwrap()
    }

    /// A signature beside the content, however it is asked for.
    pub fn sign(
        &self,
        content: &[u8],
        how: impl FnOnce(SignatureBuilder) -> SignatureBuilder,
    ) -> Vec<u8> {
        self.sign_with(content, HashAlgorithm::SHA512, how)
    }

    pub fn sign_with(
        &self,
        content: &[u8],
        hash: HashAlgorithm,
        how: impl FnOnce(SignatureBuilder) -> SignatureBuilder,
    ) -> Vec<u8> {
        let builder = SignatureBuilder::new(SignatureType::Binary).set_hash_algo(hash);
        let made = how(builder)
            .sign_message(&mut self.pair(), content)
            .unwrap();
        sequoia_openpgp::Packet::from(made).to_vec().unwrap()
    }

    /// To open what was encrypted again.
    pub async fn back(&self) -> OwnPgp {
        OwnPgp {
            own: self.locked(),
            parts: self.look().await.subkeys,
        }
    }

    /// Opens a message as my-mail does it.
    pub async fn open(&self, message: &[u8], signers: &[&Person]) -> Result<OpenedPgp, Error> {
        let read = Read::read(message).unwrap();
        let ours = self.look().await.subkeys;
        let Pick::Ours { key, header } = read.pick(&ours).unwrap() else {
            unreachable!()
        };
        let all = [&[self], signers].concat();
        let signers = Signers {
            keys: everybody(&all),
            readers: vec![self.name()],
        };
        let part = ours[key].name;
        seals()
            .open_pgp(&read, header, self.locked(), part, &signers, now())
            .await
    }
}

/// Encrypts for these, the first of whom is the sender.
pub async fn seal(sign: Option<Locked>, people: &[&Person]) -> Result<Vec<u8>, Error> {
    let back = people[0].back().await;
    let readers = everybody(people);
    seals().seal_pgp(TEXT, sign, &readers, back, now()).await
}

pub fn everybody(people: &[&Person]) -> PublicKeys {
    let keys: Vec<_> = people.iter().map(|one| public(&one.0)).collect();
    PublicKeys::read(&keys.concat()).unwrap()
}

pub fn public(cert: &Cert) -> Vec<u8> {
    cert.clone().strip_secret_key_material().to_vec().unwrap()
}

pub fn locked(key: &[u8], passphrase: &str) -> Locked {
    let key = SecretKey::read(key).unwrap().remove(0);
    Locked::pgp(&key, passphrase.to_owned().into())
}

pub fn name(fingerprint: &sequoia_openpgp::Fingerprint) -> Fingerprint {
    match fingerprint {
        sequoia_openpgp::Fingerprint::V4(name) => Fingerprint::V4(*name),
        sequoia_openpgp::Fingerprint::V6(name) => Fingerprint::V6(*name),
        _ => unreachable!(),
    }
}

/// How a message is made that my-mail would not make.
#[derive(Default)]
pub struct Made<'a> {
    pub cipher: Option<SymmetricAlgorithm>,
    /// So many layers of compression, one in the other.
    pub compressed: usize,
    pub signers: Vec<&'a Person>,
    pub times: usize,
    pub hidden: bool,
}

impl Made<'_> {
    pub fn seal(&self, content: &[u8], reader: &Person) -> Vec<u8> {
        let mut out = Vec::new();
        let mut made = Message::new(&mut out);
        for _ in 0..=self.times {
            let mut to = reader.encrypts_for();
            if self.hidden {
                to = to
                    .set_key_handle(None::<sequoia_openpgp::KeyHandle>)
                    .unwrap();
            }
            let cipher = self.cipher.unwrap_or(SymmetricAlgorithm::AES256);
            made = Encryptor::for_recipients(made, [to])
                .symmetric_algo(cipher)
                .build()
                .unwrap();
        }
        for _ in 0..self.compressed {
            made = Compressor::new(made)
                .algo(CompressionAlgorithm::Zip)
                .build()
                .unwrap();
        }
        if let Some((first, others)) = self.signers.split_first() {
            let mut signer = Signer::new(made, first.pair()).unwrap();
            for other in others {
                signer = signer.add_signer(other.pair()).unwrap();
            }
            made = signer.build().unwrap();
        }
        let mut made = LiteralWriter::new(made).build().unwrap();
        made.write_all(content).unwrap();
        made.finalize().unwrap();
        out
    }
}
