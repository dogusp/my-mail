//! **The only one that starts the helper of `my-mail-seal`, and the only one that has passphrases.**
//!
//! How long one stays in memory depends on where it is kept and on what the user chose ([`AskPassphrase`]):
//!
//! | Kept | In memory |
//! | --- | --- |
//! | in the credential store | not at all: it is read for each use and wiped after it |
//! | by the user, "After 15 minutes" | until 15 minutes after the last use |
//! | by the user, "When my-mail starts" | until my-mail ends |
//! | by the user, "Every time" | until it was used once, at most [`UNUSED`] |
//!
//! Only what the user does is a use. What my-mail does by itself, and the page with the keys, neither uses one up nor keeps it
//! longer ([`Locksmith::glance`]).
//!
//! "Keep it unlocked until my-mail closes" goes before the last three, for one key and this run.
//!
//! At most two helpers run for what the user looks at, and one for everything else: a message can take a lot of memory, and
//! what is looked at must not wait behind a draft.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use my_mail_auth::Ask;
use my_mail_cms_envelope::{Identity, Purposes};
use my_mail_confine::Secret;
use my_mail_layers::{Own, OwnKeys, OwnPgpKey, Unlock, Unlocked};
use my_mail_seal::facts::{Address, PgpKey};
use my_mail_seal::own::{
    BACKUP_WORDS, KeyFile, OwnKey as MadeKey, Stored, new_passphrase, usual_end,
};
use my_mail_seal::pgp::{Fingerprint, PublicKeys, Refused, SecretKey, Subkey};
use my_mail_seal::protocol::{LeftOut as NotTaken, Locked, Why};
use my_mail_seal::{Error, Seals};
use my_mail_store::{
    AskPassphrase, KeyAddress, KeyEntryId, KeyForm, KeyKind, KeyName, KeyPart, KeyRef, KeyStore,
    OwnKeyId, StoreError,
};
use tokio::sync::{Semaphore, SemaphorePermit};

use super::entries::{Entries, NoStore};
use super::workshop::{Fault, Forged, InFile, KeyFacts, LeftOut, Taken, Workshop};
use crate::accounts::ports::Vault;

/// "After 15 minutes".
const IDLE: Duration = Duration::from_mins(15);
/// How long one is kept that was given for one use, and isn't used.
pub(crate) const UNUSED: Duration = Duration::from_mins(2);
/// How far the two clocks may be apart before that means something.
const APART: Duration = Duration::from_secs(5);

/// For whom a helper runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    /// The user, who looks at it.
    Eyes,
    /// Everything else.
    Later,
}

/// Why there is no passphrase for a key now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoPassphrase {
    /// The user keeps it, and has to be asked.
    #[error("the user has to be asked for the passphrase")]
    Ask,
    /// The credential store is locked or fails, or there is none.
    #[error(transparent)]
    Store(NoStore),
    /// The credential store is open and has none, or nothing that can be read: the key opens again only when it is brought in.
    #[error("the passphrase is no longer in the credential store")]
    Gone,
}

/// A time by two clocks: one that nobody can set and that may stand still while the computer sleeps, and that of the day.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moment {
    steady: Instant,
    day: SystemTime,
}

impl Moment {
    pub(crate) fn now() -> Self {
        Self {
            steady: Instant::now(),
            day: SystemTime::now(),
        }
    }

    /// Later by the two clocks, which need not agree.
    #[cfg(test)]
    pub(super) fn later(self, steady: Duration, day: i64) -> Self {
        let apart = Duration::from_secs(day.unsigned_abs());
        Self {
            steady: self.steady + steady,
            day: if day < 0 {
                self.day - apart
            } else {
                self.day + apart
            },
        }
    }

    /// How long ago that was, asleep or awake. `None` when the day's clock went back and nobody can say.
    fn since(self, before: Self) -> Option<Duration> {
        let steady = self.steady.saturating_duration_since(before.steady);
        let day = self.day.duration_since(before.day).unwrap_or_default();
        (day + APART >= steady).then(|| day.max(steady))
    }
}

/// How long a passphrase stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stays {
    UntilTheEnd,
    WhileUsed,
    ForOneUse,
}

struct Held {
    passphrase: Secret,
    used: Moment,
    stays: Stays,
}

impl Held {
    fn is_over(&self, now: Moment) -> bool {
        let limit = match self.stays {
            Stays::UntilTheEnd => return false,
            Stays::WhileUsed => IDLE,
            Stays::ForOneUse => UNUSED,
        };
        now.since(self.used).is_none_or(|since| since >= limit)
    }
}

#[derive(Default)]
struct Memory {
    asks: AskPassphrase,
    held: HashMap<OwnKeyId, Held>,
    /// How often the rule was changed.
    rules: u64,
    /// How often what was known of a key was forgotten.
    forgotten: HashMap<OwnKeyId, u64>,
}

/// What was so of a key before its passphrase was tried ([`Locksmith::before`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Before {
    key: OwnKeyId,
    rules: u64,
    forgotten: u64,
}

impl Memory {
    fn before(&self, key: OwnKeyId) -> Before {
        Before {
            key,
            rules: self.rules,
            forgotten: self.forgotten.get(&key).copied().unwrap_or(0),
        }
    }
}

/// See the head of this file.
pub(crate) struct Locksmith<V, W> {
    store: KeyStore,
    pub(super) entries: Entries<V>,
    work: W,
    memory: Mutex<Memory>,
    eyes: Semaphore,
    later: Semaphore,
    clock: Box<dyn Fn() -> Moment + Send + Sync>,
}

fn again(secret: &Secret) -> Secret {
    secret[..].into()
}

impl<V: Vault, W: Workshop> Locksmith<V, W> {
    pub(crate) fn new(store: KeyStore, entries: Entries<V>, work: W) -> Self {
        Self::with_clock(store, entries, work, Moment::now)
    }

    pub(crate) fn with_clock(
        store: KeyStore,
        entries: Entries<V>,
        work: W,
        clock: impl Fn() -> Moment + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            entries,
            work,
            memory: Mutex::default(),
            eyes: Semaphore::new(2),
            later: Semaphore::new(1),
            clock: Box::new(clock),
        }
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        // Every change of it is one call, so a panic leaves it whole.
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The helper, once there is room for one more.
    pub(super) async fn bench(&self, whose: For) -> Bench<'_, W> {
        let line = match whose {
            For::Eyes => &self.eyes,
            For::Later => &self.later,
        };
        Bench {
            work: &self.work,
            // Nobody closes it.
            _place: line.acquire().await.ok(),
        }
    }

    /// Why nothing can be done with keys here, if so.
    pub(super) async fn helper_trouble(&self) -> Option<Fault> {
        self.bench(For::Eyes).await.probe().await.err()
    }

    /// When the user is asked from now on. **What is in memory goes**: it was kept by another rule.
    pub(super) fn ask_when(&self, asks: AskPassphrase) {
        let mut memory = self.memory();
        if memory.asks != asks {
            memory.asks = asks;
            memory.rules += 1;
            memory.held.clear();
        }
    }

    /// To be asked for **before** the key is read whose passphrase is tried.
    pub(super) fn before(&self, key: OwnKeyId) -> Before {
        self.memory().before(key)
    }

    /// Keeps a passphrase the user gave for as long as he chose. It is to be the right one. False, and nothing is kept, if the key was
    /// removed or got another passphrase, or the rule was changed, since `before`: whatever changes a key says so after it is stored
    /// ([`Self::forget`]), so an old passphrase is either refused here or forgotten there.
    #[must_use]
    pub(super) fn hold(&self, before: Before, passphrase: &Secret, until_the_end: bool) -> bool {
        let used = (self.clock)();
        let mut memory = self.memory();
        if memory.before(before.key) != before {
            return false;
        }
        let stays = match memory.asks {
            _ if until_the_end => Stays::UntilTheEnd,
            // A key that didn't follow the setting: it is asked for like one that is used often.
            AskPassphrase::Never | AskPassphrase::AfterFifteenMinutes => Stays::WhileUsed,
            AskPassphrase::AtStart => Stays::UntilTheEnd,
            AskPassphrase::EveryTime => Stays::ForOneUse,
        };
        let passphrase = again(passphrase);
        memory.held.insert(
            before.key,
            Held {
                passphrase,
                used,
                stays,
            },
        );
        true
    }

    /// The passphrase of this key is another now, or was wrong, or the key is gone.
    pub(super) fn forget(&self, key: OwnKeyId) {
        let mut memory = self.memory();
        memory.held.remove(&key);
        *memory.forgotten.entry(key).or_default() += 1;
    }

    /// Wipes what has been here long enough. True while something is left that will go by itself.
    pub(super) fn sweep(&self) -> bool {
        let now = (self.clock)();
        let mut memory = self.memory();
        memory.held.retain(|_, held| !held.is_over(now));
        let goes = |held: &Held| held.stays != Stays::UntilTheEnd;
        memory.held.values().any(goes)
    }

    fn held(&self, key: OwnKeyId) -> Option<Secret> {
        let now = (self.clock)();
        let mut memory = self.memory();
        let held = memory.held.get_mut(&key)?;
        if held.is_over(now) {
            memory.held.remove(&key);
            return None;
        }
        if held.stays == Stays::ForOneUse {
            return memory.held.remove(&key).map(|held| held.passphrase);
        }
        held.used = now;
        Some(again(&held.passphrase))
    }

    /// The passphrase of a key for what nobody asked for: the page, and what is done by itself. **It uses up none and keeps none
    /// longer**, so one that was given for one use is not given out here. Nobody is asked for anything.
    pub(super) async fn glance(
        &self,
        key: OwnKeyId,
        entry: Option<KeyEntryId>,
    ) -> Result<Secret, NoPassphrase> {
        if entry.is_some() {
            return self.passphrase(key, entry, Ask::Nobody).await;
        }
        let now = (self.clock)();
        let memory = self.memory();
        let held = memory.held.get(&key);
        held.filter(|held| held.stays != Stays::ForOneUse && !held.is_over(now))
            .map(|held| again(&held.passphrase))
            .ok_or(NoPassphrase::Ask)
    }

    /// The passphrase of a key for one use. `ask` says whether the system may bring up a window for its credential store.
    pub(crate) async fn passphrase(
        &self,
        key: OwnKeyId,
        entry: Option<KeyEntryId>,
        ask: Ask,
    ) -> Result<Secret, NoPassphrase> {
        let Some(entry) = entry else {
            return self.held(key).ok_or(NoPassphrase::Ask);
        };
        match self.entries.read(entry, ask).await {
            Ok(Some(passphrase)) => Ok(passphrase),
            Ok(None) | Err(NoStore::Unreadable) => Err(NoPassphrase::Gone),
            Err(error) => Err(NoPassphrase::Store(error)),
        }
    }
}

/// For reading.
#[cfg_attr(not(test), expect(dead_code, reason = "reading uses it next"))]
impl<V: Vault, W: Workshop> Locksmith<V, W> {
    /// What our own keys are, for a [`Reader`](my_mail_layers::Reader). Damaged ones and those with another kind of name aren't in it.
    pub(crate) async fn own_keys(&self) -> Result<OwnKeys, StoreError> {
        let mut own = OwnKeys::default();
        for key in self.store.own_keys().await? {
            if key.is_damaged {
                continue;
            }
            let form = self.store.own_key(key.id).await?.form;
            match key.key.kind() {
                KeyKind::Smime => own.smime.push(form.public),
                KeyKind::OpenPgp => {
                    let Some(name) = fingerprint(key.key.name()) else {
                        continue;
                    };
                    let (missing, here): (Vec<_>, Vec<_>) =
                        form.parts.iter().partition(|part| part.is_missing);
                    let parts = |all: Vec<&KeyPart>| all.into_iter().filter_map(subkey).collect();
                    own.pgp.push(OwnPgpKey {
                        name,
                        parts: parts(here),
                        missing: parts(missing),
                    });
                }
            }
        }
        Ok(own)
    }

    /// For opening one message.
    pub(crate) fn opener(&self) -> Opener<'_, V, W> {
        Opener {
            smith: self,
            why: Mutex::new(None),
        }
    }

    async fn unlocked(&self, own: &Own) -> Result<Locked, NoKey> {
        let wanted = match own {
            Own::Pgp(name) => KeyName::new(name.bytes()).map(KeyRef::openpgp),
            Own::Smime(certificate) => certificate_ref(certificate),
        };
        let keys = self.store.own_keys().await?;
        let found = keys
            .into_iter()
            .find(|key| Some(&key.key) == wanted.as_ref());
        let key = found.ok_or(NoKey::NotHere)?;
        let stored = self.store.own_key(key.id).await?;
        let passphrase = self.passphrase(key.id, stored.entry, Ask::Nobody).await?;
        let locked = Locked {
            key: stored.form.sealed.into(),
            passphrase,
        };
        Ok(locked)
    }
}

/// Why a message's key wasn't given out.
#[cfg_attr(not(test), expect(dead_code, reason = "reading uses it next"))]
#[derive(Debug, thiserror::Error)]
pub(crate) enum NoKey {
    #[error(transparent)]
    Passphrase(#[from] NoPassphrase),
    #[error("the key is not here any more")]
    NotHere,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Gives the private keys for opening one message, and remembers why it didn't: [`Unlocked`] can't say whether a store is locked or
/// has nothing, and the user is told which.
#[cfg_attr(not(test), expect(dead_code, reason = "reading uses it next"))]
pub(crate) struct Opener<'a, V, W> {
    smith: &'a Locksmith<V, W>,
    why: Mutex<Option<NoKey>>,
}

#[cfg_attr(not(test), expect(dead_code, reason = "reading uses it next"))]
impl<V, W> Opener<'_, V, W> {
    /// Why the last key wasn't given, if it was asked for in vain.
    pub(crate) fn why(self) -> Option<NoKey> {
        self.why
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl<V: Vault, W: Workshop> Unlock for Opener<'_, V, W> {
    async fn unlock(&self, key: &Own) -> Unlocked {
        match self.smith.unlocked(key).await {
            Ok(locked) => Unlocked::Key(locked),
            Err(why) => {
                let unlocked = match why {
                    NoKey::Passphrase(NoPassphrase::Ask) => Unlocked::Ask,
                    _ => Unlocked::Unavailable,
                };
                *self.why.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
                unlocked
            }
        }
    }
}

/// The helper with a place in the line.
pub(super) struct Bench<'a, W> {
    work: &'a W,
    _place: Option<SemaphorePermit<'a>>,
}

impl<W> std::ops::Deref for Bench<'_, W> {
    type Target = W;

    fn deref(&self) -> &W {
        self.work
    }
}

/// An address as keys are compared by. `None` for one that no key can be for.
pub(crate) fn key_address(address: &str) -> Option<KeyAddress> {
    Address::read(address)?.to_string().parse().ok()
}

/// The name OpenPGP has for a key.
pub(crate) fn fingerprint(name: &KeyName) -> Option<Fingerprint> {
    let bytes = name.as_bytes();
    let four = bytes.try_into().map(Fingerprint::V4);
    four.or_else(|_| bytes.try_into().map(Fingerprint::V6)).ok()
}

fn subkey(part: &KeyPart) -> Option<Subkey> {
    Some(Subkey {
        name: fingerprint(&part.name)?,
        algorithm: part.algorithm,
    })
}

fn certificate_ref(certificate: &[u8]) -> Option<KeyRef> {
    let identity = Identity::of_certificate(certificate).ok()?;
    Some(KeyRef::smime(&identity.key, certificate))
}

/// What a kind of key is called.
pub(super) fn kind_name(kind: u8) -> Option<&'static str> {
    my_mail_seal::pgp::kind_name(kind)
}

/// A passphrase that nobody has to know, for the credential store.
pub(super) fn chance() -> Result<Secret, Fault> {
    Ok(new_passphrase()?)
}

/// Finds out what a chosen file is, by what is in it.
pub(super) fn read_file(file: &Secret) -> Result<Vec<InFile>, Fault> {
    match KeyFile::read(file) {
        Ok(KeyFile::Smime) if certificate_ref(file).is_some() => Err(Fault::OnlyPublic),
        Ok(KeyFile::Smime) => Ok(vec![InFile::Smime(again(file))]),
        Ok(KeyFile::Pgp(keys)) => Ok(keys.into_iter().map(InFile::Pgp).collect()),
        Err(Refused::SomethingElse) if PublicKeys::read(file).is_ok() => Err(Fault::OnlyPublic),
        Err(Refused::TooLarge) => Err(Fault::TooLarge),
        Err(Refused::Unsupported) if file.starts_with(b"-----BEGIN CERTIFICATE") => {
            Err(Fault::OnlyPublic)
        }
        Err(Refused::Unsupported) => Err(Fault::Unusable(Vec::new())),
        Err(_) => Err(Fault::BadFile),
    }
}

/// The program `my-mail-seal`, installed with my-mail.
pub(crate) struct Helper(Seals);

impl Helper {
    pub(crate) fn installed() -> Self {
        Self(Seals::installed())
    }

    #[cfg(all(test, feature = "real-helper"))]
    pub(crate) fn at(program: &str) -> Self {
        Self(Seals::at(program))
    }
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::Unavailable(why) => Self::NotHere(why.to_string()),
            Error::TooLarge | Error::Cannot(Why::TooLarge) => Self::TooLarge,
            Error::Cannot(Why::Key) => Self::WrongPassphrase,
            Error::Cannot(Why::Easy(easy)) => Self::Easy(easy),
            Error::Cannot(Why::BadFile | Why::Damaged) => Self::BadFile,
            Error::Cannot(Why::NoKey) => Self::KeptElsewhere,
            Error::Cannot(Why::Unusable) => Self::Unusable(Vec::new()),
            error => {
                tracing::warn!(%error, "something could not be done with a key");
                Self::Broken
            }
        }
    }
}

/// A key of OpenPGP out of its row, with everything a change of it needs.
struct Row {
    secret: SecretKey,
    public: PublicKeys,
    missing: Vec<Subkey>,
}

impl Row {
    fn read(form: &KeyForm) -> Result<Self, Fault> {
        let mut secret = SecretKey::read(&form.sealed).map_err(|_| Fault::BadFile)?;
        let missing = form.parts.iter().filter(|part| part.is_missing);
        Ok(Self {
            secret: secret.pop().ok_or(Fault::BadFile)?,
            public: PublicKeys::read(&form.public).map_err(|_| Fault::BadFile)?,
            missing: missing.filter_map(subkey).collect(),
        })
    }

    fn with<'a>(&'a self, passphrase: &'a Secret) -> Stored<'a> {
        Stored {
            secret: &self.secret,
            public: &self.public,
            missing: &self.missing,
            passphrase,
        }
    }
}

fn facts_of_pgp(key: &PgpKey, missing: &[Subkey]) -> KeyFacts {
    let addresses = key.addresses.iter().filter_map(|one| key_address(one));
    KeyFacts {
        kind: KeyKind::OpenPgp,
        fingerprint: key.name.to_string(),
        names: key.names.clone(),
        addresses: addresses.collect(),
        issuer: None,
        made: key.made,
        until: key.ended,
        said: key.said,
        signs: key.signs,
        encrypts: key.encrypts,
        is_withdrawn: key.withdrawn.is_some(),
        can_be_renewed: key.withdrawn.is_none() && missing.iter().all(|one| one.name != key.name),
        missing: missing.iter().map(|one| one.algorithm).collect(),
    }
}

fn facts_of_certificate(certificate: &[u8], now: SystemTime) -> Result<KeyFacts, Fault> {
    let identity = Identity::of_certificate(certificate).map_err(|_| Fault::BadFile)?;
    let purposes = Purposes::of_certificate(certificate).map_err(|_| Fault::BadFile)?;
    let now = seconds(now);
    let is_good = purposes.for_mail() && (identity.from..=identity.until).contains(&now);
    let addresses = identity.addresses.iter().filter_map(|one| key_address(one));
    Ok(KeyFacts {
        kind: KeyKind::Smime,
        fingerprint: String::new(),
        addresses: addresses.collect(),
        issuer: Some(identity.issuer),
        names: vec![identity.name],
        made: identity.from,
        until: Some(identity.until),
        said: Some(identity.from),
        signs: is_good && purposes.signs(),
        encrypts: is_good && (purposes.wraps_keys() || purposes.agrees_on_keys()),
        is_withdrawn: false,
        can_be_renewed: false,
        missing: Vec::new(),
    })
}

pub(super) fn seconds(time: SystemTime) -> i64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
}

fn forged(made: &MadeKey) -> Result<Forged, Fault> {
    let part = |is_missing| {
        move |part: &Subkey| {
            Some(KeyPart {
                name: KeyName::new(part.name.bytes())?,
                algorithm: part.algorithm,
                is_missing,
            })
        }
    };
    let here = made.key.subkeys.iter().filter_map(part(false));
    let missing = made.missing.iter().filter_map(part(true));
    let name = KeyName::new(made.key.name.bytes()).ok_or(Fault::Broken)?;
    Ok(Forged {
        key: KeyRef::openpgp(name),
        form: KeyForm {
            sealed: made.secret.packets().to_vec(),
            public: made.public.all().concat(),
            above: Vec::new(),
            parts: here.chain(missing).collect(),
        },
        facts: facts_of_pgp(&made.key, &made.missing),
    })
}

fn locked(form: &KeyForm, passphrase: &Secret) -> Locked {
    Locked {
        key: form.sealed[..].into(),
        passphrase: again(passphrase),
    }
}

/// That the words for a backup are long enough. The helper refuses short ones too, in words that could mean anything.
fn check_words(words: &Secret) -> Result<(), Fault> {
    let text = std::str::from_utf8(words).unwrap_or_default();
    if text.chars().count() < BACKUP_WORDS {
        return Err(Fault::TooShort);
    }
    Ok(())
}

impl Workshop for Helper {
    async fn probe(&self) -> Result<(), Fault> {
        // It starts, is locked in, and has nothing to look at.
        self.0
            .look_at(&PublicKeys::default(), SystemTime::now())
            .await?;
        Ok(())
    }

    async fn make(
        &self,
        name: &str,
        address: &str,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Forged, Fault> {
        let until = usual_end(now);
        let made = self.0.make_pgp(name, address, passphrase, until, now).await;
        forged(&made?)
    }

    async fn take(
        &self,
        item: &InFile,
        words: &Secret,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Taken, Fault> {
        match item {
            InFile::Pgp(key) => {
                let made = match self.0.take_pgp(key, words, passphrase, now).await {
                    Err(Error::Cannot(Why::Unusable)) => {
                        return Err(Fault::Unusable(key.kinds()));
                    }
                    made => made?,
                };
                let parts = made.left_out.iter();
                Ok(Taken {
                    keys: vec![forged(&made)?],
                    left_out: parts.map(|part| LeftOut::Part(part.algorithm)).collect(),
                })
            }
            InFile::Smime(file) => {
                let taken = match self.0.take_smime(file, words, passphrase).await {
                    Err(Error::Cannot(Why::NoKey)) => return Err(Fault::OnlyPublic),
                    taken => taken?,
                };
                let mut keys = Vec::new();
                for one in taken.keys {
                    keys.push(Forged {
                        key: certificate_ref(&one.certificate).ok_or(Fault::BadFile)?,
                        facts: facts_of_certificate(&one.certificate, now)?,
                        form: KeyForm {
                            sealed: one.key.to_vec(),
                            public: one.certificate,
                            above: one.above,
                            parts: Vec::new(),
                        },
                    });
                }
                let left_out = taken.left_out.into_iter().map(|one| match one {
                    NotTaken::NoCertificate => LeftOut::NoCertificate,
                    NotTaken::Kind(kind) => LeftOut::Kind(kind),
                    NotTaken::Damaged => LeftOut::Damaged,
                });
                Ok(Taken {
                    keys,
                    left_out: left_out.collect(),
                })
            }
        }
    }

    async fn look(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        now: SystemTime,
    ) -> Result<KeyFacts, Fault> {
        if kind == KeyKind::Smime {
            return facts_of_certificate(&form.public, now);
        }
        let public = PublicKeys::read(&form.public).map_err(|_| Fault::BadFile)?;
        let looked = self.0.look_at(&public, now).await?.into_iter().next();
        let key = looked.flatten().ok_or(Fault::BadFile)?;
        let missing = form.parts.iter().filter(|part| part.is_missing);
        let missing: Vec<_> = missing.filter_map(subkey).collect();
        let facts = facts_of_pgp(&key, &missing);
        // Which part is for what shows only when it is opened. Until then nothing is promised of a key that isn't whole.
        let is_whole = missing.is_empty();
        Ok(KeyFacts {
            signs: facts.signs && is_whole,
            encrypts: facts.encrypts && is_whole,
            ..facts
        })
    }

    async fn open(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<KeyFacts, Fault> {
        let own = locked(form, passphrase);
        if kind == KeyKind::Smime {
            self.0.try_smime(own, &form.public).await?;
            return facts_of_certificate(&form.public, now);
        }
        let looked = self.0.look_at_own(own, now).await?;
        Ok(facts_of_pgp(&looked.key, &looked.missing))
    }

    async fn relock(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        new: &Secret,
        now: SystemTime,
    ) -> Result<KeyForm, Fault> {
        if kind == KeyKind::Smime {
            let own = locked(form, passphrase);
            let sealed = self.0.lock_smime(own, &form.public, new).await?.to_vec();
            return Ok(KeyForm {
                sealed,
                ..form.clone()
            });
        }
        let row = Row::read(form)?;
        let made = self.0.lock_pgp(row.with(passphrase), new, now).await?;
        Ok(forged(&made)?.form)
    }

    async fn renew(
        &self,
        form: &KeyForm,
        passphrase: &Secret,
        now: SystemTime,
    ) -> Result<Forged, Fault> {
        let row = Row::read(form)?;
        let own = row.with(passphrase);
        forged(&self.0.renew_pgp(own, usual_end(now), now).await?)
    }

    async fn back_up(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        passphrase: &Secret,
        words: &Secret,
        now: SystemTime,
    ) -> Result<Vec<u8>, Fault> {
        check_words(words)?;
        if kind == KeyKind::Smime {
            let (own, above) = (locked(form, passphrase), form.above.clone());
            let file = self.0.back_up_smime(own, &form.public, above, words);
            return Ok(file.await?);
        }
        let row = Row::read(form)?;
        Ok(self.0.back_up_pgp(row.with(passphrase), words, now).await?)
    }

    async fn check_backup(
        &self,
        kind: KeyKind,
        form: &KeyForm,
        file: &[u8],
        words: &Secret,
        now: SystemTime,
    ) -> Result<(), Fault> {
        if kind == KeyKind::Smime {
            let checked = self.0.check_backup_smime(file, words, &form.public);
            return Ok(checked.await?);
        }
        let row = Row::read(form)?;
        // It is compared with the public half; the passphrase in here isn't the one it is opened with.
        let own = row.with(words);
        Ok(self.0.check_backup_pgp(file, words, own, now).await?)
    }
}
