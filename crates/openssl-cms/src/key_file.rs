//! Key files, `.p12` or `.pfx` (PKCS #12): bringing in what another program wrote, and writing one as a backup.

use std::fmt;
use std::sync::OnceLock;

use my_mail_cms_envelope::{
    Bag, KeyStore, Owner, Part, Protected, Refused, bags, private_key_kind,
};
use openssl::hash::MessageDigest;
use openssl::lib_ctx::LibCtx;
use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use openssl::pkey::{Id, PKey, Private};
use openssl::provider::Provider;
use openssl::stack::Stack;
use openssl::x509::{X509, X509VerifyResult};
use zeroize::Zeroizing;

use crate::key::{Certificate, PrivateKey};
use crate::{Error, protect_memory, raw};

/// The most rounds for all of a file together: its seal, every list and every key in it can ask for some.
const ROUNDS: u64 = 20_000_000;
/// The most keys that are taken, each with one certificate.
const KEYS: usize = 20;
/// The most certificates above one.
const ABOVE: usize = 8;
/// How long an RSA key may be, in bits. The short ones are from long ago and only good for reading old mail.
const RSA: std::ops::RangeInclusive<u32> = 1024..=8192;
/// The rounds of a backup: what OWASP recommends for PBKDF2 with SHA-256.
pub(crate) const BACKUP: u32 = 600_000;
/// The curves mail is encrypted for or signed with.
const CURVES: [Nid; 6] = [
    Nid::X9_62_PRIME256V1,
    Nid::SECP384R1,
    Nid::SECP521R1,
    Nid::BRAINPOOL_P256R1,
    Nid::BRAINPOOL_P384R1,
    Nid::BRAINPOOL_P512R1,
];

/// What was in a key file.
#[derive(Debug)]
#[non_exhaustive]
pub struct KeyFile {
    /// Each private key with a certificate of it. One that was renewed is here once for every certificate: old mail
    /// names the old one.
    pub keys: Vec<FileKey>,
    /// Keys that cannot be used.
    pub left_out: Vec<LeftOut>,
}

/// A private key of a file, with its certificate.
#[derive(Debug)]
#[non_exhaustive]
pub struct FileKey {
    /// The key. It fits the certificate, and its numbers fit each other.
    pub key: PrivateKey,
    /// The certificate. **Nothing about it has been judged.**
    pub certificate: Certificate,
    /// Those above it, as far as the file has them.
    pub above: Vec<Certificate>,
}

/// Why a key of a file was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOut {
    /// Its certificate is missing, and nobody could write to it.
    NoCertificate,
    /// It is of a kind that is not for mail: the number of the kind, such as `1.2.840.10040.4.1` for DSA.
    Kind(String),
    /// Its numbers do not fit each other, or it is far too short or too long. Such a key can give itself away with the
    /// first thing it signs.
    Damaged,
}

/// OpenSSL's module with old ciphers, in a corner of its own: nothing but old key files gets to it.
struct Old {
    context: LibCtx,
    _modules: [Provider; 2],
}

/// Loads what key files of old Windows need. **Before the process locks itself in:** a system's OpenSSL reads its
/// module from the disk. Later calls change nothing. Without it such files are [`Error::Unusable`].
#[must_use]
pub fn prepare_old_key_files() -> bool {
    old().is_some()
}

fn old() -> Option<&'static Old> {
    static OLD: OnceLock<Option<Old>> = OnceLock::new();
    let load = || {
        let context = LibCtx::new().ok()?;
        let load = |name| Provider::load(Some(&context), name).ok();
        let modules = [load("default")?, load("legacy")?];
        Some(Old {
            context,
            _modules: modules,
        })
    };
    let old = OLD.get_or_init(load).as_ref();
    if old.is_none() {
        let _ = Error::library();
    }
    old
}

impl fmt::Display for LeftOut {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCertificate => formatter.write_str("its certificate is missing"),
            Self::Kind(kind) => write!(formatter, "it is of the kind {kind}"),
            Self::Damaged => formatter.write_str("it is damaged"),
        }
    }
}

/// How a file is opened.
struct Opener<'a> {
    /// An empty passphrase is written in two ways, and one is none at all.
    passphrase: Option<&'a [u8]>,
    rounds: u64,
}

impl KeyFile {
    /// Opens a file with its passphrase, which is empty if it has none.
    ///
    /// # Errors
    /// [`Error::Key`] for a wrong passphrase, [`Error::Damaged`], [`Error::TooLarge`], also when trying the passphrase
    /// would take far too long, and [`Error::Unusable`] for a file protected in a way that is not supported.
    pub fn open(file: &[u8], passphrase: &[u8]) -> Result<Self, Error> {
        let store = KeyStore::read(file).map_err(refused)?;
        protect_memory();
        let mut opener = Opener {
            passphrase: Some(passphrase),
            rounds: ROUNDS,
        };
        opener.count(store.seal_rounds)?;
        if let Some(sealed) = &store.sealed {
            let fits = |passphrase| raw::check_seal(sealed, passphrase);
            if passphrase.is_empty() && fits(None) {
                opener.passphrase = None;
            } else if !fits(Some(passphrase)) {
                return Err(Error::Key);
            }
        }
        let (mut keys, mut certificates, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
        for part in &store.parts {
            let list = match part {
                Part::Open(list) => Zeroizing::new(list.clone()),
                Part::Locked(locked) => opener.open(locked)?,
            };
            // What came out of a wrong passphrase is no list, and only a file without a seal gets this far with one.
            let damaged = |why| match (why, part, &store.sealed) {
                (Refused::Damaged, Part::Locked(_), None) => Error::Key,
                (why, ..) => refused(why),
            };
            for bag in bags(&list).map_err(damaged)? {
                // To look whether the numbers of a key fit takes a while. A renewed certificate has the same key, and a file has few.
                if keys.len() + left_out.len() == KEYS && !matches!(bag, Bag::Certificate(_)) {
                    return Err(Error::TooLarge);
                }
                let key = match bag {
                    Bag::Certificate(der) => {
                        // One that no message could name as its reader is nobody's.
                        let is_read = Owner::of_certificate(&der).is_ok();
                        certificates.extend(X509::from_der(&der).ok().filter(|_| is_read));
                        continue;
                    }
                    Bag::Key(key) => usable(key),
                    Bag::Locked(locked) => usable(&opener.open(&locked)?),
                };
                match key {
                    Ok(key) => keys.push(key),
                    Err(why) => left_out.push(why),
                }
            }
        }
        let _ = Error::library();
        if keys.is_empty() && left_out.is_empty() {
            // Certificates alone: a file of somebody else, or one without what it is brought in for.
            return Err(Error::Certificate);
        }
        let keys = together(keys, &certificates, &mut left_out)?;
        Ok(Self { keys, left_out })
    }
}

impl Opener<'_> {
    /// Takes these rounds from what is left for the file.
    fn count(&mut self, rounds: u32) -> Result<(), Error> {
        let left = self.rounds.checked_sub(rounds.into());
        self.rounds = left.ok_or(Error::TooLarge)?;
        Ok(())
    }

    fn open(&mut self, locked: &Protected) -> Result<Zeroizing<Vec<u8>>, Error> {
        self.count(locked.rounds)?;
        let context = if locked.is_old {
            Some(&*old().ok_or(Error::Unusable)?.context)
        } else {
            None
        };
        raw::unprotect(&locked.way, &locked.content, self.passphrase, context).ok_or_else(|| {
            let _ = Error::library();
            Error::Key
        })
    }
}

/// A key that mail can be opened or signed with, whose numbers fit each other.
fn usable(key: &[u8]) -> Result<PKey<Private>, LeftOut> {
    let kind = private_key_kind(key).ok_or(LeftOut::Damaged)?;
    let other = LeftOut::Kind(kind);
    let Ok(key) = PKey::private_key_from_pkcs8(key) else {
        // OpenSSL does not know the kind, or it knows it and the key is broken.
        let is_known = ["1.2.840.113549.1.1.1", "1.2.840.10045.2.1"]
            .iter()
            .any(|kind| other == LeftOut::Kind((*kind).into()));
        return Err(if is_known { LeftOut::Damaged } else { other });
    };
    let is_good = match key.id() {
        Id::RSA => {
            RSA.contains(&key.bits())
                && key
                    .rsa()
                    .is_ok_and(|key| key.check_key().is_ok_and(|fits| fits))
        }
        Id::EC => {
            let Ok(key) = key.ec_key() else {
                return Err(LeftOut::Damaged);
            };
            let curve = key.group().curve_name();
            if !curve.is_some_and(|curve| CURVES.contains(&curve)) {
                return Err(other);
            }
            key.check_key().is_ok()
        }
        // Their public half is always computed from the private one.
        Id::ED25519 | Id::ED448 | Id::X25519 | Id::X448 => true,
        _ => return Err(other),
    };
    is_good.then_some(key).ok_or(LeftOut::Damaged)
}

/// Each key with each of its certificates.
fn together(
    keys: Vec<PKey<Private>>,
    certificates: &[X509],
    left_out: &mut Vec<LeftOut>,
) -> Result<Vec<FileKey>, Error> {
    let mut found: Vec<FileKey> = Vec::new();
    for key in keys {
        let fits = |one: &&X509| one.public_key().is_ok_and(|public| key.public_eq(&public));
        let mut own = certificates.iter().filter(fits).peekable();
        if own.peek().is_none() {
            left_out.push(LeftOut::NoCertificate);
        }
        for one in own {
            // The same key, or certificate, can be in a file twice.
            if found.iter().any(|known| known.certificate.0 == *one) {
                continue;
            }
            if found.len() == KEYS {
                return Err(Error::TooLarge);
            }
            found.push(FileKey {
                key: PrivateKey(key.clone()),
                certificate: Certificate(one.clone()),
                above: above(one, certificates),
            });
        }
    }
    let _ = Error::library();
    Ok(found)
}

fn above(one: &X509, certificates: &[X509]) -> Vec<Certificate> {
    let mut chain: Vec<X509> = Vec::new();
    let mut last = one;
    while chain.len() < ABOVE {
        let made_it = |by: &&X509| {
            by.issued(last) == X509VerifyResult::OK
                && by
                    .public_key()
                    .is_ok_and(|key| last.verify(&key).is_ok_and(|fits| fits))
        };
        let Some(next) = certificates.iter().find(made_it) else {
            break;
        };
        if next == one || chain.contains(next) {
            break;
        }
        chain.push(next.clone());
        last = next;
    }
    chain.into_iter().map(Certificate).collect()
}

fn refused(why: Refused) -> Error {
    match why {
        Refused::TooLarge => Error::TooLarge,
        Refused::Unsupported => Error::Unusable,
        _ => Error::Damaged,
    }
}

impl PrivateKey {
    /// Writes it as [`read`](Self::read) reads it: PKCS #8 under a passphrase, with AES-256, and PBKDF2 with SHA-256 and
    /// 600,000 rounds.
    ///
    /// # Errors
    /// [`Error::Unusable`] for an empty passphrase or one longer than 1024 bytes; [`Error::Library`].
    pub fn write(&self, passphrase: &[u8]) -> Result<Vec<u8>, Error> {
        if passphrase.is_empty() || passphrase.len() > 1024 {
            return Err(Error::Unusable);
        }
        raw::protect(&self.0, passphrase, BACKUP)
    }

    /// Whether the certificate is one of this key.
    #[must_use]
    pub fn fits(&self, certificate: &Certificate) -> bool {
        let public = certificate.0.public_key();
        let fits = public.is_ok_and(|public| self.0.public_eq(&public));
        let _ = Error::library();
        fits
    }

    /// Writes a key file with this key, its certificate and those above it: PKCS #12, all of it with AES-256, sealed
    /// with SHA-256. Windows reads that since 2017, and every other program people have.
    ///
    /// # Errors
    /// [`Error::Unusable`] if the certificate is not of this key, or for a passphrase that is empty or no text;
    /// [`Error::Library`].
    pub fn write_file(
        &self,
        certificate: &Certificate,
        above: &[Certificate],
        passphrase: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let passphrase = std::str::from_utf8(passphrase).map_err(|_| Error::Unusable)?;
        if passphrase.is_empty() || passphrase.contains('\0') || !self.fits(certificate) {
            return Err(Error::Unusable);
        }
        let write = || {
            let mut others = Stack::new()?;
            for one in above {
                others.push(one.0.clone())?;
            }
            Pkcs12::builder()
                .pkey(&self.0)
                .cert(&certificate.0)
                .ca(others)
                .key_algorithm(Nid::AES_256_CBC)
                .cert_algorithm(Nid::AES_256_CBC)
                .key_iter(BACKUP)
                .mac_iter(BACKUP)
                .mac_md(MessageDigest::sha256())
                .build2(passphrase)?
                .to_der()
        };
        write().map_err(|why: openssl::error::ErrorStack| Error::of(&why))
    }
}
