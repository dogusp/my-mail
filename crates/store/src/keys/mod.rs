//! Keys for encrypted and signed mail: our own, those of others, and what the user said of them.
//!
//! **Our own private keys are here only sealed**, under a passphrase the store never sees: it is in the system's credential
//! store, or in the user's head. What isn't sealed is refused ([`sealed`]). So the database, its log and every copy of them
//! hold nothing that opens mail. [`own`] says how a key and its passphrase stay together, though they are in two places that
//! can't be changed at once.
//!
//! **Of others** ([`peers`]) there are the keys as they came, what was seen of whom, what the user found when comparing,
//! and which keys were taken back. The last is never forgotten: the schema itself refuses it.
//!
//! **Nothing here hangs off an account.** Keys go by addresses. Removing an account, or giving it other servers, takes no key
//! with it: without its key old mail stays closed for ever, on the server and in every other program, and removing an account
//! asks nothing about that. A key goes only when the user removes that key.
//!
//! **They have a database of their own**, `keys.db`, beside the mail's: what is in it exists nowhere else, and the mail's is
//! large, written all day, and may be moved aside when it is damaged. [`mod@file`] says how it mends itself, from `keys.copy.db`
//! beside it.
//!
//! The store judges no key. What it takes was checked before (`my-mail-seal`); its types here are plain, so that it needs
//! none of that.

#![allow(clippy::doc_markdown)] // OpenPGP is the name of a thing, not code.

mod choices;
mod companies;
mod file;
mod limits;
mod own;
mod peers;
mod records;
mod sealed;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::hash::{BuildHasher as _, RandomState};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::thread;

use rusqlite::Connection;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};
use tokio::sync::{mpsc, oneshot, watch};

pub use choices::{AskPassphrase, KeyChoices};
pub use companies::{CompanyId, TrustedCompany};
pub(crate) use file::{FILE, has_own_keys, is_name};
pub use limits::{Kept, StrangersKey};
pub use own::{
    AddedKey, BesideForm, FormId, KeyEntryId, KeyForm, KeyPart, NewOwnKey, NewPassphrase, OwnKey,
    OwnKeyId, OwnKeyWork, StoredForm, UnfinishedKey, UnprovenKey,
};
pub use peers::{
    KeySource, KeyWithdrawal, KeyWord, NewPeerKey, PeerKey, PeerKeyMark, PeerRecord, RemovedPeer,
    WhyWithdrawn,
};

use records::Dropped;

use crate::database::BUSY_TIMEOUT;
use crate::db::Db;
use crate::files::DataDirectory;
use crate::paths::Beside;
use crate::store::{self, Database, Message, QUEUE_LENGTH};
use crate::{StoreError, actions, contents};

/// The most a key may have, or the certificates above one together. `my-mail-seal` takes no more either.
pub const MAX_KEY: usize = 5_000_000;

/// `own_*` is written by [`own`], the rest by [`peers`]. What `keys.copy.db` has too is a record of its own in every row, with a check
/// sum over all of it ([`records`]): SQLite itself notices only when the order of its pages is gone. No such row hangs on another, as
/// that one may be the damaged one. So there are no foreign keys here.
///
/// - `own_keys.id` is a hash of which key it is, and so the same in every file. `birth` is a number by chance for each time the key was
///   made or brought in, and each has a row of its own; `came` says whether it came to be a key then. A key that came and of which no form
///   is left is a damaged one: it is named, and waits for a backup.
/// - `own_key_forms.births` has the births a form belongs to, one after the other. `number` is 0 while it is coming, until its passphrase
///   is kept. The highest of a key is what it is, and the others are what it was before, or what it became on another side. `run` is the
///   run of my-mail that wrote it.
/// - `removed_births` is what the user removed: **only this takes a form out of a file.** `gone_numbers` has the numbers of forms that were
///   let go and the marks of entries that went. Nothing in them is secret.
/// - `own_key_entries` has every entry of the credential store that my-mail made, or was about to make, and for which form. It is
///   written before the entry and deleted after it, so that none is left where nobody knows of it. Then its `mark` is noted in
///   `gone_numbers`: another computer has a credential store of its own, and notes the entry again under another mark when the form goes there.
/// - `own_key_uses` says with which key mail from an address is written. It may name a key that is gone; then it is none.
/// - `certificate` is the SHA-256 of an S/MIME certificate, and empty for OpenPGP. A renewed certificate can have the same
///   key, and old mail names the old one.
/// - `withdrawn_keys` is only ever added to, or made worse: from 'retired' to 'other', which is said of that certificate alone, to 'unsafe'
///   ([`WhyWithdrawn`]). `recursive_triggers` has to be on, or `REPLACE` would go round its
///   triggers.
/// - `peer_records.said` is 0 as long as the user said nothing. Of a key that was removed the row stays if the user had said something, with
///   `source` 'unknown', so that no older file brings that back.
/// - `key_choices` says what is done with a key of our own, for each time it was brought in, `key_settings` when the user is asked for a
///   passphrase ([`AskPassphrase`]). `peer_choices` has the addresses to which mail is always encrypted, each under its hash: of one that
///   was taken out again only that is left, and `address` is empty.
/// - `trusted_companies` has the certificates the user lets vouch for others ([`companies`]), each under its SHA-256. Of one that no
///   longer may only that is left.
/// - `doubts` has what can't be read any more of a withdrawal, a word of the user's or an "always encrypt", and whether the user decided
///   since. `passed_sums` are the check sums of what a higher record took the place of, so that nothing is in doubt when only that is
///   damaged somewhere.
/// - `key_steps.count` goes up with every change of what the copy has too. It only tells the step in progress to write the copy.
///   `key_steps.version` is `user_version` once more, and **every step sets it**: where the two differ, a wrong byte doesn't make a file
///   look like that of a newer my-mail. `key_steps.has_remains` says that something was deleted that may still be in the file or its log.
///
/// The numbered steps are this file's own, as `schema::MIGRATIONS` are the mail's.
pub(crate) const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE key_steps (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        count INTEGER NOT NULL,
        version INTEGER NOT NULL,
        has_remains INTEGER NOT NULL DEFAULT 0 CHECK (has_remains IN (0, 1))
    ) STRICT;
    INSERT INTO key_steps (id, count, version) VALUES (1, 0, 1);
    CREATE TABLE own_keys (
        id BLOB NOT NULL CHECK (length(id) = 16),
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
        birth BLOB NOT NULL CHECK (length(birth) = 16),
        came INTEGER NOT NULL CHECK (came IN (0, 1)),
        added_at INTEGER NOT NULL,
        backed_up_at INTEGER,
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (id, birth)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE removed_births (
        birth BLOB NOT NULL PRIMARY KEY CHECK (length(birth) = 16),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    CREATE TABLE own_key_forms (
        id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 16),
        key_id BLOB NOT NULL CHECK (length(key_id) = 16),
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
        births BLOB NOT NULL CHECK (length(births) > 0 AND length(births) % 16 = 0),
        number INTEGER NOT NULL CHECK (number >= 0),
        run INTEGER NOT NULL,
        added_at INTEGER NOT NULL,
        backed_up_at INTEGER,
        entry_id BLOB CHECK (length(entry_id) = 16),
        parts BLOB NOT NULL,
        sealed BLOB NOT NULL CHECK (length(sealed) BETWEEN 1 AND 5000000),
        public BLOB NOT NULL CHECK (length(public) BETWEEN 1 AND 5000000),
        above BLOB NOT NULL CHECK (length(above) <= 5000000),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    CREATE INDEX own_key_forms_by_key ON own_key_forms (key_id, number);
    CREATE INDEX own_key_forms_by_entry ON own_key_forms (entry_id) WHERE entry_id IS NOT NULL;
    CREATE TABLE gone_numbers (
        id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 16),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    CREATE TABLE own_key_entries (
        id BLOB NOT NULL CHECK (length(id) = 16),
        form_id BLOB NOT NULL CHECK (length(form_id) = 16),
        key_id BLOB NOT NULL CHECK (length(key_id) = 16),
        births BLOB NOT NULL CHECK (length(births) > 0 AND length(births) % 16 = 0),
        mark BLOB NOT NULL CHECK (length(mark) = 16),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (id, form_id, mark)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE own_key_addresses (
        key_id BLOB NOT NULL CHECK (length(key_id) = 16),
        address TEXT NOT NULL CHECK (length(address) BETWEEN 3 AND 320),
        birth BLOB NOT NULL CHECK (length(birth) = 16),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (key_id, address, birth)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE own_key_uses (
        address TEXT NOT NULL CHECK (length(address) BETWEEN 3 AND 320),
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        number INTEGER NOT NULL CHECK (number > 0),
        key_id BLOB NOT NULL CHECK (length(key_id) = 16),
        births BLOB NOT NULL CHECK (length(births) > 0 AND length(births) % 16 = 0),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (address, kind)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE peer_keys (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
        source TEXT NOT NULL,
        first_seen INTEGER NOT NULL,
        last_seen INTEGER NOT NULL CHECK (last_seen >= first_seen),
        is_chosen INTEGER NOT NULL DEFAULT 0 CHECK (is_chosen IN (0, 1)),
        used_at INTEGER,
        needed_at INTEGER,
        revision INTEGER NOT NULL CHECK (revision > 0),
        public BLOB NOT NULL CHECK (length(public) BETWEEN 1 AND 5000000),
        above BLOB NOT NULL CHECK (length(above) <= 5000000),
        UNIQUE (kind, name, certificate)
    ) STRICT;
    CREATE TABLE peer_records (
        address TEXT NOT NULL CHECK (length(address) BETWEEN 3 AND 320),
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        source TEXT NOT NULL,
        first_seen INTEGER NOT NULL,
        last_seen INTEGER NOT NULL CHECK (last_seen >= first_seen),
        found TEXT NOT NULL DEFAULT 'nothing' CHECK (found IN ('nothing', 'same', 'other')),
        found_at INTEGER CHECK ((found = 'nothing') = (found_at IS NULL)),
        said INTEGER NOT NULL DEFAULT 0 CHECK (said > 0 OR (said = 0 AND found = 'nothing')),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (address, kind, name)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX peer_records_by_key ON peer_records (kind, name);
    CREATE TABLE withdrawn_keys (
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
        why TEXT NOT NULL CHECK (why IN ('unsafe', 'retired')),
        withdrawn_at INTEGER,
        source TEXT NOT NULL,
        learnt_at INTEGER NOT NULL,
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (kind, name, certificate)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE doubts (
        id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 16),
        subject BLOB NOT NULL CHECK (length(subject) = 32),
        stands BLOB NOT NULL CHECK (length(stands) = 32),
        computed BLOB NOT NULL CHECK (length(computed) = 32),
        is_settled INTEGER NOT NULL CHECK (is_settled IN (0, 1)),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    CREATE INDEX doubts_by_subject ON doubts (subject);
    CREATE TABLE passed_sums (
        check_sum BLOB NOT NULL PRIMARY KEY CHECK (length(check_sum) = 32)
    ) STRICT;
    CREATE TRIGGER withdrawn_keys_stay BEFORE DELETE ON withdrawn_keys BEGIN
        SELECT raise(ABORT, 'a withdrawal is never forgotten');
    END;
    CREATE TRIGGER withdrawn_keys_get_no_better BEFORE UPDATE ON withdrawn_keys
        WHEN new.kind <> old.kind OR new.name <> old.name OR new.certificate <> old.certificate
            OR (old.why = 'unsafe' AND new.why <> 'unsafe') BEGIN
        SELECT raise(ABORT, 'a withdrawal is never forgotten');
    END;",
    "
    CREATE TABLE key_choices (
        key_id BLOB NOT NULL CHECK (length(key_id) = 16),
        birth BLOB NOT NULL CHECK (length(birth) = 16),
        number INTEGER NOT NULL CHECK (number > 0),
        is_made_here INTEGER NOT NULL CHECK (is_made_here IN (0, 1)),
        goes_along INTEGER NOT NULL CHECK (goes_along IN (0, 1)),
        is_published INTEGER NOT NULL CHECK (is_published IN (0, 1)),
        remind_at INTEGER,
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (key_id, birth)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE peer_choices (
        id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 32),
        is_always INTEGER NOT NULL CHECK (is_always IN (0, 1)),
        address TEXT CHECK (address IS NULL OR length(address) BETWEEN 3 AND 320 AND is_always = 1),
        number INTEGER NOT NULL CHECK (number > 0),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE key_settings (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        asks INTEGER NOT NULL CHECK (asks BETWEEN 0 AND 3),
        number INTEGER NOT NULL CHECK (number > 0),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    UPDATE key_steps SET version = 2;",
    "
    CREATE TABLE trusted_companies (
        id BLOB NOT NULL PRIMARY KEY CHECK (length(id) = 32),
        certificate BLOB CHECK (length(certificate) BETWEEN 1 AND 5000000),
        since INTEGER CHECK ((since IS NULL) = (certificate IS NULL)),
        number INTEGER NOT NULL CHECK (number > 0),
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32)
    ) STRICT;
    UPDATE key_steps SET version = 3;",
    // The reason 'other'. A row of which the key can still be told is never left behind, whatever else of it is wrong: its check sum
    // doesn't fit then, and it is in doubt.
    "
    CREATE TABLE withdrawn_again (
        kind TEXT NOT NULL CHECK (kind IN ('openpgp', 'smime')),
        name BLOB NOT NULL CHECK (length(name) BETWEEN 16 AND 64),
        certificate BLOB NOT NULL CHECK (length(certificate) = iif(kind = 'smime', 32, 0)),
        why TEXT NOT NULL CHECK (why IN ('unsafe', 'other', 'retired')),
        withdrawn_at INTEGER,
        source TEXT NOT NULL,
        learnt_at INTEGER NOT NULL,
        check_sum BLOB NOT NULL CHECK (length(check_sum) = 32),
        PRIMARY KEY (kind, name, certificate)
    ) STRICT, WITHOUT ROWID;
    INSERT OR IGNORE INTO withdrawn_again
        SELECT kind, name,
            iif(length(certificate) = iif(kind = 'smime', 32, 0), certificate, zeroblob(iif(kind = 'smime', 32, 0))),
            iif(why IN ('unsafe', 'other', 'retired'), why, 'unsafe'),
            withdrawn_at, source, learnt_at,
            iif(length(check_sum) = 32, check_sum, zeroblob(32))
        FROM withdrawn_keys;
    DROP TABLE withdrawn_keys;
    ALTER TABLE withdrawn_again RENAME TO withdrawn_keys;
    CREATE TRIGGER withdrawn_keys_stay BEFORE DELETE ON withdrawn_keys BEGIN
        SELECT raise(ABORT, 'a withdrawal is never forgotten');
    END;
    CREATE TRIGGER withdrawn_keys_get_no_better BEFORE UPDATE ON withdrawn_keys
        WHEN new.kind <> old.kind OR new.name <> old.name OR new.certificate <> old.certificate
            OR (old.why = 'unsafe' AND new.why <> 'unsafe') OR (old.why = 'other' AND new.why = 'retired') BEGIN
        SELECT raise(ABORT, 'a withdrawal is never forgotten');
    END;
    UPDATE key_steps SET version = 4;",
];

/// Which of the two ways to encrypt a key is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyKind {
    /// OpenPGP.
    OpenPgp,
    /// S/MIME, with a certificate.
    Smime,
}

impl KeyKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::OpenPgp => "openpgp",
            Self::Smime => "smime",
        }
    }
}

impl ToSql for KeyKind {
    fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
        self.as_str().to_sql(to)
    }
}

impl FromSql for KeyKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "openpgp" => Ok(Self::OpenPgp),
            "smime" => Ok(Self::Smime),
            _ => Err(FromSqlError::InvalidType),
        }
    }
}

/// The name of a key, computed from the key itself: the fingerprint of an OpenPGP key or of a part of one, or the hash of
/// the key in a certificate.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyName(Vec<u8>);

impl KeyName {
    /// `None` for what hasn't the length of any such name, 16 to 64 bytes.
    #[must_use]
    pub fn new(bytes: &[u8]) -> Option<Self> {
        (16..=64)
            .contains(&bytes.len())
            .then(|| Self(bytes.to_vec()))
    }

    /// The name of the key in a certificate, from the public key as it stands there (`Identity::key` of
    /// `my-mail-cms-envelope`): its SHA-256.
    #[must_use]
    pub fn of_smime(key: &[u8]) -> Self {
        Self(Sha256::digest(key).to_vec())
    }

    /// Its bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for KeyName {
    /// Without the name, which is as good as a person's.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyName(..)")
    }
}

impl ToSql for KeyName {
    fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
        self.0.as_slice().to_sql(to)
    }
}

impl FromSql for KeyName {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::new(value.as_blob()?).ok_or(FromSqlError::InvalidType)
    }
}

/// One key, or for S/MIME one certificate: two certificates may have the same key, and each is one of its own.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyRef {
    kind: KeyKind,
    name: KeyName,
    /// Empty, or the certificate's SHA-256.
    certificate: Vec<u8>,
}

impl fmt::Debug for KeyRef {
    /// Without the name and the certificate's hash, by either of which everybody can find out whose it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "KeyRef({:?}, ..)", self.kind)
    }
}

impl KeyRef {
    /// An OpenPGP key, by its fingerprint.
    #[must_use]
    pub fn openpgp(name: KeyName) -> Self {
        Self {
            kind: KeyKind::OpenPgp,
            name,
            certificate: Vec::new(),
        }
    }

    /// A certificate (DER), with the public key in it as for [`KeyName::of_smime`].
    #[must_use]
    pub fn smime(key: &[u8], certificate: &[u8]) -> Self {
        Self {
            kind: KeyKind::Smime,
            name: KeyName::of_smime(key),
            certificate: Sha256::digest(certificate).to_vec(),
        }
    }

    /// Which way to encrypt it is for.
    #[must_use]
    pub fn kind(&self) -> KeyKind {
        self.kind
    }

    /// The key's name.
    #[must_use]
    pub fn name(&self) -> &KeyName {
        &self.name
    }

    /// The certificate's SHA-256; empty for a key of OpenPGP.
    #[must_use]
    pub fn certificate(&self) -> &[u8] {
        &self.certificate
    }

    /// Whether this can be its public half: not too large, a public key or certificate and nothing else, and for S/MIME the
    /// certificate it was named by.
    fn fits(&self, public: &[u8]) -> bool {
        public.len() <= MAX_KEY
            && sealed::is_public(self.kind, public)
            && (self.kind == KeyKind::OpenPgp
                || Sha256::digest(public).as_slice() == self.certificate)
    }

    /// From three columns, the first at `at`.
    fn read(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            kind: row.get(at)?,
            name: row.get(at + 1)?,
            certificate: row.get(at + 2)?,
        })
    }
}

/// An address as keys are compared by: in small letters, with the domain as the network writes it
/// (`my_mail_seal::facts::Address`). Two ways to write one address must not be two people here, so anything else is refused.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyAddress(String);

/// It is no address in the form keys are compared by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not an address in the form keys are compared by")]
pub struct NotAKeyAddress;

impl FromStr for KeyAddress {
    type Err = NotAKeyAddress;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (local, domain) = text.rsplit_once('@').ok_or(NotAKeyAddress)?;
        let is_domain = |byte: u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.' | b'_')
        };
        let fits = !local.is_empty()
            && !domain.is_empty()
            && text.len() <= 320
            && !local.contains(|c: char| c == '@' || c.is_whitespace() || c.is_control())
            && local.to_lowercase() == local
            && domain.bytes().all(is_domain);
        fits.then(|| Self(text.to_owned())).ok_or(NotAKeyAddress)
    }
}

impl KeyAddress {
    /// The address.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for KeyAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyAddress(..)")
    }
}

impl ToSql for KeyAddress {
    fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
        self.0.as_str().to_sql(to)
    }
}

impl FromSql for KeyAddress {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|_| FromSqlError::InvalidType)
    }
}

/// Certificates one after the other. Each says its own length, so nothing is needed between them.
///
/// Fails for what isn't one, and when they are too large together.
fn join(certificates: &[Vec<u8>]) -> Result<Vec<u8>, StoreError> {
    let is_whole = |one: &Vec<u8>| sealed::is_public(KeyKind::Smime, one);
    let size: usize = certificates.iter().map(Vec::len).sum();
    if size > MAX_KEY || !certificates.iter().all(is_whole) {
        return Err(StoreError::KeyUnfit);
    }
    Ok(certificates.concat())
}

/// The opposite of [`join`]. `None` for what it never wrote.
fn split(mut all: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut certificates = Vec::new();
    while !all.is_empty() {
        let (_, rest) = sealed::structure(all)?;
        certificates.push(all[..all.len() - rest.len()].to_vec());
        all = rest;
    }
    Some(certificates)
}

/// The hash of these, each with its length before it, so that none can be taken for another.
fn check_sum(parts: &[&[u8]]) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hash.finalize().into()
}

/// What a step of the keys leaves behind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Old {
    /// What it deletes goes from the log with the next checkpoint.
    MayWait,
    /// It goes now.
    GoesNow,
    /// It goes now, and from `keys.copy.db` before anything is said to be done: if that can't be written, nothing is done.
    GoesEverywhere,
}

/// my-mail's database of keys, in a file of its own beside the mail's.
///
/// A cheap handle, as [`Store`](crate::Store) is one for the mail: clones share the one database and its thread. Whatever changes
/// here is on the disk when it is answered.
#[derive(Clone, Debug)]
pub struct KeyStore {
    sender: mpsc::Sender<Message>,
    path: Arc<Path>,
    data: DataDirectory,
    /// Whoever changes the keys holds it: [`file::Held`].
    copy_lock: Arc<File>,
    /// How many rows were written; see [`KeyStore::written`].
    written: watch::Receiver<u64>,
    /// This opening of the database, a number by chance: what was written before it is told from what is written since
    /// ([`own`]).
    run: i64,
    /// The keys the user said are not somebody's, when that couldn't be written. Until it is, **nobody may take them for good**.
    refused: Arc<Mutex<HashSet<Refused>>>,
}

/// Whose key this is not.
type Refused = (KeyAddress, KeyKind, KeyName);

/// A file with keys that was damaged and is kept, as it was when it was looked at. Two are equal only if it is still the same file with the
/// same content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamagedFile {
    /// Its name in the folder of the keys.
    pub name: String,
    /// How many bytes it has.
    pub size: u64,
    /// When it was changed last, if the system says so.
    pub changed_at: Option<SystemTime>,
    /// The SHA-256 of its content. None when it can't be read: a damaged file may lie on a damaged disk, and size and time have
    /// to do then.
    pub print: Option<[u8; 32]>,
}

impl KeyStore {
    /// Opens the keys beside the mail's database in `directory`, in a folder of their own, and makes what isn't there.
    ///
    /// **A damaged file mends itself here**, as far as it can be read and with what is in its copy. It is kept
    /// ([`KeyStore::damaged_files`]), and a key that couldn't be saved is still named ([`OwnKey::is_damaged`]).
    ///
    /// # Errors
    ///
    /// Those of [`Store::open`](crate::Store::open), about the file of the keys. [`StoreError::Busy`] also when the file has to
    /// be mended while another my-mail uses it. Nothing was changed then.
    pub async fn open(directory: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let directory = directory.into();
        if !directory.is_absolute() {
            return Err(StoreError::RelativeDirectory { path: directory });
        }
        let folder = Beside::Keys.below(&directory);
        let looked = folder.clone();
        let is_there = tokio::task::spawn_blocking(move || contents::is_directory(&looked));
        // A link in its place is refused, as for the store's other folders.
        is_there.await.map_err(|_| StoreError::Interrupted)??;
        Self::open_in(folder).await
    }

    /// Opens the keys in this very folder.
    async fn open_in(directory: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let directory = directory.into();
        let (sender, receiver) = mpsc::channel(QUEUE_LENGTH);
        let (opened, opening) = oneshot::channel();
        let (wrote, written) = watch::channel(0);
        thread::Builder::new()
            .name("my-mail-keys".to_owned())
            .spawn(move || {
                let open = match file::open(&directory) {
                    Ok(open) => open,
                    Err(failure) => {
                        let _ = opened.send(Err(failure));
                        return;
                    }
                };
                let path = open.data.given_database();
                if opened.send(Ok((open.data, open.copy_lock))).is_ok() {
                    let connection = open.connection;
                    store::serve(Database { connection, path }, receiver, &wrote);
                }
                // Until here nobody else may take the file for one to be mended.
                drop(open.lock);
            })
            .map_err(StoreError::Thread)?;
        let (data, copy_lock) = opening.await.map_err(|_| StoreError::Interrupted)??;
        Ok(Self {
            sender,
            path: Arc::from(data.given_database()),
            data,
            copy_lock: Arc::new(copy_lock),
            written,
            run: RandomState::new()
                .hash_one(std::process::id())
                .cast_signed(),
            refused: Arc::default(),
        })
    }

    /// The file, in the directory the store was given.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Changes whenever something was written, whoever asked for it. It ends with the store.
    #[must_use]
    pub fn written(&self) -> watch::Receiver<u64> {
        self.written.clone()
    }

    /// Closes it after the requests already sent, for every handle; later ones fail with [`StoreError::Closed`].
    ///
    /// # Errors
    ///
    /// The error SQLite gave.
    pub async fn close(self) -> Result<(), StoreError> {
        store::end(&self.sender).await
    }

    /// Files with keys that were damaged and are kept, as something may still be got out of them. my-mail deletes none by itself.
    /// While there is one, no key can be removed for certain ([`KeyStore::remove_own_key`]).
    ///
    /// # Errors
    ///
    /// When the directory can't be read.
    pub async fn damaged_files(&self) -> Result<Vec<PathBuf>, StoreError> {
        let data = self.data.clone();
        self.call(move |_, _| file::damaged(&data)).await
    }

    /// The same files as they are now, for the question before they are deleted.
    ///
    /// # Errors
    ///
    /// When the directory can't be read.
    pub async fn look_at_damaged_files(&self) -> Result<Vec<DamagedFile>, StoreError> {
        let data = self.data.clone();
        self.call(move |_, _| file::look_at_damaged(&data)).await
    }

    /// Deletes `files`, about which the user was asked. **Nothing brings back what is only there**, so they have to be all that is kept and
    /// still what they were when he was: if one was replaced or changed, came or went meanwhile, nothing is deleted and this is
    /// false. Then he is asked anew.
    ///
    /// # Errors
    ///
    /// When one can't be deleted; those before it are gone.
    #[must_use = "false means that nothing was deleted"]
    pub async fn delete_damaged_files(&self, files: Vec<DamagedFile>) -> Result<bool, StoreError> {
        let data = self.data.clone();
        self.call(move |_, _| file::delete_damaged(&data, &files))
            .await
    }

    /// Runs `work` on the thread of the keys.
    pub(crate) async fn call<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection, &Path) -> Result<T, StoreError> + Send + 'static,
    {
        store::ask(&self.sender, work).await
    }

    /// Runs `work`, which only reads, in one transaction.
    async fn step<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(Db<'_>) -> Result<T, StoreError> + Send + 'static,
    {
        self.call(move |connection, path| actions::transaction(connection, path, work))
            .await
    }

    /// Runs `work` in one transaction that is on the disk when it is answered. If it changed what the copy has too
    /// ([`file::touch`]), the two are joined, and the copy is written before the transaction ends and takes its place after it. So the
    /// copy is never ahead of the database, unless somebody brought an older database. What is deleted or replaced is written over with zeros
    /// in the database (`secure_delete`), and what must not stay is wiped with [`wipe_remains`].
    ///
    /// What the disk itself keeps of a file that was written over or deleted, and what is in backups of the user's files, is
    /// out of reach. There a private key is still sealed, and its passphrase was never there.
    async fn key_step<T, F>(&self, old: Old, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(Db<'_>) -> Result<T, StoreError> + Send + 'static,
    {
        self.dropping_step(old, move |db, _| work(db)).await
    }

    /// A [step](KeyStore::key_step) that may let something go of our own keys, and says what: the copy still has it, and is not to bring
    /// it back.
    async fn dropping_step<T, F>(&self, old: Old, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(Db<'_>, &mut Dropped) -> Result<T, StoreError> + Send + 'static,
    {
        let (data, copy_lock) = (self.data.clone(), Arc::clone(&self.copy_lock));
        self.call(move |connection, path| {
            let _held = file::Held::take(&data, &copy_lock)?;
            let mut written = None;
            let mut is_copy_unread = false;
            let result = actions::transaction(connection, path, |db| {
                let before = file::steps(db)?;
                let mut dropped = Dropped::default();
                let done = work(db, &mut dropped)?;
                if old != Old::MayWait {
                    note_remains(db)?;
                }
                if file::steps(db)? != before {
                    match file::Both::read(db, &data, &dropped) {
                        // What has to go may be in it, and so may the only copy of another key.
                        Ok(both) if old == Old::GoesEverywhere && !both.has_whole_copy() => {
                            is_copy_unread = true;
                            return Err(StoreError::KeyInDamagedFile);
                        }
                        Ok(both) => {
                            both.write(db)?;
                            written = Some(both.build(&data).map(|()| both));
                        }
                        Err(error) => written = Some(Err(error)),
                    }
                    if old == Old::GoesEverywhere
                        && let Some(Err(error)) = written.take_if(|written| written.is_err())
                    {
                        return Err(error);
                    }
                }
                Ok(done)
            });
            if is_copy_unread {
                // It is put aside, where the user finds it, and a new one takes its place.
                file::settle(connection, &data)?;
            }
            match written {
                Some(Ok(both)) if result.is_ok() => {
                    both.put_copy(&data, old == Old::GoesEverywhere)?;
                }
                // The key itself is safe, and the copy is written with the next change or at the next start.
                Some(Err(error)) => tracing::warn!(%error, "the copy of the keys is written later"),
                _ => {}
            }
            if result.is_ok() && old != Old::MayWait {
                wipe_remains(connection);
            }
            result
        })
        .await
    }
}

/// Notes that something was deleted that must not stay on the disk, in the same step ([`wipe_remains`]).
fn note_remains(db: Db<'_>) -> Result<(), StoreError> {
    db.run("UPDATE key_steps SET has_remains = 1", [])?;
    Ok(())
}

/// If something was deleted that must not stay, writes the whole database anew and empties the write-ahead log.
///
/// Neither is done by deleting: the log has the pages from before in it. And `secure_delete` writes zeros over a row where it is, but SQLite
/// doesn't promise that nothing of it is left where the row once was, before its page was divided or put in order.
///
/// It can't be done while another process reads from the log, or when the disk is full, and nobody waits for that. What was asked
/// for has happened all the same; it is done with the next such step or at the next start, as it is noted in the database.
fn wipe_remains(connection: &Connection) {
    let wipe = || {
        let has_remains = connection.query_row("SELECT has_remains FROM key_steps", [], |row| {
            row.get::<_, bool>(0)
        })?;
        if !has_remains {
            return Ok(true);
        }
        connection.busy_timeout(std::time::Duration::ZERO)?;
        connection.execute_batch("VACUUM")?;
        let busy = connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        })?;
        if busy == 0 {
            connection.execute("UPDATE key_steps SET has_remains = 0", [])?;
        }
        Ok::<_, rusqlite::Error>(busy == 0)
    };
    match wipe() {
        Ok(true) => {}
        Ok(false) => tracing::info!("the log of the keys is in use and is emptied later"),
        Err(error) => {
            tracing::warn!(%error, "what is left of deleted keys in the file is wiped later");
        }
    }
    if let Err(error) = connection.busy_timeout(BUSY_TIMEOUT) {
        tracing::warn!(%error, "the keys no longer wait for another my-mail");
    }
}
