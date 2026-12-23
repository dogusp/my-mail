//! From an answer to what may be offered.

use std::time::SystemTime;

use my_mail_seal::facts::{Address, PgpKey};
use my_mail_seal::pgp::{Fingerprint, PublicKeys};
use my_mail_seal::verdict::{Known, Record};
use my_mail_seal::{Error, Seals};

use crate::Problem;

/// The most keys of one answer that are looked at. A domain has one or two for an address.
const KEYS: usize = 10;

/// Where a key was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
}

/// What came of looking.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Search {
    /// Keys that mail can be encrypted for.
    pub offers: Vec<Offer>,
    /// Keys that have ended or were taken back. **Never offered**; but one that is known already is so from now on.
    pub over: Vec<Offer>,
    /// Places that told nothing, and why. Without an offer, "No key found" is only true if there are none.
    pub problems: Vec<(Place, Problem)>,
}

impl Search {
    pub(crate) fn add(&mut self, other: Self) {
        self.offers.extend(other.offers);
        self.over.extend(other.over);
        self.problems.extend(other.problems);
    }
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
    let mut search = Search::default();
    let mut wanted = keys.only_for(address).each();
    wanted.truncate(KEYS);
    for public in wanted {
        let looked = seals.look_at(&public, now).await?;
        let Some(key) = looked.into_iter().next().flatten() else {
            continue;
        };
        let is_theirs = |one: &String| Address::read(one).as_ref() == Some(address);
        if !key.addresses.iter().any(is_theirs) {
            continue;
        }
        let is_usable = key.encrypts && key.withdrawn.is_none();
        let offer = Offer { public, key, place };
        if is_usable {
            search.offers.push(offer);
        } else {
            search.over.push(offer);
        }
    }
    Ok(search)
}
