//! What can be done with a private key, in the words of the store. The helper of `my-mail-seal` does it
//! ([`Helper`](super::locksmith::Helper)); the tests of the rest have one that fails when they want.

use std::time::SystemTime;

use my_mail_confine::Secret;
use my_mail_store::{KeyAddress, KeyForm, KeyKind, KeyRef};

pub use my_mail_seal::passphrase::Easy;

/// What is known of a key without its passphrase, or a little more with it.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct KeyFacts {
    /// Which way it is for.
    pub kind: KeyKind,
    /// What people compare: the fingerprint in capital letters, or for a certificate nothing.
    pub fingerprint: String,
    /// The names it has, or whom the certificate names.
    pub names: Vec<String>,
    /// The addresses it says are its own.
    pub addresses: Vec<KeyAddress>,
    /// Who made the certificate. `None` for a key that was made here or anywhere else by its owner.
    pub issuer: Option<String>,
    /// When it was made or begins, in seconds since 1970.
    pub made: i64,
    /// When it ends.
    pub until: Option<i64>,
    /// When the key last said something of itself: made, renewed, taken back.
    pub said: Option<i64>,
    /// Whether it signs here and now.
    pub signs: bool,
    /// Whether mail can be encrypted for it now, and read here.
    pub encrypts: bool,
    /// Whether it was taken back.
    pub is_withdrawn: bool,
    /// Whether it can be renewed here. A certificate is renewed by who made it.
    pub can_be_renewed: bool,
    /// The kinds of its parts whose private half isn't here, as OpenPGP numbers them.
    pub missing: Vec<u8>,
}

impl std::fmt::Debug for KeyFacts {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("KeyFacts")
            .field("kind", &self.kind)
            .field("until", &self.until)
            .field("signs", &self.signs)
            .field("encrypts", &self.encrypts)
            .field("missing", &self.missing)
            .finish_non_exhaustive()
    }
}

/// A key as it is to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Forged {
    pub(crate) key: KeyRef,
    pub(crate) form: KeyForm,
    pub(crate) facts: KeyFacts,
}

/// Something in a key file that wasn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LeftOut {
    /// A part of a key, of a kind my-mail can't use. The number is that of OpenPGP
    /// ([`key_kind_name`](crate::key_kind_name)).
    Part(u8),
    /// A key without its certificate.
    NoCertificate,
    /// A key of a kind that isn't for mail: its number as certificates have it.
    Kind(String),
    /// A damaged one, or one of a length no key has.
    Damaged,
}

/// One key out of a file, or a whole file for S/MIME, which only the helper looks into.
pub(crate) enum InFile {
    Pgp(my_mail_seal::pgp::SecretKey),
    Smime(Secret),
}

/// Why something couldn't be done with a key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Fault {
    #[error("the passphrase is wrong")]
    WrongPassphrase,
    #[error("the new passphrase is easy to guess")]
    Easy(Easy),
    #[error("the new passphrase is too short")]
    TooShort,
    #[error("the key file is damaged")]
    BadFile,
    #[error("the file has only a public key or a certificate")]
    OnlyPublic,
    #[error("the private key is kept elsewhere")]
    KeptElsewhere,
    #[error("the file asks for more than a key needs")]
    TooLarge,
    /// With the kinds of the key, as OpenPGP numbers them.
    #[error("the key is of a kind that can't be used")]
    Unusable(Vec<u8>),
    /// The helper doesn't run here; technical words.
    #[error("encryption does not work here: {0}")]
    NotHere(String),
    /// It broke, or answered something else.
    #[error("the helper did not finish")]
    Broken,
}

/// What came of one item of a file.
#[derive(Debug, Default)]
pub(crate) struct Taken {
    pub(crate) keys: Vec<Forged>,
    pub(crate) left_out: Vec<LeftOut>,
}

/// Whoever works on private keys. Every new form was opened with its new passphrase before it is given out.
pub(crate) trait Workshop: Send + Sync + 'static {
    /// Whether anything can be done here at all.
    fn probe(&self) -> impl Future<Output = Result<(), Fault>> + Send;

    /// Makes a key of OpenPGP for this person.
    fn make(
        &self,
        name: &str,
        address: &str,
        passphrase: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<Forged, Fault>> + Send;

    /// Takes the keys out of an item of a file whose passphrase is `words`, and puts them under `passphrase`.
    fn take(
        &self,
        item: &InFile,
        words: &Secret,
        passphrase: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<Taken, Fault>> + Send;

    /// What is known of a key without opening it.
    fn look(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        now: SystemTime,
    ) -> impl Future<Output = Result<KeyFacts, Fault>> + Send;

    /// Opens a key, tries it, and says what it is.
    fn open(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<KeyFacts, Fault>> + Send;

    /// Puts a key under another passphrase.
    fn relock(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        new: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<KeyForm, Fault>> + Send;

    /// Gives a key of OpenPGP its usual life anew.
    fn renew(
        &self,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<Forged, Fault>> + Send;

    /// A backup under a passphrase of its own.
    fn back_up(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        words: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<Vec<u8>, Fault>> + Send;

    /// That a file is a backup of all of this key, and opens with these words.
    fn check_backup(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        file: &[u8],
        words: &Secret,
        now: SystemTime,
    ) -> impl Future<Output = Result<(), Fault>> + Send;
}
