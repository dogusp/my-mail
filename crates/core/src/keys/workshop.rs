//! What can be done with a private key, in the words of the store. The helper of `my-mail-seal` does it
//! ([`Helper`](super::locksmith::Helper)); the tests of the rest have one that fails when they want.

use std::time::SystemTime;

use my_mail_confine::Secret;
use my_mail_model::DisplayName;
use my_mail_store::{CompanyId, KeyAddress, KeyForm, KeyKind, KeyRef};

pub use my_mail_seal::passphrase::Easy;

/// What is known of a key without its passphrase, or a little more with it.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct KeyFacts {
    /// Which way it is for.
    pub kind: KeyKind,
    /// What people compare: the fingerprint in capital letters, or for a certificate nothing.
    pub fingerprint: String,
    /// The names it has, or whom the certificate names. **Anybody can write any name there**; it is only made safe to show.
    pub names: Vec<DisplayName>,
    /// The addresses it says are its own.
    pub addresses: Vec<KeyAddress>,
    /// Who made the certificate. `None` for a key that was made here or anywhere else by its owner.
    pub issuer: Option<DisplayName>,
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

/// Where somebody's key was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPlace {
    /// At the servers of the mail domain.
    Domain,
    /// On keys.openpgp.org.
    PublicList,
    /// In a file the user chose.
    File,
}

/// Why nothing can be encrypted for a key that was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOver {
    /// It was taken back.
    Withdrawn {
        /// Since when, in seconds since 1970.
        when: Option<i64>,
        /// Its owner only stopped using it.
        is_retired: bool,
        /// Somebody else says so, and that can't be checked here.
        is_unchecked: bool,
    },
    /// It ended then, in seconds since 1970.
    Ended(i64),
    /// It isn't for encrypting.
    NotForMail,
}

/// Why a place told nothing. **Not** that it has no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceTrouble {
    /// Nobody answered.
    NoAnswer,
    /// It was asked too often.
    Busy,
    /// Its answer was none.
    Unexpected,
}

/// Somebody's public key as it was found, with names for that address only.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FoundKey {
    pub(crate) key: KeyRef,
    pub(crate) public: Vec<u8>,
    /// For a certificate, those above it.
    pub(crate) above: Vec<Vec<u8>>,
    pub(crate) place: KeyPlace,
    pub(crate) until: Option<i64>,
    pub(crate) over: Option<KeyOver>,
}

impl std::fmt::Debug for FoundKey {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FoundKey")
            .field("place", &self.place)
            .field("over", &self.over)
            .finish_non_exhaustive()
    }
}

/// What came of looking for somebody's key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// Those mail can be encrypted for.
    pub(crate) offers: Vec<FoundKey>,
    /// Copies of keys that are over.
    pub(crate) over: Vec<FoundKey>,
    /// Keys that say in the same second that they are over and that they aren't.
    pub(crate) unclear: Vec<FoundKey>,
    /// Places that told nothing.
    pub(crate) silent: Vec<(KeyPlace, PlaceTrouble)>,
}

/// What a public key or a certificate says of itself.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PublicFacts {
    /// Its names, each with the address it stands with. **Anybody can write any name there.**
    pub(crate) names: Vec<(DisplayName, KeyAddress)>,
    /// Until when mail can be encrypted for it.
    pub(crate) until: Option<i64>,
    /// Why that can't be done now.
    pub(crate) over: Option<KeyOver>,
}

impl std::fmt::Debug for PublicFacts {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PublicFacts")
            .field("until", &self.until)
            .field("over", &self.over)
            .finish_non_exhaustive()
    }
}

/// A certificate out of a file that can vouch for others.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Authority {
    pub(crate) id: CompanyId,
    pub(crate) certificate: Vec<u8>,
    /// Whom it names. Anybody can write any name there.
    pub(crate) name: DisplayName,
    /// The digits of its SHA-256.
    pub(crate) groups: String,
    pub(crate) over: Option<KeyOver>,
}

impl std::fmt::Debug for Authority {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Authority")
            .field("over", &self.over)
            .finish_non_exhaustive()
    }
}

/// Whom a file has something for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Whose {
    /// Each address once.
    pub(crate) people: Vec<KeyAddress>,
    /// Certificates that can vouch for others and that no other one in the file made.
    pub(crate) authorities: Vec<Authority>,
    /// Whether it has certificates, and not keys of OpenPGP.
    pub(crate) are_certificates: bool,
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

    /// Asks the servers for somebody's key. **Only after the user pressed for it.**
    fn find(
        &self,
        address: &str,
        now: SystemTime,
    ) -> impl Future<Output = Result<Found, Fault>> + Send;

    /// What a file has for this address: public keys or certificates. [`Fault::OnlyPublic`] is not an answer here;
    /// [`Fault::BadFile`] is one for a file that has neither.
    fn read_public(
        &self,
        file: &[u8],
        address: &str,
        now: SystemTime,
    ) -> impl Future<Output = Result<Found, Fault>> + Send;

    /// Whom a file has public keys or certificates for. As for [`Workshop::read_public`].
    fn whose(
        &self,
        file: &[u8],
        now: SystemTime,
    ) -> impl Future<Output = Result<Whose, Fault>> + Send;

    /// What these keys say of themselves, in their order. `None` for one that can't be read.
    fn look_at_all(
        &self,
        keys: &[(KeyKind, &[u8])],
        now: SystemTime,
    ) -> impl Future<Output = Result<Vec<Option<PublicFacts>>, Fault>> + Send;

    /// Who vouches for this certificate as that of this address: somebody who is trusted for mail, or one of `companies`. Whether it was
    /// taken back isn't asked, as that would tell others. `above` are those that came with it.
    fn voucher(
        &self,
        certificate: &[u8],
        above: &[Vec<u8>],
        companies: Vec<Vec<u8>>,
        address: &str,
        now: SystemTime,
    ) -> impl Future<Output = Result<Option<DisplayName>, Fault>> + Send;

    /// A public key as other programs read it from a file.
    fn public_file(&self, kind: KeyKind, public: &[u8]) -> Result<Vec<u8>, Fault>;

    /// A public key without the signatures on it that say nothing of it: anybody can add those, and with too many nothing new fits.
    fn cleaned(
        &self,
        kind: KeyKind,
        public: &[u8],
    ) -> impl Future<Output = Result<Vec<u8>, Fault>> + Send;

    /// What was here of a key and what was found of it, as one.
    fn merged(&self, kind: KeyKind, here: &[u8], found: &[u8]) -> Result<Vec<u8>, Fault>;

    /// Puts a key of our own on the public list, with this address. True if the list asks by mail first. The inner error is
    /// the list's.
    fn publish(
        &self,
        form: &KeyForm,
        address: &str,
        now: SystemTime,
    ) -> impl Future<Output = Result<Result<bool, PlaceTrouble>, Fault>> + Send;
}
