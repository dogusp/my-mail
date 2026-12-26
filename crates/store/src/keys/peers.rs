//! The keys of others, what was seen of whom, what the user said of it, and which keys were taken back.
//!
//! A key is here once, whoever uses it. Which address it was seen with is a record of its own, and what the user found when
//! comparing hangs on that: a key is somebody's or not, whatever else is known of it.
//!
//! - **What the user said is changed by the user only.** A key that is seen again, or comes with more, leaves it as it is.
//! - **Two halves of one key are put together outside**, as the store can't read keys. So whoever writes says which
//!   [`revision`](PeerKey::revision) it was made from, and nothing that came in between is lost.
//! - **A withdrawal is never forgotten**: not with the key, not with the record, and not by another one that sounds better.
//!   **One that can't be read any more counts as the worst**, and so does a word on somebody's key, until the user decides
//!   ([`KeyStore::say_key_is_good`], [`KeyStore::say_of_peer_key`]).
//! - Keys come with every signed mail, from whoever sends one. How many are kept says [`limits`].

use std::collections::HashSet;
use std::sync::{MutexGuard, PoisonError};

use my_mail_model::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Row, params};

use super::file::{self, unreadable};
use super::limits::{self, Kept};
use super::records::{self, Doubt, Pair, RECORD, Seen, Sum};
use super::{KeyAddress, KeyKind, KeyName, KeyRef, KeyStore, Old, Refused, check_sum, join, split};
use crate::StoreError;
use crate::db::Db;

/// Something with a few values, each with a word in the database.
macro_rules! words {
    ($name:ident { $($value:ident = $word:literal),+ $(,)? }) => {
        impl $name {
            const fn word(self) -> &'static str {
                match self { $(Self::$value => $word),+ }
            }
        }

        impl ToSql for $name {
            fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
                self.word().to_sql(to)
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                match value.as_str()? {
                    $($word => Ok(Self::$value),)+
                    _ => Err(FromSqlError::InvalidType),
                }
            }
        }
    };
}

/// Where a key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeySource {
    /// From the servers of the address's domain.
    Domain,
    /// From the public list (keys.openpgp.org).
    PublicList,
    /// In a mail from the address.
    Mail,
    /// In an encrypted mail in which somebody sent the keys of all its readers along.
    MailOfAnother,
    /// From a file the user brought in.
    File,
    /// It is our own.
    Own,
    /// From whoever issued the certificate: only of a withdrawal, which the user had looked up.
    Authority,
    /// It can't be said any more: only of a withdrawal that is in doubt, as its record is damaged.
    Unknown,
}

impl KeySource {
    /// How much it says, the more the better: who asked for a key and got it from where it belongs knows more than who was sent
    /// one.
    const fn weight(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::MailOfAnother => 1,
            Self::Mail => 2,
            Self::PublicList => 3,
            Self::Domain => 4,
            Self::File => 5,
            Self::Authority => 6,
            Self::Own => 7,
        }
    }

    /// The one of the two that says more.
    pub(super) fn or(self, other: Self) -> Self {
        if other.weight() > self.weight() {
            other
        } else {
            self
        }
    }
}

words!(KeySource {
    Domain = "domain",
    PublicList = "public_list",
    Mail = "mail",
    MailOfAnother = "mail_of_another",
    File = "file",
    Own = "own",
    Authority = "authority",
    Unknown = "unknown",
});

/// What the user found when comparing a key with somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyWord {
    /// It was never compared.
    Nothing,
    /// It is the same: the key is theirs.
    Same,
    /// It is another: the key is not theirs.
    Other,
}

words!(KeyWord {
    Nothing = "nothing",
    Same = "same",
    Other = "other",
});

/// Why a key was taken back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WhyWithdrawn {
    /// Somebody else may have it, or it is a key of OpenPGP and nobody said why. No signature of it counts, in whatever certificate.
    Unsafe,
    /// Of a certificate alone: whoever issued it gave another reason, or none. No signature counts, but it says nothing of another
    /// certificate with the same key, such as the one it was renewed with.
    Other,
    /// It was replaced, or is no longer used. What was signed before still counts.
    Retired,
}

words!(WhyWithdrawn {
    Unsafe = "unsafe",
    Other = "other",
    Retired = "retired",
});

/// A key that was taken back, certainly. A withdrawal that can't be checked yet is none: it is seen in the key each time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyWithdrawal {
    /// Which key, or certificate.
    pub key: KeyRef,
    /// Why.
    pub why: WhyWithdrawn,
    /// Since when, if it is known.
    pub since: Option<Timestamp>,
    /// Where that was said.
    pub source: KeySource,
    /// When my-mail heard of it.
    pub learnt_at: Timestamp,
}

/// Somebody's key, as it was found.
#[derive(Clone)]
pub struct NewPeerKey {
    /// Which it is.
    pub key: KeyRef,
    /// The key, put together with what was here before, or the certificate.
    pub public: Vec<u8>,
    /// The certificates above it, from the nearest on. None for OpenPGP.
    pub above: Vec<Vec<u8>>,
    /// The [`revision`](PeerKey::revision) it was put together with, or none if there was no such key.
    pub from: Option<i64>,
    /// The addresses it was seen with.
    pub addresses: Vec<KeyAddress>,
    /// Where.
    pub source: KeySource,
    /// When.
    pub at: Timestamp,
}

impl std::fmt::Debug for NewPeerKey {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NewPeerKey")
            .field("key", &self.key)
            .field("source", &self.source)
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}

/// Somebody's key, as it is here.
#[derive(Clone, PartialEq, Eq)]
pub struct PeerKey {
    /// Which it is.
    pub key: KeyRef,
    /// The key or certificate.
    pub public: Vec<u8>,
    /// The certificates above it, from the nearest on.
    pub above: Vec<Vec<u8>>,
    /// The best place it came from.
    pub source: KeySource,
    /// When.
    pub first_seen: Timestamp,
    /// Another number after each change.
    pub revision: i64,
    /// If it was taken back.
    pub withdrawal: Option<KeyWithdrawal>,
}

impl std::fmt::Debug for PeerKey {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PeerKey")
            .field("key", &self.key)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// That a key was seen with an address, and what the user said of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerRecord {
    /// The address.
    pub address: KeyAddress,
    /// Which way to encrypt the key is for.
    pub kind: KeyKind,
    /// The key. For S/MIME it can be in several certificates.
    pub name: KeyName,
    /// The best place it was seen in.
    pub source: KeySource,
    /// When.
    pub first_seen: Timestamp,
    /// When it was seen last.
    pub last_seen: Timestamp,
    /// What the user said.
    pub found: KeyWord,
    /// When, if the user said something.
    pub found_at: Option<Timestamp>,
}

/// That a key is here, without what is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerKeyMark {
    /// Which it is.
    pub key: KeyRef,
    /// Another number after each change.
    pub revision: i64,
    /// If it was taken back.
    pub withdrawal: Option<KeyWithdrawal>,
}

/// What was here of somebody, before it was [removed](KeyStore::remove_peer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedPeer {
    /// The keys.
    pub keys: Vec<PeerKey>,
    /// What was seen of them with the address, and what the user said.
    pub records: Vec<PeerRecord>,
}

fn time(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

pub(super) const WITHDRAWN: &str =
    "kind, name, certificate, why, withdrawn_at, source, learnt_at, check_sum";

/// What is left of a withdrawal that can't be read, from the columns of [`WITHDRAWN`]. An error if nobody can tell of which key.
pub(super) fn doubt_of_withdrawal(row: &Row<'_>) -> rusqlite::Result<Doubt> {
    let subject = records::subject_of_withdrawal(row.get(0)?, &row.get(1)?);
    let computed = KeyWithdrawal::as_it_stands(row).ok().map(|one| one.sum());
    Doubt::of(row, subject, 7, computed)
}

impl KeyWithdrawal {
    fn as_it_stands(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: KeyRef::read(row, 0)?,
            why: row.get(3)?,
            since: row.get::<_, Option<i64>>(4)?.map(time),
            source: row.get(5)?,
            learnt_at: time(row.get(6)?),
        })
    }

    /// From the columns of [`WITHDRAWN`], or `None` if it isn't what was written.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let one = Self::as_it_stands(row)?;
        Ok((row.get::<_, Vec<u8>>(7)? == one.sum()).then_some(one))
    }

    /// Its check sum.
    pub(super) fn sum(&self) -> Sum {
        let since = self.since.map(|at| at.unix_millis().to_be_bytes());
        check_sum(&[
            self.key.kind.as_str().as_bytes(),
            self.key.name.as_bytes(),
            &self.key.certificate,
            self.why.word().as_bytes(),
            since.as_ref().map_or(&[], |since| &since[..]),
            self.source.word().as_bytes(),
            &self.learnt_at.unix_millis().to_be_bytes(),
        ])
    }

    /// Something was there of this key and can't be read. It may have been the worst.
    fn in_doubt(key: &KeyRef) -> Self {
        Self {
            key: key.clone(),
            why: WhyWithdrawn::Unsafe,
            since: None,
            source: KeySource::Unknown,
            learnt_at: time(0),
        }
    }

    /// Whether this one counts and not the other, which is of the same key: the worse, then the earlier.
    pub(super) fn is_before(&self, other: &Self) -> bool {
        let rank = |one: &Self| {
            let since = one.since.map(Timestamp::unix_millis);
            (
                one.why,
                since.is_none(),
                since,
                one.learnt_at.unix_millis(),
                std::cmp::Reverse(one.source.weight()),
            )
        };
        rank(self) < rank(other)
    }
}

/// Notes a withdrawal. The worse reason stays, and with it what is known of it. Of two that are alike it is the first, unless
/// the later one says since when, or since an earlier time. False if nothing changed.
///
/// What is in doubt stays so, unless what comes is as bad.
pub(super) fn withdraw(db: Db<'_>, new: &KeyWithdrawal) -> Result<bool, StoreError> {
    let here = db.first(
        &format!("SELECT {WITHDRAWN} FROM withdrawn_keys WHERE kind = ?1 AND name = ?2 AND certificate = ?3"),
        params![new.key.kind, new.key.name, new.key.certificate],
        |row| {
            Ok(match KeyWithdrawal::read(row) {
                Ok(Some(known)) => Ok(known),
                Ok(None) | Err(_) => Err((doubt_of_withdrawal(row)?, row.get::<_, String>(3).ok())),
            })
        },
    )?;
    let known = match here {
        Some(Err((doubt, why))) => {
            doubt.write(db)?;
            // The schema keeps a reason from being replaced by a better one, also where the rest of it is damaged.
            let reasons = [WhyWithdrawn::Unsafe, WhyWithdrawn::Other];
            let known = reasons
                .into_iter()
                .find(|one| why.as_deref() == Some(one.word()));
            if known.is_some_and(|known| known < new.why) {
                return Ok(true);
            }
            None
        }
        Some(Ok(known)) => Some(known),
        None => None,
    };
    if let Some(known) = known {
        if !new.is_before(&known) {
            return Ok(false);
        }
        records::write_passed(db, &known.sum())?;
    }
    write_withdrawal(db, new)?;
    Ok(true)
}

/// Writes a withdrawal over what is known of this key.
pub(super) fn write_withdrawal(db: Db<'_>, one: &KeyWithdrawal) -> Result<(), StoreError> {
    db.run(
        &format!(
            "INSERT INTO withdrawn_keys ({WITHDRAWN}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT (kind, name, certificate) DO UPDATE SET why = excluded.why, withdrawn_at = excluded.withdrawn_at, \
                 source = excluded.source, learnt_at = excluded.learnt_at, check_sum = excluded.check_sum"
        ),
        params![
            one.key.kind,
            one.key.name,
            one.key.certificate,
            one.why,
            one.since.map(Timestamp::unix_millis),
            one.source,
            one.learnt_at.unix_millis(),
            one.sum(),
        ],
    )?;
    Ok(())
}

/// What was said of this key, in whatever certificate. `None` for what can't be read.
fn withdrawals(db: Db<'_>, key: &KeyRef) -> Result<Vec<Option<KeyWithdrawal>>, StoreError> {
    db.all(
        &format!("SELECT {WITHDRAWN} FROM withdrawn_keys WHERE kind = ?1 AND name = ?2 ORDER BY certificate"),
        params![key.kind, key.name],
        |row| Ok(KeyWithdrawal::read(row).ok().flatten()),
    )
}

/// Whether this key was taken back. A certificate that is only no longer used, or was taken back for whatever its issuer didn't say,
/// says nothing of another with the same key. But a key that somebody else may have is lost in every certificate; the withdrawal then
/// names the one it was said of.
pub(super) fn withdrawal(db: Db<'_>, key: &KeyRef) -> Result<Option<KeyWithdrawal>, StoreError> {
    let all = withdrawals(db, key)?;
    let is_any_damaged = all.iter().any(Option::is_none);
    let all: Vec<KeyWithdrawal> = all.into_iter().flatten().collect();
    let of_this = |one: &&KeyWithdrawal| one.key == *key;
    let is_unsafe = |one: &&KeyWithdrawal| one.why == WhyWithdrawn::Unsafe;
    if let Some(worst) = (all.iter().find(|one| of_this(one) && is_unsafe(one)))
        .or_else(|| all.iter().find(is_unsafe))
    {
        return Ok(Some(worst.clone()));
    }
    let known: Vec<Sum> = all.iter().map(KeyWithdrawal::sum).collect();
    let subject = records::subject_of_withdrawal(key.kind, &key.name);
    if is_any_damaged || records::is_in_doubt(db, &subject, &known)? {
        return Ok(Some(KeyWithdrawal::in_doubt(key)));
    }
    Ok(all.iter().find(of_this).cloned())
}

/// What the user said of a key and an address, and the number of when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) found: KeyWord,
    pub(super) found_at: Option<i64>,
    /// 0 if the user never said anything.
    pub(super) said: i64,
}

impl Word {
    pub(super) const NONE: Self = Self {
        found: KeyWord::Nothing,
        found_at: None,
        said: 0,
    };
    pub(super) fn sum(&self, (address, kind, name): &Pair) -> [u8; 32] {
        let found_at = self.found_at.map(i64::to_be_bytes);
        check_sum(&[
            b"word",
            address.as_str().as_bytes(),
            kind.as_str().as_bytes(),
            name.as_bytes(),
            self.found.word().as_bytes(),
            found_at.as_ref().map_or(&[], |at| &at[..]),
            &self.said.to_be_bytes(),
        ])
    }

    /// The higher of two counts: what was said later. On two sides at once, the more careful.
    pub(super) fn rank(&self) -> (i64, u8, Option<i64>) {
        let careful = match self.found {
            KeyWord::Same => 0,
            KeyWord::Nothing => 1,
            KeyWord::Other => 2,
        };
        (self.said, careful, self.found_at)
    }
}

/// What is known of a key and an address.
struct Known {
    word: Word,
    seen: Seen,
    /// Whether something that can't be read was said of it, and the user said nothing since. It counts as "not theirs".
    is_in_doubt: bool,
}

/// What is known of a key and an address, for a step that writes it again: what can't be read of it is noted as a doubt.
fn record(db: Db<'_>, address: &KeyAddress, key: &KeyRef) -> Result<Option<Known>, StoreError> {
    let found = db.first(
        &format!(
            "SELECT {RECORD} FROM peer_records WHERE address = ?1 AND kind = ?2 AND name = ?3"
        ),
        params![address, key.kind, key.name],
        |row| {
            let (pair, word, seen) = records::read_record(row)?;
            let doubt = match word {
                Some(_) => None,
                None => records::doubt_of_word(row, &pair)?,
            };
            Ok((pair, word, seen, doubt))
        },
    )?;
    let Some((pair, word, seen, doubt)) = found else {
        return Ok(None);
    };
    if let Some(doubt) = doubt {
        doubt.write(db)?;
        file::touch(db)?;
    }
    let word = word.unwrap_or(Word::NONE);
    Ok(Some(Known {
        word,
        seen: seen.unwrap_or(Seen::FORGOTTEN),
        is_in_doubt: is_in_doubt(db, &pair, &word)?,
    }))
}

fn is_in_doubt(db: Db<'_>, pair: &Pair, word: &Word) -> Result<bool, StoreError> {
    records::is_in_doubt(db, &records::subject_of_word(pair), &[word.sum(pair)])
}

/// Of a key that was removed only this is left: that something said of it doesn't count any more.
fn is_forgotten(word: &Word, seen: &Seen) -> bool {
    *seen == Seen::FORGOTTEN && word.found == KeyWord::Nothing
}

/// A key that is here was seen with an address. What the user said of the two stays.
fn see(
    db: Db<'_>,
    address: &KeyAddress,
    key: &KeyRef,
    source: KeySource,
    at: Timestamp,
) -> Result<(), StoreError> {
    let known = record(db, address, key)?;
    let is_new = known
        .as_ref()
        .is_none_or(|known| is_forgotten(&known.word, &known.seen));
    if is_new && !limits::may_be_seen_with_more(db, key, source, at)? {
        return Ok(());
    }
    let at = at.unix_millis();
    let now = Seen {
        source,
        first: at,
        last: at,
    };
    let (word, seen) = known.map_or((Word::NONE, Seen::FORGOTTEN), |known| {
        (known.word, known.seen)
    });
    let pair = (address.clone(), key.kind, key.name.clone());
    records::write_record(db, &pair, &(word, seen.join(now)))
}

fn keep(db: Db<'_>, new: &NewPeerKey) -> Result<i64, StoreError> {
    let above = join(&new.above)?;
    let KeyRef {
        kind,
        name,
        certificate,
    } = &new.key;
    let known: Option<(i64, Option<KeySource>)> = db.first(
        "SELECT revision, source FROM peer_keys WHERE kind = ?1 AND name = ?2 AND certificate = ?3",
        params![kind, name, certificate],
        |row| Ok((row.get(0)?, row.get(1).ok())),
    )?;
    if known.map(|(revision, _)| revision) != new.from {
        return Err(StoreError::KeyChanged);
    }
    let source = known
        .and_then(|(_, source)| source)
        .map_or(new.source, |known| known.or(new.source));
    // A key that was removed and comes again must not have a number somebody may still remember.
    let revision: i64 = db
        .first("SELECT random() & 0x7fffffffffffffff | 1", [], |row| {
            row.get(0)
        })?
        .unwrap_or(1);
    db.run(
        "INSERT INTO peer_keys (kind, name, certificate, public, above, revision, first_seen, last_seen, source) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8) ON CONFLICT (kind, name, certificate) DO UPDATE SET \
         public = excluded.public, above = excluded.above, revision = excluded.revision, source = excluded.source, \
         first_seen = min(first_seen, excluded.first_seen), last_seen = max(last_seen, excluded.last_seen)",
        params![
            kind,
            name,
            certificate,
            new.public,
            above,
            revision,
            new.at.unix_millis(),
            source
        ],
    )?;
    for address in &new.addresses {
        see(db, address, &new.key, new.source, new.at)?;
    }
    Ok(revision)
}

/// A key was seen again, with this address. If it isn't here, only what was noted of it is kept up.
fn seen(
    db: Db<'_>,
    address: &KeyAddress,
    key: &KeyRef,
    source: KeySource,
    at: Timestamp,
) -> Result<(), StoreError> {
    let is_here = db.run(
        "UPDATE peer_keys SET last_seen = max(last_seen, ?4), first_seen = min(first_seen, ?4) \
         WHERE kind = ?1 AND name = ?2 AND certificate = ?3",
        params![key.kind, key.name, key.certificate, at.unix_millis()],
    )? == 1;
    let is_known =
        record(db, address, key)?.is_some_and(|known| !is_forgotten(&known.word, &known.seen));
    if is_known || is_here {
        see(db, address, key, source, at)?;
    }
    if is_here {
        Ok(())
    } else {
        Err(StoreError::KeyNotFound)
    }
}

const KEYS: &str =
    "SELECT kind, name, certificate, public, above, source, first_seen, revision FROM peer_keys";

/// One of somebody's keys from the columns of [`KEYS`], or `None` if it isn't what was written.
fn read_key(row: &Row<'_>) -> rusqlite::Result<Option<PeerKey>> {
    let above: Vec<u8> = row.get(4)?;
    let key = PeerKey {
        key: KeyRef::read(row, 0)?,
        public: row.get(3)?,
        above: Vec::new(),
        source: row.get(5)?,
        first_seen: time(row.get(6)?),
        revision: row.get(7)?,
        withdrawal: None,
    };
    let above = split(&above).filter(|_| key.key.fits(&key.public));
    Ok(above.map(|above| PeerKey { above, ..key }))
}

/// The keys that can be read. Of one that can't nothing is said but that there is one: it comes again with the next mail.
fn keys(
    db: Db<'_>,
    which: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<PeerKey>, StoreError> {
    let rows = db.all(
        &format!("{KEYS} WHERE {which} ORDER BY first_seen, id"),
        params,
        |row| Ok(file::passed_over("peer_keys", read_key(row)).flatten()),
    )?;
    rows.into_iter()
        .flatten()
        .map(|mut key| {
            key.withdrawal = withdrawal(db, &key.key)?;
            Ok(key)
        })
        .collect()
}

/// The row of a key that was removed, of which only that is left.
pub(super) const FORGOTTEN: &str = "(source = 'unknown' AND found = 'nothing')";

fn records(db: Db<'_>, address: Option<&KeyAddress>) -> Result<Vec<PeerRecord>, StoreError> {
    let rows = db.all(
        &format!(
            "SELECT {RECORD} FROM peer_records WHERE ?1 IS NULL OR address = ?1 \
             ORDER BY address, first_seen, kind, name"
        ),
        [address],
        |row| {
            let read = || {
                let (pair, word, seen) = records::read_record(row)?;
                let is_in_doubt = word.is_none() && records::doubt_of_word(row, &pair)?.is_some();
                Ok((pair, word, seen, is_in_doubt))
            };
            Ok(file::passed_over("peer_records", read()))
        },
    )?;
    let mut all = Vec::new();
    for (pair, word, seen, is_damaged) in rows.into_iter().flatten() {
        let (word, seen) = (word.unwrap_or(Word::NONE), seen.unwrap_or(Seen::FORGOTTEN));
        let is_in_doubt = is_damaged || is_in_doubt(db, &pair, &word)?;
        if is_forgotten(&word, &seen) && !is_in_doubt {
            continue;
        }
        let (address, kind, name) = pair;
        all.push(PeerRecord {
            address,
            kind,
            name,
            source: seen.source,
            first_seen: time(seen.first),
            last_seen: time(seen.last),
            found: if is_in_doubt {
                KeyWord::Other
            } else {
                word.found
            },
            found_at: word.found_at.filter(|_| !is_in_doubt).map(time),
        });
    }
    Ok(all)
}

fn remove(db: Db<'_>, key: &KeyRef) -> Result<(), StoreError> {
    let removed = db.run(
        "DELETE FROM peer_keys WHERE kind = ?1 AND name = ?2 AND certificate = ?3",
        params![key.kind, key.name, key.certificate],
    )?;
    if removed == 0 {
        return Err(StoreError::KeyNotFound);
    }
    forget_records(db, key)
}

/// Forgets with which addresses a key was seen that isn't here any more in any certificate, but not that it is **not** theirs. That it
/// was found to be the same doesn't count any more, and no older file is to bring that back.
pub(super) fn forget_records(db: Db<'_>, key: &KeyRef) -> Result<(), StoreError> {
    if db.exists(
        "SELECT 1 FROM peer_keys WHERE kind = ?1 AND name = ?2",
        params![key.kind, key.name],
    )? {
        return Ok(());
    }
    forget(db, key, None)
}

/// The same for one address, or for all.
fn forget(db: Db<'_>, key: &KeyRef, address: Option<&KeyAddress>) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM peer_records WHERE kind = ?1 AND name = ?2 AND (?3 IS NULL OR address = ?3) AND said = 0",
        params![key.kind, key.name, address],
    )?;
    let said = db.all(
        &format!(
            "SELECT {RECORD} FROM peer_records WHERE kind = ?1 AND name = ?2 \
             AND (?3 IS NULL OR address = ?3) AND found <> 'other'"
        ),
        params![key.kind, key.name, address],
        |row| Ok(file::passed_over("peer_records", records::read_record(row))),
    )?;
    for (pair, word, seen) in said.into_iter().flatten() {
        // What can't be read stays, as it may have been that it isn't theirs.
        let Some(word) = word.filter(|word| {
            word.found != KeyWord::Other && !seen.is_some_and(|seen| is_forgotten(word, &seen))
        }) else {
            continue;
        };
        let taken_back = Word {
            said: records::next(word.said),
            ..Word::NONE
        };
        records::write_passed(db, &word.sum(&pair))?;
        records::write_record(db, &pair, &(taken_back, Seen::FORGOTTEN))?;
        file::touch(db)?;
    }
    Ok(())
}

fn remove_peer(db: Db<'_>, address: &KeyAddress) -> Result<RemovedPeer, StoreError> {
    let which = "(kind, name) IN (SELECT kind, name FROM peer_records WHERE address = ?1 AND source <> 'unknown')";
    let removed = RemovedPeer {
        keys: keys(db, which, [address])?,
        records: records(db, Some(address))?,
    };
    if removed.keys.is_empty() {
        return Err(StoreError::KeyNotFound);
    }
    for PeerKey { key, .. } in &removed.keys {
        // It may be somebody else's too, or his at another address.
        db.run(
            "DELETE FROM peer_keys WHERE kind = ?1 AND name = ?2 AND certificate = ?3 AND NOT EXISTS \
             (SELECT 1 FROM peer_records AS r WHERE r.kind = ?1 AND r.name = ?2 AND r.address <> ?4 AND r.source <> 'unknown')",
            params![key.kind, key.name, key.certificate, address],
        )?;
        forget(db, key, Some(address))?;
    }
    Ok(removed)
}

impl KeyStore {
    /// Every key of others that is here, without what is in it.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn peer_key_marks(&self) -> Result<Vec<PeerKeyMark>, StoreError> {
        self.step(|db| {
            let rows = db.all(
                "SELECT kind, name, certificate, revision FROM peer_keys ORDER BY id",
                [],
                |row| {
                    let read = || Ok((KeyRef::read(row, 0)?, row.get(3)?));
                    Ok(file::passed_over("peer_keys", read()))
                },
            )?;
            let marks = rows.into_iter().flatten().map(|(key, revision)| {
                Ok(PeerKeyMark {
                    withdrawal: withdrawal(db, &key)?,
                    key,
                    revision,
                })
            });
            marks.collect()
        })
        .await
    }

    /// Removes every key of the person with this address, in one step, and gives back what was here. A key that was seen with another
    /// address too stays for that one. As with [`KeyStore::remove_peer_key`] it is kept that a key was taken back, and that it is
    /// **not** somebody's.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`] if there is none, and the write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn remove_peer(&self, address: KeyAddress) -> Result<RemovedPeer, StoreError> {
        self.key_step(Old::GoesNow, move |db| remove_peer(db, &address))
            .await
    }

    /// Writes somebody's key, new or put together with what was here, and that it was seen with these addresses. Gives its new
    /// revision, or says that there is [no room](Kept::NoRoom) for another key that only came with mail: then nothing was written.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyChanged`] when it isn't at [`NewPeerKey::from`] any more: read it again and put the two together.
    /// [`StoreError::KeyUnfit`] for what no key can be, and the write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn keep_peer_key(&self, new: NewPeerKey) -> Result<Kept<i64>, StoreError> {
        if !new.key.fits(&new.public) || (new.key.kind == KeyKind::OpenPgp && !new.above.is_empty())
        {
            return Err(StoreError::KeyUnfit);
        }
        self.key_step(Old::MayWait, move |db| {
            limits::within(db, &new.key, &new.addresses, new.at, || keep(db, &new))
        })
        .await
    }

    /// The key was seen again, with nothing new in it, and with this address. There may be [no room](Kept::NoRoom) for another key
    /// with this address.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`] when it isn't here (any more): then it is to be [kept](KeyStore::keep_peer_key). The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn peer_key_seen(
        &self,
        address: KeyAddress,
        key: KeyRef,
        source: KeySource,
        at: Timestamp,
    ) -> Result<Kept<()>, StoreError> {
        let done = self.key_step(Old::MayWait, move |db| {
            let addresses = std::slice::from_ref(&address);
            let seen = limits::within(db, &key, addresses, at, || {
                match seen(db, &address, &key, source, at) {
                    // What was noted of it stays.
                    Err(StoreError::KeyNotFound) => Ok(false),
                    done => done.map(|()| true),
                }
            })?;
            Ok(seen)
        });
        match done.await? {
            Kept::Here(true) => Ok(Kept::Here(())),
            Kept::Here(false) => Err(StoreError::KeyNotFound),
            Kept::NoRoom(keys) => Ok(Kept::NoRoom(keys)),
        }
    }

    /// One key of somebody's, or certificate.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyDamaged`], and the read errors of [`KeyStore::own_keys`].
    pub async fn peer_key(&self, key: KeyRef) -> Result<Option<PeerKey>, StoreError> {
        self.step(move |db| {
            let found = db.first(
                &format!("{KEYS} WHERE kind = ?1 AND name = ?2 AND certificate = ?3"),
                params![key.kind, key.name, key.certificate],
                read_key,
            );
            match unreadable(found)? {
                Some(None) => Ok(None),
                Some(Some(Some(mut found))) => {
                    found.withdrawal = withdrawal(db, &key)?;
                    Ok(Some(found))
                }
                None | Some(Some(None)) => Err(StoreError::KeyDamaged(key.name)),
            }
        })
        .await
    }

    /// Every key that was seen with this address, the first seen first: also those the user said are not theirs, and those that
    /// were taken back.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn peer_keys_of(&self, address: KeyAddress) -> Result<Vec<PeerKey>, StoreError> {
        self.step(move |db| {
            let which = format!(
                "(kind, name) IN (SELECT kind, name FROM peer_records WHERE address = ?1 AND NOT {FORGOTTEN})"
            );
            keys(db, &which, [address])
        })
        .await
    }

    /// What was seen with this address, or with every address, and what the user said of it. A record can be there without its key.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn peer_records(
        &self,
        address: Option<KeyAddress>,
    ) -> Result<Vec<PeerRecord>, StoreError> {
        let mut all = self.step(move |db| records(db, address.as_ref())).await?;
        let refused = self.refused();
        for one in &mut all {
            if refused.contains(&(one.address.clone(), one.kind, one.name.clone())) {
                (one.found, one.found_at) = (KeyWord::Other, None);
            }
        }
        Ok(all)
    }

    fn refused(&self) -> MutexGuard<'_, HashSet<Refused>> {
        // Every change is one call, so a panic leaves it whole.
        self.refused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the user found when comparing. Only for what the user said. Whatever was in doubt about the two is settled by it.
    ///
    /// **When "they don't" can't be written, the key counts as refused all the same**, until this program ends or it is said anew.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`] when the key was never seen with this address, and the write errors of
    /// [`Store::add_account`](crate::Store::add_account).
    pub async fn say_of_peer_key(
        &self,
        address: KeyAddress,
        key: KeyRef,
        found: KeyWord,
        at: Timestamp,
    ) -> Result<(), StoreError> {
        let pair = (address.clone(), key.kind, key.name.clone());
        let said = self.key_step(Old::MayWait, move |db| {
            let known = record(db, &address, &key)?
                .filter(|known| known.is_in_doubt || !is_forgotten(&known.word, &known.seen))
                .ok_or(StoreError::KeyNotFound)?;
            let word = Word {
                found,
                found_at: (found != KeyWord::Nothing).then_some(at.unix_millis()),
                said: records::next(known.word.said),
            };
            let pair = (address, key.kind, key.name);
            if known.word != Word::NONE {
                records::write_passed(db, &known.word.sum(&pair))?;
            }
            records::settle_doubts(db, &records::subject_of_word(&pair))?;
            records::write_record(db, &pair, &(word, known.seen))?;
            file::touch(db)
        });
        let said = said.await;
        match &said {
            Ok(()) => {
                self.refused().remove(&pair);
            }
            Err(StoreError::KeyNotFound) => {}
            Err(_) if found == KeyWord::Other => {
                self.refused().insert(pair);
            }
            Err(_) => {}
        }
        said
    }

    /// Removes somebody's key, and with its last certificate what was seen of it. Two things stay: that it was taken back, and
    /// that the user said it is **not** somebody's, or it would be offered again as if new.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`], and the write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn remove_peer_key(&self, key: KeyRef) -> Result<(), StoreError> {
        self.key_step(Old::GoesNow, move |db| remove(db, &key))
            .await
    }

    /// Notes that a key was taken back, whether it is here or not. For good: nothing takes that away, and a better reason that
    /// comes later doesn't count.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn withdraw_key(&self, withdrawal: KeyWithdrawal) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            if withdraw(db, &withdrawal)? {
                file::touch(db)?;
            }
            Ok(())
        })
        .await
    }

    /// The user looked, and says of a key whose withdrawal is only [in doubt](KeySource::Unknown), as its record was damaged, that it is
    /// good. What can be read of a withdrawal stays, whatever is said here.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn say_key_is_good(&self, key: KeyRef) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            records::settle_doubts(db, &records::subject_of_withdrawal(key.kind, &key.name))?;
            file::touch(db)
        })
        .await
    }

    /// Whether a key was taken back. A key that is [unsafe](WhyWithdrawn::Unsafe) is so in every certificate: then this may name another
    /// one.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn key_withdrawal(&self, key: KeyRef) -> Result<Option<KeyWithdrawal>, StoreError> {
        self.step(move |db| withdrawal(db, &key)).await
    }

    /// Every certificate that was taken back, with why, in an order that stays: what was found out about others with the help of these
    /// has to be found out again when it is another list. Those of which nobody can say which they are aren't in it.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn withdrawn_certificates(&self) -> Result<Vec<(KeyRef, WhyWithdrawn)>, StoreError> {
        self.step(|db| {
            let read = db.all(
                "SELECT kind, name, certificate, why FROM withdrawn_keys WHERE kind = ?1 ORDER BY name, certificate",
                params![KeyKind::Smime],
                // One whose reason can't be read may have the worst.
                |row| {
                    let why = row.get(3).unwrap_or(WhyWithdrawn::Unsafe);
                    Ok(KeyRef::read(row, 0).ok().map(|key| (key, why)))
                },
            )?;
            Ok(read.into_iter().flatten().collect())
        })
        .await
    }
}
