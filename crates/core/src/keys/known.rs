//! "People's keys": everybody whose key is here, how far each key is known, and what the user does with them.
//!
//! **Nothing here asks a server.** Looking for a key is in [`people`](super::people), and only the user's press starts it.
//!
//! What a key says of itself takes the helper a moment, so it is [remembered](Memory) until the key changes. Whether anybody vouches for
//! a certificate takes a helper for each: the page is told before that is known, and again after it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use my_mail_cms_envelope::Identity;
use my_mail_model::{DisplayName, Timestamp};
use my_mail_store::{
    CompanyId, Kept, KeyAddress, KeyKind, KeyRef, KeySource, KeyStore, KeyWord, NewPeerKey,
    PeerKeyMark, PeerRecord, RemovedPeer, TrustedCompany, WhyWithdrawn,
};

use super::backup;
use super::choose::{Candidate, Person, Standing};
use super::locksmith::{self, For, seconds};
use super::own::{Keys, NotDone};
use super::people::{TRIES, whose, with_what_came};
use super::view::{
    CompanyRow, KeyStanding, KeyTrouble, KeysDone, KeysTask, OfferedCompany, PeoplePage, PersonKey,
    PersonRow, PersonState,
};
use super::workshop::{Authority, Fault, KeyOver, PublicFacts, Workshop};
use crate::accounts::ports::Vault;

/// How much the helper looks at in one go. A single key can have more.
const BATCH: usize = 2 * 1024 * 1024;
/// The same in keys.
const KEYS: usize = 200;
/// After how many certificates the page is told what is known by then.
const SOME: usize = 25;
/// How many removals can be undone. Each is on the screen for a few seconds.
const REMOVALS: usize = 20;
const DAY: i64 = 24 * 60 * 60;

/// Who vouches for a certificate, and what that was found with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Vouched {
    revision: i64,
    companies: Vec<CompanyId>,
    /// The certificates that were taken back then: it may have hung on one of them.
    withdrawn: Vec<(KeyRef, WhyWithdrawn)>,
    /// The day it was looked at: both it and those above it end some day.
    day: i64,
    by: Option<DisplayName>,
}

/// Something that was removed, as it was.
#[derive(Debug, Clone)]
enum Gone {
    Person(KeyAddress, RemovedPeer),
    Company(TrustedCompany),
}

/// What is remembered of others' keys while my-mail runs.
#[derive(Default)]
pub(crate) struct Memory {
    facts: Mutex<HashMap<KeyRef, (i64, Option<PublicFacts>)>>,
    vouched: Mutex<HashMap<(KeyRef, KeyAddress), Vouched>>,
    /// Each under the number with which it was removed.
    removed: Mutex<VecDeque<(KeysTask, Gone)>>,
    /// The certificates the user is asked about, under the number of that question.
    asked: Mutex<Option<(KeysTask, Vec<Authority>)>>,
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every change is one call, so a panic leaves it whole.
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Memory {
    fn note(&self, task: KeysTask, gone: Gone) {
        let mut removed = locked(&self.removed);
        removed.push_back((task, gone));
        while removed.len() > REMOVALS {
            removed.pop_front();
        }
    }

    fn removed(&self, task: KeysTask) -> Option<Gone> {
        let removed = locked(&self.removed);
        let found = removed.iter().find(|(number, _)| *number == task);
        found.map(|(_, gone)| gone.clone())
    }

    /// Forgets what was found of keys that aren't here any more.
    fn keep_only(&self, marks: &[PeerKeyMark]) {
        let here = |key: &KeyRef| marks.iter().any(|mark| mark.key == *key);
        locked(&self.facts).retain(|key, _| here(key));
        locked(&self.vouched).retain(|(key, _), _| here(key));
    }

    /// Whether this key was looked at as it is now, also when nothing could be read out of it.
    fn has_looked_at(&self, mark: &PeerKeyMark) -> bool {
        let facts = locked(&self.facts);
        facts
            .get(&mark.key)
            .is_some_and(|(revision, _)| *revision == mark.revision)
    }

    /// What it says of itself, as far as that is known.
    fn facts_of(&self, mark: &PeerKeyMark) -> Option<PublicFacts> {
        let facts = locked(&self.facts);
        let known = facts.get(&mark.key)?;
        known.1.clone().filter(|_| known.0 == mark.revision)
    }

    fn voucher_of(
        &self,
        (mark, address): (&PeerKeyMark, &KeyAddress),
        here: &Here,
        now: i64,
    ) -> Option<KeyStanding> {
        let vouched = locked(&self.vouched);
        let known = vouched.get(&(mark.key.clone(), address.clone()))?;
        let is_so = known.revision == mark.revision
            && known.day == now / DAY
            && known.withdrawn == here.withdrawn
            && (known.companies.iter()).eq(here.companies.iter().map(|one| &one.id));
        let standing = |by: &DisplayName| KeyStanding::Vouched(by.clone());
        is_so.then(|| known.by.as_ref().map_or(KeyStanding::Seen, standing))
    }
}

/// Everything the page is made of.
struct Here {
    marks: Vec<PeerKeyMark>,
    records: Vec<PeerRecord>,
    companies: Vec<TrustedCompany>,
    withdrawn: Vec<(KeyRef, WhyWithdrawn)>,
    always: Vec<KeyAddress>,
}

/// Whether a record is of a key that is somebody's here, and not only what is left of one that was removed.
fn is_seen(record: &PeerRecord) -> bool {
    record.source != KeySource::Unknown
}

/// How many people have a key here.
pub(super) async fn count(store: &KeyStore) -> Result<usize, NotDone> {
    let mut records = store.peer_records(None).await?;
    // They come by address.
    records.retain(is_seen);
    records.dedup_by(|one, other| one.address == other.address);
    Ok(records.len())
}

impl<V: Vault, W: Workshop> Keys<V, W> {
    /// Tells the page, more than once if it takes long.
    pub(super) async fn people(&self, memory: &Memory, mut tell: impl FnMut(PeoplePage)) {
        let here = match self.here().await {
            Ok(here) => here,
            Err(error) => {
                return tell(PeoplePage {
                    problem: Some(error.into()),
                    ..PeoplePage::default()
                });
            }
        };
        memory.keep_only(&here.marks);
        let looked = self.look_at_new(memory, &here).await;
        let mut problem = looked.err().map(KeyTrouble::from);
        let now = seconds(SystemTime::now());
        let page = |problem: &Option<KeyTrouble>| {
            let mut page = here.page(memory, now);
            page.problem.clone_from(problem);
            page
        };
        let wanted = here.unvouched(memory, now);
        if wanted.is_empty() || problem.is_some() {
            return tell(page(&problem));
        }
        for some in wanted.chunks(SOME) {
            tell(page(&None));
            for (mark, address) in some {
                if let Err(error) = self.look_for_voucher(memory, &here, mark, address).await {
                    problem = Some(error.into());
                    break;
                }
            }
            if problem.is_some() {
                break;
            }
        }
        tell(page(&problem));
    }

    /// These people with every key that is here for them, for choosing whom a mail is encrypted for. A certificate counts as vouched for
    /// only after it was looked at here. Whoever has none is in it, with none.
    pub(crate) async fn for_people(
        &self,
        memory: &Memory,
        mut addresses: Vec<KeyAddress>,
    ) -> Result<Vec<Person>, NotDone> {
        let mut seen = std::collections::HashSet::new();
        addresses.retain(|one| seen.insert(one.clone()));
        let mut here = self.here().await?;
        here.records.retain(|one| seen.contains(&one.address));
        let is_theirs = |mark: &PeerKeyMark| {
            let mut records = here.records.iter();
            records.any(|one| one.kind == mark.key.kind() && one.name == *mark.key.name())
        };
        let marks = std::mem::take(&mut here.marks);
        here.marks = marks.into_iter().filter(|mark| is_theirs(mark)).collect();
        self.look_at_new(memory, &here).await?;
        let now = seconds(SystemTime::now());
        for (mark, address) in here.unvouched(memory, now) {
            self.look_for_voucher(memory, &here, &mark, &address)
                .await?;
        }
        let known = here.by_person(memory);
        let person = |address: KeyAddress| {
            let keys = known.get(&address).into_iter().flatten();
            let keys = keys.map(|one| candidate(&here.key(memory, &address, one, now)));
            Person {
                keys: keys.collect(),
                address,
            }
        };
        Ok(addresses.into_iter().map(person).collect())
    }

    async fn here(&self) -> Result<Here, NotDone> {
        let store = &self.store;
        let mut records = store.peer_records(None).await?;
        records.retain(is_seen);
        let mut addresses: Vec<_> = records.iter().map(|one| one.address.clone()).collect();
        addresses.dedup();
        Ok(Here {
            marks: store.peer_key_marks().await?,
            companies: store.trusted_companies().await?,
            withdrawn: store.withdrawn_certificates().await?,
            always: store.always_encrypted(addresses).await?,
            records,
        })
    }

    /// Finds out what the keys say of themselves, as far as that isn't known yet.
    async fn look_at_new(&self, memory: &Memory, here: &Here) -> Result<(), NotDone> {
        let is_new = |mark: &&PeerKeyMark| !memory.has_looked_at(mark);
        let mut new = here.marks.iter().filter(is_new).peekable();
        while new.peek().is_some() {
            let (mut size, mut batch) = (0, Vec::new());
            while size < BATCH && batch.len() < KEYS {
                let Some(mark) = new.next() else {
                    break;
                };
                match self.store.peer_key(mark.key.clone()).await {
                    Ok(Some(key)) => {
                        size += key.public.len();
                        batch.push((key.key, key.revision, key.public));
                    }
                    // It went meanwhile.
                    Ok(None) => {}
                    // It comes again with the next mail.
                    Err(my_mail_store::StoreError::KeyDamaged(_)) => {
                        locked(&memory.facts).insert(mark.key.clone(), (mark.revision, None));
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            let keys = batch
                .iter()
                .map(|(key, _, public)| (key.kind(), &public[..]));
            let keys: Vec<_> = keys.collect();
            let bench = self.smith.bench(For::Eyes).await;
            let looked = bench.look_at_all(&keys, SystemTime::now()).await?;
            drop(bench);
            let mut facts = locked(&memory.facts);
            for ((key, revision, _), found) in batch.into_iter().zip(looked) {
                facts.insert(key, (revision, found));
            }
        }
        Ok(())
    }

    async fn look_for_voucher(
        &self,
        memory: &Memory,
        here: &Here,
        mark: &PeerKeyMark,
        address: &KeyAddress,
    ) -> Result<(), NotDone> {
        let key = match self.store.peer_key(mark.key.clone()).await {
            Ok(Some(key)) => key,
            Ok(None) | Err(my_mail_store::StoreError::KeyDamaged(_)) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let companies = here.companies.iter().map(|one| one.certificate.clone());
        // Nobody vouches with a certificate that was taken back, or with a key that somebody else may have. An authority has several with
        // one key: the store says which of them are meant.
        let mut above = Vec::new();
        for one in key.above {
            let is_back = match certificate_ref(&one) {
                Some(its) => self.store.key_withdrawal(its).await?.is_some(),
                None => false,
            };
            if !is_back {
                above.push(one);
            }
        }
        let now = SystemTime::now();
        let bench = self.smith.bench(For::Eyes).await;
        let by = bench
            .voucher(
                &key.public,
                &above,
                companies.collect(),
                address.as_str(),
                now,
            )
            .await?;
        drop(bench);
        let vouched = Vouched {
            revision: mark.revision,
            companies: here.companies.iter().map(|one| one.id).collect(),
            withdrawn: here.withdrawn.clone(),
            day: seconds(now) / DAY,
            by,
        };
        locked(&memory.vouched).insert((mark.key.clone(), address.clone()), vouched);
        Ok(())
    }

    /// What the user found when comparing this key with the person it is said to be of.
    pub(super) async fn say(
        &self,
        address: &str,
        key: &KeyRef,
        word: KeyWord,
    ) -> Result<(), NotDone> {
        let who = whose(address)?;
        let said = (self.store).say_of_peer_key(who, key.clone(), word, Timestamp::now());
        Ok(said.await?)
    }

    /// "Always encrypt to …".
    pub(crate) async fn always(&self, address: &str, is_on: bool) -> Result<(), NotDone> {
        Ok(self.store.always_encrypt(whose(address)?, is_on).await?)
    }

    /// "Save as a file…". The user chose the place, and agreed if something was there.
    pub(super) async fn save_public(
        &self,
        key: &KeyRef,
        to: std::path::PathBuf,
    ) -> Result<(), NotDone> {
        let found = self.store.peer_key(key.clone()).await?;
        let found = found.ok_or(NotDone::Changed)?;
        let bench = self.smith.bench(For::Eyes).await;
        let file = bench.public_file(key.kind(), &found.public)?;
        drop(bench);
        Ok(backup::write(to, file).await?.put().await?)
    }

    /// "Remove" on a person's page. `task` is by what it can be undone.
    pub(super) async fn remove_person(
        &self,
        task: KeysTask,
        address: &str,
        memory: &Memory,
    ) -> Result<(), NotDone> {
        let who = whose(address)?;
        let removed = self.store.remove_peer(who.clone()).await?;
        memory.note(task, Gone::Person(who, removed));
        Ok(())
    }

    /// "Remove" on a company's row. As often as it is pressed: one that isn't trusted isn't.
    pub(super) async fn distrust(
        &self,
        task: KeysTask,
        company: CompanyId,
        memory: &Memory,
    ) -> Result<(), NotDone> {
        let all = self.store.trusted_companies().await?;
        let here = all.into_iter().find(|one| one.id == company);
        self.store.distrust_company(company).await?;
        if let Some(here) = here {
            memory.note(task, Gone::Company(here));
        }
        Ok(())
    }

    /// "Undo" after one of the two.
    pub(super) async fn undo(&self, removal: KeysTask, memory: &Memory) -> Result<(), NotDone> {
        match memory.removed(removal).ok_or(NotDone::Changed)? {
            Gone::Person(who, removed) => self.bring_back(&who, removed).await?,
            Gone::Company(TrustedCompany {
                certificate, since, ..
            }) => {
                self.store.trust_company(certificate, since).await?;
            }
        }
        // Only now: what failed can be tried again.
        locked(&memory.removed).retain(|(number, _)| *number != removal);
        Ok(())
    }

    async fn bring_back(&self, who: &KeyAddress, removed: RemovedPeer) -> Result<(), NotDone> {
        for record in removed.records.iter().filter(|one| is_seen(one)) {
            let is_it = |key: &KeyRef| key.kind() == record.kind && *key.name() == record.name;
            let keys = removed.keys.iter().filter(|one| is_it(&one.key));
            for key in keys {
                self.put_back(who, key, record).await?;
                let seen = self.store.peer_key_seen(
                    who.clone(),
                    key.key.clone(),
                    record.source,
                    record.last_seen,
                );
                seen.await?;
                if let Some(at) = record.found_at {
                    let store = &self.store;
                    let said =
                        store.say_of_peer_key(who.clone(), key.key.clone(), record.found, at);
                    said.await?;
                }
            }
        }
        Ok(())
    }

    /// Writes a key that was removed as it was, put together with what came of it since.
    async fn put_back(
        &self,
        who: &KeyAddress,
        key: &my_mail_store::PeerKey,
        record: &PeerRecord,
    ) -> Result<(), NotDone> {
        for _ in 0..TRIES {
            let here = self.store.peer_key(key.key.clone()).await?;
            let bench = self.smith.bench(For::Eyes).await;
            let public = match &here {
                Some(here) => {
                    with_what_came(&*bench, key.key.kind(), &here.public, &key.public).await?
                }
                None => bench.cleaned(key.key.kind(), &key.public).await?,
            };
            drop(bench);
            let new = NewPeerKey {
                key: key.key.clone(),
                public,
                above: key.above.clone(),
                from: here.map(|here| here.revision),
                addresses: vec![who.clone()],
                source: record.source,
                at: record.first_seen,
            };
            match self.store.keep_peer_key(new).await {
                Ok(Kept::Here(_)) => return Ok(()),
                Ok(Kept::NoRoom(_)) => return Err(Fault::TooLarge.into()),
                Err(my_mail_store::StoreError::KeyChanged) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(NotDone::Changed)
    }

    /// "Add from a file…" on the page: the keys of everybody who is in it. If there are none, but a certificate that can vouch for others,
    /// nothing is done and the user is asked.
    pub(super) async fn add_people(
        &self,
        task: KeysTask,
        file: &[u8],
        memory: &Memory,
    ) -> Result<KeysDone, NotDone> {
        let bench = self.smith.bench(For::Eyes).await;
        let found = bench.whose(file, SystemTime::now()).await?;
        drop(bench);
        let (mut kept, mut not_kept) = (Vec::new(), Vec::new());
        for who in &found.people {
            let address = who.as_str().to_owned();
            match self.add_from_file(&address, file).await {
                Ok(()) => kept.push(address),
                Err(why @ (NotDone::Over(_) | NotDone::NotTheirs | NotDone::NobodysKey)) => {
                    not_kept.push((address, why.into()));
                }
                // What came before it is here, and the page shows that.
                Err(error) => return Err(error),
            }
        }
        if !found.people.is_empty() {
            return Ok(KeysDone::PeopleAdded { kept, not_kept });
        }
        let trusted = self.store.trusted_companies().await?;
        let (mut asks, mut offered, mut here) = (Vec::new(), Vec::new(), None);
        for one in found.authorities {
            if let Some(over) = one.over {
                not_kept.push((one.name.as_str().to_owned(), NotDone::Over(over).into()));
            } else if trusted.iter().any(|known| known.id == one.id) {
                here = Some(one.id);
            } else {
                offered.push(OfferedCompany {
                    id: one.id,
                    name: one.name.clone(),
                    groups: one.groups.clone(),
                });
                asks.push(one);
            }
        }
        if !offered.is_empty() {
            *locked(&memory.asked) = Some((task, asks));
            return Ok(KeysDone::CompanyFound(offered));
        }
        if let Some(company) = here {
            return Ok(KeysDone::CompanyTrusted(company));
        }
        if !not_kept.is_empty() {
            return Ok(KeysDone::PeopleAdded { kept, not_kept });
        }
        Err(if found.are_certificates {
            NotDone::NoAuthority
        } else {
            NotDone::NobodysKey
        })
    }

    /// "Trust it", to the question with this number.
    pub(super) async fn trust(
        &self,
        asked: KeysTask,
        company: CompanyId,
        memory: &Memory,
    ) -> Result<(), NotDone> {
        let certificate = {
            let asked_about = locked(&memory.asked);
            let question = asked_about.as_ref().filter(|(number, _)| *number == asked);
            let one = question.and_then(|(_, all)| all.iter().find(|one| one.id == company));
            one.map(|one| one.certificate.clone())
        };
        let certificate = certificate.ok_or(NotDone::Changed)?;
        let trusted = self.store.trust_company(certificate, Timestamp::now());
        trusted.await?;
        Ok(())
    }
}

/// Which key of somebody is meant, and what is known of it.
struct OneKey<'a> {
    mark: &'a PeerKeyMark,
    record: &'a PeerRecord,
    facts: Option<PublicFacts>,
}

impl Here {
    /// Every key with every address it was seen with, by address.
    fn by_person(&self, memory: &Memory) -> BTreeMap<&KeyAddress, Vec<OneKey<'_>>> {
        let mut marks: HashMap<_, Vec<&PeerKeyMark>> = HashMap::new();
        for mark in &self.marks {
            let name = (mark.key.kind(), mark.key.name());
            marks.entry(name).or_default().push(mark);
        }
        let mut people: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for record in &self.records {
            let keys = marks.get(&(record.kind, &record.name));
            for mark in keys.into_iter().flatten() {
                people.entry(&record.address).or_default().push(OneKey {
                    mark,
                    record,
                    facts: memory.facts_of(mark),
                });
            }
        }
        people
    }

    /// The certificates of which nobody has looked yet whether somebody vouches for them.
    fn unvouched(&self, memory: &Memory, now: i64) -> Vec<(PeerKeyMark, KeyAddress)> {
        let mut wanted = Vec::new();
        for (address, keys) in self.by_person(memory) {
            for one in keys {
                let which = (one.mark, address);
                if one.mark.key.kind() == KeyKind::Smime
                    && one.record.found == KeyWord::Nothing
                    && memory.voucher_of(which, self, now).is_none()
                {
                    wanted.push((one.mark.clone(), address.clone()));
                }
            }
        }
        wanted
    }

    fn page(&self, memory: &Memory, now: i64) -> PeoplePage {
        let people = self.by_person(memory).into_iter();
        let people = people.map(|(address, keys)| self.person(memory, address, &keys, now));
        let mut people: Vec<_> = people.collect();
        let by = |one: &PersonRow| {
            let shown = match one.name.as_str() {
                "" => &one.address,
                name => name,
            };
            (shown.to_lowercase(), one.address.clone())
        };
        people.sort_by_cached_key(by);
        let companies = self.companies.iter().map(|one| CompanyRow {
            id: one.id,
            name: locksmith::name_of(&one.certificate),
            since: one.since,
            ended: locksmith::end_of(&one.certificate).filter(|end| *end <= now),
        });
        PeoplePage {
            people,
            companies: companies.collect(),
            problem: None,
        }
    }

    fn person(
        &self,
        memory: &Memory,
        address: &KeyAddress,
        keys: &[OneKey<'_>],
        now: i64,
    ) -> PersonRow {
        let mut rows: Vec<PersonKey> = keys
            .iter()
            .map(|one| self.key(memory, address, one, now))
            .collect();
        // The one that is used first, then the newest first.
        let person = Person {
            address: address.clone(),
            keys: rows.iter().map(candidate).collect(),
        };
        let ways = [KeyKind::OpenPgp, KeyKind::Smime];
        let mut picks: Vec<_> = ways.iter().filter_map(|way| person.pick(*way)).collect();
        picks.sort_by_key(|pick| (!pick.asks_first, !pick.is_known));
        let asks_first = picks.first().is_some_and(|pick| pick.asks_first);
        let first = picks.first().map(|pick| pick.key.clone());
        rows.sort_by_key(|one| {
            let is_first = Some(&one.key) == first.as_ref();
            (!is_first, std::cmp::Reverse(one.first_seen))
        });
        PersonRow {
            address: address.as_str().to_owned(),
            name: name_for(address, keys, &rows),
            state: state_of(&rows, first.is_some(), asks_first),
            is_always: self.always.contains(address),
            keys: rows,
        }
    }

    fn key(&self, memory: &Memory, address: &KeyAddress, one: &OneKey<'_>, now: i64) -> PersonKey {
        let OneKey {
            mark,
            record,
            facts,
        } = one;
        let standing = match (record.found, record.found_at) {
            (KeyWord::Other, _) => KeyStanding::NotTheirs,
            (KeyWord::Same, Some(at)) => KeyStanding::Compared(at),
            _ if mark.key.kind() == KeyKind::OpenPgp => KeyStanding::Seen,
            _ => {
                let vouched = memory.voucher_of((mark, address), self, now);
                vouched.unwrap_or(KeyStanding::NotYet)
            }
        };
        let until = facts.as_ref().and_then(|facts| facts.until);
        let ended = until.filter(|until| *until <= now).map(KeyOver::Ended);
        // What my-mail knows of its withdrawal goes before what the copy that is here says.
        let over = match &mark.withdrawal {
            Some(known) => Some(KeyOver::Withdrawn {
                when: known.since.map(|since| since.unix_millis() / 1000),
                is_retired: known.why == WhyWithdrawn::Retired,
                is_unchecked: false,
            }),
            None => facts.as_ref().and_then(|facts| facts.over).or(ended),
        };
        PersonKey {
            key: mark.key.clone(),
            groups: groups_of(&mark.key),
            was_asked_for: was_asked_for(record.source),
            first_seen: record.first_seen,
            last_seen: record.last_seen,
            standing,
            over,
            is_read: facts.is_some(),
        }
    }
}

/// Which key a certificate (DER) is. `None` for what can't be read.
pub(crate) fn certificate_ref(certificate: &[u8]) -> Option<KeyRef> {
    let identity = Identity::of_certificate(certificate).ok()?;
    Some(KeyRef::smime(&identity.key, certificate))
}

/// What people compare: the fingerprint of a key, or the SHA-256 of a certificate.
pub(crate) fn groups_of(key: &KeyRef) -> String {
    locksmith::digits(match key.kind() {
        KeyKind::OpenPgp => key.name().as_bytes(),
        KeyKind::Smime => key.certificate(),
    })
}

/// Whether the user went for a key himself.
const fn was_asked_for(source: KeySource) -> bool {
    match source {
        KeySource::Domain | KeySource::PublicList | KeySource::File | KeySource::Own => true,
        KeySource::Mail | KeySource::MailOfAnother | KeySource::Authority | KeySource::Unknown => {
            false
        }
    }
}

fn candidate(one: &PersonKey) -> Candidate {
    Candidate {
        key: one.key.clone(),
        standing: match one.standing {
            KeyStanding::NotTheirs => Standing::NotTheirs,
            KeyStanding::Vouched(_) => Standing::Vouched,
            KeyStanding::Compared(_) => Standing::Compared,
            KeyStanding::Seen | KeyStanding::NotYet => Standing::Seen,
        },
        is_usable: one.is_read && one.over.is_none(),
        was_asked_for: one.was_asked_for,
        first_seen: one.first_seen.unix_millis(),
    }
}

/// What stands at a person: that of the key that is used, and if none can be, why.
fn state_of(rows: &[PersonKey], is_used: bool, asks_first: bool) -> PersonState {
    let known = |one: &PersonKey| match &one.standing {
        KeyStanding::NotYet => PersonState::NotYet,
        KeyStanding::NotTheirs => PersonState::NotTheirs,
        KeyStanding::Seen => PersonState::NotCompared,
        KeyStanding::Vouched(by) => PersonState::VouchedFor(by.clone()),
        KeyStanding::Compared(at) => PersonState::Compared(*at),
    };
    if asks_first {
        return PersonState::New;
    }
    let is_theirs = |one: &&PersonKey| one.standing != KeyStanding::NotTheirs;
    // A certificate nobody vouches for isn't used, and can be compared.
    let good = |one: &&PersonKey| is_theirs(one) && one.over.is_none();
    let first = if is_used {
        rows.first()
    } else {
        rows.iter().find(good)
    };
    if let Some(first) = first {
        return known(first);
    }
    let over = rows.iter().find(is_theirs).and_then(|one| one.over);
    over.map_or(PersonState::NotTheirs, PersonState::Over)
}

/// The name the first key that has one for this address says. **Anybody can write any name into a key**: it stands beside the address, and
/// one that looks like an address isn't shown at all.
fn name_for(address: &KeyAddress, keys: &[OneKey<'_>], rows: &[PersonKey]) -> DisplayName {
    let is_theirs = |one: &&PersonKey| one.standing != KeyStanding::NotTheirs;
    let theirs = rows.iter().filter(is_theirs);
    let others = rows.iter().filter(|one| !is_theirs(one));
    let named = theirs.chain(others).find_map(|row| {
        let one = keys.iter().find(|one| one.mark.key == row.key)?;
        let names = &one.facts.as_ref()?.names;
        let mut names = names.iter().filter(|(_, whose)| whose == address);
        names
            .find(|(name, _)| !name.is_empty() && !name.looks_like_address())
            .map(|(name, _)| name.clone())
    });
    named.unwrap_or_else(|| DisplayName::new(""))
}
