//! The keys of others: looking for one when the user presses for it, and keeping what was found.
//!
//! What is found is offered and nothing more. "Use it" keeps it as *seen*: that it is theirs is only known after comparing, and what
//! the user said of a key before stays as he said it.

use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use my_mail_model::Timestamp;
use my_mail_store::{
    Kept, KeyAddress, KeyKind, KeyRef, KeySource, KeyStore, KeyWithdrawal, KeyWord, NewPeerKey,
    OwnKeyId, StoreError, StrangersKey, WhyWithdrawn,
};

use super::locksmith::{For, key_address};
use super::own::{Keys, NotDone};
use super::view::{Looked, OfferedKey};
use super::workshop::{Fault, Found, FoundKey, KeyOver, KeyPlace, Workshop};
use crate::accounts::ports::Vault;

/// Another my-mail may write the same key at the same moment, but not for ever.
pub(super) const TRIES: usize = 5;

/// How many times it is asked at one start which keys weren't seen for a year: some hundreds come each time.
const FORGOTTEN_AT_ONCE: usize = 20;

/// What the last search offered, and for whom.
#[derive(Debug, Default)]
pub(super) struct Offered(Mutex<Option<(KeyAddress, FoundKey)>>);

impl Offered {
    fn set(&self, offer: Option<(KeyAddress, FoundKey)>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = offer;
    }

    fn of(&self, address: &KeyAddress) -> Option<FoundKey> {
        let offered = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let offered = offered.as_ref().filter(|(whose, _)| whose == address);
        offered.map(|(_, found)| found.clone())
    }
}

/// What the user can do nothing with isn't looked for.
pub(super) fn whose(address: &str) -> Result<KeyAddress, NotDone> {
    key_address(address).ok_or(NotDone::NobodysKey)
}

impl From<KeyPlace> for KeySource {
    fn from(place: KeyPlace) -> Self {
        match place {
            KeyPlace::Domain => Self::Domain,
            KeyPlace::PublicList => Self::PublicList,
            KeyPlace::File => Self::File,
        }
    }
}

/// What is here of a key with what came of it. Most copies bring nothing new, and only for the others the helper is asked which of their
/// signatures count.
pub(super) async fn with_what_came(
    bench: &impl Workshop,
    kind: KeyKind,
    here: &[u8],
    came: &[u8],
) -> Result<Vec<u8>, Fault> {
    if let Ok(whole) = bench.merged(kind, here, came)
        && whole == here
    {
        return Ok(whole);
    }
    let known = bench.cleaned(kind, here).await?;
    let came = bench.cleaned(kind, came).await?;
    bench.merged(kind, &known, &came)
}

impl<V: Vault, W: Workshop> Keys<V, W> {
    /// Asks the servers for somebody's key.
    pub(super) async fn look_for(
        &self,
        address: &str,
        offered: &Offered,
    ) -> Result<Looked, NotDone> {
        let who = whose(address)?;
        // An offer that is no longer on the screen isn't to be used.
        offered.set(None);
        let bench = self.smith.bench(For::Later).await;
        let mut found = bench.find(address, SystemTime::now()).await?;
        drop(bench);
        self.learn_what_is_over(&found).await?;
        let is_another = self.leave_what_is_known(&who, &mut found).await?;
        let offer = found.offers.first();
        let looked = Looked {
            address: address.to_owned(),
            offer: offer.map(|one| OfferedKey {
                place: one.place,
                until: one.until,
                older: older(one, &found.over),
                is_another,
            }),
            over: found
                .over
                .iter()
                .filter_map(|one| Some((one.place, one.over?)))
                .collect(),
            unclear: found.unclear.first().map(|one| one.place),
            silent: found.silent.clone(),
        };
        offered.set(offer.map(|one| (who, one.clone())));
        Ok(looked)
    }

    /// Notes of every key that is here already that it was taken back, if it surely was.
    async fn learn_what_is_over(&self, found: &Found) -> Result<(), NotDone> {
        for one in &found.over {
            let Some(KeyOver::Withdrawn {
                when,
                is_retired,
                is_unchecked: false,
            }) = one.over
            else {
                continue;
            };
            if self.store.peer_key(one.key.clone()).await?.is_none() {
                continue;
            }
            let withdrawal = KeyWithdrawal {
                key: one.key.clone(),
                why: if is_retired {
                    WhyWithdrawn::Retired
                } else {
                    WhyWithdrawn::Unsafe
                },
                since: when.map(|when| Timestamp::from_unix_millis(when.saturating_mul(1000))),
                source: one.place.into(),
                learnt_at: Timestamp::now(),
            };
            self.store.withdraw_key(withdrawal).await?;
        }
        Ok(())
    }

    /// Takes away what the user found not to be theirs and what was taken back, as my-mail knows. True if another key than
    /// the first that is left was compared before.
    async fn leave_what_is_known(
        &self,
        who: &KeyAddress,
        found: &mut Found,
    ) -> Result<bool, NotDone> {
        let records = self.store.peer_records(Some(who.clone())).await?;
        let mut left = Vec::new();
        for one in std::mem::take(&mut found.offers) {
            let is_it = |record: &&my_mail_store::PeerRecord| {
                record.kind == one.key.kind() && record.name == *one.key.name()
            };
            let word = records.iter().find(is_it).map(|record| record.found);
            let is_back = self.store.key_withdrawal(one.key.clone()).await?;
            if let Some(back) = is_back {
                let when = back.since.map(|since| since.unix_millis() / 1000);
                found.over.push(FoundKey {
                    over: Some(KeyOver::Withdrawn {
                        when,
                        is_retired: back.why == WhyWithdrawn::Retired,
                        is_unchecked: false,
                    }),
                    ..one
                });
            } else if word != Some(KeyWord::Other) {
                left.push(one);
            }
        }
        found.offers = left;
        let Some(first) = found.offers.first() else {
            return Ok(false);
        };
        let is_compared = |record: &my_mail_store::PeerRecord| {
            record.found == KeyWord::Same
                && record.kind == first.key.kind()
                && record.name != *first.key.name()
        };
        Ok(records.iter().any(is_compared))
    }

    /// "Use it".
    pub(super) async fn use_found(&self, address: &str, offered: &Offered) -> Result<(), NotDone> {
        let who = whose(address)?;
        let found = offered.of(&who).ok_or(NotDone::Changed)?;
        self.keep(&who, &found).await?;
        offered.set(None);
        Ok(())
    }

    /// Keeps what a file has for this person.
    pub(super) async fn add_from_file(&self, address: &str, file: &[u8]) -> Result<(), NotDone> {
        let who = whose(address)?;
        let bench = self.smith.bench(For::Later).await;
        let mut found = bench.read_public(file, address, SystemTime::now()).await?;
        drop(bench);
        self.learn_what_is_over(&found).await?;
        let had_any = !found.offers.is_empty();
        self.leave_what_is_known(&who, &mut found).await?;
        if found.offers.is_empty() {
            let over = found.over.iter().find_map(|one| one.over);
            let nothing = if had_any {
                NotDone::NotTheirs
            } else {
                NotDone::NobodysKey
            };
            return Err(over.map_or(nothing, NotDone::Over));
        }
        for one in &found.offers {
            self.keep(&who, one).await?;
        }
        Ok(())
    }

    /// Keeps a key, put together with what is here of it.
    async fn keep(&self, who: &KeyAddress, found: &FoundKey) -> Result<(), NotDone> {
        for _ in 0..TRIES {
            let here = self.store.peer_key(found.key.clone()).await?;
            let bench = self.smith.bench(For::Later).await;
            let kind = found.key.kind();
            let public = match &here {
                Some(here) => with_what_came(&*bench, kind, &here.public, &found.public).await?,
                None => bench.cleaned(kind, &found.public).await?,
            };
            drop(bench);
            let new = NewPeerKey {
                key: found.key.clone(),
                public,
                above: match &here {
                    Some(here) if found.above.is_empty() => here.above.clone(),
                    _ => found.above.clone(),
                },
                from: here.map(|here| here.revision),
                addresses: vec![who.clone()],
                source: found.place.into(),
                at: Timestamp::now(),
            };
            match self.store.keep_peer_key(new).await {
                Ok(Kept::Here(_)) => return Ok(()),
                // Only for keys that nobody asked for.
                Ok(Kept::NoRoom(_)) => return Err(Fault::TooLarge.into()),
                Err(StoreError::KeyChanged) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(NotDone::Changed)
    }

    /// Keeps the key of a signature, which came with a mail from `who` and fits: it was seen, and nobody has compared it. `public` is the
    /// key as the mail has it, if it does.
    pub(crate) async fn keep_from_mail(
        &self,
        who: &KeyAddress,
        key: &KeyRef,
        public: Option<Vec<u8>>,
        above: Vec<Vec<u8>>,
    ) -> Result<(), NotDone> {
        for _ in 0..TRIES {
            let here = self.store.peer_key(key.clone()).await?;
            let whole = match (&here, &public) {
                (None, None) => return Ok(()),
                (None, Some(public)) => {
                    let bench = self.smith.bench(For::Later).await;
                    Some(bench.cleaned(key.kind(), public).await?)
                }
                (Some(_), None) => None,
                (Some(here), Some(public)) => {
                    let bench = self.smith.bench(For::Later).await;
                    let whole = with_what_came(&*bench, key.kind(), &here.public, public).await?;
                    (whole != here.public).then_some(whole)
                }
            };
            let Some(whole) = whole else {
                // Nothing new, but that it was seen.
                let now = Timestamp::now();
                let (who, key) = (who.clone(), key.clone());
                let seen = self.store.peer_key_seen(who, key, KeySource::Mail, now);
                match seen.await? {
                    Kept::NoRoom(others) if self.make_room(&others).await? => continue,
                    _ => return Ok(()),
                }
            };
            let new = NewPeerKey {
                key: key.clone(),
                public: whole,
                above: match &here {
                    Some(here) if above.is_empty() => here.above.clone(),
                    _ => above.clone(),
                },
                from: here.map(|here| here.revision),
                addresses: vec![who.clone()],
                source: KeySource::Mail,
                at: Timestamp::now(),
            };
            match self.store.keep_peer_key(new).await {
                Ok(Kept::NoRoom(others)) if self.make_room(&others).await? => {}
                // Where there is no room for one more that nobody asked for, it comes again with the next mail.
                Ok(_) => return Ok(()),
                Err(StoreError::KeyChanged) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(NotDone::Changed)
    }

    /// Lets one of these go, which only came with mail, that nobody needs: the one that wasn't seen for longest. **The first key of an
    /// address stays**, or whoever sends enough of them would push it out, and his own would be the only one, about which nobody is asked.
    /// So does one of somebody who is always written to encrypted. Answers whether one went.
    async fn make_room(&self, others: &[StrangersKey]) -> Result<bool, NotDone> {
        for one in others {
            if self.is_needed(one).await? {
                continue;
            }
            let gone = self
                .store
                .let_go_peer_keys(vec![one.key.clone()], Timestamp::now());
            if gone.await? > 0 {
                return Ok(true);
            }
        }
        tracing::info!("there is no room for one more key that came with a mail");
        Ok(false)
    }

    async fn is_needed(&self, one: &StrangersKey) -> Result<bool, NotDone> {
        let marked = self.store.always_encrypted(one.addresses.clone()).await?;
        if !marked.is_empty() {
            return Ok(true);
        }
        for address in &one.addresses {
            let records = self.store.peer_records(Some(address.clone())).await?;
            let ours = records.iter().filter(|its| its.kind == one.key.kind());
            let first = ours
                .filter(|its| its.found != KeyWord::Other)
                .min_by_key(|its| its.first_seen);
            if first.is_some_and(|first| first.name == *one.key.name()) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Lets go what only came with mail and wasn't seen for a year, but for those who are always written to encrypted.
    pub(super) async fn forget_unseen(&self) -> Result<(), NotDone> {
        let now = Timestamp::now();
        // Some come at a time, and what is needed isn't named again.
        for _ in 0..FORGOTTEN_AT_ONCE {
            let unseen = self.store.unseen_peer_keys(now).await?;
            if unseen.is_empty() {
                break;
            }
            let (mut needed, mut over) = (Vec::new(), Vec::new());
            for one in unseen {
                let marked = self.store.always_encrypted(one.addresses).await?;
                if marked.is_empty() {
                    &mut over
                } else {
                    &mut needed
                }
                .push(one.key);
            }
            if !needed.is_empty() {
                self.store.peer_keys_needed(needed, now).await?;
            }
            self.store.let_go_peer_keys(over, now).await?;
        }
        Ok(())
    }

    /// Puts a key on the public list, once, and notes that it is there.
    pub(super) async fn publish(&self, key: OwnKeyId, address: &str) -> Result<bool, NotDone> {
        let own = self.one(key).await?;
        // The list has no certificates.
        if own.key.kind() == KeyKind::Smime {
            return Err(Fault::Unusable(Vec::new()).into());
        }
        let stored = self.store.own_key(key).await?;
        let bench = self.smith.bench(For::Later).await;
        let told = bench
            .publish(&stored.form, address, SystemTime::now())
            .await?;
        drop(bench);
        let is_asked = told.map_err(NotDone::List)?;
        let store: &KeyStore = &self.store;
        let note = |choices: &mut my_mail_store::KeyChoices| choices.is_published = true;
        store.choose_for_own_key(key, note).await?;
        Ok(is_asked)
    }
}

/// The copy of the same key that ended, if there is one.
fn older(offer: &FoundKey, over: &[FoundKey]) -> Option<(KeyPlace, i64)> {
    over.iter().find_map(|one| match one.over {
        Some(KeyOver::Ended(at)) if one.key == offer.key => Some((one.place, at)),
        _ => None,
    })
}
