//! From an answer to what may be offered.

use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use my_mail_seal::facts::{Address, PgpKey, Withdrawn};
use my_mail_seal::pgp::{Fingerprint, PublicKeys};
use my_mail_seal::verdict::{Known, Record};
use my_mail_seal::{Error, Seals};

use crate::Problem;

/// The most keys of one answer for one address. A domain has one or two; from somebody who sends more nothing is taken, as
/// passing over some would hide the one that counts.
const KEYS: usize = 100;

/// Where a key was found, in the order of what is shown first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Place {
    /// At the servers of the mail domain.
    Domain,
    /// On keys.openpgp.org.
    PublicList,
    /// In a mail from this address.
    Mail,
    /// In an encrypted mail in which somebody sent the keys of all its readers along.
    MailOfAnother,
}

/// A key that may be somebody's. **Nobody has checked that it is.**
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Offer {
    /// The key, with names for the wanted address only.
    pub public: PublicKeys,
    /// What it says of itself. Its [name](PgpKey::name) is the fingerprint, which is shown with the offer.
    pub key: PgpKey,
    /// Where it was found.
    pub place: Place,
}

impl Offer {
    /// How it stands to the keys that are known for this address. Only [`Known::First`] and [`Known::Seen`] are a plain offer.
    /// With [`Known::Changed`] another key was compared before: **that one stays**, and the warning about a changed key is
    /// shown. [`Known::Denied`] was found not to be theirs, and is not offered.
    #[must_use]
    pub fn known(&self, records: &[Record<Fingerprint>]) -> Known {
        Known::of(&self.key.name, records)
    }

    /// Why it is over at this time, or `None` if messages can be encrypted for it.
    #[must_use]
    pub fn over(&self, now: SystemTime) -> Option<Over> {
        over(&self.key, now)
    }
}

/// Why this key is over at this time, or `None` if messages can be encrypted for it.
#[must_use]
pub fn over(key: &PgpKey, now: SystemTime) -> Option<Over> {
    if let Some(withdrawn) = key.withdrawn {
        return Some(Over::Withdrawn(withdrawn));
    }
    if key.encrypts {
        return None;
    }
    let now = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let is_past = |end: &i64| u64::try_from(*end).is_ok_and(|end| end <= now);
    let end = key.encrypts_until.filter(is_past);
    Some(end.map_or(Over::NotForMail, Over::Ended))
}

/// Why nothing can be encrypted for a key that was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    /// It was taken back.
    Withdrawn(Withdrawn),
    /// It ended then, in seconds since 1970.
    Ended(i64),
    /// It is not for encrypting, or not in a way that my-mail uses.
    NotForMail,
}

/// What came of looking.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Search {
    /// Keys that mail can be encrypted for, those of the domain first.
    pub offers: Vec<Offer>,
    /// Copies of keys that [are over](Offer::over), each with its place. **Never offered.** A key that is known already is over
    /// from now on, unless it is among the offers too: then it was renewed ([`PgpKey::said`]), and this copy is an older one.
    pub over: Vec<Offer>,
    /// Keys that said in the same second that they are over and that they are not ([`PgpKey::is_unclear`]).
    /// **Not offered.**
    pub unclear: Vec<Offer>,
    /// Places that told nothing, and why, also beside an offer: what such a place knows of the key is not known then. Without an offer, "No key found" is only true if there are none.
    pub problems: Vec<(Place, Problem)>,
}

/// Everything that came, from every place, before anything is judged.
#[derive(Debug, Default)]
pub(crate) struct Copies(Vec<Found>);

/// One copy of a key, with names for the wanted address only.
#[derive(Debug, Clone)]
struct Found {
    name: Fingerprint,
    public: PublicKeys,
    place: Place,
    /// Whether it has a name for the address. Whether that is the key's own is found later.
    has_name: bool,
}

impl Copies {
    /// Takes in what a place gave for this address.
    pub(crate) fn take(&mut self, keys: &PublicKeys, address: &Address, place: Place) {
        for (public, has_name) in keys.without_others(address) {
            // One of a kind nobody knows can't be offered.
            if let [Some(name)] = public.names()[..] {
                self.0.push(Found {
                    name,
                    public,
                    place,
                    has_name,
                });
            }
        }
    }

    /// Leaves the keys of which some copy has a name for the address. The other copies of these stay, as one of them may say
    /// that the key was taken back.
    fn only_wanted(&mut self) {
        let named = self.0.iter().filter(|one| one.has_name);
        let named: HashSet<_> = named.map(|one| one.name).collect();
        self.0.retain(|one| named.contains(&one.name));
        // Twice the same tells nothing new.
        let mut seen = HashSet::new();
        self.0
            .retain(|one| one.has_name || seen.insert((one.place, one.public.all().to_vec())));
    }

    /// Drops what came from a place that gave too much, and names it.
    fn within_bounds(&mut self) -> Vec<Place> {
        let mut counts = BTreeMap::new();
        for one in &self.0 {
            *counts.entry(one.place).or_insert(0) += 1;
        }
        counts.retain(|_, count| *count > KEYS);
        self.0.retain(|one| !counts.contains_key(&one.place));
        counts.into_keys().collect()
    }
}

impl Search {
    /// Decides what is offered of all that came.
    ///
    /// A place may have a copy from before, or one that lacks something. So **all copies of a key are put together first, and
    /// the whole is judged**: what was taken back in one of them is so for good, and of two words about its end the later
    /// counts. A single copy only tells where something stands.
    ///
    /// # Errors
    /// As for [`Seals::look_at`].
    pub(crate) async fn judge(
        &mut self,
        mut copies: Copies,
        address: &Address,
        seals: &Seals,
        now: SystemTime,
    ) -> Result<(), Error> {
        copies.only_wanted();
        let too_much = copies.within_bounds();
        let too_much = too_much.into_iter().map(|one| (one, Problem::Unexpected));
        self.problems.extend(too_much);

        let looked = look(seals, copies.0.iter().map(|one| &one.public), now).await?;
        let mut keys: Vec<(Fingerprint, Vec<(Offer, bool)>)> = Vec::new();
        for (copy, key) in copies.0.into_iter().zip(looked) {
            let Some(key) = key else {
                continue;
            };
            let is_theirs = is_for(&key, address);
            let (public, place) = (copy.public, copy.place);
            let offer = Offer { public, key, place };
            match keys.iter_mut().find(|(name, _)| *name == copy.name) {
                Some((_, all)) => all.push((offer, is_theirs)),
                None => keys.push((copy.name, vec![(offer, is_theirs)])),
            }
        }

        let mut joined = Vec::new();
        for (_, all) in keys {
            let mut parts = all.iter().map(|(one, _)| &one.public);
            let first = parts.next().cloned().unwrap_or_default();
            if let Some(whole) = parts.try_fold(first, |whole, one| whole.merged(one)) {
                joined.push((whole, all));
            } else {
                // Too much for one key: nothing can be said of it.
                self.problems.push((all[0].0.place, Problem::Unexpected));
                self.tell_what_is_over(&all, now);
            }
        }
        // A key of which there is one copy has been looked at already.
        let of_several = joined.iter().filter(|(_, all)| all.len() > 1);
        let looked = look(seals, of_several.map(|(whole, _)| whole), now).await?;
        let mut looked = looked.into_iter();
        for (public, all) in joined {
            self.tell_what_is_over(&all, now);
            let key = match &all[..] {
                [(one, _)] => Some(one.key.clone()),
                _ => looked.next().flatten(),
            };
            let Some(key) = key else {
                self.problems.push((all[0].0.place, Problem::Unexpected));
                continue;
            };
            self.sort_in(public, key, &all, address, now);
        }
        self.offers.sort_by_key(|one| one.place);
        Ok(())
    }

    /// Names the copies that are over by themselves.
    fn tell_what_is_over(&mut self, all: &[(Offer, bool)], now: SystemTime) {
        let over = all
            .iter()
            .filter(|(one, is_theirs)| *is_theirs && one.over(now).is_some());
        self.over.extend(over.map(|(one, _)| one.clone()));
    }

    /// Decides about one key, of which this is the whole.
    fn sort_in(
        &mut self,
        public: PublicKeys,
        key: PgpKey,
        all: &[(Offer, bool)],
        address: &Address,
        now: SystemTime,
    ) {
        if !is_for(&key, address) {
            return;
        }
        let is_back = |one: &Offer| one.key.withdrawn.is_some();
        if key.withdrawn.is_some() {
            let is_told = all
                .iter()
                .any(|(one, is_theirs)| *is_theirs && is_back(one));
            // A copy without her name said it, or only the copies together do.
            if !is_told {
                let from = all.iter().find(|(one, _)| is_back(one));
                let place = from.map_or(all[0].0.place, |(one, _)| one.place);
                self.over.push(Offer { public, key, place });
            }
            return;
        }
        // The first place that was asked and has a copy that goes on.
        let theirs = || all.iter().filter(|(_, is_theirs)| *is_theirs);
        let best = theirs().find(|(one, _)| one.over(now).is_none());
        let best = best.or_else(|| theirs().next());
        let place = best.map_or(all[0].0.place, |(one, _)| one.place);
        let offer = Offer { public, key, place };
        if offer.key.is_unclear {
            self.unclear.push(offer);
        } else if offer.over(now).is_none() {
            self.offers.push(offer);
        }
    }
}

/// Looks at these keys, one each.
async fn look(
    seals: &Seals,
    keys: impl Iterator<Item = &PublicKeys>,
    now: SystemTime,
) -> Result<Vec<Option<PgpKey>>, Error> {
    let all = PublicKeys::together(keys);
    if all.all().is_empty() {
        return Ok(vec![]);
    }
    seals.look_at(&all, now).await
}

/// Whether a key bears this address, by its own word.
fn is_for(key: &PgpKey, address: &Address) -> bool {
    let mut all = key.addresses.iter();
    all.any(|one| Address::read(one).as_ref() == Some(address))
}

/// The public half of a key of our own as others get it: with this address alone. `None` if it has no such name, if it
/// is not the key that `own` is about, or if mail for it could not be read here ([`PgpKey::encrypts`]). One that was taken
/// back goes out all the same: that is how others learn of it.
pub(crate) fn for_others(
    public: &PublicKeys,
    own: &PgpKey,
    address: &Address,
) -> Option<PublicKeys> {
    let public = public.only_for(address);
    let is_meant = public.names() == [Some(own.name)];
    (is_meant && (own.encrypts || own.withdrawn.is_some())).then_some(public)
}

/// What may be offered of these keys for this address: those that bear it, by their own word. All names for other
/// addresses are dropped before anything is looked at.
///
/// # Errors
/// As for [`Seals::look_at`].
pub async fn offers(
    seals: &Seals,
    keys: &PublicKeys,
    address: &Address,
    place: Place,
    now: SystemTime,
) -> Result<Search, Error> {
    let (mut search, mut copies) = (Search::default(), Copies::default());
    copies.take(keys, address, place);
    search.judge(copies, address, seals, now).await?;
    Ok(search)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use my_mail_seal::facts::WhyWithdrawn;

    use super::*;

    #[test]
    fn why_a_key_is_over_is_told() {
        let mut offer = Offer {
            public: PublicKeys::default(),
            key: PgpKey {
                name: Fingerprint::V4([1; 20]),
                names: vec![],
                addresses: vec![],
                made: 0,
                ended: None,
                withdrawn: None,
                signs: true,
                encrypts: false,
                encrypts_until: None,
                said: None,
                is_unclear: false,
                subkeys: vec![],
            },
            place: Place::Domain,
        };
        let now = UNIX_EPOCH + Duration::from_secs(100);
        for (until, over) in [
            (None, Over::NotForMail),
            // It goes on, and is of no use all the same.
            (Some(101), Over::NotForMail),
            (Some(100), Over::Ended(100)),
            (Some(-1), Over::NotForMail),
        ] {
            offer.key.encrypts_until = until;
            assert_eq!(offer.over(now), Some(over));
        }
        offer.key.encrypts = true;
        assert_eq!(offer.over(now), None);
        let withdrawn = Withdrawn {
            when: None,
            why: WhyWithdrawn::Retired,
        };
        offer.key.withdrawn = Some(withdrawn);
        assert_eq!(offer.over(now), Some(Over::Withdrawn(withdrawn)));
    }
}
