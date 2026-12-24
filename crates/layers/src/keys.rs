//! The keys of the one who reads.

use std::fmt;

use my_mail_seal::pgp::{Fingerprint, Subkey};
use my_mail_seal::protocol::Locked;

/// What is known of our own keys without opening any: old ones too, as old mail was encrypted for them.
#[derive(Debug, Clone, Default)]
pub struct OwnKeys {
    /// Those of OpenPGP.
    pub pgp: Vec<OwnPgpKey>,
    /// The certificates of those of S/MIME (DER).
    pub smime: Vec<Vec<u8>>,
}

/// A key of our own of OpenPGP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnPgpKey {
    /// Its name.
    pub name: Fingerprint,
    /// Every part of it that messages were encrypted for
    /// ([`PgpKey::subkeys`](my_mail_seal::facts::PgpKey::subkeys)).
    pub parts: Vec<Subkey>,
    /// The parts that are not here ([`Looked::missing`](my_mail_seal::own::Looked::missing)).
    pub missing: Vec<Subkey>,
}

/// One key of our own.
#[derive(Clone, PartialEq, Eq)]
pub enum Own {
    /// Of OpenPGP, by its name.
    Pgp(Fingerprint),
    /// Of S/MIME, by its certificate (DER).
    Smime(Vec<u8>),
}

impl fmt::Debug for Own {
    /// Only the kind: a certificate names a person.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Pgp(_) => "Pgp",
            Self::Smime(_) => "Smime",
        })
    }
}

/// What came of asking for a private key.
#[derive(Debug)]
pub enum Unlocked {
    /// Here it is, still under its passphrase.
    Key(Locked),
    /// The person has to be asked for the passphrase first.
    Ask,
    /// The key could not be had: the store of the system did not give it.
    Unavailable,
}

/// Where the private keys are.
pub trait Unlock: Sync {
    /// Gives one, for one message. **Called only once it is known that the message is encrypted for it.**
    fn unlock(&self, key: &Own) -> impl Future<Output = Unlocked> + Send;
}
