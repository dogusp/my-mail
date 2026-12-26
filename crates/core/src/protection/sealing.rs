//! Encrypting and signing what is written here (`docs/DESIGN.md` §3.40).
//!
//! - **What a mail could be protected with** ([`Protects::standing`]) is told while it is written: whether the account has a key, and who of
//!   the people has one. It is asked anew when the mail is made ([`Protects::prepare`]): a key may be withdrawn, removed or over by then, and
//!   **whoever fell out stops the mail**.
//! - **Drafts** are encrypted for their writer alone ([`Protects::close`], [`Protects::open`]), unsigned. So is the message that one is at its
//!   server ([`Protects::draft`]).
//! - **Our key's passphrase** stays here while a protected mail is written or waits to be made, also when it was given for one use, and is
//!   wiped with the last of them ([`Protects::needed`]).
//! - Everything is computed by the helper program, which opens what it made with our own key before it is believed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_auth::Ask;
use my_mail_cms_envelope::{Cipher, Digest, Envelope, Owner};
use my_mail_confine::Secret;
use my_mail_mime::{
    Autocrypt, Cover, CoverOptions, FileContent, Hash, Outgoing, Protected, Readers,
    SubjectOutside, WriteError,
};
use my_mail_model::Timestamp;
use my_mail_seal::pgp::{Message, Pick, PublicKeys};
use my_mail_seal::protocol::{Locked, SmimeReader, Why};
use my_mail_seal::{Error, OwnPgp, OwnSmime, Signers};
use my_mail_store::{KeyKind, KeyRef, OwnKey, OwnKeyId, Protection, StoreError};

use super::open::Coming;
use crate::accounts::ports::Vault;
use crate::keys::choose::{Chosen, Ours, Person, choose};
use crate::keys::{
    For, Helper, KeyOver, Keys, Listed, NoPassphrase, NotDone, PeopleMemory, key_address, subkey,
};

/// Whom a mail goes to.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Wish {
    /// The address it is from.
    pub(crate) account: String,
    /// Everybody who gets it, in the order they stand there.
    pub(crate) people: Vec<String>,
    /// How the message was encrypted that it answers.
    pub(crate) answers: Option<KeyKind>,
}

/// The account's own key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OwnState {
    /// It has none, so nothing about encryption is offered.
    None,
    /// It has one that can be used. `waits` says why it can't be opened now.
    Ready {
        key: OwnKeyId,
        waits: Option<NoPassphrase>,
    },
    /// It is over.
    Over { over: KeyOver, is_certificate: bool },
    /// It is here and nothing can be done with it: damaged, or without the part that is needed.
    Broken,
}

/// Whether everybody can read it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    /// Everybody has a key.
    Everybody {
        way: KeyKind,
        /// Those with a new key that nobody compared, each with the new key's name.
        ask_first: Vec<(String, String)>,
    },
    /// These have none.
    Missing(Vec<String>),
    /// Some have only certificates, others only keys. With an empty side it is the account that has the other.
    NoCommonWay {
        certificate: Vec<String>,
        key: Vec<String>,
    },
    /// Nobody can be told: there is nobody yet, or no key of our own.
    Nobody,
}

/// What a mail could be protected with now.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Standing {
    pub(crate) own: OwnState,
    pub(crate) reading: Reading,
    /// Whether everybody is marked "Always encrypt".
    pub(crate) always: bool,
}

/// It can't be found out what a mail could be protected with. **That never means that it goes readable**: people are marked "Always
/// encrypt" whether or not something else works.
#[derive(Debug)]
pub(crate) struct Unsure {
    pub(crate) why: NotProtected,
    /// Whether everybody is marked so, as far as that is known: when it can't be read, they count as marked.
    pub(crate) always: bool,
}

/// What a mail is made with.
pub(crate) struct Ready {
    pub(crate) protection: Protection,
    pub(crate) way: KeyKind,
    own: Option<(OwnKey, my_mail_store::KeyForm)>,
    /// The key of each address.
    readers: HashMap<String, Vec<u8>>,
    autocrypt: Option<Autocrypt>,
}

#[cfg(test)]
impl Ready {
    /// Made up for a test, without any key in it.
    pub(crate) fn made_up(protection: Protection, way: KeyKind) -> Self {
        Self {
            protection,
            way,
            own: None,
            readers: HashMap::new(),
            autocrypt: None,
        }
    }
}

/// Why something was not protected. **Then nothing leaves**, and nothing is written readable in its place.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NotProtected {
    /// The account has no key any more.
    #[error("the account has no key")]
    NoKeyOfOurs,
    /// The account's key ended or was withdrawn.
    #[error("the account's key is over")]
    Over { over: KeyOver, is_certificate: bool },
    /// It is damaged.
    #[error("the account's key can't be used")]
    Broken,
    /// Somebody has no key that can be used.
    #[error("{} people have no key", .0.len())]
    Missing(Vec<String>),
    /// Some have only certificates and others only keys.
    #[error("there is no way that everybody can read")]
    NoCommonWay,
    /// A compared key was replaced, and the user did not agree to the new one.
    #[error("{} people have a key nobody compared", .0.len())]
    AskFirst(Vec<String>),
    /// This key of ours is locked. An account may have two: the user is asked for the passphrase of this one.
    #[error("our key can't be opened: {1}")]
    Locked(OwnKeyId, NoPassphrase),
    /// Encryption doesn't work on this computer.
    #[error("encryption doesn't work here")]
    NotHere,
    #[error("it is too large to be encrypted")]
    TooLarge,
    /// What is stored can't be opened with any key that is here.
    #[error("the encrypted draft can't be opened")]
    Unreadable,
    /// The helper broke, or the store did. It may work later.
    #[error("the helper or the store failed")]
    Passing,
    /// What was to be protected could not be written.
    #[error(transparent)]
    Write(#[from] WriteError),
}

impl From<StoreError> for NotProtected {
    fn from(error: StoreError) -> Self {
        tracing::warn!(%error, "the keys can't be read");
        Self::Passing
    }
}

impl From<NotDone> for NotProtected {
    fn from(error: NotDone) -> Self {
        tracing::warn!(%error, "what is known of keys can't be used now");
        Self::Passing
    }
}

/// What only we can open.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OwnSealed {
    pub(crate) bytes: Vec<u8>,
    /// With which of our keys.
    pub(crate) key: OwnKeyId,
}

/// Protects what is written. One for the whole core.
pub(crate) trait Protects: Send + Sync {
    /// What a mail could be protected with.
    fn standing(&self, wish: Wish) -> Coming<'_, Result<Standing, Unsure>>;

    /// Has a key opened: with the passphrase the user gave, or by asking the system for its credential store.
    fn unlock(
        &self,
        key: OwnKeyId,
        words: Option<(Secret, bool)>,
    ) -> Coming<'_, Result<(), NotProtected>>;

    /// Marks these people as "Always encrypt", or no longer.
    fn always(&self, people: Vec<String>, is_on: bool) -> Coming<'_, Result<(), NotProtected>>;

    /// Which of these addresses are marked so, as they are written here. **An error is not a no**: nobody knows it then.
    fn marked(&self, people: Vec<String>) -> Coming<'_, Result<Vec<String>, NotProtected>>;

    /// Whether the passphrases that were used are still needed. `false` wipes them.
    fn needed(&self, is_so: bool);

    /// Encrypts for the account alone: a draft, or a file of one.
    fn close(
        &self,
        account: String,
        content: Vec<u8>,
    ) -> Coming<'_, Result<OwnSealed, NotProtected>>;

    /// Which key [`Self::close`] would use now. It needn't be open for that.
    fn closes_with(&self, account: String) -> Coming<'_, Result<OwnKeyId, NotProtected>>;

    /// Makes the message that a draft is at its server, for the account alone. Nobody signs it: it isn't sent. Its subject stands only
    /// inside. `mark` is the header it is known by, and `note` what is told to whoever writes on.
    fn draft(
        &self,
        account: String,
        message: Outgoing,
        mark: [u8; 16],
        note: Vec<u8>,
    ) -> Coming<'_, Result<Vec<u8>, NotProtected>>;

    /// Opens what [`Self::close`] made, or what is encrypted in a message of [`Self::draft`].
    fn open(&self, sealed: Vec<u8>) -> Coming<'_, Result<Vec<u8>, NotProtected>>;

    /// Finds everything a mail is made with, anew. `accepted` are the names of the keys the user agreed to though nobody compared them.
    fn prepare(
        &self,
        wish: Wish,
        protection: Protection,
        accepted: Vec<String>,
    ) -> Coming<'_, Result<Ready, NotProtected>>;

    /// Makes the message, whole, for `readers`, and ourselves.
    fn protect<'a>(
        &'a self,
        ready: &'a Ready,
        message: Outgoing,
        cover: Readers,
        readers: Vec<String>,
    ) -> Coming<'a, Result<Vec<u8>, NotProtected>>;
}

/// In the place of the real one when the file of the keys can't be opened: nothing is protected, and nobody knows who is marked "Always
/// encrypt". So a mail stops until the user says that it goes without encryption.
pub(crate) struct WithoutKeys;

fn not_here<'a, T: Send + 'a>() -> Coming<'a, Result<T, NotProtected>> {
    Box::pin(std::future::ready(Err(NotProtected::NotHere)))
}

impl Protects for WithoutKeys {
    fn standing(&self, wish: Wish) -> Coming<'_, Result<Standing, Unsure>> {
        Box::pin(std::future::ready(Err(Unsure {
            why: NotProtected::NotHere,
            always: !wish.people.is_empty(),
        })))
    }

    fn unlock(
        &self,
        _: OwnKeyId,
        _: Option<(Secret, bool)>,
    ) -> Coming<'_, Result<(), NotProtected>> {
        not_here()
    }

    fn always(&self, _: Vec<String>, _: bool) -> Coming<'_, Result<(), NotProtected>> {
        not_here()
    }

    fn marked(&self, _: Vec<String>) -> Coming<'_, Result<Vec<String>, NotProtected>> {
        not_here()
    }

    fn needed(&self, _: bool) {}

    fn close(&self, _: String, _: Vec<u8>) -> Coming<'_, Result<OwnSealed, NotProtected>> {
        not_here()
    }

    fn closes_with(&self, _: String) -> Coming<'_, Result<OwnKeyId, NotProtected>> {
        not_here()
    }

    fn draft(
        &self,
        _: String,
        _: Outgoing,
        _: [u8; 16],
        _: Vec<u8>,
    ) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        not_here()
    }

    fn open(&self, _: Vec<u8>) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        not_here()
    }

    fn prepare(
        &self,
        _: Wish,
        _: Protection,
        _: Vec<String>,
    ) -> Coming<'_, Result<Ready, NotProtected>> {
        not_here()
    }

    fn protect<'a>(
        &'a self,
        _: &'a Ready,
        _: Outgoing,
        _: Readers,
        _: Vec<String>,
    ) -> Coming<'a, Result<Vec<u8>, NotProtected>> {
        not_here()
    }
}

/// The own keys as they were listed at one moment.
type KnownOwn = (u64, i64, Arc<Vec<Listed>>);

/// The real one.
pub(crate) struct Protecting<V> {
    keys: Keys<V, Helper>,
    people: PeopleMemory,
    /// Listing them asks the helper about each.
    own: Mutex<Option<KnownOwn>>,
    held: Mutex<HashMap<OwnKeyId, Secret>>,
}

const DAY: i64 = 24 * 60 * 60;

fn again(secret: &Secret) -> Secret {
    secret[..].into()
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every change is one call, so a panic leaves it whole.
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a key is remembered as one the user agreed to.
#[must_use]
pub fn key_name(key: &KeyRef) -> String {
    use std::fmt::Write as _;

    let bytes = key.name().as_bytes().iter().chain(key.certificate());
    bytes.fold(String::new(), |mut name, byte| {
        // A text takes whatever is written to it.
        let _ = write!(name, "{byte:02x}");
        name
    })
}

/// Why the helper did not do it with this key of ours.
fn failed(key: OwnKeyId, error: &Error) -> NotProtected {
    tracing::warn!(%error, "something could not be encrypted or signed");
    match error {
        Error::Unavailable(_) => NotProtected::NotHere,
        Error::TooLarge | Error::Cannot(Why::TooLarge) => NotProtected::TooLarge,
        Error::Cannot(Why::Key) => NotProtected::Locked(key, NoPassphrase::Ask),
        Error::Cannot(Why::NoKey | Why::Unusable) => NotProtected::Broken,
        _ => NotProtected::Passing,
    }
}

impl<V: Vault> Protecting<V> {
    pub(crate) fn new(keys: Keys<V, Helper>) -> Self {
        Self {
            keys,
            people: PeopleMemory::default(),
            own: Mutex::default(),
            held: Mutex::default(),
        }
    }

    async fn listed(&self) -> Result<Arc<Vec<Listed>>, NotProtected> {
        let number = *self.keys.store.written().borrow();
        let day = seconds() / DAY;
        let known = locked(&self.own).clone();
        if let Some((_, _, all)) = known.filter(|known| (known.0, known.1) == (number, day)) {
            return Ok(all);
        }
        let all = Arc::new(self.keys.list().await?);
        // One whose facts could not be found out is looked at again.
        if all
            .iter()
            .all(|one| one.facts.is_some() || one.own.is_damaged)
        {
            *locked(&self.own) = Some((number, day, Arc::clone(&all)));
        }
        Ok(all)
    }

    /// The keys mail from this address is written with, in their order, usable ones and others.
    async fn ours(&self, account: &str) -> Result<Vec<Listed>, NotProtected> {
        let Some(address) = key_address(account) else {
            return Ok(Vec::new());
        };
        let all = self.listed().await?;
        let is_for = |one: &&Listed| {
            let mut addresses = one.own.addresses.iter();
            addresses.any(|(its, is_written_with)| *is_written_with && *its == address)
        };
        Ok(all.iter().filter(is_for).cloned().collect())
    }

    /// The passphrase of a key, which stays here while it is needed.
    async fn words(&self, key: &OwnKey, ask: Ask) -> Result<Secret, NoPassphrase> {
        if key.entry.is_none()
            && let Some(held) = locked(&self.held).get(&key.id)
        {
            return Ok(again(held));
        }
        let words = self.keys.smith.passphrase(key.id, key.entry, ask).await?;
        if key.entry.is_none() {
            locked(&self.held).insert(key.id, again(&words));
        }
        Ok(words)
    }

    /// Whether it could be opened now. It uses nothing up.
    async fn waits(&self, key: &OwnKey) -> Option<NoPassphrase> {
        self.words(key, Ask::Nobody).await.err()
    }

    /// A wrong passphrase is of no use any more.
    fn heard(&self, key: OwnKeyId, error: &Error) -> NotProtected {
        if matches!(error, Error::Cannot(Why::Key)) {
            locked(&self.held).remove(&key);
        }
        failed(key, error)
    }

    async fn form(&self, key: OwnKeyId) -> Result<my_mail_store::KeyForm, NotProtected> {
        Ok(self.keys.store.own_key(key).await?.form)
    }

    async fn people_of(&self, wish: &Wish) -> Result<Vec<Person>, NotProtected> {
        let mut addresses = Vec::new();
        for one in &wish.people {
            // One that no key can be for has none.
            addresses.extend(key_address(one));
        }
        Ok(self.keys.for_people(&self.people, addresses).await?)
    }

    /// Whether everybody is marked "Always encrypt". With or without a key of our own: it is the user's word.
    async fn are_marked(&self, wish: &Wish) -> Result<bool, NotProtected> {
        let addresses = wish.people.iter().map(|one| key_address(one));
        // One that no key can be for can't be marked.
        let addresses: Option<Vec<_>> = addresses.collect();
        let Some(addresses) = addresses.filter(|all| !all.is_empty()) else {
            return Ok(false);
        };
        let marked = self.keys.store.always_encrypted(addresses.clone()).await?;
        Ok(addresses.iter().all(|one| marked.contains(one)))
    }

    /// Our own key, and who can read it.
    async fn look(&self, wish: &Wish) -> Result<(OwnState, Reading), NotProtected> {
        let ours = self.ours(&wish.account).await?;
        let (usable, state) = stand(&ours);
        let mut own = state;
        let mut reading = Reading::Nobody;
        if !usable.is_empty() && !wish.people.is_empty() {
            reading = self.read_by(wish, &usable).await?.0;
        }
        if let Some(key) = key_for(&usable, way_of(&reading)) {
            own = OwnState::Ready {
                key: key.id,
                waits: self.waits(key).await,
            };
        }
        Ok((own, reading))
    }

    /// Who can read it, and with which keys.
    async fn read_by(
        &self,
        wish: &Wish,
        usable: &[OwnKey],
    ) -> Result<(Reading, Vec<(my_mail_store::KeyAddress, KeyRef)>), NotProtected> {
        let people = self.people_of(wish).await?;
        let ways: Vec<_> = usable.iter().map(|one| one.key.kind()).collect();
        let ours = Ours {
            ways: &ways,
            answers: wish.answers,
        };
        let without: Vec<_> = wish
            .people
            .iter()
            .filter(|one| key_address(one).is_none())
            .cloned()
            .collect();
        let named = |all: &[my_mail_store::KeyAddress]| -> Vec<String> {
            let is_it = |one: &&String| key_address(one).is_some_and(|its| all.contains(&its));
            wish.people.iter().filter(is_it).cloned().collect()
        };
        let mut found = Vec::new();
        let reading = match choose(&people, ours) {
            Chosen::NoKeyOfOurs => Reading::Nobody,
            Chosen::Missing { way, people: who } => {
                let other = match way {
                    KeyKind::Smime => KeyKind::OpenPgp,
                    KeyKind::OpenPgp => KeyKind::Smime,
                };
                // Whoever has a key of the other kind isn't without one: it is we who can't use it.
                let has_other = |address: &my_mail_store::KeyAddress| {
                    let mut one = people.iter().filter(|one| one.address == *address);
                    one.any(|one| one.pick(other).is_some())
                };
                if without.is_empty() && who.iter().all(has_other) {
                    let who = named(&who);
                    match other {
                        KeyKind::Smime => Reading::NoCommonWay {
                            certificate: who,
                            key: Vec::new(),
                        },
                        KeyKind::OpenPgp => Reading::NoCommonWay {
                            certificate: Vec::new(),
                            key: who,
                        },
                    }
                } else {
                    let mut all = named(&who);
                    all.extend(without);
                    Reading::Missing(all)
                }
            }
            _ if !without.is_empty() => Reading::Missing(without),
            Chosen::NoCommonWay { certificate, key } => Reading::NoCommonWay {
                certificate: named(&certificate),
                key: named(&key),
            },
            Chosen::Everybody {
                way,
                keys,
                ask_first,
            } => {
                let new = |one: &my_mail_store::KeyAddress| {
                    let key = keys.iter().find(|(its, _)| its == one)?;
                    let who = named(std::slice::from_ref(one)).into_iter().next()?;
                    Some((who, key_name(&key.1)))
                };
                let ask_first = ask_first.iter().filter_map(new).collect();
                found = keys;
                Reading::Everybody { way, ask_first }
            }
        };
        Ok((reading, found))
    }

    async fn get_ready(
        &self,
        wish: Wish,
        protection: Protection,
        accepted: Vec<String>,
    ) -> Result<Ready, NotProtected> {
        let ours = self.ours(&wish.account).await?;
        let (usable, state) = stand(&ours);
        match state {
            OwnState::None => return Err(NotProtected::NoKeyOfOurs),
            OwnState::Over {
                over,
                is_certificate,
            } => {
                return Err(NotProtected::Over {
                    over,
                    is_certificate,
                });
            }
            OwnState::Broken => return Err(NotProtected::Broken),
            OwnState::Ready { .. } => {}
        }
        let mut readers = HashMap::new();
        let mut way = wish.answers;
        if protection == Protection::Encrypted {
            let (reading, keys) = self.read_by(&wish, &usable).await?;
            match reading {
                Reading::Everybody {
                    way: its,
                    ask_first,
                } => {
                    let not_agreed = ask_first
                        .into_iter()
                        .filter(|(_, key)| !accepted.contains(key));
                    let not_agreed: Vec<_> = not_agreed.map(|(who, _)| who).collect();
                    if !not_agreed.is_empty() {
                        return Err(NotProtected::AskFirst(not_agreed));
                    }
                    way = Some(its);
                }
                Reading::Missing(who) => return Err(NotProtected::Missing(who)),
                Reading::NoCommonWay { .. } => return Err(NotProtected::NoCommonWay),
                Reading::Nobody => return Err(NotProtected::Missing(Vec::new())),
            }
            for (address, key) in keys {
                let found = self.keys.store.peer_key(key.clone()).await?;
                // Nobody pushes out by sending mail what the user writes with.
                let used = self.keys.store.peer_key_used(key, Timestamp::now());
                if let Err(error) = used.await {
                    tracing::warn!(%error, "it could not be noted that a key was used");
                }
                let who = address.as_str().to_owned();
                match found {
                    Some(key) => readers.insert(who, key.public),
                    // It was removed a moment ago.
                    None => return Err(NotProtected::Missing(vec![who])),
                };
            }
        }
        let own = key_for(&usable, way)
            .ok_or(NotProtected::NoKeyOfOurs)?
            .clone();
        // Said before any work is done.
        self.words(&own, Ask::Nobody)
            .await
            .map_err(|why| NotProtected::Locked(own.id, why))?;
        let form = self.form(own.id).await?;
        let way = own.key.kind();
        Ok(Ready {
            protection,
            way,
            autocrypt: (way == KeyKind::OpenPgp && own.choices.goes_along)
                .then(|| autocrypt(&wish.account, &form.public))
                .flatten(),
            own: Some((own, form)),
            readers,
        })
    }

    /// Our key with its passphrase, for one step of the helper.
    async fn ours_locked(
        &self,
        own: &OwnKey,
        form: &my_mail_store::KeyForm,
    ) -> Result<Locked, NotProtected> {
        let words = self.words(own, Ask::Nobody).await;
        Ok(Locked {
            key: form.sealed.clone().into(),
            passphrase: words.map_err(|why| NotProtected::Locked(own.id, why))?,
        })
    }

    async fn close_for(
        &self,
        helper: &Helper,
        (own, form): (&OwnKey, &my_mail_store::KeyForm),
        content: &[u8],
        signed_and_others: (bool, &[&[u8]]),
        cipher: Cipher,
    ) -> Result<Vec<u8>, NotProtected> {
        let seals = helper.seals();
        let now = SystemTime::now();
        let (is_signed, others) = signed_and_others;
        let back = self.ours_locked(own, form).await?;
        let made = match own.key.kind() {
            KeyKind::Smime => {
                let mut all = vec![form.public.clone()];
                for one in others {
                    if !all.iter().any(|known| known == one) {
                        all.push(one.to_vec());
                    }
                }
                let readers = all.into_iter().map(|certificate| SmimeReader {
                    certificate,
                    oaep: false,
                });
                let back = OwnSmime {
                    own: back,
                    certificate: form.public.clone(),
                };
                seals
                    .seal_smime(content, readers.collect(), cipher, back, now)
                    .await
            }
            KeyKind::OpenPgp => {
                let mut all = vec![read_public(&form.public)?];
                for one in others {
                    all.push(read_public(one)?);
                }
                let parts = form.parts.iter().filter(|part| !part.is_missing);
                let back = OwnPgp {
                    own: back,
                    parts: parts.filter_map(subkey).collect(),
                };
                let signing = if is_signed {
                    Some(self.ours_locked(own, form).await?)
                } else {
                    None
                };
                let readers = PublicKeys::together(&all);
                seals.seal_pgp(content, signing, &readers, back, now).await
            }
        };
        made.map_err(|error| match error {
            Error::Cannot(Why::Reader { at, why }) => {
                tracing::warn!(at, ?why, "a key can't be encrypted for");
                NotProtected::Missing(Vec::new())
            }
            error => self.heard(own.id, &error),
        })
    }

    /// The key drafts of this account are encrypted with.
    async fn for_drafts(&self, account: &str) -> Result<OwnKey, NotProtected> {
        let mut ours = self.ours(account).await?;
        // One that is about to be removed would take them with it.
        ours.retain(|one| !self.keys.is_going(one.own.id));
        // A draft stays closed with a key that is over: it is for oneself, and opens as before.
        let is_whole = |one: &&Listed| {
            !one.own.is_damaged && one.facts.as_ref().is_some_and(|facts| facts.encrypts)
        };
        let own = ours.iter().find(is_whole);
        own.map(|one| one.own.clone()).ok_or_else(|| {
            if ours.is_empty() {
                NotProtected::NoKeyOfOurs
            } else {
                stand(&ours).1.into()
            }
        })
    }

    async fn close_own(
        &self,
        account: String,
        content: Vec<u8>,
    ) -> Result<OwnSealed, NotProtected> {
        let own = &self.for_drafts(&account).await?;
        let form = self.form(own.id).await?;
        let bench = self.keys.smith.bench(For::Eyes).await;
        let made = self.close_for(
            &bench,
            (own, &form),
            &content,
            (false, &[]),
            Cipher::Aes256Gcm,
        );
        Ok(OwnSealed {
            bytes: made.await?,
            key: own.id,
        })
    }

    async fn draft_own(
        &self,
        account: String,
        message: Outgoing,
        mark: [u8; 16],
        note: Vec<u8>,
    ) -> Result<Vec<u8>, NotProtected> {
        let own = &self.for_drafts(&account).await?;
        let form = self.form(own.id).await?;
        let options = CoverOptions {
            cover: Cover::Encrypted {
                // Nobody else reads it, so no program has to be able to show it.
                subject: SubjectOutside::Hidden,
                readers: Readers::OwnDraft {
                    mark: Some(mark),
                    note: Some(note),
                },
            },
            is_international: message.needs_international_server(),
            autocrypt: None,
        };
        let (entity, message) = write(Arc::new(message), options.clone(), |covered, out| {
            covered.write_payload(out)
        })
        .await?;
        let bench = self.keys.smith.bench(For::Later).await;
        let made = self.close_for(
            &bench,
            (own, &form),
            &entity,
            (false, &[]),
            Cipher::Aes256Gcm,
        );
        let data = FileContent::Bytes(made.await?);
        drop(bench);
        let body = match own.key.kind() {
            KeyKind::OpenPgp => Protected::PgpEncrypted { data },
            KeyKind::Smime => Protected::SmimeEncrypted {
                data,
                is_authenticated: true,
            },
        };
        let (made, _) = write(message, options, move |covered, out| {
            covered.write(&body, out)
        })
        .await?;
        Ok(made)
    }

    async fn open_own(&self, sealed: Vec<u8>) -> Result<Vec<u8>, NotProtected> {
        let all = self.keys.store.own_keys().await?;
        let all = all.iter().filter(|one| !one.is_damaged);
        let bench = self.keys.smith.bench(For::Eyes).await;
        let seals = bench.seals();
        if let Ok(message) = Message::read(&sealed) {
            for own in all.filter(|one| one.key.kind() == KeyKind::OpenPgp) {
                let form = self.form(own.id).await?;
                let here = form.parts.iter().filter(|part| !part.is_missing);
                let parts: Vec<_> = here.filter_map(subkey).collect();
                let Ok(Pick::Ours { key, header }) = message.pick(&parts) else {
                    continue;
                };
                let Some(part) = parts.get(key).map(|part| part.name) else {
                    continue;
                };
                let ours = self.ours_locked(own, &form).await?;
                let signers = Signers {
                    keys: read_public(&form.public)?,
                    readers: Vec::new(),
                };
                let now = SystemTime::now();
                let opened = seals
                    .open_pgp(&message, header, ours, part, &signers, now)
                    .await;
                return match opened {
                    Ok(opened) => Ok(opened.content),
                    Err(error) => Err(self.not_opened(own.id, &error)),
                };
            }
            return Err(NotProtected::Unreadable);
        }
        let envelope = Envelope::read(&sealed).map_err(|_| NotProtected::Unreadable)?;
        for own in all.filter(|one| one.key.kind() == KeyKind::Smime) {
            let form = self.form(own.id).await?;
            let Ok(owner) = Owner::of_certificate(&form.public) else {
                continue;
            };
            let Ok(Some(header)) = envelope.for_owner(&owner) else {
                continue;
            };
            let ours = self.ours_locked(own, &form).await?;
            let opened = seals.open_smime(&envelope, header, ours).await;
            return opened.map_err(|error| self.not_opened(own.id, &error));
        }
        Err(NotProtected::Unreadable)
    }

    fn not_opened(&self, key: OwnKeyId, error: &Error) -> NotProtected {
        match error {
            Error::Failed(_) => NotProtected::Unreadable,
            error => self.heard(key, error),
        }
    }

    async fn make(
        &self,
        ready: &Ready,
        message: Outgoing,
        cover: Readers,
        readers: Vec<String>,
    ) -> Result<Vec<u8>, NotProtected> {
        let (own, form) = ready.own.as_ref().ok_or(NotProtected::NoKeyOfOurs)?;
        let is_encrypted = match ready.protection {
            Protection::Encrypted => true,
            Protection::Signed => false,
            // Nobody asks for that here, and nothing readable is made in place of what is protected.
            Protection::None => return Err(NotProtected::Passing),
        };
        let mut theirs = Vec::new();
        if is_encrypted {
            for one in &readers {
                let address = key_address(one);
                let key = address.and_then(|address| ready.readers.get(address.as_str()));
                theirs.push(&key.ok_or_else(|| NotProtected::Missing(vec![one.clone()]))?[..]);
            }
        }
        let options = CoverOptions {
            cover: if is_encrypted {
                Cover::Encrypted {
                    subject: match ready.way {
                        KeyKind::OpenPgp => SubjectOutside::Hidden,
                        KeyKind::Smime => SubjectOutside::Readable,
                    },
                    readers: cover,
                }
            } else {
                Cover::Signed {
                    with_bcc: matches!(cover, Readers::OwnDraft { .. }),
                }
            },
            is_international: message.needs_international_server(),
            autocrypt: ready.autocrypt.clone(),
        };
        let message = Arc::new(message);
        let (entity, message) = write(message, options.clone(), |covered, out| {
            covered.write_payload(out)
        })
        .await?;
        let bench = self.keys.smith.bench(For::Later).await;
        let seals = bench.seals();
        let now = SystemTime::now();
        let body = match (ready.way, is_encrypted) {
            (KeyKind::OpenPgp, false) => {
                let ours = self.ours_locked(own, form).await?;
                let made = seals.sign_pgp(&entity, ours, now).await;
                let made = made.map_err(|error| self.heard(own.id, &error))?;
                Protected::PgpSigned {
                    entity: FileContent::Bytes(entity),
                    signature: String::from_utf8(made).map_err(|_| NotProtected::Passing)?,
                    // What our helper signs with, whichever kind the key is.
                    hash: Hash::Sha512,
                }
            }
            (KeyKind::OpenPgp, true) => {
                let made = self.close_for(
                    &bench,
                    (own, form),
                    &entity,
                    (true, &theirs),
                    Cipher::Aes256Cbc,
                );
                Protected::PgpEncrypted {
                    data: FileContent::Bytes(made.await?),
                }
            }
            (KeyKind::Smime, _) => {
                let ours = self.ours_locked(own, form).await?;
                let (certificate, above) = (form.public.clone(), form.above.clone());
                let made = seals.sign_smime(&entity, ours, certificate, above, Digest::Sha256);
                let signature = made.await.map_err(|error| self.heard(own.id, &error))?;
                let signed = Protected::SmimeSigned {
                    entity: FileContent::Bytes(entity),
                    signature,
                    hash: Hash::Sha256,
                };
                if is_encrypted {
                    let (whole, _) = write(
                        Arc::clone(&message),
                        options.clone(),
                        move |covered, out| covered.write_signed(&signed, out),
                    )
                    .await?;
                    // Every program that reads S/MIME reads this one; nobody said yet that he reads another.
                    let cipher = Cipher::Aes256Cbc;
                    let made =
                        self.close_for(&bench, (own, form), &whole, (false, &theirs), cipher);
                    Protected::SmimeEncrypted {
                        data: FileContent::Bytes(made.await?),
                        is_authenticated: false,
                    }
                } else {
                    signed
                }
            }
        };
        drop(bench);
        let (made, _) = write(message, options, move |covered, out| {
            covered.write(&body, out)
        })
        .await?;
        Ok(made)
    }
}

/// Writes one part of a message, on a thread that may block.
async fn write(
    message: Arc<Outgoing>,
    options: CoverOptions,
    what: impl FnOnce(&my_mail_mime::Covered<'_>, &mut dyn std::io::Write) -> Result<(), WriteError>
    + Send
    + 'static,
) -> Result<(Vec<u8>, Arc<Outgoing>), NotProtected> {
    let done = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        what(&message.covered(&options)?, &mut out)?;
        Ok::<_, WriteError>((out, message))
    });
    match done.await {
        Ok(done) => Ok(done?),
        Err(error) => {
            tracing::error!(%error, "writing a protected mail failed");
            Err(NotProtected::Passing)
        }
    }
}

fn read_public(key: &[u8]) -> Result<PublicKeys, NotProtected> {
    PublicKeys::read(key).map_err(|_| NotProtected::Broken)
}

/// The header with which others can answer encrypted. Without it if the key is too large for one.
fn autocrypt(account: &str, public: &[u8]) -> Option<Autocrypt> {
    let keys = PublicKeys::read(public).ok()?;
    let address = my_mail_seal::facts::Address::read(account)?;
    let data = STANDARD.encode(keys.only_for(&address).all().concat());
    // Each line is folded at a space.
    let lines: Vec<_> = data
        .as_bytes()
        .chunks(72)
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect();
    Autocrypt::new(&format!("addr={account}; keydata={}", lines.join(" ")))
}

fn seconds() -> i64 {
    Timestamp::now().unix_millis() / 1000
}

fn way_of(reading: &Reading) -> Option<KeyKind> {
    match reading {
        Reading::Everybody { way, .. } => Some(*way),
        _ => None,
    }
}

/// The first key of that way, or the first of all.
fn key_for(usable: &[OwnKey], way: Option<KeyKind>) -> Option<&OwnKey> {
    let of_way = usable.iter().find(|one| Some(one.key.kind()) == way);
    of_way.or_else(|| usable.first())
}

/// Those of the account's keys that can be used, and what is said if there are none.
fn stand(ours: &[Listed]) -> (Vec<OwnKey>, OwnState) {
    let now = seconds();
    let mut usable = Vec::new();
    let mut state = OwnState::None;
    for one in ours {
        let facts = one.facts.as_ref().filter(|_| !one.own.is_damaged);
        let Some(facts) = facts else {
            if state == OwnState::None {
                state = OwnState::Broken;
            }
            continue;
        };
        let is_certificate = one.own.key.kind() == KeyKind::Smime;
        let withdrawn = one.own.withdrawal.as_ref();
        let over = if facts.is_withdrawn || withdrawn.is_some() {
            Some(KeyOver::Withdrawn {
                when: withdrawn
                    .and_then(|known| known.since)
                    .map(|since| since.unix_millis() / 1000),
                is_retired: false,
                is_unchecked: false,
            })
        } else {
            let ended = facts.until.filter(|until| *until <= now);
            ended.map(KeyOver::Ended)
        };
        if let Some(over) = over {
            if usable.is_empty() {
                state = OwnState::Over {
                    over,
                    is_certificate,
                };
            }
        } else if facts.signs && facts.encrypts {
            if usable.is_empty() {
                state = OwnState::Ready {
                    key: one.own.id,
                    waits: None,
                };
            }
            usable.push(one.own.clone());
        } else if state == OwnState::None {
            state = OwnState::Broken;
        }
    }
    (usable, state)
}

impl From<OwnState> for NotProtected {
    /// Why nothing can be encrypted with it, for one that isn't usable.
    fn from(state: OwnState) -> Self {
        match state {
            OwnState::None => Self::NoKeyOfOurs,
            OwnState::Over {
                over,
                is_certificate,
            } => Self::Over {
                over,
                is_certificate,
            },
            OwnState::Ready { .. } | OwnState::Broken => Self::Broken,
        }
    }
}

impl<V: Vault> Protects for Protecting<V> {
    fn standing(&self, wish: Wish) -> Coming<'_, Result<Standing, Unsure>> {
        Box::pin(async move {
            // Whatever comes of the rest, this counts.
            let marked = self.are_marked(&wish).await;
            let found = self.look(&wish).await;
            match (found, marked) {
                (Ok((own, reading)), Ok(always)) => Ok(Standing {
                    own,
                    reading,
                    always,
                }),
                (Err(why), marked) => Err(Unsure {
                    why,
                    always: marked.unwrap_or(true),
                }),
                (Ok(_), Err(why)) => Err(Unsure { why, always: true }),
            }
        })
    }

    fn unlock(
        &self,
        key: OwnKeyId,
        words: Option<(Secret, bool)>,
    ) -> Coming<'_, Result<(), NotProtected>> {
        Box::pin(async move {
            let ask = if let Some((words, until_the_end)) = words {
                match self.keys.unlock(key, &words, until_the_end).await {
                    Ok(()) => {}
                    Err(error) if error.is_wrong_passphrase() => {
                        return Err(NotProtected::Locked(key, NoPassphrase::Ask));
                    }
                    Err(error) => return Err(error.into()),
                }
                // Taken over from the keys below: one that is for one use would stay there, and open the next message unasked.
                locked(&self.held).remove(&key);
                Ask::Nobody
            } else {
                Ask::User
            };
            let own = self.keys.store.own_keys().await?;
            let own = own.iter().find(|one| one.id == key);
            let own = own.ok_or(NotProtected::NoKeyOfOurs)?;
            let words = self.words(own, ask).await;
            words
                .map(drop)
                .map_err(|why| NotProtected::Locked(key, why))
        })
    }

    fn always(&self, people: Vec<String>, is_on: bool) -> Coming<'_, Result<(), NotProtected>> {
        Box::pin(async move {
            for one in people {
                self.keys.always(&one, is_on).await?;
            }
            Ok(())
        })
    }

    fn marked(&self, people: Vec<String>) -> Coming<'_, Result<Vec<String>, NotProtected>> {
        Box::pin(async move {
            // One that no key can be for can't be marked.
            let known = people
                .into_iter()
                .filter_map(|one| Some((key_address(&one)?, one)));
            let known: Vec<_> = known.collect();
            if known.is_empty() {
                return Ok(Vec::new());
            }
            let addresses = known.iter().map(|(address, _)| address.clone()).collect();
            let marked = self.keys.store.always_encrypted(addresses).await?;
            let is_marked = known.into_iter().filter(|(one, _)| marked.contains(one));
            Ok(is_marked.map(|(_, one)| one).collect())
        })
    }

    fn needed(&self, is_so: bool) {
        if !is_so {
            locked(&self.held).clear();
        }
    }

    fn close(
        &self,
        account: String,
        content: Vec<u8>,
    ) -> Coming<'_, Result<OwnSealed, NotProtected>> {
        Box::pin(self.close_own(account, content))
    }

    fn closes_with(&self, account: String) -> Coming<'_, Result<OwnKeyId, NotProtected>> {
        Box::pin(async move { Ok(self.for_drafts(&account).await?.id) })
    }

    fn draft(
        &self,
        account: String,
        message: Outgoing,
        mark: [u8; 16],
        note: Vec<u8>,
    ) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        Box::pin(self.draft_own(account, message, mark, note))
    }

    fn open(&self, sealed: Vec<u8>) -> Coming<'_, Result<Vec<u8>, NotProtected>> {
        Box::pin(self.open_own(sealed))
    }

    fn prepare(
        &self,
        wish: Wish,
        protection: Protection,
        accepted: Vec<String>,
    ) -> Coming<'_, Result<Ready, NotProtected>> {
        Box::pin(self.get_ready(wish, protection, accepted))
    }

    fn protect<'a>(
        &'a self,
        ready: &'a Ready,
        message: Outgoing,
        cover: Readers,
        readers: Vec<String>,
    ) -> Coming<'a, Result<Vec<u8>, NotProtected>> {
        Box::pin(self.make(ready, message, cover, readers))
    }
}
