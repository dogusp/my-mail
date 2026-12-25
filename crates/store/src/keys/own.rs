//! Our own keys: one row for each, and beside it its forms, with what is sealed.
//!
//! # A key and its passphrase
//!
//! The private key is here, its passphrase in the credential store. Whoever has one without the other can open nothing, and
//! the two can't be written at once. So the caller goes in this order, and wherever it stops, one whole pair is left:
//!
//! 1. The store writes the new form as *coming*, and the number of the entry its passphrase is to have
//!    ([`KeyStore::add_own_key`], [`KeyStore::change_own_key`]). What was there before goes on being the key.
//! 2. The caller saves the passphrase under that number, reads it back, and opens the key with it.
//! 3. [`KeyStore::own_key_proved`] makes it the key, in one transaction. What was the key before is kept. If step 2 failed,
//!    [`KeyStore::own_key_failed`] takes the new form back.
//! 4. A credential store may say "saved" before it is. So the form from before goes only when the new one was opened after
//!    **another start** of my-mail ([`KeyStore::own_key_lasted`]). If its passphrase is lost by then, the caller tries the others, the
//!    newest first, and [`KeyStore::own_key_went_back`] makes the one that opens the key again. If none does, all of them stay.
//!
//! **No private key goes but by the user's own removal** ([`records`](super::records)). A form is let go only for another that has every
//! part of it and has just been opened, and only here: another file that still has it brings it back, and it is looked at again.
//!
//! **If a form is gone at step 2 or 3** ([`StoreError::KeyNotFound`]), another my-mail took it for unfinished. Whoever made the
//! entry deletes it then, as nobody else knows of it any more.
//!
//! [`KeyStore::own_key_work`] says at every start what is left to do. Entries of the credential store that nothing needs any
//! more are named there until [`KeyStore::key_entry_is_gone`]: also those of a removed key, whose row goes at once.
//!
//! **Two files may have gone on apart**, and then a key has a form of each side. One of them is the key, and
//! none goes that has something the key hasn't: it is named in [`OwnKeyWork::beside`] until the two are put together, which takes
//! the passphrases. So does nothing go that can't be read: its entry in the credential store stays until the key is removed. Two
//! computers that share the files each have a credential store of their own, and each uses the form that opens there.
//!
//! **"The credential store is locked" is not "there is no such passphrase".** Nothing is judged then; it waits for the next start.

use std::collections::BTreeSet;
use std::fmt;

use my_mail_model::Timestamp;
use rusqlite::params;
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};

use super::choices::{self, KeyChoices};
use super::file::{self, unreadable};
use super::peers::{self, KeyWithdrawal};
use super::records::{self, ABOUT, About, Births, Dropped, ENTRY, Entry, FORM, Form, USE, Use};
use super::{KeyAddress, KeyKind, KeyName, KeyRef, KeyStore, MAX_KEY, Old, check_sum, sealed};
use crate::StoreError;
use crate::db::Db;

/// The most parts a key may have, as `my-mail-seal` takes no more of one.
const PARTS: usize = 1000;

/// A number of 128 bits.
macro_rules! number {
    ($(#[$about:meta])* $seen:vis $name:ident) => {
        $(#[$about])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        $seen struct $name(pub(super) [u8; 16]);

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.iter().try_for_each(|byte| write!(formatter, "{byte:02x}"))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}({self})", stringify!($name))
            }
        }

        impl ToSql for $name {
            fn to_sql(&self, to: Assign<'_>) -> rusqlite::Result<()> {
                self.0.as_slice().to_sql(to)
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                let bytes = value.as_blob()?.try_into();
                bytes.map(Self).map_err(|_| FromSqlError::InvalidType)
            }
        }
    };
}

number! {
    /// One of our own keys. It says which key it is, so it is the same in every file, and again when the key was removed and is brought
    /// in again.
    pub OwnKeyId
}
number! {
    /// That a key was made here, or brought in: another number each time. A removal names these.
    pub(super) Birth
}
number! {
    /// An entry of the system's credential store that has the passphrase of a key. Its text (32 letters and digits) is all of
    /// the entry's name that depends on the key: nothing in it says whose key it is.
    pub KeyEntryId
}

impl KeyEntryId {
    /// Its number.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}
number! {
    /// A key as it was written once. Every change of a key makes a new one, with a number by chance.
    pub FormId
}

impl OwnKeyId {
    /// The key with this number, as [`as_bytes`](Self::as_bytes) gave it.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub(super) fn of(key: &KeyRef) -> Self {
        let sum = check_sum(&[
            b"own key",
            key.kind.as_str().as_bytes(),
            key.name.as_bytes(),
            &key.certificate,
        ]);
        let mut id = [0; 16];
        id.copy_from_slice(&sum[..16]);
        Self(id)
    }
}

/// A part of a key, by name: one that opens something here, or one that isn't here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPart {
    /// Its name.
    pub name: KeyName,
    /// Its kind, as OpenPGP numbers them.
    pub algorithm: u8,
    /// Whether its private half is somewhere else.
    pub is_missing: bool,
}

/// What a key consists of.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyForm {
    /// The private half, **under a passphrase**: the packets of OpenPGP, or PKCS #8 for S/MIME.
    pub sealed: Vec<u8>,
    /// The public half, or the certificate.
    pub public: Vec<u8>,
    /// The certificates above it, from the nearest on. None for OpenPGP.
    pub above: Vec<Vec<u8>>,
    /// The parts that open something here, and those that aren't here. None for S/MIME.
    pub parts: Vec<KeyPart>,
}

impl fmt::Debug for KeyForm {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyForm")
            .field("sealed", &self.sealed.len())
            .field("public", &self.public.len())
            .field("above", &self.above.len())
            .field("parts", &self.parts.len())
            .finish()
    }
}

/// Where the passphrase of a new form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewPassphrase {
    /// It is to be saved in the credential store, in an entry of its own.
    Saved,
    /// The user is asked for it every time.
    Asked,
}

/// A key made here, or brought in.
#[derive(Debug, Clone)]
pub struct NewOwnKey {
    /// Which it is.
    pub key: KeyRef,
    /// What it consists of.
    pub form: KeyForm,
    /// The addresses it is for.
    pub addresses: Vec<KeyAddress>,
    /// Whether it was made here. Then somebody has to be reminded of a backup.
    pub is_made_here: bool,
    /// Where its passphrase is.
    pub passphrase: NewPassphrase,
    /// Now.
    pub at: Timestamp,
}

/// What came of writing a form of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddedKey {
    /// It is the key now.
    Ready {
        /// The key.
        key: OwnKeyId,
        /// The form.
        form: FormId,
    },
    /// It will be, once its passphrase was saved in this entry, read back, and the key opened with it
    /// ([`KeyStore::own_key_proved`]).
    Coming {
        /// The key.
        key: OwnKeyId,
        /// The form.
        form: FormId,
        /// The entry to make.
        entry: KeyEntryId,
    },
    /// It is here already, and nothing was changed. It can be changed ([`KeyStore::change_own_key`]) when what was brought in has
    /// more of it.
    HereAlready {
        /// The key.
        key: OwnKeyId,
    },
}

/// One of our own keys, for a list. A key that is only coming is not in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnKey {
    /// Its number.
    pub id: OwnKeyId,
    /// Which it is.
    pub key: KeyRef,
    /// The addresses it is for, each with whether mail from there is written with it.
    pub addresses: Vec<(KeyAddress, bool)>,
    /// When it was made here or brought in.
    pub added_at: Timestamp,
    /// When a backup of it was last saved and found to be good. None as well when parts of the key came after it.
    pub backed_up_at: Option<Timestamp>,
    /// Where its passphrase is, or none if the user is asked.
    pub entry: Option<KeyEntryId>,
    /// What is done with it.
    pub choices: KeyChoices,
    /// If it was taken back.
    pub withdrawal: Option<KeyWithdrawal>,
    /// It is here and can't be read any more. It opens nothing until it is brought in again from a backup
    /// ([`KeyStore::add_own_key`]).
    pub is_damaged: bool,
}

/// A key as it is stored, for opening it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredForm {
    /// Which form.
    pub id: FormId,
    /// What it consists of.
    pub form: KeyForm,
    /// Where its passphrase is, or none if the user is asked.
    pub entry: Option<KeyEntryId>,
}

/// A form that was still coming when my-mail ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnfinishedKey {
    /// Its key.
    pub key: OwnKeyId,
    /// The form. If it opens with what is in its entry, it is [proved](KeyStore::own_key_proved); if there is no such entry or it is
    /// another passphrase, it [failed](KeyStore::own_key_failed).
    pub form: FormId,
    /// Whether there is no key without it: it was being made or brought in, not changed.
    pub is_new: bool,
}

/// A key that was changed before this start, and still has what it was before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnprovenKey {
    /// The key.
    pub key: OwnKeyId,
    /// What it is now. If it opens, it [lasted](KeyStore::own_key_lasted).
    pub form: FormId,
    /// What it was before, or is on another computer: if the passphrase of `form` is lost, these are tried in this order, and the first
    /// that opens [is the key again](KeyStore::own_key_went_back).
    pub others: Vec<FormId>,
}

/// A form of a key that went its own way in another file, with a part that the key as it is now hasn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BesideForm {
    /// The key.
    pub key: OwnKeyId,
    /// The form, to be [read](KeyStore::own_key_form), opened with its own passphrase, and put together with what the key is now. When
    /// the key has everything of it and [lasted](KeyStore::own_key_lasted), it goes. If this one opens and the key doesn't, it
    /// [is the key](KeyStore::own_key_went_back).
    pub form: FormId,
}

/// What is to be done for our own keys after a start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnKeyWork {
    /// Forms whose passphrase may or may not have been saved.
    pub unfinished: Vec<UnfinishedKey>,
    /// Keys that were changed, to be opened as they are now.
    pub unproven: Vec<UnprovenKey>,
    /// Forms with something the key hasn't. Nothing is lost while they wait.
    pub beside: Vec<BesideForm>,
    /// Entries of the credential store to delete.
    pub unneeded: Vec<KeyEntryId>,
}

fn millis(at: Timestamp) -> i64 {
    at.unix_millis()
}

fn chance(db: Db<'_>) -> Result<[u8; 16], StoreError> {
    db.first("SELECT randomblob(16)", [], |row| row.get(0))?
        .ok_or_else(|| db.invalid("own_key_forms", "id"))
}

/// Refuses what must not get onto the disk, before a transaction begins.
fn check(key: &KeyRef, form: &KeyForm) -> Result<(), StoreError> {
    if !sealed::is_sealed(key.kind, &form.sealed) {
        return Err(StoreError::KeyNotSealed);
    }
    let is_smime = key.kind == KeyKind::Smime;
    let fits = form.sealed.len() <= MAX_KEY
        && key.fits(&form.public)
        && form.parts.len() <= PARTS
        && if is_smime {
            form.parts.is_empty()
        } else {
            form.above.is_empty()
        };
    fits.then_some(()).ok_or(StoreError::KeyUnfit)
}

/// Where the forms and rows of one key stand.
struct Here {
    id: OwnKeyId,
    /// The rows that can be read, one for each time it was brought in.
    abouts: Vec<About>,
    /// The forms that can be read, the lowest number first.
    forms: Vec<Form>,
    /// Those that can't.
    unreadable: Vec<FormId>,
}

impl Here {
    fn read(db: Db<'_>, id: OwnKeyId) -> Result<Self, StoreError> {
        let mut here = Self {
            id,
            abouts: abouts(db, id)?,
            forms: Vec::new(),
            unreadable: Vec::new(),
        };
        let all: Vec<FormId> = db.all(
            "SELECT id FROM own_key_forms WHERE key_id = ?1 ORDER BY number, id",
            [id],
            |row| row.get(0),
        )?;
        for form in all {
            match read_form(db, form)? {
                Some(form) => here.forms.push(form),
                None => here.unreadable.push(form),
            }
        }
        Ok(here)
    }

    /// The highest number of a form.
    fn last(&self) -> i64 {
        self.forms.last().map_or(0, |form| form.number)
    }

    /// Lets a form go from this database and its copy, and notes that its passphrase isn't needed for it.
    fn let_go(db: Db<'_>, form: &Form, dropped: &mut Dropped) -> Result<(), StoreError> {
        let id = form.id();
        Entry::note(db, form)?;
        records::write_gone(db, &id.0)?;
        db.run("DELETE FROM own_key_forms WHERE id = ?1", [id])?;
        if form.number == 0 {
            dropped.coming.insert(id);
        } else {
            dropped.old.insert(id);
        }
        Ok(())
    }

    /// A change that never came to an end gives way to another.
    fn let_coming_go(&mut self, db: Db<'_>, dropped: &mut Dropped) -> Result<(), StoreError> {
        for form in self.forms.extract_if(.., |form| form.number == 0) {
            Self::let_go(db, &form, dropped)?;
        }
        self.forget_nothing(db, dropped).map(drop)
    }

    /// Takes out the bringings-in that came to nothing: no form is of them, and none ever was a key. True if there was one.
    fn forget_nothing(&mut self, db: Db<'_>, dropped: &mut Dropped) -> Result<bool, StoreError> {
        // A form that can't be read may be of any.
        if !self.unreadable.is_empty() {
            return Ok(false);
        }
        let forms = &self.forms;
        let is_nothing = |about: &mut About| {
            !about.came && !forms.iter().any(|form| form.births.contains(&about.birth))
        };
        let mut was_any = false;
        for About { birth, .. } in self.abouts.extract_if(.., is_nothing) {
            for table in ["own_keys", "own_key_addresses", "key_choices"] {
                let key = if table == "own_keys" { "id" } else { "key_id" };
                db.run(
                    &format!("DELETE FROM {table} WHERE {key} = ?1 AND birth = ?2"),
                    params![self.id, birth],
                )?;
            }
            dropped.births.insert(birth);
            was_any = true;
        }
        Ok(was_any)
    }

    /// The key came to be with this form, for all that it belongs to.
    fn came(&self, db: Db<'_>, form: &Form) -> Result<(), StoreError> {
        for of_form in form.abouts() {
            let known = self.abouts.iter().find(|one| one.birth == of_form.birth);
            let about = known.cloned().map_or(of_form.clone(), |known| About {
                came: true,
                ..known
            });
            about.write(db)?;
        }
        Ok(())
    }

    /// The key is brought in once more, for the same addresses.
    fn born_again(&self, db: Db<'_>, about: &About) -> Result<(), StoreError> {
        about.write(db)?;
        let addresses = db.all(
            "SELECT DISTINCT address FROM own_key_addresses WHERE key_id = ?1",
            [self.id],
            |row| Ok(file::passed_over("own_key_addresses", row.get(0))),
        )?;
        for address in addresses.into_iter().flatten() {
            records::write_address(db, self.id, &address, about.birth)?;
        }
        choices::go_on(db, self.id, about.birth, None)
    }
}

/// The rows of a key that can be read.
fn abouts(db: Db<'_>, id: OwnKeyId) -> Result<Vec<About>, StoreError> {
    let found = db.all(
        &format!("SELECT {ABOUT} FROM own_keys WHERE id = ?1 ORDER BY birth"),
        [id],
        |row| Ok(file::passed_over("own_keys", About::read(row)).flatten()),
    )?;
    Ok(found.into_iter().flatten().collect())
}

/// Every bringing-in of a key whose row can be read, also of one that is only coming.
pub(super) fn births_of_row(db: Db<'_>, id: OwnKeyId) -> Result<Births, StoreError> {
    let births: Births = abouts(db, id)?.iter().map(|about| about.birth).collect();
    if births.is_empty() {
        return Err(StoreError::KeyNotFound);
    }
    Ok(births)
}

/// A form, or `None` if it can't be read. [`StoreError::KeyNotFound`] if there is no such row.
fn read_form(db: Db<'_>, form: FormId) -> Result<Option<Form>, StoreError> {
    let read = db.first(
        &format!("SELECT {FORM} FROM own_key_forms WHERE id = ?1"),
        [form],
        Form::read,
    );
    match unreadable(read)? {
        Some(Some(form)) => Ok(form),
        Some(None) => Err(StoreError::KeyNotFound),
        None => Ok(None),
    }
}

/// The key as it is now, or why there is none.
fn current(db: Db<'_>, key: OwnKeyId) -> Result<FormId, StoreError> {
    let form = db.first(
        "SELECT id FROM own_key_forms WHERE key_id = ?1 AND number > 0 ORDER BY number DESC, id DESC LIMIT 1",
        [key],
        |row| row.get(0),
    )?;
    if let Some(form) = form {
        return Ok(form);
    }
    let came = abouts(db, key)?.into_iter().find(|about| about.came);
    Err(came.map_or(StoreError::KeyNotFound, |about| {
        StoreError::KeyDamaged(about.key.name)
    }))
}

/// Writes a new key, unless it is here already.
fn add(
    db: Db<'_>,
    new: &NewOwnKey,
    run: i64,
    dropped: &mut Dropped,
) -> Result<AddedKey, StoreError> {
    let id = OwnKeyId::of(&new.key);
    match current(db, id) {
        Ok(form) if read_form(db, form)?.is_some() => {
            return Ok(AddedKey::HereAlready { key: id });
        }
        Ok(_) | Err(StoreError::KeyDamaged(_) | StoreError::KeyNotFound) => {}
        Err(error) => return Err(error),
    }
    let mut here = Here::read(db, id)?;
    // What can't be read any more says nothing. If another file has it, it comes back from there.
    for form in here.unreadable.drain(..) {
        db.run("DELETE FROM own_key_forms WHERE id = ?1", [form])?;
    }
    let about = About {
        key: new.key.clone(),
        birth: Birth(chance(db)?),
        came: false,
        added_at: millis(new.at),
        backed_up_at: None,
    };
    // A row that can't be read may be all that still says that there was such a key. Now its name is known again.
    let births: Vec<Birth> = db.all("SELECT birth FROM own_keys WHERE id = ?1", [id], |row| {
        row.get(0)
    })?;
    for birth in births {
        if !here.abouts.iter().any(|about| about.birth == birth) {
            let named = About {
                birth,
                came: true,
                ..about.clone()
            };
            named.write(db)?;
            here.abouts.push(named);
        }
    }
    // It was coming, and never came.
    here.let_coming_go(db, dropped)?;
    about.write(db)?;
    let made = KeyChoices {
        is_made_here: new.is_made_here,
        ..KeyChoices::default()
    };
    let is_here = here.abouts.iter().any(|about| about.came);
    choices::go_on(db, id, about.birth, (!is_here).then_some(made))?;
    for address in &new.addresses {
        records::write_address(db, id, address, about.birth)?;
    }
    let form = Form {
        key: new.key.clone(),
        births: Births::from([about.birth]),
        number: 0,
        run,
        added_at: about.added_at,
        backed_up_at: None,
        stored: StoredForm {
            id: FormId(chance(db)?),
            form: new.form.clone(),
            entry: None,
        },
    };
    here.abouts.push(about);
    place(db, &here, form, new.passphrase)
}

/// Writes a form with a passphrase of its own.
fn place(
    db: Db<'_>,
    here: &Here,
    mut form: Form,
    passphrase: NewPassphrase,
) -> Result<AddedKey, StoreError> {
    let (key, id) = (here.id, form.id());
    match passphrase {
        NewPassphrase::Asked => {
            form.number = records::next(here.last());
            form.write(db)?;
            here.came(db, &form)?;
            Ok(AddedKey::Ready { key, form: id })
        }
        NewPassphrase::Saved => {
            let entry = KeyEntryId(chance(db)?);
            form.stored.entry = Some(entry);
            Entry::note(db, &form)?;
            form.write(db)?;
            Ok(AddedKey::Coming {
                key,
                form: id,
                entry,
            })
        }
    }
}

/// What a key is to be from now on.
struct Change {
    from: FormId,
    form: KeyForm,
    passphrase: Option<NewPassphrase>,
    withdrawal: Option<KeyWithdrawal>,
    /// Whether something was brought in for it, and is in this form.
    is_brought_in: bool,
}

fn change(
    db: Db<'_>,
    key: OwnKeyId,
    change: &Change,
    run: i64,
    dropped: &mut Dropped,
) -> Result<AddedKey, StoreError> {
    let Change { from, form, .. } = change;
    if current(db, key)? != *from {
        return Err(StoreError::KeyChanged);
    }
    let mut here = Here::read(db, key)?;
    let Some(old) = here.forms.iter().find(|form| form.id() == *from).cloned() else {
        return Err(damaged(db, *from)?);
    };
    check(&old.key, form)?;
    if let Some(withdrawal) = &change.withdrawal {
        if withdrawal.key != old.key {
            return Err(StoreError::KeyUnfit);
        }
        peers::withdraw(db, withdrawal)?;
    }
    here.let_coming_go(db, dropped)?;
    // The backup doesn't have what is new: a part nobody had heard of, or one that wasn't here.
    let has = |parts: &[KeyPart], name: &KeyName, is_missing: bool| {
        parts
            .iter()
            .any(|part| part.name == *name && part.is_missing == is_missing)
    };
    let had = &old.stored.form.parts;
    let has_more = form
        .parts
        .iter()
        .any(|part| !part.is_missing && !has(had, &part.name, false))
        || had
            .iter()
            .any(|part| part.is_missing && !has(&form.parts, &part.name, true));
    let mut new = Form {
        run,
        number: 0,
        backed_up_at: old.backed_up_at.filter(|_| !has_more),
        stored: StoredForm {
            id: FormId(chance(db)?),
            form: form.clone(),
            entry: old.stored.entry,
        },
        ..old
    };
    if change.is_brought_in {
        let about = About {
            key: new.key.clone(),
            birth: Birth(chance(db)?),
            came: false,
            added_at: new.added_at,
            backed_up_at: None,
        };
        here.born_again(db, &about)?;
        new.births.insert(about.birth);
        here.abouts.push(about);
    }
    if let Some(passphrase) = change.passphrase {
        new.stored.entry = None;
        return place(db, &here, new, passphrase);
    }
    new.number = records::next(here.last());
    Entry::note(db, &new)?;
    new.write(db)?;
    here.came(db, &new)?;
    Ok(AddedKey::Ready {
        key,
        form: new.id(),
    })
}

/// The key of a form, and its number.
fn owner(db: Db<'_>, form: FormId) -> Result<(OwnKeyId, i64), StoreError> {
    db.first(
        "SELECT key_id, number FROM own_key_forms WHERE id = ?1",
        [form],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?
    .ok_or(StoreError::KeyNotFound)
}

/// The key of a form that is what the key is now.
fn owner_of_current(db: Db<'_>, form: FormId) -> Result<OwnKeyId, StoreError> {
    let (key, _) = owner(db, form)?;
    if current(db, key).ok() == Some(form) {
        Ok(key)
    } else {
        Err(StoreError::KeyChanged)
    }
}

fn proved(db: Db<'_>, form: FormId) -> Result<(), StoreError> {
    let (key, number) = owner(db, form)?;
    if number > 0 {
        return owner_of_current(db, form).map(drop);
    }
    let here = Here::read(db, key)?;
    let Some(coming) = here.forms.iter().find(|one| one.id() == form) else {
        return Err(damaged(db, form)?);
    };
    let now = Form {
        number: records::next(here.last()),
        ..coming.clone()
    };
    now.write(db)?;
    here.came(db, &now)
}

fn failed(db: Db<'_>, form: FormId, dropped: &mut Dropped) -> Result<(), StoreError> {
    let (key, number) = match owner(db, form) {
        Err(StoreError::KeyNotFound) => return Ok(()),
        owner => owner?,
    };
    if number > 0 {
        return Err(StoreError::KeyChanged);
    }
    let mut here = Here::read(db, key)?;
    let Some(at) = here.forms.iter().position(|one| one.id() == form) else {
        return Err(damaged(db, form)?);
    };
    Here::let_go(db, &here.forms.remove(at), dropped)?;
    here.forget_nothing(db, dropped).map(drop)
}

/// The other forms of a key that may go when `current` lasted: those of which it has everything.
fn replaced<'a>(here: &'a Here, current: &Form) -> Vec<&'a Form> {
    let others = here.forms.iter().filter(|form| form.number > 0);
    others
        .filter(|form| form.id() != current.id() && current.has_all_of(form))
        .collect()
}

fn lasted(db: Db<'_>, form: FormId, run: i64, dropped: &mut Dropped) -> Result<FormId, StoreError> {
    let key = owner_of_current(db, form)?;
    let here = Here::read(db, key)?;
    let Some(current) = here.forms.iter().find(|one| one.id() == form) else {
        return Err(damaged(db, form)?);
    };
    if current.run == run {
        return Err(StoreError::KeyChanged);
    }
    let old = replaced(&here, current);
    // It takes over what they belong to, or a removal that only knows of its own would take the key from under the others.
    let births: Births = (old.iter().copied().chain([current]))
        .flat_map(|form| form.births.iter().copied())
        .collect();
    let mut stays = form;
    if births != current.births {
        let new = current.with_births(births, records::next(here.last()));
        Entry::note(db, &new)?;
        new.write(db)?;
        here.came(db, &new)?;
        Here::let_go(db, current, dropped)?;
        stays = new.id();
    }
    // If it was made before, and this one came again beside it, it is among them.
    for old in old.into_iter().filter(|old| old.id() != stays) {
        Here::let_go(db, old, dropped)?;
    }
    Ok(stays)
}

fn went_back(db: Db<'_>, form: FormId, to: FormId) -> Result<(), StoreError> {
    let key = owner_of_current(db, form)?;
    let here = Here::read(db, key)?;
    let Some(before) = here.forms.iter().find(|one| one.id() == to) else {
        return Err(damaged(db, to)?);
    };
    if before.number == 0 {
        return Err(StoreError::KeyChanged);
    }
    let now = Form {
        number: records::next(here.last()),
        ..before.clone()
    };
    now.write(db)
}

/// That the key of this form can't be read.
fn damaged(db: Db<'_>, form: FormId) -> Result<StoreError, StoreError> {
    let (key, _) = owner(db, form)?;
    if let Some(about) = abouts(db, key)?.into_iter().next() {
        return Ok(StoreError::KeyDamaged(about.key.name));
    }
    let name = db.first(
        "SELECT name FROM own_key_forms WHERE id = ?1",
        [form],
        |row| row.get(0),
    );
    let name = unreadable(name)?.flatten();
    Ok(name.map_or_else(
        || db.invalid("own_key_forms", "name"),
        StoreError::KeyDamaged,
    ))
}

/// A form that is whole. Of another nothing is given out.
fn read(db: Db<'_>, form: FormId) -> Result<StoredForm, StoreError> {
    match read_form(db, form)? {
        Some(form) => Ok(form.stored),
        None => Err(damaged(db, form)?),
    }
}

/// The addresses of a key, each with whether mail from there is written with it.
fn addresses(
    db: Db<'_>,
    key: OwnKeyId,
    kind: KeyKind,
) -> Result<Vec<(KeyAddress, bool)>, StoreError> {
    let addresses = db.all(
        "SELECT DISTINCT address FROM own_key_addresses WHERE key_id = ?1 ORDER BY address",
        [key],
        |row| Ok(file::passed_over("own_key_addresses", row.get(0))),
    )?;
    let addresses = addresses.into_iter().flatten();
    addresses
        .map(|address: KeyAddress| {
            let used = used(db, &address, kind)?.filter(|used| used.key == key);
            let is_used = match used {
                Some(used) => !records::are_removed(db, &used.births)?,
                None => false,
            };
            Ok((address, is_used))
        })
        .collect()
}

/// With which key mail from this address is written. That one may be gone.
fn used(db: Db<'_>, address: &KeyAddress, kind: KeyKind) -> Result<Option<Use>, StoreError> {
    let found = db.first(
        &format!("SELECT {USE} FROM own_key_uses WHERE address = ?1 AND kind = ?2"),
        params![address, kind],
        Use::read,
    );
    Ok(unreadable(found)?.flatten().flatten().map(|(_, used)| used))
}

fn list(db: Db<'_>) -> Result<Vec<OwnKey>, StoreError> {
    let rows = db.all(
        &format!("SELECT {ABOUT} FROM own_keys ORDER BY added_at, id"),
        [],
        |row| Ok(file::passed_over("own_keys", About::read(row)).flatten()),
    )?;
    let mut keys: Vec<OwnKey> = Vec::new();
    for about in rows.into_iter().flatten().filter(|about| about.came) {
        let id = OwnKeyId::of(&about.key);
        let backup = about.backed_up_at.map(Timestamp::from_unix_millis);
        // It was brought in more than once.
        if let Some(known) = keys.iter_mut().find(|known| known.id == id) {
            if known.is_damaged {
                known.backed_up_at = known.backed_up_at.max(backup);
            }
            continue;
        }
        let form = match current(db, id) {
            Ok(form) => read_form(db, form)?,
            Err(StoreError::KeyDamaged(_)) => None,
            Err(error) => return Err(error),
        };
        keys.push(OwnKey {
            id,
            addresses: addresses(db, id, about.key.kind)?,
            added_at: Timestamp::from_unix_millis(about.added_at),
            choices: choices::of(db, id)?,
            // What is damaged is brought in again from a backup, whatever form that was made of.
            backed_up_at: form.as_ref().map_or(backup, |form| {
                form.backed_up_at.map(Timestamp::from_unix_millis)
            }),
            withdrawal: peers::withdrawal(db, &about.key)?,
            is_damaged: form.is_none(),
            entry: form.and_then(|form| form.stored.entry),
            key: about.key,
        });
    }
    Ok(keys)
}

/// Entries that no form here is under, and of which every form they were made for was let go, or everything it belonged to removed. One
/// of which something can't be read is kept.
fn unneeded(db: Db<'_>) -> Result<Vec<KeyEntryId>, StoreError> {
    let rows = db.all(
        &format!("SELECT {ENTRY} FROM own_key_entries ORDER BY id"),
        [],
        |row| {
            Ok((
                row.get::<_, KeyEntryId>(0).ok(),
                Entry::read(row).ok().flatten(),
            ))
        },
    )?;
    let under = db.all(
        "SELECT DISTINCT entry_id FROM own_key_forms WHERE entry_id IS NOT NULL",
        [],
        |row| Ok(row.get(0).ok()),
    )?;
    let mut needed: BTreeSet<KeyEntryId> = under.into_iter().flatten().collect();
    let mut all = Vec::new();
    for (id, entry) in rows {
        let is_needed = match &entry {
            Some(entry) => {
                !records::is_gone(db, &entry.form.0)? && !records::are_removed(db, &entry.births)?
            }
            None => true,
        };
        if is_needed {
            needed.extend(id);
        }
        all.extend(id);
    }
    all.dedup();
    all.retain(|id| !needed.contains(id));
    Ok(all)
}

fn work(db: Db<'_>, run: i64) -> Result<OwnKeyWork, StoreError> {
    let mut work = OwnKeyWork::default();
    let keys: Vec<OwnKeyId> = db.all(
        "SELECT key_id FROM own_key_forms GROUP BY key_id HAVING count(*) > 1 OR max(number) = 0 ORDER BY min(rowid)",
        [],
        |row| row.get(0),
    )?;
    for key in keys {
        let here = Here::read(db, key)?;
        let now = here.forms.iter().rfind(|form| form.number > 0);
        let coming = here.forms.iter().filter(|form| form.number == 0);
        let coming = coming.filter(|form| form.run != run);
        work.unfinished.extend(coming.map(|form| UnfinishedKey {
            key,
            form: form.id(),
            is_new: now.is_none(),
        }));
        // One that can't be read is named with the key, and mended at the next start.
        let Some(now) = now.filter(|now| current(db, key).ok() == Some(now.id())) else {
            continue;
        };
        let replaced: Vec<_> = replaced(&here, now).iter().map(|form| form.id()).collect();
        let others = here.forms.iter().rev().filter(|form| form.number > 0);
        let others = others.map(Form::id).filter(|form| *form != now.id());
        let others: Vec<FormId> = others.collect();
        let beside = others.iter().filter(|form| !replaced.contains(form));
        work.beside
            .extend(beside.map(|form| BesideForm { key, form: *form }));
        if now.run != run && !replaced.is_empty() {
            let form = now.id();
            work.unproven.push(UnprovenKey { key, form, others });
        }
    }
    work.unneeded = unneeded(db)?;
    Ok(work)
}

/// Takes out what is left of keys that were only coming, and never came, after files were joined.
fn forget_nothing(db: Db<'_>, dropped: &mut Dropped) -> Result<(), StoreError> {
    let keys: Vec<Option<OwnKeyId>> = db.all(
        "SELECT DISTINCT id FROM own_keys WHERE came = 0",
        [],
        |row| Ok(row.get(0).ok()),
    )?;
    for key in keys.into_iter().flatten() {
        if Here::read(db, key)?.forget_nothing(db, dropped)? {
            file::touch(db)?;
        }
    }
    Ok(())
}

fn use_for(db: Db<'_>, key: OwnKeyId, address: &KeyAddress) -> Result<(), StoreError> {
    current(db, key)?;
    let abouts = abouts(db, key)?;
    let kind = (abouts.first().map(|about| about.key.kind)).ok_or(StoreError::KeyNotFound)?;
    if !db.exists(
        "SELECT 1 FROM own_key_addresses WHERE key_id = ?1 AND address = ?2",
        params![key, address],
    )? {
        return Err(StoreError::KeyUnfit);
    }
    let known = used(db, address, kind)?;
    let used = Use {
        number: records::next(known.map_or(0, |used| used.number)),
        key,
        births: abouts.iter().map(|about| about.birth).collect(),
    };
    used.write(db, address, kind)
}

fn backed_up(db: Db<'_>, form: FormId, at: i64) -> Result<bool, StoreError> {
    let key = match owner_of_current(db, form) {
        Err(StoreError::KeyNotFound | StoreError::KeyChanged) => return Ok(false),
        key => key?,
    };
    let Some(mut form) = read_form(db, form)? else {
        return Ok(false);
    };
    form.backed_up_at = Some(at);
    form.write(db)?;
    let rows = abouts(db, key)?;
    for of_form in form.abouts() {
        let known = rows.iter().find(|one| one.birth == of_form.birth);
        let about = known.cloned().map_or(of_form.clone(), |known| About {
            backed_up_at: known.backed_up_at.max(Some(at)),
            ..known
        });
        about.write(db)?;
    }
    Ok(true)
}

/// Removes a key, by every bringing-in of it that is seen here, also in what can't be read as a whole. The copy adds those it knows.
fn remove(db: Db<'_>, key: OwnKeyId, dropped: &mut Dropped) -> Result<(), StoreError> {
    let is_here = db.exists("SELECT 1 FROM own_keys WHERE id = ?1", [key])?
        || db.exists("SELECT 1 FROM own_key_forms WHERE key_id = ?1", [key])?;
    if !is_here {
        return Err(StoreError::KeyNotFound);
    }
    for form in &Here::read(db, key)?.forms {
        Entry::note(db, form)?;
    }
    for (column, table, of) in [
        ("birth", "own_keys", "id"),
        ("births", "own_key_forms", "key_id"),
        ("birth", "own_key_addresses", "key_id"),
        ("birth", "key_choices", "key_id"),
        ("births", "own_key_entries", "key_id"),
    ] {
        let births = db.all(
            &format!("SELECT {column} FROM {table} WHERE {of} = ?1"),
            [key],
            |row| Ok(file::passed_over(table, records::read_births(row, 0))),
        )?;
        for birth in births.into_iter().flatten().flatten() {
            records::write_removed(db, birth)?;
        }
    }
    for (table, of) in [
        ("own_key_forms", "key_id"),
        ("own_key_addresses", "key_id"),
        ("key_choices", "key_id"),
        ("own_keys", "id"),
    ] {
        db.run(&format!("DELETE FROM {table} WHERE {of} = ?1"), [key])?;
    }
    dropped.removed = Some(key);
    Ok(())
}

impl KeyStore {
    /// Writes a new key of our own, made here or brought in.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotSealed`] for a private key that isn't under a passphrase, [`StoreError::KeyUnfit`] for what no key can be,
    /// and the write errors of [`Store::add_account`](crate::Store::add_account). Nothing was written then.
    pub async fn add_own_key(&self, new: NewOwnKey) -> Result<AddedKey, StoreError> {
        check(&new.key, &new.form)?;
        let run = self.run;
        self.dropping_step(Old::MayWait, move |db, dropped| {
            let added = add(db, &new, run, dropped)?;
            if !matches!(added, AddedKey::HereAlready { .. }) {
                file::touch(db)?;
            }
            Ok(added)
        })
        .await
    }

    /// Changes a key: renewed, taken back, under another passphrase, or with parts it didn't have. `from` is the form the new one was
    /// made from. `passphrase` is where the new one's is, or `None` if it has the same one as before.
    ///
    /// With a `withdrawal` the key is taken back for good, in the same step: whatever becomes of the new form.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyChanged`] when it isn't `from` any more, [`StoreError::KeyNotFound`], and those of
    /// [`KeyStore::add_own_key`]. Nothing was changed then.
    pub async fn change_own_key(
        &self,
        key: OwnKeyId,
        from: FormId,
        form: KeyForm,
        passphrase: Option<NewPassphrase>,
        withdrawal: Option<KeyWithdrawal>,
    ) -> Result<AddedKey, StoreError> {
        let new = Change {
            from,
            form,
            passphrase,
            withdrawal,
            is_brought_in: false,
        };
        self.change(key, new).await
    }

    /// Changes a key that is here already, with something that was brought in for it: `form` has what is new, and all that was here. As
    /// [`KeyStore::change_own_key`], but it counts as brought in once more: where only the key from before is known and removed, this one
    /// stays.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::change_own_key`].
    pub async fn bring_into_own_key(
        &self,
        key: OwnKeyId,
        from: FormId,
        form: KeyForm,
        passphrase: Option<NewPassphrase>,
        withdrawal: Option<KeyWithdrawal>,
    ) -> Result<AddedKey, StoreError> {
        let new = Change {
            from,
            form,
            passphrase,
            withdrawal,
            is_brought_in: true,
        };
        self.change(key, new).await
    }

    async fn change(&self, key: OwnKeyId, new: Change) -> Result<AddedKey, StoreError> {
        let run = self.run;
        self.dropping_step(Old::MayWait, move |db, dropped| {
            file::touch(db)?;
            change(db, key, &new, run, dropped)
        })
        .await
    }

    /// The passphrase of this form is in its entry: it was read back from there, and the form opened with it. It is the key now. Asking
    /// twice changes nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`] when the form is gone, as another my-mail may have taken it for unfinished. **Whoever made
    /// the entry deletes it then**, and nothing was saved.
    pub async fn own_key_proved(&self, form: FormId) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            file::touch(db)?;
            proved(db, form)
        })
        .await
    }

    /// The passphrase of this form wasn't saved: the form goes, and its key with it if it had no other. Its entry is then in
    /// [`OwnKeyWork::unneeded`]. If it is gone already, that is fine.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyChanged`] when it is the key by now.
    pub async fn own_key_failed(&self, form: FormId) -> Result<(), StoreError> {
        self.dropping_step(Old::GoesNow, move |db, dropped| {
            file::touch(db)?;
            failed(db, form, dropped)
        })
        .await
    }

    /// This form, which was written before this start, was **opened just now** with the passphrase that is kept for it, or that the user
    /// gave: what the key was before goes here. A form that has something this one hasn't stays ([`OwnKeyWork::beside`]).
    ///
    /// Gives the number the key has now. It is another when what went had been brought in by itself: the key stands for both then.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyChanged`] when it isn't the key now, or was written since this start, which proves nothing;
    /// [`StoreError::KeyNotFound`].
    pub async fn own_key_lasted(&self, form: FormId) -> Result<FormId, StoreError> {
        let run = self.run;
        self.dropping_step(Old::GoesNow, move |db, dropped| {
            file::touch(db)?;
            lasted(db, form, run, dropped)
        })
        .await
    }

    /// The passphrase of this form is lost here, and `to`, another form of the key, **was opened just now**: it is the key again. Only for
    /// a passphrase that is certainly not there, not for a credential store that is locked. Nothing goes, as another computer may open
    /// what this one can't; and a withdrawal stays. If none opens, nothing is to be done: the passphrase may come back with a backup of the
    /// credential store.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyChanged`] when `form` isn't the key now, or `to` never was; [`StoreError::KeyNotFound`].
    pub async fn own_key_went_back(&self, form: FormId, to: FormId) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            file::touch(db)?;
            went_back(db, form, to)
        })
        .await
    }

    /// Our own keys, the oldest first, without those that are only coming. One that can't be read is among them, and says so
    /// ([`OwnKey::is_damaged`]).
    ///
    /// # Errors
    ///
    /// The errors of [`KeyStore::open`], and [`StoreError::Closed`] after [`KeyStore::close`].
    pub async fn own_keys(&self) -> Result<Vec<OwnKey>, StoreError> {
        self.step(list).await
    }

    /// A key as it is now, to open it.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`], also for one that is only coming; [`StoreError::KeyDamaged`]; and those of
    /// [`KeyStore::own_keys`].
    pub async fn own_key(&self, key: OwnKeyId) -> Result<StoredForm, StoreError> {
        self.step(move |db| {
            let form = current(db, key)?;
            read(db, form)
        })
        .await
    }

    /// One form of a key, whatever it is, to see whether it opens.
    ///
    /// # Errors
    ///
    /// As [`KeyStore::own_key`].
    pub async fn own_key_form(&self, form: FormId) -> Result<StoredForm, StoreError> {
        self.step(move |db| read(db, form)).await
    }

    /// Which key it is, also of one that is only coming.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyNotFound`], and those of [`KeyStore::own_keys`].
    pub async fn own_key_ref(&self, key: OwnKeyId) -> Result<KeyRef, StoreError> {
        self.step(move |db| {
            let about = abouts(db, key)?.into_iter().next();
            about.map(|about| about.key).ok_or(StoreError::KeyNotFound)
        })
        .await
    }

    /// What is left to do, for every start and after every change. Empties the log of what an earlier run deleted.
    ///
    /// # Errors
    ///
    /// Those of [`KeyStore::own_keys`].
    pub async fn own_key_work(&self) -> Result<OwnKeyWork, StoreError> {
        let run = self.run;
        self.dropping_step(Old::GoesNow, move |db, dropped| {
            forget_nothing(db, dropped)?;
            work(db, run)
        })
        .await
    }

    /// The entry is not in the credential store any more. One that a key needs is kept, whatever is said.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn key_entry_is_gone(&self, entry: KeyEntryId) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            if unneeded(db)?.contains(&entry) {
                let marks = db.all(
                    "SELECT mark FROM own_key_entries WHERE id = ?1",
                    [entry],
                    |row| row.get(0),
                )?;
                for mark in marks {
                    records::write_gone(db, &mark)?;
                }
                db.run("DELETE FROM own_key_entries WHERE id = ?1", [entry])?;
                file::touch(db)?;
            }
            Ok(())
        })
        .await
    }

    /// Mail from `address` is written with this key from now on, and with no other of its kind.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyUnfit`] when it isn't one of its addresses, and [`StoreError::KeyNotFound`], also for one that is only
    /// coming.
    pub async fn use_own_key(&self, key: OwnKeyId, address: KeyAddress) -> Result<(), StoreError> {
        self.key_step(Old::MayWait, move |db| {
            file::touch(db)?;
            use_for(db, key, &address)
        })
        .await
    }

    /// A backup of this form was saved, read again and found to be good. False when the key has changed since: then this
    /// backup counts for nothing, and another is needed.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn own_key_backed_up(&self, form: FormId, at: Timestamp) -> Result<bool, StoreError> {
        self.key_step(Old::MayWait, move |db| {
            let changed = backed_up(db, form, millis(at))?;
            if changed {
                file::touch(db)?;
            }
            Ok(changed)
        })
        .await
    }

    /// Removes a key with everything it was. **Nothing brings it back**: the user was asked. Its passphrases are then in
    /// [`OwnKeyWork::unneeded`]. That it was taken back, if it was, is still known. When this succeeds, it is in none of
    /// my-mail's files any more.
    ///
    /// # Errors
    ///
    /// [`StoreError::KeyInDamagedFile`] while a damaged file is kept, also if it was found just now: nothing was removed, and the user is
    /// told that the key may still be in it, and asked whether it may go as well
    /// ([`KeyStore::delete_damaged_files`]). [`StoreError::KeyNotFound`], and the write errors of [`Store::add_account`](crate::Store::add_account).
    pub async fn remove_own_key(&self, key: OwnKeyId) -> Result<(), StoreError> {
        let data = self.data.clone();
        self.dropping_step(Old::GoesEverywhere, move |db, dropped| {
            if !file::damaged(&data)?.is_empty() {
                return Err(StoreError::KeyInDamagedFile);
            }
            file::touch(db)?;
            remove(db, key, dropped)
        })
        .await
    }
}
