//! The records that `keys.db` and `keys.copy.db` both have, and how two files are joined.
//!
//! Any older or other state of either file may turn up beside the other: from a backup, from a disk that lost its last writes, from
//! another computer. **Files are never compared as a whole**, and nothing here asks which one is newer. Only records are joined, each
//! by itself, and both files get the result.
//!
//! **Only the user's own removal takes a private key away.** Hence:
//!
//! - Every record says by itself what it is about, and has a check sum over all of it. **One that can't be read says nothing**,
//!   neither that something is there nor that it was removed.
//! - **A removal names bringings-in** ([`All::removed`]). Making a key or bringing one in gets a number by chance, its [`Birth`]. A
//!   [form](Form) belongs to one or to several, for good, and is left out when all of them were removed. So a key that was brought in
//!   by itself somewhere else stays, whatever any clock says.
//! - **Letting go of a form is no removal**, and is not joined: `gone` only says that its passphrase isn't needed for it. What one file
//!   let go of ([`Dropped`]) comes back from another that has it, and is looked at again.
//! - What can have only one value has a [number](next), and the higher one counts. If two sides wrote the same one, what it says
//!   decides, the more careful first.
//!
//! So the join takes the higher of two records about the same thing, or all of a set, and then leaves out what a removal names. It
//! doesn't matter which file comes first, how many there are, or how often it is done.
//!
//! **A doubt** ([`Doubt`]) is a record too. A withdrawal, a word on somebody's key, or "always encrypt", that is seen to have been there
//! and can't be read counts as the worst it can have been, until the user decides. No other record takes its place, but the very one that
//! was damaged: its check sum tells it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::types::ValueRef;
use rusqlite::{Row, params};

use super::choices::{ALWAYS, ASKS, Always, Asks, CHOSEN, Chosen, NameHash};
use super::companies::{CompanyId, TRUSTED, Trusted};
use super::file::scan;
use super::own::{Birth, FormId, KeyEntryId, KeyForm, KeyPart, OwnKeyId, StoredForm};
use super::peers::{self, KeySource, KeyWithdrawal, WITHDRAWN, Word, write_withdrawal};
use super::{KeyAddress, KeyKind, KeyName, KeyRef, check_sum, join, split};
use crate::StoreError;
use crate::db::Db;

/// The number of a change: more than any known here, and more than one of an earlier day that nobody here can read any more. A clock
/// that is wrong can make an older choice count. It can't lose a key: a removal goes by no number.
pub(super) fn next(known: i64) -> i64 {
    known.saturating_add(1).max(now())
}

fn now() -> i64 {
    #[cfg(test)]
    if let Some(now) = CLOCK.get() {
        return now;
    }
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

#[cfg(test)]
thread_local! {
    /// What this thread takes for the time, in milliseconds.
    pub(super) static CLOCK: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Eight bytes, or none.
pub(super) fn bytes(number: Option<i64>) -> Vec<u8> {
    number.map_or(Vec::new(), |number| number.to_be_bytes().to_vec())
}

/// A row that says what it is about, with its check sum in the last column.
pub(super) fn is_right(row: &Row<'_>, at: usize, sum: &Sum) -> rusqlite::Result<bool> {
    Ok(row.get::<_, Vec<u8>>(at)? == sum)
}

/// The bringings-in something belongs to.
pub(super) type Births = BTreeSet<Birth>;

pub(super) fn births_to_bytes(births: &Births) -> Vec<u8> {
    births.iter().flat_map(|birth| birth.0).collect()
}

/// From one column. An error for what was never written: there is at least one.
pub(super) fn read_births(row: &Row<'_>, at: usize) -> rusqlite::Result<Births> {
    let (births, rest) = row.get_ref(at)?.as_blob()?.as_chunks::<16>();
    if births.is_empty() || !rest.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(births.iter().map(|birth| Birth(*birth)).collect())
}

/// What stands of one of our keys beside its forms, for each time it was brought in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct About {
    pub(super) key: KeyRef,
    pub(super) birth: Birth,
    /// Whether it came to be a key then: not while it is only coming.
    pub(super) came: bool,
    pub(super) added_at: i64,
    /// The last backup of any form of it.
    pub(super) backed_up_at: Option<i64>,
}

pub(super) const ABOUT: &str =
    "id, kind, name, certificate, birth, came, added_at, backed_up_at, check_sum";

impl About {
    fn sum(&self) -> Sum {
        check_sum(&[
            b"key",
            self.key.kind.as_str().as_bytes(),
            self.key.name.as_bytes(),
            &self.key.certificate,
            &self.birth.0,
            &[u8::from(self.came)],
            &self.added_at.to_be_bytes(),
            &bytes(self.backed_up_at),
        ])
    }

    pub(super) fn id(&self) -> (OwnKeyId, Birth) {
        (OwnKeyId::of(&self.key), self.birth)
    }

    /// From the columns of [`ABOUT`], or `None` if it isn't what was written.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let about = Self {
            key: KeyRef::read(row, 1)?,
            birth: row.get(4)?,
            came: row.get(5)?,
            added_at: row.get(6)?,
            backed_up_at: row.get(7)?,
        };
        let is_whole = row.get::<_, OwnKeyId>(0)? == OwnKeyId::of(&about.key)
            && is_right(row, 8, &about.sum())?;
        Ok(is_whole.then_some(about))
    }

    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO own_keys ({ABOUT}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
            params![
                OwnKeyId::of(&self.key),
                self.key.kind,
                self.key.name,
                self.key.certificate,
                self.birth,
                self.came,
                self.added_at,
                self.backed_up_at,
                self.sum()
            ],
        )?;
        Ok(())
    }

    /// Two records of one bringing-in.
    pub(super) fn join(self, other: &Self) -> Self {
        Self {
            came: self.came || other.came,
            added_at: self.added_at.min(other.added_at),
            backed_up_at: self.backed_up_at.max(other.backed_up_at),
            ..self
        }
    }
}

/// A form of a key, with everything that is needed to know whose it is. But for its number and its backup, nothing of it ever changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Form {
    pub(super) key: KeyRef,
    /// The bringings-in it belongs to. It goes when the last of them is removed.
    pub(super) births: Births,
    /// 0 while it is coming. Of the others the highest is what the key is.
    pub(super) number: i64,
    /// The run of my-mail that wrote it.
    pub(super) run: i64,
    /// When the key came.
    pub(super) added_at: i64,
    /// When a backup of this form was saved, or of one that had everything of it.
    pub(super) backed_up_at: Option<i64>,
    pub(super) stored: StoredForm,
}

pub(super) const FORM: &str = "id, key_id, kind, name, certificate, births, number, run, added_at, \
    backed_up_at, entry_id, parts, sealed, public, above, check_sum";

/// Each with its length before it.
fn parts_to_bytes(parts: &[KeyPart]) -> Vec<u8> {
    let mut all = Vec::new();
    for part in parts {
        let name = part.name.as_bytes();
        // A name has 64 bytes at most.
        all.push(u8::try_from(name.len()).unwrap_or(u8::MAX));
        all.extend_from_slice(name);
        all.extend([part.algorithm, u8::from(part.is_missing)]);
    }
    all
}

fn parts_from_bytes(mut all: &[u8]) -> Option<Vec<KeyPart>> {
    let mut parts = Vec::new();
    while let Some((length, rest)) = all.split_first() {
        let (name, rest) = rest.split_at_checked(usize::from(*length))?;
        let (about, rest) = rest.split_at_checked(2)?;
        parts.push(KeyPart {
            name: KeyName::new(name)?,
            algorithm: about[0],
            is_missing: about[1] == 1,
        });
        all = rest;
    }
    Some(parts)
}

impl Form {
    pub(super) fn id(&self) -> FormId {
        self.stored.id
    }

    fn sum(&self, above: &[u8]) -> Sum {
        let StoredForm { id, form, entry } = &self.stored;
        check_sum(&[
            b"form",
            &id.0,
            self.key.kind.as_str().as_bytes(),
            self.key.name.as_bytes(),
            &self.key.certificate,
            &births_to_bytes(&self.births),
            &self.number.to_be_bytes(),
            &self.run.to_be_bytes(),
            &self.added_at.to_be_bytes(),
            &bytes(self.backed_up_at),
            entry.as_ref().map_or(&[], |entry| &entry.0[..]),
            &parts_to_bytes(&form.parts),
            &form.sealed,
            &form.public,
            above,
        ])
    }

    /// From the columns of [`FORM`], or `None` if it isn't what was written.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let Some(parts) = parts_from_bytes(row.get_ref(11)?.as_blob()?) else {
            return Ok(None);
        };
        let above: Vec<u8> = row.get(14)?;
        let form = Self {
            key: KeyRef::read(row, 2)?,
            births: read_births(row, 5)?,
            number: row.get(6)?,
            run: row.get(7)?,
            added_at: row.get(8)?,
            backed_up_at: row.get(9)?,
            stored: StoredForm {
                id: row.get(0)?,
                entry: row.get(10)?,
                form: KeyForm {
                    sealed: row.get(12)?,
                    public: row.get(13)?,
                    above: Vec::new(),
                    parts,
                },
            },
        };
        let is_whole = row.get::<_, OwnKeyId>(1)? == OwnKeyId::of(&form.key)
            && is_right(row, 15, &form.sum(&above))?;
        let above = split(&above).filter(|_| is_whole);
        Ok(above.map(|above| {
            let mut form = form;
            form.stored.form.above = above;
            form
        }))
    }

    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        let StoredForm { id, form, entry } = &self.stored;
        let above = join(&form.above)?;
        db.run(
            &format!(
                "INSERT OR REPLACE INTO own_key_forms ({FORM}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)"
            ),
            params![
                id,
                OwnKeyId::of(&self.key),
                self.key.kind,
                self.key.name,
                self.key.certificate,
                births_to_bytes(&self.births),
                self.number,
                self.run,
                self.added_at,
                self.backed_up_at,
                entry,
                parts_to_bytes(&form.parts),
                form.sealed,
                form.public,
                above,
                self.sum(&above)
            ],
        )?;
        Ok(())
    }

    /// Two records of one form. What is in it never changes, only how far it came.
    fn join(self, other: Self) -> Self {
        let number = self.number.max(other.number);
        let backed_up_at = self.backed_up_at.max(other.backed_up_at);
        let bare = |form: Self| Self {
            number,
            backed_up_at,
            ..form
        };
        let (one, two) = (bare(self), bare(other));
        let sum = |form: &Self| form.sum(&form.stored.form.above.concat());
        // Nobody writes two that differ. Were it so, it must not matter which file comes first.
        if one != two && sum(&two) > sum(&one) {
            two
        } else {
            one
        }
    }

    /// What this form alone says of its key, for each time that was brought in.
    pub(super) fn abouts(&self) -> impl Iterator<Item = About> {
        self.births.iter().map(|birth| About {
            key: self.key.clone(),
            birth: *birth,
            came: self.number > 0,
            added_at: self.added_at,
            backed_up_at: self.backed_up_at,
        })
    }

    /// The same form, that belongs to all these. Two computers that do this have the same one after it.
    pub(super) fn with_births(&self, births: Births, number: i64) -> Self {
        let sum = check_sum(&[b"with births", &self.stored.id.0, &births_to_bytes(&births)]);
        let mut form = self.clone();
        form.births = births;
        form.number = number;
        form.stored.id.0.copy_from_slice(&sum[..16]);
        form
    }

    /// Whether every secret in `other` is in this one too.
    pub(super) fn has_all_of(&self, other: &Self) -> bool {
        let here = |form: &Self| -> BTreeSet<KeyName> {
            let parts = form.stored.form.parts.iter();
            parts
                .filter(|part| !part.is_missing)
                .map(|part| part.name.clone())
                .collect()
        };
        let missing = |form: &Self| -> BTreeSet<KeyName> {
            let parts = form.stored.form.parts.iter();
            parts
                .filter(|part| part.is_missing)
                .map(|part| part.name.clone())
                .collect()
        };
        // One that only signs is named when it is missing, and not when it is here.
        here(self).is_superset(&here(other)) && missing(self).is_subset(&missing(other))
    }
}

/// Which key mail from an address is written with. The order says which of two counts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Use {
    pub(super) number: i64,
    pub(super) key: OwnKeyId,
    /// What the key belonged to then. Once all of these are removed the choice counts no more, also if the key comes again.
    pub(super) births: Births,
}

pub(super) const USE: &str = "address, kind, number, key_id, births, check_sum";

impl Use {
    fn sum(&self, address: &KeyAddress, kind: KeyKind) -> Sum {
        check_sum(&[
            b"use",
            address.as_str().as_bytes(),
            kind.as_str().as_bytes(),
            &self.number.to_be_bytes(),
            &self.key.0,
            &births_to_bytes(&self.births),
        ])
    }

    /// From the columns of [`USE`].
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<((KeyAddress, KeyKind), Self)>> {
        let which = (row.get(0)?, row.get(1)?);
        let one = Self {
            number: row.get(2)?,
            key: row.get(3)?,
            births: read_births(row, 4)?,
        };
        let is_whole = is_right(row, 5, &one.sum(&which.0, which.1))?;
        Ok(is_whole.then_some((which, one)))
    }

    pub(super) fn write(
        &self,
        db: Db<'_>,
        address: &KeyAddress,
        kind: KeyKind,
    ) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO own_key_uses ({USE}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
            params![
                address,
                kind,
                self.number,
                self.key,
                births_to_bytes(&self.births),
                self.sum(address, kind)
            ],
        )?;
        Ok(())
    }
}

/// For which form of a key an entry of the credential store was made. **Every computer has a credential store of its own**: what one deleted
/// is still in the other's. So when a form goes that came back after its entry had been deleted somewhere, this is noted
/// [again](Entry::again), under another mark.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Entry {
    pub(super) id: KeyEntryId,
    pub(super) form: FormId,
    pub(super) key: OwnKeyId,
    /// Those of the form.
    pub(super) births: Births,
    /// What is noted when the entry was deleted: how often this was written for the form.
    pub(super) mark: Number,
}

pub(super) const ENTRY: &str = "id, form_id, key_id, births, mark, check_sum";

impl Entry {
    /// For the entry a form names, if it names one, with a mark that isn't noted to have gone.
    fn again(form: &Form, mut is_gone: impl FnMut(&Number) -> bool) -> Option<Self> {
        let id = form.stored.entry?;
        let mark = (0_u64..).find_map(|turn| {
            let sum = check_sum(&[b"mark", &id.0, &form.id().0, &turn.to_be_bytes()]);
            let mut mark = [0; 16];
            mark.copy_from_slice(&sum[..16]);
            (!is_gone(&mark)).then_some(mark)
        })?;
        Some(Self {
            id,
            form: form.id(),
            key: OwnKeyId::of(&form.key),
            births: form.births.clone(),
            mark,
        })
    }

    /// Notes the entry of this form, unless it is noted already.
    pub(super) fn note(db: Db<'_>, form: &Form) -> Result<(), StoreError> {
        if db.exists(
            "SELECT 1 FROM own_key_entries WHERE id = ?1 AND form_id = ?2",
            params![form.stored.entry, form.id()],
        )? {
            return Ok(());
        }
        let mut failure = None;
        let entry = Self::again(form, |mark| {
            is_gone(db, mark).unwrap_or_else(|error| {
                failure = Some(error);
                false
            })
        });
        failure.map_or(Ok(()), Err)?;
        entry.map_or(Ok(()), |entry| entry.write(db))
    }

    fn sum(&self) -> Sum {
        check_sum(&[
            b"entry",
            &self.id.0,
            &self.form.0,
            &self.key.0,
            &births_to_bytes(&self.births),
            &self.mark,
        ])
    }

    /// From the columns of [`ENTRY`].
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let entry = Self {
            id: row.get(0)?,
            form: row.get(1)?,
            key: row.get(2)?,
            births: read_births(row, 3)?,
            mark: row.get(4)?,
        };
        Ok(is_right(row, 5, &entry.sum())?.then_some(entry))
    }

    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            &format!(
                "INSERT OR REPLACE INTO own_key_entries ({ENTRY}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
            ),
            params![
                self.id,
                self.form,
                self.key,
                births_to_bytes(&self.births),
                self.mark,
                self.sum()
            ],
        )?;
        Ok(())
    }
}

fn sum_of_address(key: OwnKeyId, address: &KeyAddress, birth: Birth) -> Sum {
    check_sum(&[b"address", &key.0, address.as_str().as_bytes(), &birth.0])
}

/// Notes that a key is for this address.
pub(super) fn write_address(
    db: Db<'_>,
    key: OwnKeyId,
    address: &KeyAddress,
    birth: Birth,
) -> Result<(), StoreError> {
    db.run(
        "INSERT OR REPLACE INTO own_key_addresses (key_id, address, birth, check_sum) VALUES (?1, ?2, ?3, ?4)",
        params![key, address, birth, sum_of_address(key, address, birth)],
    )?;
    Ok(())
}

fn sum_of_removed(birth: Birth) -> Sum {
    check_sum(&[b"removed", &birth.0])
}

/// Notes that the user removed what was brought in then.
pub(super) fn write_removed(db: Db<'_>, birth: Birth) -> Result<(), StoreError> {
    db.run(
        "INSERT OR REPLACE INTO removed_births (birth, check_sum) VALUES (?1, ?2)",
        params![birth, sum_of_removed(birth)],
    )?;
    Ok(())
}

const REMOVED: &str = "SELECT birth, check_sum FROM removed_births";

fn read_removed(row: &Row<'_>) -> rusqlite::Result<Option<Birth>> {
    let birth = row.get(0)?;
    Ok(is_right(row, 1, &sum_of_removed(birth))?.then_some(birth))
}

/// Whether the user removed all of these, as far as that can be read.
pub(super) fn are_removed(db: Db<'_>, births: &Births) -> Result<bool, StoreError> {
    for birth in births {
        let found = db.first(
            &format!("{REMOVED} WHERE birth = ?1"),
            [birth],
            read_removed,
        );
        if super::file::unreadable(found)?
            .flatten()
            .flatten()
            .is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The number of a form, or the mark of an entry.
pub(super) type Number = [u8; 16];

fn sum_of_gone(number: &Number) -> Sum {
    check_sum(&[b"gone", number])
}

/// Whether the form with this number, or the entry with this mark, is noted to have gone.
pub(super) fn is_gone(db: Db<'_>, number: &Number) -> Result<bool, StoreError> {
    let found = db.first(
        "SELECT check_sum FROM gone_numbers WHERE id = ?1",
        [number],
        |row| is_right(row, 0, &sum_of_gone(number)),
    );
    Ok(super::file::unreadable(found)?.flatten() == Some(true))
}

/// Notes that the form with this number, or the entry with this mark, went.
pub(super) fn write_gone(db: Db<'_>, number: &Number) -> Result<(), StoreError> {
    db.run(
        "INSERT OR REPLACE INTO gone_numbers (id, check_sum) VALUES (?1, ?2)",
        params![number, sum_of_gone(number)],
    )?;
    Ok(())
}

/// Where a key was seen with an address, and when. Nothing of it hangs on this, so it has no check sum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    pub(super) source: KeySource,
    pub(super) first: i64,
    pub(super) last: i64,
}

impl Seen {
    /// What is left of it when the key was removed.
    pub(super) const FORGOTTEN: Self = Self {
        source: KeySource::Unknown,
        first: 0,
        last: 0,
    };

    pub(super) fn join(self, other: Self) -> Self {
        if self.source == KeySource::Unknown {
            return other;
        }
        if other.source == KeySource::Unknown {
            return self;
        }
        Self {
            source: self.source.or(other.source),
            first: self.first.min(other.first),
            last: self.last.max(other.last),
        }
    }
}

/// Which key with which address.
pub(super) type Pair = (KeyAddress, KeyKind, KeyName);

pub(super) const RECORD: &str =
    "address, kind, name, source, first_seen, last_seen, found, found_at, said, check_sum";

/// A record from the columns of [`RECORD`]: which it is, what the user said, and where it was seen, each of the last two if it can be
/// read.
pub(super) fn read_record(row: &Row<'_>) -> rusqlite::Result<(Pair, Option<Word>, Option<Seen>)> {
    let pair = (row.get(0)?, row.get(1)?, row.get(2)?);
    let seen = || {
        Ok::<_, rusqlite::Error>(Seen {
            source: row.get(3)?,
            first: row.get(4)?,
            last: row.get(5)?,
        })
    };
    let seen = seen().ok();
    let is_whole = |word: &Word| is_right(row, 9, &word.sum(&pair)).unwrap_or(false);
    let word = word_as_it_stands(row).ok().filter(is_whole);
    Ok((pair, word, seen))
}

fn word_as_it_stands(row: &Row<'_>) -> rusqlite::Result<Word> {
    Ok(Word {
        found: row.get(6)?,
        found_at: row.get(7)?,
        said: row.get(8)?,
    })
}

/// What is left of a word that can't be read: a doubt, unless it is seen that nothing had been said.
pub(super) fn doubt_of_word(row: &Row<'_>, pair: &Pair) -> rusqlite::Result<Option<Doubt>> {
    let computed = word_as_it_stands(row).ok().map(|word| word.sum(pair));
    let doubt = Doubt::of(row, subject_of_word(pair), 9, computed)?;
    let nothing = Word::NONE.sum(pair);
    Ok((doubt.stands != nothing && doubt.computed != nothing).then_some(doubt))
}

pub(super) fn write_record(
    db: Db<'_>,
    pair: &Pair,
    (word, seen): &(Word, Seen),
) -> Result<(), StoreError> {
    db.run(
        &format!("INSERT OR REPLACE INTO peer_records ({RECORD}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
        params![
            pair.0,
            pair.1,
            pair.2,
            seen.source,
            seen.first,
            seen.last.max(seen.first),
            word.found,
            word.found_at,
            word.said,
            word.sum(pair)
        ],
    )?;
    Ok(())
}

/// The check sum of a record.
pub(super) type Sum = [u8; 32];

/// What a doubt is about: a key that may have been taken back, in whatever certificate.
pub(super) fn subject_of_withdrawal(kind: KeyKind, name: &KeyName) -> Sum {
    check_sum(&[b"withdrawal", kind.as_str().as_bytes(), name.as_bytes()])
}

/// What a doubt is about: a key that may not be somebody's.
pub(super) fn subject_of_word((address, kind, name): &Pair) -> Sum {
    check_sum(&[
        b"word on",
        address.as_str().as_bytes(),
        kind.as_str().as_bytes(),
        name.as_bytes(),
    ])
}

/// What a doubt is about: an address to which mail may always be encrypted.
pub(super) fn subject_of_always(id: &NameHash) -> Sum {
    check_sum(&[b"always for", id])
}

/// That something against a key, or for encrypting, was there and can't be read. It counts as the worst it can have been, until the user decides, or the
/// very record that was damaged is found: then this says nothing more than that one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Doubt {
    /// The same for the same damage in the same record, wherever it is read.
    pub(super) id: Number,
    pub(super) subject: Sum,
    /// The check sum as it stands in the damaged record. If that part of it is whole, it says which record it was.
    pub(super) stands: Sum,
    /// The check sum of what stands there: if only the check sum was damaged, this one says it.
    pub(super) computed: Sum,
    /// Whether the user decided since.
    pub(super) is_settled: bool,
}

pub(super) const DOUBT: &str = "id, subject, stands, computed, is_settled, check_sum";

impl Doubt {
    /// Of a row that can't be read, with its check sum in the last column, `at`.
    pub(super) fn of(
        row: &Row<'_>,
        subject: Sum,
        at: usize,
        computed: Option<Sum>,
    ) -> rusqlite::Result<Self> {
        let mut values = Vec::new();
        for column in 0..=at {
            values.push(match row.get_ref(column)? {
                ValueRef::Null => vec![0],
                ValueRef::Integer(number) => number.to_be_bytes().to_vec(),
                ValueRef::Real(number) => number.to_be_bytes().to_vec(),
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.to_vec(),
            });
        }
        let values: Vec<&[u8]> = values.iter().map(Vec::as_slice).collect();
        let sum = check_sum(&[b"doubt of", &subject, &check_sum(&values)]);
        let mut id = [0; 16];
        id.copy_from_slice(&sum[..16]);
        Ok(Self {
            id,
            subject,
            stands: row.get(at).unwrap_or_default(),
            computed: computed.unwrap_or_default(),
            is_settled: false,
        })
    }

    pub(super) fn sum(&self) -> Sum {
        check_sum(&[
            b"doubt",
            &self.id,
            &self.subject,
            &self.stands,
            &self.computed,
            &[u8::from(self.is_settled)],
        ])
    }

    /// From the columns of [`DOUBT`], and whether it could be read. One that can't is a doubt again; it is an error if nobody can tell
    /// of what.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<(Self, bool)> {
        let subject = row.get(1)?;
        let read = || {
            Ok::<_, rusqlite::Error>(Self {
                id: row.get(0)?,
                subject,
                stands: row.get(2)?,
                computed: row.get(3)?,
                is_settled: row.get(4)?,
            })
        };
        let computed = match read() {
            Ok(one) if is_right(row, 5, &one.sum()).unwrap_or(false) => return Ok((one, true)),
            Ok(one) => Some(one.sum()),
            Err(_) => None,
        };
        Ok((Self::of(row, subject, 5, computed)?, false))
    }

    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO doubts ({DOUBT}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"),
            params![
                self.id,
                self.subject,
                self.stands,
                self.computed,
                self.is_settled,
                self.sum()
            ],
        )?;
        Ok(())
    }
}

/// Notes the check sum of a record whose place a higher one took: where that very record is damaged, nothing is in doubt.
pub(super) fn write_passed(db: Db<'_>, sum: &Sum) -> Result<(), StoreError> {
    db.run(
        "INSERT OR IGNORE INTO passed_sums (check_sum) VALUES (?1)",
        [sum],
    )?;
    Ok(())
}

/// The doubts about this, and whether there is one that can't be read itself.
fn doubts(db: Db<'_>, subject: &Sum) -> Result<(Vec<Doubt>, bool), StoreError> {
    let all = db.all(
        &format!("SELECT {DOUBT} FROM doubts WHERE subject = ?1"),
        [subject],
        Doubt::read,
    )?;
    let is_any_damaged = all.iter().any(|(_, is_whole)| !is_whole);
    let doubts = all.into_iter().map(|(doubt, _)| doubt).collect();
    Ok((doubts, is_any_damaged))
}

/// Whether something is in doubt here. `known` are the check sums of the records about this that can be read.
pub(super) fn is_in_doubt(db: Db<'_>, subject: &Sum, known: &[Sum]) -> Result<bool, StoreError> {
    let (doubts, is_any_damaged) = doubts(db, subject)?;
    if is_any_damaged {
        return Ok(true);
    }
    let known: BTreeSet<Sum> = (known.iter().copied())
        .chain(doubts.iter().map(Doubt::sum))
        .collect();
    for doubt in doubts.iter().filter(|doubt| !doubt.is_settled) {
        let sums = [doubt.stands, doubt.computed];
        let is_known = sums.iter().any(|sum| known.contains(sum))
            || db.exists(
                "SELECT 1 FROM passed_sums WHERE check_sum IN (?1, ?2)",
                params![sums[0], sums[1]],
            )?;
        if !is_known {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The user decided what is so: no doubt about it that is known here counts any more.
pub(super) fn settle_doubts(db: Db<'_>, subject: &Sum) -> Result<(), StoreError> {
    let (doubts, is_any_damaged) = doubts(db, subject)?;
    if is_any_damaged {
        // They are written again below, as what they are now.
        db.run("DELETE FROM doubts WHERE subject = ?1", [subject])?;
    }
    for mut doubt in doubts {
        if !doubt.is_settled {
            write_passed(db, &doubt.sum())?;
            doubt.is_settled = true;
        }
        doubt.write(db)?;
    }
    Ok(())
}

/// What a step let go of, which its own copy is not to bring back. **No other file hears of it.**
#[derive(Debug, Default)]
pub(super) struct Dropped {
    /// Forms that were only coming.
    pub(super) coming: BTreeSet<FormId>,
    /// Forms that gave way to another.
    pub(super) old: BTreeSet<FormId>,
    /// Bringings-in that came to nothing.
    pub(super) births: Births,
    /// The key the user removed: all that the copy knows of it goes too.
    pub(super) removed: Option<OwnKeyId>,
}

/// All records of a file that can be read, but for others' keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct All {
    pub(super) keys: BTreeMap<(OwnKeyId, Birth), About>,
    /// The bringings-in the user removed.
    pub(super) removed: Births,
    pub(super) addresses: BTreeSet<(OwnKeyId, KeyAddress, Birth)>,
    /// What was chosen of a key, for each bringing-in of it.
    pub(super) choices: BTreeMap<(OwnKeyId, Birth), Chosen>,
    /// When the user is asked for a passphrase, if that was ever chosen.
    pub(super) asks: Option<Asks>,
    /// To whom mail is always encrypted, and who was taken out again.
    pub(super) always: BTreeMap<NameHash, Always>,
    /// Who may vouch for others, and who no longer may.
    pub(super) trusted: BTreeMap<CompanyId, Trusted>,
    /// May name a key that was removed. Then mail from that address is written with none.
    pub(super) uses: BTreeMap<(KeyAddress, KeyKind), Use>,
    pub(super) forms: BTreeMap<FormId, Form>,
    /// The entries that went, and forms that were let go somewhere. A form that is here is here, whatever this says.
    pub(super) gone: BTreeSet<Number>,
    pub(super) entries: BTreeSet<Entry>,
    pub(super) withdrawn: BTreeMap<KeyRef, KeyWithdrawal>,
    pub(super) records: BTreeMap<Pair, (Word, Seen)>,
    pub(super) doubts: BTreeMap<Number, Doubt>,
    /// The check sums of what a higher record took the place of.
    pub(super) passed: BTreeSet<Sum>,
}

/// The higher of two records for each, as `join` finds it.
fn unite<K: Ord, V>(
    one: &mut BTreeMap<K, V>,
    two: BTreeMap<K, V>,
    mut join: impl FnMut(V, V) -> V,
) {
    for (key, value) in two {
        let value = match one.remove(&key) {
            Some(known) => join(known, value),
            None => value,
        };
        one.insert(key, value);
    }
}

impl All {
    /// What two files say together.
    pub(super) fn join(mut self, other: Self) -> Self {
        let mut passed = std::mem::take(&mut self.passed);
        passed.extend(other.passed);
        unite(&mut self.keys, other.keys, |one, two| one.join(&two));
        self.removed.extend(other.removed);
        self.addresses.extend(other.addresses);
        unite(&mut self.choices, other.choices, Chosen::join);
        self.asks = self.asks.max(other.asks);
        for (id, two) in other.always {
            let always = match self.always.remove(&id) {
                None => two,
                Some(one) if one == two => one,
                Some(one) => {
                    let (high, low) = if two > one { (two, one) } else { (one, two) };
                    passed.insert(low.sum(&id));
                    high
                }
            };
            self.always.insert(id, always);
        }
        unite(&mut self.trusted, other.trusted, Trusted::join);
        unite(&mut self.uses, other.uses, Ord::max);
        unite(&mut self.forms, other.forms, Form::join);
        self.gone.extend(other.gone);
        self.entries.extend(other.entries);
        unite(&mut self.withdrawn, other.withdrawn, |one, two| {
            let (high, low) = if two.is_before(&one) {
                (two, one)
            } else {
                (one, two)
            };
            if high != low {
                passed.insert(low.sum());
            }
            high
        });
        for (pair, two) in other.records {
            let record = match self.records.remove(&pair) {
                None => two,
                Some(one) if one.0 == two.0 => (one.0, one.1.join(two.1)),
                Some(one) => {
                    let (high, low) = if two.0.rank() > one.0.rank() {
                        (two, one)
                    } else {
                        (one, two)
                    };
                    if low.0 != Word::NONE {
                        passed.insert(low.0.sum(&pair));
                    }
                    high
                }
            };
            self.records.insert(pair, record);
        }
        unite(&mut self.doubts, other.doubts, |one, two| {
            let (high, low) = if two.is_settled {
                (two, one)
            } else {
                (one, two)
            };
            if high != low {
                passed.insert(low.sum());
            }
            high
        });
        self.passed = passed;
        self.without_removed()
    }

    /// Whether the user removed all of these.
    pub(super) fn are_removed(&self, births: &Births) -> bool {
        births.is_subset(&self.removed)
    }

    /// Leaves out what a removal names, and notes of every key what its forms say of it.
    fn without_removed(mut self) -> Self {
        let removed = std::mem::take(&mut self.removed);
        self.forms
            .retain(|_, form| !form.births.is_subset(&removed));
        self.entries
            .retain(|entry| !self.gone.contains(&entry.mark));
        self.keys.retain(|(_, birth), _| !removed.contains(birth));
        self.addresses
            .retain(|(_, _, birth)| !removed.contains(birth));
        self.choices
            .retain(|(_, birth), _| !removed.contains(birth));
        let abouts = self.forms.values().flat_map(Form::abouts);
        for about in abouts.filter(|about| !removed.contains(&about.birth)) {
            let about = match self.keys.remove(&about.id()) {
                None => about,
                Some(known) => known.join(&about),
            };
            self.keys.insert(about.id(), about);
        }
        self.removed = removed;
        self
    }

    /// Notes again the entries of forms that are in one of these, which were joined here, and not in this any more: somebody else removed
    /// them, and deleted them only from a credential store of his own. This is no part of the join, as it is about this computer.
    pub(super) fn note_entries_of(&mut self, joined: [&Self; 2]) {
        for form in joined.into_iter().flat_map(|one| one.forms.values()) {
            let is_noted =
                |entry: &Entry| Some(entry.id) == form.stored.entry && entry.form == form.id();
            if !self.forms.contains_key(&form.id()) && !self.entries.iter().any(is_noted) {
                let entry = Entry::again(form, |mark| self.gone.contains(mark));
                self.entries.extend(entry);
            }
        }
    }

    /// Every bringing-in of this key that is seen here.
    fn births_of(&self, key: OwnKeyId) -> Births {
        let forms = self.forms.values();
        let forms = forms.filter(|form| OwnKeyId::of(&form.key) == key);
        let entries = self.entries.iter().filter(|entry| entry.key == key);
        let rows = self.keys.keys().filter(|(id, _)| *id == key);
        let addresses = self.addresses.iter().filter(|(id, ..)| *id == key);
        let choices = self.choices.keys().filter(|(id, _)| *id == key);
        (forms.flat_map(|form| &form.births))
            .chain(choices.map(|(_, birth)| birth))
            .chain(entries.flat_map(|entry| &entry.births))
            .chain(rows.map(|(_, birth)| birth))
            .chain(addresses.map(|(_, _, birth)| birth))
            .copied()
            .collect()
    }

    /// What `keys.copy.db` has of this: all but what was only seen of others.
    pub(super) fn for_copy(&self) -> Self {
        let mut copy = self.clone();
        let doubtful: BTreeSet<Sum> = self.doubts.values().map(|doubt| doubt.subject).collect();
        copy.records.retain(|pair, (word, _)| {
            *word != Word::NONE || doubtful.contains(&subject_of_word(pair))
        });
        copy
    }

    /// Whether the copy has what it is to have. When a key was last seen doesn't matter there.
    pub(super) fn is_copied_by(&self, copy: &Self) -> bool {
        let bare = |all: &Self| {
            let mut all = all.for_copy();
            for (_, seen) in all.records.values_mut() {
                *seen = Seen::FORGOTTEN;
            }
            all
        };
        bare(self) == bare(copy)
    }

    /// Writes this over what is in the database: `there`, which is all of it.
    pub(super) fn write(&self, db: Db<'_>, there: &Self) -> Result<(), StoreError> {
        for id in there.keys.keys().filter(|id| !self.keys.contains_key(id)) {
            db.run(
                "DELETE FROM own_keys WHERE id = ?1 AND birth = ?2",
                params![id.0, id.1],
            )?;
        }
        for (key, address, birth) in there.addresses.difference(&self.addresses) {
            db.run(
                "DELETE FROM own_key_addresses WHERE key_id = ?1 AND address = ?2 AND birth = ?3",
                params![key, address, birth],
            )?;
        }
        for id in there.choices.keys() {
            if !self.choices.contains_key(id) {
                db.run(
                    "DELETE FROM key_choices WHERE key_id = ?1 AND birth = ?2",
                    params![id.0, id.1],
                )?;
            }
        }
        for id in there.forms.keys().filter(|id| !self.forms.contains_key(id)) {
            db.run("DELETE FROM own_key_forms WHERE id = ?1", [id])?;
        }
        let is_new = |known: bool| !known;
        for (id, about) in &self.keys {
            if is_new(there.keys.get(id) == Some(about)) {
                about.write(db)?;
            }
        }
        for birth in self.removed.difference(&there.removed) {
            write_removed(db, *birth)?;
        }
        for (key, address, birth) in self.addresses.difference(&there.addresses) {
            write_address(db, *key, address, *birth)?;
        }
        for (id, chosen) in &self.choices {
            if is_new(there.choices.get(id) == Some(chosen)) {
                chosen.write(db, id)?;
            }
        }
        if let Some(asks) = self.asks.filter(|asks| there.asks != Some(*asks)) {
            asks.write(db)?;
        }
        for (id, always) in &self.always {
            if is_new(there.always.get(id) == Some(always)) {
                always.write(db, id)?;
            }
        }
        for (id, trusted) in &self.trusted {
            if is_new(there.trusted.get(id) == Some(trusted)) {
                trusted.write(db, id)?;
            }
        }
        for (which, one) in &self.uses {
            if is_new(there.uses.get(which) == Some(one)) {
                one.write(db, &which.0, which.1)?;
            }
        }
        for (id, form) in &self.forms {
            if is_new(there.forms.get(id) == Some(form)) {
                form.write(db)?;
            }
        }
        for entry in there.entries.difference(&self.entries) {
            db.run(
                "DELETE FROM own_key_entries WHERE id = ?1 AND form_id = ?2 AND mark = ?3",
                params![entry.id, entry.form, entry.mark],
            )?;
        }
        for number in self.gone.difference(&there.gone) {
            write_gone(db, number)?;
        }
        for entry in self.entries.difference(&there.entries) {
            entry.write(db)?;
        }
        for (key, one) in &self.withdrawn {
            if is_new(there.withdrawn.get(key) == Some(one)) {
                write_withdrawal(db, one)?;
            }
        }
        for (pair, record) in &self.records {
            if is_new(there.records.get(pair) == Some(record)) {
                write_record(db, pair, record)?;
            }
        }
        for (id, doubt) in &self.doubts {
            if is_new(there.doubts.get(id) == Some(doubt)) {
                doubt.write(db)?;
            }
        }
        for sum in self.passed.difference(&there.passed) {
            write_passed(db, sum)?;
        }
        Ok(())
    }
}

/// What is found in a file.
#[derive(Debug, Default)]
pub(super) struct Found {
    /// The records that can be read, and the doubts.
    pub(super) all: All,
    /// Whether that is all there is.
    pub(super) is_whole: bool,
    /// Whether something that was deleted may still be between the records.
    pub(super) has_remains: bool,
}

/// Reads one kind of record. False if one was passed over.
fn each<T>(
    db: Db<'_>,
    sql: &str,
    order: &str,
    read: impl Fn(&Row<'_>) -> rusqlite::Result<Option<T>>,
    mut give: impl FnMut(T),
) -> bool {
    let mut are_right = true;
    let are_read = scan(db, sql, order, read, |one| match one {
        Some(one) => give(one),
        None => are_right = false,
    });
    are_read && are_right
}

impl Found {
    /// No file at all, in which nothing is damaged.
    pub(super) fn nothing() -> Self {
        Self {
            is_whole: true,
            ..Self::default()
        }
    }

    pub(super) fn read(db: Db<'_>) -> Self {
        let mut found = Self::default();
        let are_whole = [
            found.read_choices(db),
            found.read_rows(db),
            found.read_forms(db),
            found.read_said(db),
        ];
        found.is_whole = are_whole == [true; 4];
        let remains = db.first(
            "SELECT has_remains FROM key_steps WHERE id = 1",
            [],
            |row| row.get(0),
        );
        found.has_remains = !matches!(remains, Ok(Some(false)));
        found
    }

    /// Our own keys but for their forms. False if something was passed over, as in the next two.
    fn read_rows(&mut self, db: Db<'_>) -> bool {
        let all = &mut self.all;
        let mut whole = true;
        whole &= each(
            db,
            &format!("SELECT {ABOUT} FROM own_keys"),
            "id, birth",
            About::read,
            |about| {
                all.keys.insert(about.id(), about);
            },
        );
        whole &= each(db, REMOVED, "rowid", read_removed, |birth| {
            all.removed.insert(birth);
        });
        whole &= each(
            db,
            "SELECT key_id, address, birth, check_sum FROM own_key_addresses",
            "key_id, address, birth",
            |row| {
                let (key, address, birth) = (row.get(0)?, row.get(1)?, row.get(2)?);
                let is_whole = is_right(row, 3, &sum_of_address(key, &address, birth))?;
                Ok(is_whole.then_some((key, address, birth)))
            },
            |one| {
                all.addresses.insert(one);
            },
        );
        whole &= each(
            db,
            &format!("SELECT {USE} FROM own_key_uses"),
            "address, kind",
            Use::read,
            |(which, one)| {
                all.uses.insert(which, one);
            },
        );
        whole &= each(
            db,
            "SELECT id, check_sum FROM gone_numbers",
            "rowid",
            |row| {
                let number = row.get(0)?;
                Ok(is_right(row, 1, &sum_of_gone(&number))?.then_some(number))
            },
            |number| {
                all.gone.insert(number);
            },
        );
        whole &= each(
            db,
            &format!("SELECT {ENTRY} FROM own_key_entries"),
            "id, form_id, mark",
            Entry::read,
            |entry| {
                all.entries.insert(entry);
            },
        );
        whole
    }

    fn read_choices(&mut self, db: Db<'_>) -> bool {
        let all = &mut self.all;
        let mut whole = each(
            db,
            &format!("SELECT {CHOSEN} FROM key_choices"),
            "key_id, birth",
            Chosen::read,
            |(id, chosen)| {
                all.choices.insert(id, chosen);
            },
        );
        whole &= each(
            db,
            &format!("SELECT {ASKS} FROM key_settings"),
            "id",
            Asks::read,
            |asks| all.asks = Some(asks),
        );
        whole &= each(
            db,
            &format!("SELECT {TRUSTED} FROM trusted_companies"),
            "rowid",
            Trusted::read,
            |(id, trusted)| {
                all.trusted.insert(id, trusted);
            },
        );
        let mut new_doubts = Vec::new();
        whole &= each(
            db,
            &format!("SELECT {ALWAYS} FROM peer_choices"),
            "id",
            |row| Always::read(row).map(Some),
            |(id, always)| match always {
                Ok(always) => {
                    all.always.insert(id, always);
                }
                Err(doubt) => new_doubts.push(doubt),
            },
        );
        self.note_doubts(new_doubts) && whole
    }

    fn read_forms(&mut self, db: Db<'_>) -> bool {
        let all = &mut self.all;
        each(
            db,
            &format!("SELECT {FORM} FROM own_key_forms"),
            "rowid",
            Form::read,
            |form| {
                all.forms.insert(form.id(), form);
            },
        )
    }

    /// The withdrawals, what is noted of others' keys, and what is in doubt.
    fn read_said(&mut self, db: Db<'_>) -> bool {
        let all = &mut self.all;
        let mut whole = true;
        let mut new_doubts = Vec::new();
        whole &= each(
            db,
            &format!("SELECT {WITHDRAWN} FROM withdrawn_keys"),
            "kind, name, certificate",
            |row| match KeyWithdrawal::read(row) {
                Ok(Some(one)) => Ok(Some(Ok(one))),
                Ok(None) | Err(_) => Ok(Some(Err(peers::doubt_of_withdrawal(row)?))),
            },
            |one| match one {
                Ok(one) => {
                    all.withdrawn.insert(one.key.clone(), one);
                }
                Err(doubt) => new_doubts.push(doubt),
            },
        );
        let mut are_whole = true;
        whole &= each(
            db,
            &format!("SELECT {RECORD} FROM peer_records"),
            "address, kind, name",
            |row| {
                let (pair, word, seen) = read_record(row)?;
                let doubt = match word {
                    Some(_) => None,
                    None => doubt_of_word(row, &pair)?,
                };
                Ok(Some((pair, word, seen, doubt)))
            },
            |(pair, word, seen, doubt)| {
                are_whole &= word.is_some() && seen.is_some();
                new_doubts.extend(doubt);
                let record = (word.unwrap_or(Word::NONE), seen.unwrap_or(Seen::FORGOTTEN));
                all.records.insert(pair, record);
            },
        );
        whole &= each(
            db,
            &format!("SELECT {DOUBT} FROM doubts"),
            "rowid",
            |row| Doubt::read(row).map(Some),
            |(doubt, is_whole)| {
                are_whole &= is_whole;
                all.doubts.insert(doubt.id, doubt);
            },
        );
        whole &= each(
            db,
            "SELECT check_sum FROM passed_sums",
            "rowid",
            |row| row.get(0).map(Some),
            |sum| {
                all.passed.insert(sum);
            },
        );
        self.note_doubts(new_doubts) && whole && are_whole
    }

    /// What was just found to be in doubt. True if there is nothing.
    fn note_doubts(&mut self, new: Vec<Doubt>) -> bool {
        let is_nothing = new.is_empty();
        for doubt in new {
            // The same may stand there already, and be settled.
            self.all.doubts.entry(doubt.id).or_insert(doubt);
        }
        is_nothing
    }

    /// Whether a form is seen in it all of whose bringings-in were removed, as `all` knows.
    pub(super) fn has_removed(&self, all: &All) -> bool {
        let mut forms = self.all.forms.values();
        forms.any(|form| all.are_removed(&form.births))
    }

    /// What is to be joined of a copy, after a step that let go of something.
    pub(super) fn without(&self, dropped: &Dropped) -> All {
        let mut all = self.all.clone();
        if let Some(key) = dropped.removed {
            let births = all.births_of(key);
            all.removed.extend(births);
        }
        all.forms.retain(|id, form| {
            !dropped.old.contains(id) && (form.number > 0 || !dropped.coming.contains(id))
        });
        // One that came to something in this file after all is no longer nothing.
        let forms = all.forms.values().flat_map(|form| &form.births);
        let rows = all.keys.values().filter(|about| about.came);
        let living: Births = forms
            .chain(rows.map(|about| &about.birth))
            .copied()
            .collect();
        let is_nothing = |birth: &Birth| dropped.births.contains(birth) && !living.contains(birth);
        all.keys.retain(|(_, birth), _| !is_nothing(birth));
        all.addresses.retain(|(_, _, birth)| !is_nothing(birth));
        all.choices.retain(|(_, birth), _| !is_nothing(birth));
        all
    }
}
