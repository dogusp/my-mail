//! Our own keys: making, bringing in, backing up, renewing, removing, and what is left to do after a start.
//!
//! A private key is in the store and its passphrase in the credential store, and the two can't be written at once. The order is
//! that of `my_mail_store::keys::own`: the new form as *coming*, its passphrase, that read back, the key opened with it, and only
//! then it is the key. Whatever fails before takes the new form back, and what was the key goes on.
//!
//! One change at a time: two could each be made from the same form.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::SystemTime;

use my_mail_auth::Ask;
use my_mail_confine::Secret;
use my_mail_model::Timestamp;
use my_mail_seal::pgp::PublicKeys;
use my_mail_store::{
    AddedKey, AskPassphrase, FormId, KeyAddress, KeyForm, KeyKind, KeyStore, NewOwnKey,
    NewPassphrase, OwnKey, OwnKeyId, StoreError, StoredForm,
};
use tokio::sync::Mutex;

use super::backup::{self, NotWritten};
use super::entries::NoStore;
use super::locksmith::{For, Locksmith, NoPassphrase, chance, key_address, read_file, seconds};
use super::view::KeyTrouble;
use super::workshop::{Fault, Forged, InFile, KeyFacts, LeftOut, Workshop};
use crate::accounts::ports::Vault;

/// Whether a secret that is in `old` isn't in `new`: one of a part that is missing there, or that nothing in it speaks of.
fn loses(kind: KeyKind, old: &KeyForm, new: &KeyForm) -> bool {
    let missing = |form: &KeyForm| -> BTreeSet<_> {
        let parts = form.parts.iter().filter(|part| part.is_missing);
        parts.map(|part| part.name.clone()).collect()
    };
    if !missing(new).is_subset(&missing(old)) {
        return true;
    }
    let all = |form: &KeyForm| -> Option<BTreeSet<_>> {
        let parts = PublicKeys::read(&form.public).ok()?.parts().ok()?;
        Some(parts.into_iter().flatten().map(|part| part.name).collect())
    };
    kind == KeyKind::OpenPgp
        && match (all(old), all(new)) {
            (Some(old), Some(new)) => !old.is_subset(&new),
            // What can't be read is no reason to give a key away.
            _ => true,
        }
}

/// Why something with a key wasn't done. The key is then what it was before.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NotDone {
    #[error(transparent)]
    Fault(#[from] Fault),
    #[error(transparent)]
    Passphrase(#[from] NoPassphrase),
    /// The credential store didn't take the new passphrase.
    #[error("the new passphrase could not be saved: {0}")]
    NotSaved(NoStore),
    /// The user is to be asked for passphrases, and gave none.
    #[error("a passphrase is needed")]
    NoWords,
    /// Another my-mail changed it meanwhile.
    #[error("the key was changed meanwhile")]
    Changed,
    /// It was taken back for good, and only opens old mail.
    #[error("the key was withdrawn")]
    Withdrawn,
    #[error(transparent)]
    NotWritten(#[from] NotWritten),
    #[error("the public list did not take it")]
    List(super::workshop::PlaceTrouble),
    #[error("the file has no key for this person")]
    NobodysKey,
    #[error("the key for this person is over")]
    Over(super::workshop::KeyOver),
    /// The user compared it, and it isn't theirs.
    #[error("the user found this key not to be theirs")]
    NotTheirs,
    #[error("the certificate can't vouch for others")]
    NoAuthority,
    #[error(transparent)]
    Store(StoreError),
}

impl NotDone {
    /// Whether the user gave another passphrase than the key's.
    pub(crate) const fn is_wrong_passphrase(&self) -> bool {
        matches!(self, Self::Fault(Fault::WrongPassphrase))
    }
}

impl From<StoreError> for NotDone {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::KeyChanged | StoreError::KeyNotFound => Self::Changed,
            error => Self::Store(error),
        }
    }
}

/// What came of one key of a file.
#[derive(Debug)]
pub(crate) enum Came {
    /// It is here now, or has more than it had.
    Here(OwnKeyId),
    /// It was here already, with all of this.
    Before(OwnKeyId),
    NotTaken(NotDone),
}

/// What came of a file.
#[derive(Debug, Default)]
pub(crate) struct BroughtIn {
    pub(crate) keys: Vec<Came>,
    pub(crate) left_out: Vec<LeftOut>,
}

/// What a start found out.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    /// Something waits for the credential store.
    pub(crate) waits: bool,
    /// Why something failed that is tried again: the helper broke, or the disk did. The other keys were seen to all the same.
    pub(crate) failed: Option<KeyTrouble>,
    /// Keys whose passphrase is lost for good, as far as an open store knows.
    pub(crate) lost: Vec<OwnKeyId>,
}

impl Settled {
    fn note(&mut self, key: Option<OwnKeyId>, left: Result<Left, NotDone>) {
        match left {
            Ok(Left::Nothing) => {}
            Ok(Left::Waits) => self.waits = true,
            Ok(Left::Lost) => self.lost.extend(key),
            // Whoever changed it has seen to it, or it is seen to at the next start.
            Err(NotDone::Changed) => tracing::info!("a key was changed while it was looked at"),
            Err(error) => {
                tracing::warn!(%error, "something is left to do for a key");
                self.failed = Some(error.into());
            }
        }
    }
}

/// What is left to do for one key.
enum Left {
    Nothing,
    /// The credential store has to be open for it.
    Waits,
    /// None of its forms opens, and none can any more.
    Lost,
}

/// A key for the page.
#[derive(Debug, Clone)]
pub(crate) struct Listed {
    pub(crate) own: OwnKey,
    /// `None` where nothing could be found out.
    pub(crate) facts: Option<KeyFacts>,
    /// Its passphrase is no longer in the credential store, which is open.
    pub(crate) is_gone: bool,
}

/// Our own keys. A cheap handle.
pub(crate) struct Keys<V, W> {
    pub(crate) store: KeyStore,
    pub(crate) smith: Arc<Locksmith<V, W>>,
    changing: Arc<Mutex<()>>,
    /// Those that are about to be removed: nothing is encrypted for them any more.
    going: Arc<StdMutex<BTreeSet<OwnKeyId>>>,
}

/// While this is there, nothing new is encrypted for the key.
pub(crate) struct Going {
    key: OwnKeyId,
    all: Arc<StdMutex<BTreeSet<OwnKeyId>>>,
}

impl Drop for Going {
    fn drop(&mut self) {
        (self.all.lock().unwrap_or_else(PoisonError::into_inner)).remove(&self.key);
    }
}

impl<V, W> Clone for Keys<V, W> {
    fn clone(&self) -> Self {
        Self {
            store: self.store.clone(),
            smith: Arc::clone(&self.smith),
            changing: Arc::clone(&self.changing),
            going: Arc::clone(&self.going),
        }
    }
}

/// Whether a form opens with its passphrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    Yes,
    /// The passphrase is certainly not there, or another.
    No,
    /// The user has the passphrase, and only he can say.
    Asked,
    /// Nobody can say now, as the credential store is locked.
    Locked,
    /// The entry can't be read. **That proves nothing**, and doesn't become any better by waiting.
    Unreadable,
}

impl<V: Vault, W: Workshop> Keys<V, W> {
    pub(crate) fn new(store: KeyStore, smith: Arc<Locksmith<V, W>>) -> Self {
        Self {
            store,
            smith,
            changing: Arc::default(),
            going: Arc::default(),
        }
    }

    /// Has nothing encrypted for this key from now on, as long as what is given back is kept.
    pub(crate) fn goes(&self, key: OwnKeyId) -> Going {
        (self.going.lock().unwrap_or_else(PoisonError::into_inner)).insert(key);
        Going {
            key,
            all: Arc::clone(&self.going),
        }
    }

    /// Whether this key is about to be removed.
    pub(crate) fn is_going(&self, key: OwnKeyId) -> bool {
        (self.going.lock().unwrap_or_else(PoisonError::into_inner)).contains(&key)
    }

    /// The passphrase for a new form: the user's, or one of ours if he isn't to be asked.
    async fn new_passphrase(
        &self,
        words: Option<&Secret>,
    ) -> Result<(Secret, NewPassphrase), NotDone> {
        if self.store.asks_for_passphrase().await? == AskPassphrase::Never {
            return Ok((chance()?, NewPassphrase::Saved));
        }
        let words = words.ok_or(NotDone::NoWords)?;
        Ok((words[..].into(), NewPassphrase::Asked))
    }

    /// Makes a key for this address and uses it for writing from there.
    pub(crate) async fn make(
        &self,
        name: &str,
        address: &str,
        words: Option<&Secret>,
    ) -> Result<OwnKeyId, NotDone> {
        let _alone = self.changing.lock().await;
        let (passphrase, kept) = self.new_passphrase(words).await?;
        let bench = self.smith.bench(For::Later).await;
        let forged = bench
            .make(name, address, &passphrase, SystemTime::now())
            .await?;
        drop(bench);
        let addresses = forged.facts.addresses.clone();
        let added = self.add(&forged, kept, true).await?;
        let key = self.finish(added, &passphrase, forged.key.kind()).await?;
        for address in addresses {
            self.store.use_own_key(key, address).await?;
        }
        Ok(key)
    }

    async fn add(
        &self,
        forged: &Forged,
        passphrase: NewPassphrase,
        is_made_here: bool,
    ) -> Result<AddedKey, NotDone> {
        let new = NewOwnKey {
            key: forged.key.clone(),
            form: forged.form.clone(),
            addresses: forged.facts.addresses.clone(),
            passphrase,
            is_made_here,
            at: Timestamp::now(),
        };
        Ok(self.store.add_own_key(new).await?)
    }

    /// Saves the passphrase of what is coming, opens the key with what was read back, and makes it the key.
    async fn finish(
        &self,
        added: AddedKey,
        passphrase: &Secret,
        kind: KeyKind,
    ) -> Result<OwnKeyId, NotDone> {
        let (key, form, entry) = match added {
            AddedKey::HereAlready { key } => return Ok(key),
            AddedKey::Ready { key, .. } => {
                // What was in memory opened what the key was before.
                self.smith.forget(key);
                return Ok(key);
            }
            AddedKey::Coming { key, form, entry } => (key, form, entry),
        };
        let proved = async {
            let kept = self.smith.entries.save(entry, passphrase).await;
            let kept = kept.map_err(NotDone::NotSaved)?;
            let stored = self.store.own_key_form(form).await?;
            let bench = self.smith.bench(For::Later).await;
            bench
                .open(kind, &stored.form, &kept, SystemTime::now())
                .await?;
            drop(bench);
            self.store.own_key_proved(form).await?;
            Ok(())
        };
        let Err(error) = proved.await else {
            self.smith.forget(key);
            return Ok(key);
        };
        tracing::info!(%error, "a new form of a key was not taken");
        match self.store.own_key_failed(form).await {
            Ok(()) => {}
            // At the next start it is found out whether it opens.
            Err(failed) => tracing::warn!(error = %failed, "it is looked at again later"),
        }
        self.sweep_later().await;
        Err(error)
    }

    /// The key as it is now, and its passphrase: for one use of the user's, or for what is done by itself ([`Locksmith::glance`]).
    async fn unlocked(
        &self,
        key: OwnKeyId,
        ask: Ask,
    ) -> Result<(OwnKey, StoredForm, Secret), NotDone> {
        let own = self.one(key).await?;
        let stored = self.store.own_key(key).await?;
        let passphrase = match ask {
            Ask::User => self.smith.passphrase(key, stored.entry, ask).await?,
            Ask::Nobody => self.smith.glance(key, stored.entry).await?,
        };
        Ok((own, stored, passphrase))
    }

    pub(super) async fn one(&self, key: OwnKeyId) -> Result<OwnKey, NotDone> {
        let keys = self.store.own_keys().await?;
        keys.into_iter()
            .find(|own| own.id == key)
            .ok_or(NotDone::Changed)
    }

    /// Tries a passphrase the user gave, and keeps it as he chose. [`NotDone::Changed`] if the key or the rule was changed meanwhile:
    /// it doesn't wait for such a change, and what was tried is then not kept.
    pub(crate) async fn unlock(
        &self,
        key: OwnKeyId,
        words: &Secret,
        until_the_end: bool,
    ) -> Result<(), NotDone> {
        let before = self.smith.before(key);
        let own = self.one(key).await?;
        let stored = self.store.own_key(key).await?;
        let bench = self.smith.bench(For::Eyes).await;
        bench
            .open(own.key.kind(), &stored.form, words, SystemTime::now())
            .await?;
        drop(bench);
        self.opened(&stored).await;
        // One that is in the credential store is read from there each time.
        if stored.entry.is_none() && !self.smith.hold(before, words, until_the_end) {
            return Err(NotDone::Changed);
        }
        Ok(())
    }

    /// Brings in every key of a file, each for itself. `words` is the passphrase of the file, empty at first;
    /// `mine` is for the keys here, if the user is to be asked for it. `accounts` are the addresses of the accounts.
    ///
    /// Fails as a whole only for what is so of all of it: a file that is none, or a wrong passphrase.
    pub(crate) async fn bring_in(
        &self,
        file: &Secret,
        words: &Secret,
        mine: Option<&Secret>,
        accounts: &[KeyAddress],
    ) -> Result<BroughtIn, NotDone> {
        let _alone = self.changing.lock().await;
        let items = read_file(file)?;
        let mut came = BroughtIn::default();
        for item in &items {
            match self.take(item, words, mine, accounts).await {
                Ok((mut keys, mut left_out)) => {
                    came.keys.append(&mut keys);
                    came.left_out.append(&mut left_out);
                }
                Err(error) if items.len() == 1 => return Err(error),
                Err(error) => came.keys.push(Came::NotTaken(error)),
            }
        }
        let is_locked =
            |one: &Came| matches!(one, Came::NotTaken(NotDone::Fault(Fault::WrongPassphrase)));
        if !came.keys.is_empty() && came.keys.iter().all(is_locked) {
            return Err(Fault::WrongPassphrase.into());
        }
        Ok(came)
    }

    async fn take(
        &self,
        item: &InFile,
        words: &Secret,
        mine: Option<&Secret>,
        accounts: &[KeyAddress],
    ) -> Result<(Vec<Came>, Vec<LeftOut>), NotDone> {
        let (passphrase, kept) = self.new_passphrase(mine).await?;
        let bench = self.smith.bench(For::Later).await;
        let taken = bench
            .take(item, words, &passphrase, SystemTime::now())
            .await?;
        drop(bench);
        let mut came = Vec::new();
        for forged in &taken.keys {
            let one = self.take_one(forged, &passphrase, kept, accounts).await;
            came.push(one.unwrap_or_else(Came::NotTaken));
        }
        Ok((came, taken.left_out))
    }

    async fn take_one(
        &self,
        forged: &Forged,
        passphrase: &Secret,
        kept: NewPassphrase,
        accounts: &[KeyAddress],
    ) -> Result<Came, NotDone> {
        let kind = forged.key.kind();
        let added = self.add(forged, kept, false).await?;
        let came = if let AddedKey::HereAlready { key } = added {
            let stored = self.store.own_key(key).await?;
            if self.adds(key, &stored, forged, passphrase).await? {
                let form = forged.form.clone();
                let changed = self
                    .store
                    .bring_into_own_key(key, stored.id, form, Some(kept), None)
                    .await?;
                Came::Here(self.finish(changed, passphrase, kind).await?)
            } else {
                Came::Before(key)
            }
        } else {
            Came::Here(self.finish(added, passphrase, kind).await?)
        };
        if let Came::Here(key) | Came::Before(key) = came {
            self.use_it(key, &forged.facts, accounts).await?;
        }
        Ok(came)
    }

    /// Whether what was brought in is more than the key that is here. **It never takes a part away from it.**
    async fn adds(
        &self,
        key: OwnKeyId,
        stored: &StoredForm,
        forged: &Forged,
        words: &Secret,
    ) -> Result<bool, NotDone> {
        let here = |form: &KeyForm| -> Vec<_> {
            let parts = form.parts.iter().filter(|part| !part.is_missing);
            parts.map(|part| part.name.clone()).collect()
        };
        let (had, has) = (here(&stored.form), here(&forged.form));
        if !had.iter().all(|part| has.contains(part)) {
            return Ok(false);
        }
        // A part that only signs, the first one above all, has no name among those that are here.
        let loses = loses(forged.key.kind(), &stored.form, &forged.form);
        if has.len() > had.len() && !loses {
            return Ok(true);
        }
        // Its passphrase may be lost, and then this is how it comes back.
        let is_lost = match stored.entry {
            Some(_) => {
                let found = self.smith.glance(key, stored.entry).await;
                matches!(found, Err(NoPassphrase::Gone))
            }
            None => !self.opens_with(forged.key.kind(), stored, words).await?,
        };
        if is_lost {
            // What is here stays beside it, for whoever finds the passphrase.
            return Ok(true);
        }
        if loses {
            return Ok(false);
        }
        let now = SystemTime::now();
        let bench = self.smith.bench(For::Later).await;
        let known = bench.look(forged.key.kind(), &stored.form, now).await?;
        Ok(forged.facts.said > known.said)
    }

    /// Uses a key for writing from the accounts it is for, if that is better than what is used there: a key where there was none,
    /// one in place of one that has ended, and a certificate that lasts longer.
    async fn use_it(
        &self,
        key: OwnKeyId,
        facts: &KeyFacts,
        accounts: &[KeyAddress],
    ) -> Result<(), NotDone> {
        if !facts.signs && !facts.encrypts {
            return Ok(());
        }
        let keys = self.store.own_keys().await?;
        // The file it came from may be older than its withdrawal.
        let is_withdrawn = |own: &OwnKey| own.id == key && own.withdrawal.is_some();
        if keys.iter().any(is_withdrawn) {
            return Ok(());
        }
        for address in accounts {
            if !facts.addresses.contains(address) {
                continue;
            }
            let is_used = |own: &&OwnKey| {
                own.key.kind() == facts.kind && own.addresses.contains(&(address.clone(), true))
            };
            let used = keys.iter().find(is_used);
            let is_better = match used {
                None => true,
                Some(own) if own.id == key => false,
                Some(own) if own.is_damaged || own.withdrawal.is_some() => true,
                Some(own) => {
                    let form = self.store.own_key(own.id).await?.form;
                    let bench = self.smith.bench(For::Later).await;
                    let before = bench.look(facts.kind, &form, SystemTime::now()).await?;
                    let is_over = !before.signs && !before.encrypts && before.missing.is_empty();
                    is_over || (facts.kind == KeyKind::Smime && facts.until > before.until)
                }
            };
            if is_better {
                self.store.use_own_key(key, address.clone()).await?;
            }
        }
        Ok(())
    }

    /// Saves a backup at this place, and says so only after it was read from there and opened.
    pub(crate) async fn back_up(
        &self,
        key: OwnKeyId,
        words: &Secret,
        to: std::path::PathBuf,
    ) -> Result<(), NotDone> {
        let _alone = self.changing.lock().await;
        let (own, stored, passphrase) = self.unlocked(key, Ask::User).await?;
        let (kind, form, now) = (own.key.kind(), &stored.form, SystemTime::now());
        let bench = self.smith.bench(For::Later).await;
        let file = bench.back_up(kind, form, &passphrase, words, now).await?;
        let written = backup::write(to, file).await?;
        let read = written.read().await?;
        bench.check_backup(kind, form, &read, words, now).await?;
        drop(bench);
        written.put().await?;
        if !(self.store.own_key_backed_up(stored.id, Timestamp::now())).await? {
            return Err(NotDone::Changed);
        }
        Ok(())
    }

    /// Gives a key its usual life anew. Nothing of it goes out by itself. One that was taken back gets none.
    pub(crate) async fn renew(&self, key: OwnKeyId, ask: Ask) -> Result<KeyFacts, NotDone> {
        let _alone = self.changing.lock().await;
        let (own, stored, passphrase) = self.unlocked(key, ask).await?;
        if own.key.kind() == KeyKind::Smime {
            return Err(Fault::KeptElsewhere.into());
        }
        if own.withdrawal.is_some() {
            return Err(NotDone::Withdrawn);
        }
        let bench = self.smith.bench(For::Later).await;
        let made = bench
            .renew(&stored.form, &passphrase, SystemTime::now())
            .await?;
        drop(bench);
        self.store
            .change_own_key(key, stored.id, made.form, None, None)
            .await?;
        Ok(made.facts)
    }

    /// Changes when the user is asked, and brings every key along. `words` is the passphrase the user chose, unless he isn't to be
    /// asked any more. What is given back are the keys that could not follow, each with why. **Those stay as they were.** Without any
    /// other the rule is the new one all the same: it is for the next key too.
    pub(crate) async fn ask_when(
        &self,
        asks: AskPassphrase,
        words: Option<&Secret>,
    ) -> Result<Vec<(OwnKeyId, NotDone)>, NotDone> {
        let _alone = self.changing.lock().await;
        let mut left = Vec::new();
        for own in self.store.own_keys().await? {
            let is_asked = own.entry.is_none();
            if own.is_damaged || is_asked == (asks != AskPassphrase::Never) {
                continue;
            }
            if let Err(error) = self.relock(&own, asks, words).await {
                left.push((own.id, error));
            }
        }
        self.store.ask_for_passphrase(asks).await?;
        self.smith.ask_when(asks);
        self.sweep_later().await;
        Ok(left)
    }

    async fn relock(
        &self,
        own: &OwnKey,
        asks: AskPassphrase,
        words: Option<&Secret>,
    ) -> Result<(), NotDone> {
        let (_, stored, passphrase) = self.unlocked(own.id, Ask::User).await?;
        let (new, kept) = if asks == AskPassphrase::Never {
            (chance()?, NewPassphrase::Saved)
        } else {
            let words = words.ok_or(NotDone::NoWords)?;
            (words[..].into(), NewPassphrase::Asked)
        };
        let (kind, now) = (own.key.kind(), SystemTime::now());
        let bench = self.smith.bench(For::Later).await;
        let form = bench
            .relock(kind, &stored.form, &passphrase, &new, now)
            .await?;
        drop(bench);
        let changed = self
            .store
            .change_own_key(own.id, stored.id, form, Some(kept), None)
            .await?;
        self.finish(changed, &new, kind).await.map(drop)
    }

    /// Removes a key with everything it was. The user was asked, and **nothing here is encrypted for it alone any more**: whoever calls
    /// this has asked for that ([`super::Leave`]).
    pub(crate) async fn remove(&self, key: OwnKeyId) -> Result<(), NotDone> {
        let _alone = self.changing.lock().await;
        self.store.remove_own_key(key).await?;
        self.smith.forget(key);
        self.sweep_later().await;
        Ok(())
    }

    /// The user's passphrase just opened this form. What the key was before under another passphrase may go, which nothing but this proves:
    /// an old passphrase that is easy to guess is not to open the key for ever.
    ///
    /// If the keys are being changed, it is for the next time: whoever opens a key doesn't wait for this.
    async fn opened(&self, stored: &StoredForm) {
        let Ok(_alone) = self.changing.try_lock() else {
            return;
        };
        let lasted = async {
            let work = self.store.own_key_work().await?;
            if stored.entry.is_none() && work.unproven.iter().any(|one| one.form == stored.id) {
                self.store.own_key_lasted(stored.id).await?;
                self.sweep().await?;
            }
            Ok::<_, NotDone>(())
        };
        if let Err(error) = lasted.await {
            tracing::warn!(%error, "what a key was before goes later");
        }
    }

    /// Whether these words open a form. A broken helper or a full disk says nothing about them, and is an error.
    async fn opens_with(
        &self,
        kind: KeyKind,
        stored: &StoredForm,
        words: &Secret,
    ) -> Result<bool, NotDone> {
        let bench = self.smith.bench(For::Later).await;
        let opened = bench
            .open(kind, &stored.form, words, SystemTime::now())
            .await;
        match opened {
            Ok(_) => Ok(true),
            Err(Fault::WrongPassphrase) => Ok(false),
            Err(fault) => Err(fault.into()),
        }
    }

    /// Whether a form opens with what the credential store has for it.
    async fn opens(&self, key: OwnKeyId, form: FormId) -> Result<Opens, NotDone> {
        let stored = match self.store.own_key_form(form).await {
            Err(StoreError::KeyDamaged(_)) => return Ok(Opens::Unreadable),
            stored => stored?,
        };
        let Some(entry) = stored.entry else {
            return Ok(Opens::Asked);
        };
        let kind = self.store.own_key_ref(key).await?.kind();
        Ok(match self.smith.entries.read(entry, Ask::Nobody).await {
            Ok(Some(passphrase)) if self.opens_with(kind, &stored, &passphrase).await? => {
                Opens::Yes
            }
            Ok(_) => Opens::No,
            Err(NoStore::Unreadable) => Opens::Unreadable,
            Err(NoStore::Locked | NoStore::Missing) => Opens::Locked,
        })
    }

    /// What is left to do for our keys, after a start and whenever the credential store opens. **With a locked one nothing is judged**,
    /// and what fails for one key holds up no other.
    pub(crate) async fn settle(&self) -> Result<Settled, NotDone> {
        let _alone = self.changing.lock().await;
        self.smith.ask_when(self.store.asks_for_passphrase().await?);
        let mut settled = Settled::default();
        for one in self.store.own_key_work().await?.unfinished {
            settled.note(None, self.finish_left(one.key, one.form).await);
        }
        let work = self.store.own_key_work().await?;
        // Forms that may take the place of what a key is now, the newest first.
        let mut before = BTreeMap::new();
        for one in &work.beside {
            before
                .entry(one.key)
                .or_insert_with(Vec::new)
                .push(one.form);
        }
        let mut unproven = BTreeSet::new();
        for one in work.unproven {
            before.insert(one.key, one.others);
            unproven.insert(one.key);
        }
        for (key, others) in before {
            let left = self.look_at(key, &others, unproven.contains(&key)).await;
            settled.note(Some(key), left);
        }
        settled.note(None, self.sweep().await);
        Ok(settled)
    }

    /// A form that was only coming when my-mail ended is the key now, or goes.
    async fn finish_left(&self, key: OwnKeyId, form: FormId) -> Result<Left, NotDone> {
        match self.opens(key, form).await? {
            Opens::Yes => self.store.own_key_proved(form).await?,
            Opens::No => self.store.own_key_failed(form).await?,
            Opens::Locked => return Ok(Left::Waits),
            Opens::Asked | Opens::Unreadable => {}
        }
        Ok(Left::Nothing)
    }

    /// If a key opens, what it was before may go. If it can't be opened any more, it goes back to the newest form that can: the keyring
    /// lost the passphrase, or never had it, as the form came with a file from another computer.
    async fn look_at(
        &self,
        key: OwnKeyId,
        others: &[FormId],
        is_unproven: bool,
    ) -> Result<Left, NotDone> {
        let now = self.store.own_key(key).await?.id;
        match self.opens(key, now).await? {
            Opens::Yes => {
                if is_unproven {
                    self.store.own_key_lasted(now).await?;
                }
                return Ok(Left::Nothing);
            }
            Opens::No => {}
            Opens::Locked => return Ok(Left::Waits),
            // That is seen when he gives it ([`Self::opened`]), and the page says what can't be read: a backup brings that back.
            Opens::Asked | Opens::Unreadable => return Ok(Left::Nothing),
        }
        let (mut asked, mut failure, mut can_be) = (None, None, false);
        for form in others.iter().copied() {
            match self.opens(key, form).await {
                Ok(Opens::Yes) => {
                    self.store.own_key_went_back(now, form).await?;
                    self.smith.forget(key);
                    match self.store.own_key_lasted(form).await {
                        // It was written since the start, and is proven at the next one.
                        Ok(_) | Err(StoreError::KeyChanged) => return Ok(Left::Nothing),
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok(Opens::Asked) => asked = asked.or(Some(form)),
                Ok(Opens::Locked) => return Ok(Left::Waits),
                Ok(Opens::Unreadable) => can_be = true,
                Ok(Opens::No) => {}
                // Another may still open.
                Err(error) => failure = Some(error),
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if let Some(form) = asked {
            self.store.own_key_went_back(now, form).await?;
            self.smith.forget(key);
            return Ok(Left::Nothing);
        }
        Ok(if can_be { Left::Nothing } else { Left::Lost })
    }

    /// Deletes the entries nothing needs.
    async fn sweep(&self) -> Result<Left, NotDone> {
        let mut failure = None;
        let mut left = Left::Nothing;
        for entry in self.store.own_key_work().await?.unneeded {
            match self.smith.entries.delete(entry).await {
                Ok(()) => {
                    if let Err(error) = self.store.key_entry_is_gone(entry).await {
                        failure = Some(error.into());
                    }
                }
                Err(NoStore::Locked | NoStore::Missing) => left = Left::Waits,
                Err(error) => failure = Some(NoPassphrase::Store(error).into()),
            }
        }
        failure.map_or(Ok(left), Err)
    }

    /// The same after something the user asked for, which doesn't fail with it: it is done again at the next start.
    async fn sweep_later(&self) {
        if let Err(error) = self.sweep().await {
            tracing::warn!(%error, "what is left of old keys is looked at later");
        }
    }

    /// Every key with what is known of it, for the page.
    pub(crate) async fn list(&self) -> Result<Vec<Listed>, NotDone> {
        let mut all = Vec::new();
        for own in self.store.own_keys().await? {
            let facts = self.facts(&own).await;
            let is_gone = match own.entry.filter(|_| !own.is_damaged) {
                // Read, and wiped at once.
                Some(_) => {
                    let found = self.smith.glance(own.id, own.entry).await;
                    matches!(found, Err(NoPassphrase::Gone))
                }
                None => false,
            };
            all.push(Listed {
                own,
                facts,
                is_gone,
            });
        }
        Ok(all)
    }

    /// What is known of a key, its withdrawal too if only the store knows of that.
    async fn facts(&self, own: &OwnKey) -> Option<KeyFacts> {
        let facts = self.facts_of_form(own).await?;
        if own.withdrawal.is_none() {
            return Some(facts);
        }
        Some(KeyFacts {
            is_withdrawn: true,
            can_be_renewed: false,
            signs: false,
            encrypts: false,
            ..facts
        })
    }

    async fn facts_of_form(&self, own: &OwnKey) -> Option<KeyFacts> {
        if own.is_damaged {
            return None;
        }
        let stored = self.store.own_key(own.id).await.ok()?;
        let (kind, now) = (own.key.kind(), SystemTime::now());
        // What is missing says little without opening it. A passphrase that would have to be asked for isn't.
        if stored.form.parts.iter().any(|part| part.is_missing)
            && let Ok(passphrase) = self.smith.glance(own.id, stored.entry).await
        {
            let bench = self.smith.bench(For::Eyes).await;
            let opened = bench.open(kind, &stored.form, &passphrase, now).await;
            if let Ok(facts) = opened {
                return Some(facts);
            }
        }
        let bench = self.smith.bench(For::Eyes).await;
        bench.look(kind, &stored.form, now).await.ok()
    }

    /// Whether a key ends within this many days, or has ended.
    pub(crate) fn ends_within(facts: &KeyFacts, days: i64, now: SystemTime) -> bool {
        let limit = seconds(now).saturating_add(days * 24 * 60 * 60);
        facts.until.is_some_and(|until| until <= limit)
    }
}

/// The addresses of the accounts, as keys are compared by.
pub(crate) fn addresses<'a>(accounts: impl IntoIterator<Item = &'a str>) -> Vec<KeyAddress> {
    accounts.into_iter().filter_map(key_address).collect()
}
