//! How many keys are kept that nobody asked for.
//!
//! A key comes with every signed mail, and whoever sends one chooses it. So what only came with mail is limited: in the size of
//! one, in how many there are for an address, and in all. When there is no room, the one that wasn't seen for longest is offered to
//! go.
//!
//! **What the user has to do with is no stranger's key** and isn't counted among them, so nobody can push it out by sending mail:
//! one that was compared, whatever came of it; chosen; fetched, or from a file; or used for writing in the last twelve months. A
//! withdrawal isn't a key and stays anyway.
//!
//! The store can't know everything that needs a key: a message here may be signed with it, and its address may be one that is always
//! encrypted to. That is known to the caller, who is told which ones would go and says which are needed
//! ([`KeyStore::peer_keys_needed`]); the others he [lets go](KeyStore::let_go_peer_keys), and tries again. If all are needed there
//! is nothing left to offer, and the new key isn't kept: it is read from its message each time.

use my_mail_model::Timestamp;
use rusqlite::params;

use super::file::passed_over;
use super::peers::{FORGOTTEN, forget_records};
use super::{KeyAddress, KeyRef, KeySource, KeyStore, Old};
use crate::StoreError;
use crate::db::Db;

/// The most a stranger's key may have, with the certificates above it.
pub(super) const ONE: i64 = 1_000_000;
/// The most keys of strangers for one address.
pub(super) const FOR_AN_ADDRESS: u32 = 4;
/// The most addresses a key may have been seen with that nobody asked for.
pub(super) const ADDRESSES: u32 = 100;
/// The most all of them may have together.
pub(super) const ALL: i64 = 64_000_000;
/// How many are offered at once.
const OFFERED: usize = 200;

const DAY: i64 = 24 * 60 * 60 * 1000;
/// How long a key stays that isn't seen, and one that was written with.
const UNSEEN: i64 = 365 * DAY;
/// How long it counts that somebody said a key is needed. The message with it may be deleted later.
const NEEDED: i64 = 30 * DAY;

/// What came of keeping a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept<T> {
    /// It is here.
    Here(T),
    /// There is no room for it, and nothing was changed. These would be the next to go, the one not seen for longest first. If none
    /// is named, this key can't be kept, whatever goes.
    NoRoom(Vec<StrangersKey>),
}

/// A key that only came with mail and may go, unless somebody needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrangersKey {
    /// Which it is.
    pub key: KeyRef,
    /// The addresses it was seen with.
    pub addresses: Vec<KeyAddress>,
}

/// Whether the row `k` of `peer_keys` is a stranger's, at `?1`.
fn strangers() -> String {
    format!(
        "(k.source NOT IN ('domain', 'public_list', 'file', 'own') AND k.is_chosen = 0 \
         AND ifnull(k.used_at <= ?1 - {UNSEEN}, 1) AND ifnull(k.needed_at <= ?1 - {NEEDED}, 1) \
         AND NOT EXISTS (SELECT 1 FROM peer_records AS s \
             WHERE s.kind = k.kind AND s.name = k.name AND s.found <> 'nothing'))"
    )
}

/// Does `work`, which writes the key or that it was seen with these addresses, unless there is no room for what comes of it.
pub(super) fn within<T>(
    db: Db<'_>,
    key: &KeyRef,
    addresses: &[KeyAddress],
    at: Timestamp,
    work: impl FnOnce() -> Result<T, StoreError>,
) -> Result<Kept<T>, StoreError> {
    let sql = |sql| {
        db.connection
            .execute_batch(sql)
            .map_err(|error| StoreError::from_sqlite(db.path, error))
    };
    sql("SAVEPOINT room")?;
    // An error takes the whole step back.
    let done = work()?;
    match too_much(db, key, addresses, at.unix_millis())? {
        None => {
            sql("RELEASE room")?;
            Ok(Kept::Here(done))
        }
        Some(offered) => {
            sql("ROLLBACK TO room; RELEASE room")?;
            Ok(Kept::NoRoom(offered))
        }
    }
}

/// Whether one more address may be noted of this key, which is here. **A key the user has to do with takes no end of them either**:
/// whoever has it could send it from as many as he likes. It stays, and the address isn't noted. A stranger's is counted by
/// [`within`], and an address somebody asked for is always noted.
pub(super) fn may_be_seen_with_more(
    db: Db<'_>,
    key: &KeyRef,
    source: KeySource,
    at: Timestamp,
) -> Result<bool, StoreError> {
    let was_asked_for = matches!(
        source,
        KeySource::Domain | KeySource::PublicList | KeySource::File | KeySource::Own
    );
    if was_asked_for || size_of_strangers(db, key, at.unix_millis())?.is_some() {
        return Ok(true);
    }
    Ok(seen_with(db, key)? < ADDRESSES)
}

fn seen_with(db: Db<'_>, key: &KeyRef) -> Result<u32, StoreError> {
    db.count(
        &format!(
            "SELECT count(*) FROM peer_records WHERE kind = ?1 AND name = ?2 AND NOT {FORGOTTEN}"
        ),
        params![key.kind, key.name],
    )
}

/// `None` if it isn't here, or is no stranger's.
fn size_of_strangers(db: Db<'_>, key: &KeyRef, now: i64) -> Result<Option<i64>, StoreError> {
    db.first(
        &format!(
            "SELECT length(k.public) + length(k.above) FROM peer_keys AS k \
             WHERE k.kind = ?2 AND k.name = ?3 AND k.certificate = ?4 AND {}",
            strangers()
        ),
        params![now, key.kind, key.name, key.certificate],
        |row| row.get(0),
    )
}

/// What may go in place of this key, if it is one too many.
fn too_much(
    db: Db<'_>,
    key: &KeyRef,
    addresses: &[KeyAddress],
    now: i64,
) -> Result<Option<Vec<StrangersKey>>, StoreError> {
    let strangers = strangers();
    let Some(size) = size_of_strangers(db, key, now)? else {
        return Ok(None);
    };
    if size > ONE || seen_with(db, key)? > ADDRESSES {
        return Ok(Some(Vec::new()));
    }
    for address in addresses {
        let of_it = format!(
            "{strangers} AND (k.kind, k.name) IN (SELECT kind, name FROM peer_records WHERE address = ?2 AND NOT {FORGOTTEN})"
        );
        let count = db.count(
            &format!("SELECT count(*) FROM peer_keys AS k WHERE {of_it}"),
            params![now, address],
        )?;
        if count > FOR_AN_ADDRESS {
            return offer(db, key, &of_it, params![now, address]).map(Some);
        }
    }
    let all: Option<i64> = db.first(
        &format!(
            "SELECT sum(length(k.public) + length(k.above)) FROM peer_keys AS k WHERE {strangers}"
        ),
        [now],
        |row| row.get(0),
    )?;
    if all.unwrap_or(0) > ALL {
        return offer(db, key, &strangers, [now]).map(Some);
    }
    Ok(None)
}

/// The next that would go, but not `but`.
fn offer(
    db: Db<'_>,
    but: &KeyRef,
    which: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<StrangersKey>, StoreError> {
    let mut offered = find(db, which, params)?;
    offered.retain(|one| one.key != *but);
    Ok(offered)
}

fn find(
    db: Db<'_>,
    which: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<StrangersKey>, StoreError> {
    let keys = db.all(
        &format!(
            "SELECT k.kind, k.name, k.certificate FROM peer_keys AS k WHERE {which} \
             ORDER BY k.last_seen, k.id LIMIT {OFFERED}"
        ),
        params,
        |row| Ok(passed_over("peer_keys", KeyRef::read(row, 0))),
    )?;
    keys.into_iter()
        .flatten()
        .map(|key| {
            let addresses = db.all(
                &format!("SELECT address FROM peer_records WHERE kind = ?1 AND name = ?2 AND NOT {FORGOTTEN} ORDER BY address"),
                params![key.kind, key.name],
                |row| Ok(passed_over("peer_records", row.get(0))),
            )?;
            Ok(StrangersKey {
                key,
                addresses: addresses.into_iter().flatten().collect(),
            })
        })
        .collect()
}

impl KeyStore {
    /// Keys that only came with mail and weren't seen for twelve months, some at a time: those that nobody
    /// [needs](KeyStore::peer_keys_needed) are to be [let go](KeyStore::let_go_peer_keys). To be asked now and then, until none
    /// comes.
    ///
    /// # Errors
    ///
    /// The read errors of [`KeyStore::own_keys`].
    pub async fn unseen_peer_keys(&self, now: Timestamp) -> Result<Vec<StrangersKey>, StoreError> {
        self.step(move |db| {
            let which = format!("{} AND k.last_seen <= ?1 - {UNSEEN}", strangers());
            find(db, &which, [now.unix_millis()])
        })
        .await
    }

    /// These keys are needed: a message here is signed with them, or one of their addresses is always encrypted to. For thirty
    /// days they are not offered again, and not counted with those of strangers.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn peer_keys_needed(
        &self,
        keys: Vec<KeyRef>,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.mark("needed_at", keys, now).await
    }

    /// Something was encrypted with this key. For twelve months it is nobody's to push out.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::peer_keys_needed`].
    pub async fn peer_key_used(&self, key: KeyRef, now: Timestamp) -> Result<(), StoreError> {
        self.mark("used_at", vec![key], now).await
    }

    async fn mark(
        &self,
        column: &'static str,
        keys: Vec<KeyRef>,
        now: Timestamp,
    ) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            for key in &keys {
                db.run(
                    &format!(
                        "UPDATE peer_keys SET {column} = max(ifnull({column}, ?4), ?4) \
                         WHERE kind = ?1 AND name = ?2 AND certificate = ?3"
                    ),
                    params![key.kind, key.name, key.certificate, now.unix_millis()],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// The user chose this key, or takes that back. Chosen, it stays.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`], and those of [`KeyStore::peer_keys_needed`].
    pub async fn choose_peer_key(&self, key: KeyRef, is_chosen: bool) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            let changed = db.run(
                "UPDATE peer_keys SET is_chosen = ?4 WHERE kind = ?1 AND name = ?2 AND certificate = ?3",
                params![key.kind, key.name, key.certificate, is_chosen],
            )?;
            if changed == 0 {
                return Err(StoreError::KeyNotFound);
            }
            Ok(())
        })
        .await
    }

    /// Lets these keys go, as far as they still only came with mail: one that somebody has to do with by now stays. Answers how many
    /// went.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn let_go_peer_keys(
        &self,
        keys: Vec<KeyRef>,
        now: Timestamp,
    ) -> Result<usize, StoreError> {
        self.key_step(Old::MayWait, move |db| {
            let delete = format!(
                "DELETE FROM peer_keys AS k \
                 WHERE k.kind = ?2 AND k.name = ?3 AND k.certificate = ?4 AND {}",
                strangers()
            );
            let mut gone = 0;
            for key in &keys {
                let here = params![now.unix_millis(), key.kind, key.name, key.certificate];
                if db.run(&delete, here)? > 0 {
                    gone += 1;
                    forget_records(db, key)?;
                }
            }
            Ok(gone)
        })
        .await
    }
}
