//! What the user chose about keys: for each of our own what is done with it by itself, and to whom mail is always encrypted.
//!
//! "Always encrypt" keeps mail from going out readable, so losing it would be noticed by nobody until it is too late. It is in
//! `keys.copy.db` too, like everything here.

use my_mail_model::Timestamp;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Row, params};

use super::file::{self, unreadable};
use super::own::{self, Birth};
use super::records::{self, Doubt, Sum, bytes, is_right};
use super::{KeyAddress, KeyStore, Old, OwnKeyId, check_sum};
use crate::StoreError;
use crate::db::Db;

/// What is done with one of our own keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyChoices {
    /// It was made here, so nobody else has a backup of it. Of a key that was brought in nobody knows.
    pub is_made_here: bool,
    /// "Send it along with my messages": its public half, unseen in every message.
    pub goes_along: bool,
    /// It was put on the public list.
    pub is_published: bool,
    /// The user put a reminder about this key off until then.
    pub remind_at: Option<Timestamp>,
}

impl Default for KeyChoices {
    /// Those of a key that was brought in.
    fn default() -> Self {
        Self {
            is_made_here: false,
            goes_along: true,
            is_published: false,
            remind_at: None,
        }
    }
}

/// When the user is asked for the passphrase of a key. **It says how keys are to be kept, not how one is**: that is in
/// [`OwnKey::entry`](super::OwnKey::entry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum AskPassphrase {
    /// Never: the credential store of the system has it.
    #[default]
    Never,
    /// When it wasn't used for 15 minutes.
    AfterFifteenMinutes,
    /// Once, with the first use after my-mail started.
    AtStart,
    /// For every use.
    EveryTime,
}

impl AskPassphrase {
    /// Every choice, in the order the settings list them, which is also how the file counts them.
    pub const ALL: [Self; 4] = [
        Self::Never,
        Self::AfterFifteenMinutes,
        Self::AtStart,
        Self::EveryTime,
    ];
}

impl ToSql for AskPassphrase {
    fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
        i64::from(*self as u8).to_sql(to)
    }
}

impl FromSql for AskPassphrase {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let number = usize::try_from(value.as_i64()?).ok();
        let found = number.and_then(|number| Self::ALL.get(number));
        found.copied().ok_or(FromSqlError::InvalidType)
    }
}

/// What was chosen of a key, and the number of when. Two sides that chose at once are told apart by what they say. It is written for
/// every bringing-in of the key, and goes with it: of those that are left, the highest counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Chosen {
    pub(super) number: i64,
    pub(super) choices: KeyChoices,
}

pub(super) const CHOSEN: &str =
    "key_id, birth, number, is_made_here, goes_along, is_published, remind_at, check_sum";

impl Chosen {
    fn sum(&self, (key, birth): &(OwnKeyId, Birth)) -> Sum {
        let KeyChoices {
            is_made_here,
            goes_along,
            is_published,
            remind_at,
        } = self.choices;
        check_sum(&[
            b"choices",
            &key.0,
            &birth.0,
            &self.number.to_be_bytes(),
            &[is_made_here, goes_along, is_published].map(u8::from),
            &bytes(remind_at.map(Timestamp::unix_millis)),
        ])
    }

    /// From the columns of [`CHOSEN`], or `None` if it isn't what was written.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<((OwnKeyId, Birth), Self)>> {
        let id = (row.get(0)?, row.get(1)?);
        let remind_at: Option<i64> = row.get(6)?;
        let chosen = Self {
            number: row.get(2)?,
            choices: KeyChoices {
                is_made_here: row.get(3)?,
                goes_along: row.get(4)?,
                is_published: row.get(5)?,
                remind_at: remind_at.map(Timestamp::from_unix_millis),
            },
        };
        Ok(is_right(row, 7, &chosen.sum(&id))?.then_some((id, chosen)))
    }

    pub(super) fn write(&self, db: Db<'_>, id: &(OwnKeyId, Birth)) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO key_choices ({CHOSEN}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"),
            params![
                id.0,
                id.1,
                self.number,
                self.choices.is_made_here,
                self.choices.goes_along,
                self.choices.is_published,
                self.choices.remind_at.map(Timestamp::unix_millis),
                self.sum(id)
            ],
        )?;
        Ok(())
    }

    pub(super) fn join(self, other: Self) -> Self {
        let rank = |one: &Self| {
            let KeyChoices {
                is_made_here,
                goes_along,
                is_published,
                remind_at,
            } = one.choices;
            let remind_at = remind_at.map(Timestamp::unix_millis);
            // A key that isn't sent along can still be; one that was can't be taken back.
            let choices = (is_made_here, !goes_along, is_published, remind_at);
            (one.number, choices)
        };
        if rank(&other) > rank(&self) {
            other
        } else {
            self
        }
    }
}

fn chosen(db: Db<'_>, key: OwnKeyId) -> Result<Option<Chosen>, StoreError> {
    let read = db.all(
        &format!("SELECT {CHOSEN} FROM key_choices WHERE key_id = ?1"),
        [key],
        |row| Ok(file::passed_over("key_choices", Chosen::read(row)).flatten()),
    )?;
    let all = read.into_iter().flatten().map(|(_, one)| one);
    Ok(all.reduce(Chosen::join))
}

/// The choices of a key. What can't be read is as if nothing had been chosen.
pub(super) fn of(db: Db<'_>, key: OwnKeyId) -> Result<KeyChoices, StoreError> {
    Ok(chosen(db, key)?.map_or_else(KeyChoices::default, |one| one.choices))
}

/// A key was brought in, with this birth: what was chosen of it goes on. If nothing was, `new` is.
pub(super) fn go_on(
    db: Db<'_>,
    key: OwnKeyId,
    birth: Birth,
    new: Option<KeyChoices>,
) -> Result<(), StoreError> {
    let new = new.map(|choices| Chosen { number: 1, choices });
    match new.or(chosen(db, key)?) {
        Some(chosen) => chosen.write(db, &(key, birth)),
        None => Ok(()),
    }
}

/// When the user is asked for a passphrase, and the number of when that was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Asks {
    pub(super) number: i64,
    pub(super) asks: AskPassphrase,
}

pub(super) const ASKS: &str = "asks, number, check_sum";

impl Asks {
    fn sum(self) -> [u8; 32] {
        check_sum(&[b"asks", &[self.asks as u8], &self.number.to_be_bytes()])
    }

    /// From the columns of [`ASKS`].
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let asks = Self {
            asks: row.get(0)?,
            number: row.get(1)?,
        };
        Ok(is_right(row, 2, &asks.sum())?.then_some(asks))
    }

    pub(super) fn write(self, db: Db<'_>) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO key_settings (id, {ASKS}) VALUES (1, ?1, ?2, ?3)"),
            params![self.asks, self.number, self.sum()],
        )?;
        Ok(())
    }
}

fn asks(db: Db<'_>) -> Result<Option<Asks>, StoreError> {
    let read = db.first(
        &format!("SELECT {ASKS} FROM key_settings WHERE id = 1"),
        [],
        Asks::read,
    );
    Ok(unreadable(read)?.flatten().flatten())
}

/// By what an address is found that isn't written down any more.
pub(super) type NameHash = [u8; 32];

/// Whether mail to an address is always encrypted, and the number of when that was said. The order says which of two counts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Always {
    pub(super) number: i64,
    pub(super) is_on: bool,
    /// Whose it is, as long as it is always, and known.
    pub(super) address: Option<KeyAddress>,
}

pub(super) const ALWAYS: &str = "id, is_always, address, number, check_sum";

impl Always {
    pub(super) fn sum(&self, id: &NameHash) -> Sum {
        let address = self.address.as_ref();
        check_sum(&[
            b"always",
            id,
            &[u8::from(self.is_on)],
            address.map_or(&[], |address| address.as_str().as_bytes()),
            &self.number.to_be_bytes(),
        ])
    }

    /// From the columns of [`ALWAYS`]. If it isn't what was written it is in doubt, and then it is always: mail is not to go out readable
    /// because a disk failed.
    pub(super) fn read(row: &Row<'_>) -> rusqlite::Result<(NameHash, Result<Self, Doubt>)> {
        let id: NameHash = row.get(0)?;
        let read = || {
            Ok::<_, rusqlite::Error>(Self {
                is_on: row.get(1)?,
                address: row.get(2)?,
                number: row.get(3)?,
            })
        };
        let computed = match read() {
            Ok(one) if is_right(row, 4, &one.sum(&id)).unwrap_or(false) => {
                return Ok((id, Ok(one)));
            }
            Ok(one) => Some(one.sum(&id)),
            Err(_) => None,
        };
        let subject = records::subject_of_always(&id);
        Ok((id, Err(Doubt::of(row, subject, 4, computed)?)))
    }

    pub(super) fn write(&self, db: Db<'_>, id: &NameHash) -> Result<(), StoreError> {
        db.run(
            &format!("INSERT OR REPLACE INTO peer_choices ({ALWAYS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
            params![id, self.is_on, self.address, self.number, self.sum(id)],
        )?;
        Ok(())
    }
}

fn hash(address: &KeyAddress) -> NameHash {
    check_sum(&[b"address", address.as_str().as_bytes()])
}

fn always(db: Db<'_>, id: &NameHash) -> Result<Option<Result<Always, Doubt>>, StoreError> {
    let found = db.first(
        &format!("SELECT {ALWAYS} FROM peer_choices WHERE id = ?1"),
        [id],
        Always::read,
    )?;
    Ok(found.map(|(_, always)| always))
}

fn is_always(db: Db<'_>, id: &NameHash) -> Result<bool, StoreError> {
    let known = match always(db, id)? {
        Some(Ok(always)) if !always.is_on => Some(always.sum(id)),
        Some(_) => return Ok(true),
        None => None,
    };
    records::is_in_doubt(db, &records::subject_of_always(id), known.as_slice())
}

fn write_always(db: Db<'_>, address: &KeyAddress, is_on: bool) -> Result<(), StoreError> {
    let id = hash(address);
    let subject = records::subject_of_always(&id);
    let number = match always(db, &id)? {
        Some(Ok(known)) => {
            records::write_passed(db, &known.sum(&id))?;
            known.number
        }
        // Only settled, or another file that has the same damage would bring it back.
        Some(Err(doubt)) => {
            doubt.write(db)?;
            0
        }
        // Nothing is left of somebody who was never in it.
        None if !is_on && !records::is_in_doubt(db, &subject, &[])? => return Ok(()),
        None => 0,
    };
    records::settle_doubts(db, &subject)?;
    let now = Always {
        number: records::next(number),
        is_on,
        address: is_on.then(|| address.clone()),
    };
    now.write(db, &id)?;
    file::touch(db)
}

impl KeyStore {
    /// Changes what is done with a key, in one step with whatever else changes about it.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`], and the write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn choose_for_own_key(
        &self,
        key: OwnKeyId,
        change: impl FnOnce(&mut KeyChoices) + Send + 'static,
    ) -> Result<KeyChoices, StoreError> {
        self.key_step(Old::MayWait, move |db| {
            let births = own::births_of_row(db, key)?;
            let known = chosen(db, key)?;
            let before = known.map_or_else(KeyChoices::default, |one| one.choices);
            let mut choices = before;
            change(&mut choices);
            if choices != before {
                let now = Chosen {
                    number: records::next(known.map_or(0, |one| one.number)),
                    choices,
                };
                for birth in births {
                    now.write(db, &(key, birth))?;
                }
                file::touch(db)?;
            }
            Ok(choices)
        })
        .await
    }

    /// When the user is asked for the passphrase of a key.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::own_keys`].
    pub async fn asks_for_passphrase(&self) -> Result<AskPassphrase, StoreError> {
        self.step(|db| Ok(asks(db)?.map_or_else(AskPassphrase::default, |asks| asks.asks)))
            .await
    }

    /// Changes that. It changes no key: [`KeyStore::change_own_key`] does.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn ask_for_passphrase(&self, when: AskPassphrase) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            let known = asks(db)?.map_or(0, |asks| asks.number);
            let now = Asks {
                number: records::next(known),
                asks: when,
            };
            now.write(db)?;
            file::touch(db)
        })
        .await
    }

    /// "Always encrypt to …", on or off.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn always_encrypt(
        &self,
        address: KeyAddress,
        is_always: bool,
    ) -> Result<(), StoreError> {
        // Taken out, only its hash is left in the files.
        let old = if is_always {
            Old::MayWait
        } else {
            Old::GoesNow
        };
        self.key_step(old, move |db| write_always(db, &address, is_always))
            .await
    }

    /// Which of these are marked "Always encrypt", in their order.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::own_keys`]. **Whoever asks before sending doesn't send then**: an error is not a "no".
    pub async fn always_encrypted(
        &self,
        addresses: Vec<KeyAddress>,
    ) -> Result<Vec<KeyAddress>, StoreError> {
        self.step(move |db| {
            let mut found = Vec::new();
            for address in addresses {
                if is_always(db, &hash(&address))? {
                    found.push(address);
                }
            }
            Ok(found)
        })
        .await
    }
}
