//! The files of the keys: `keys.db`, its copy, and what happens when one is damaged.
//!
//! Losing a private key closes old mail for ever, and forgetting that a key was taken back makes it good again. So there are two
//! files with both.
//!
//! - **`keys.db`** is the database. After every change it is on the disk.
//! - **`keys.copy.db`** has our own keys, the withdrawals, and what the user said of others' keys, written anew with every
//!   change of these: beside the old one, flushed, read back, and only then put in its place by renaming. So one whole copy is
//!   there at every moment. Others' keys are not in it: they come again.
//!
//! **At every start, and with every change, the two are joined**, record by record ([`records`](super::records)), and both get the
//! result. So it doesn't matter which is the older one, or whether each has something the other hasn't: nothing here asks.
//!
//! If something in `keys.db` can't be read, a new one is made of what can be read of both. The new file is written and read back like
//! the copy. Then the old one is renamed to `keys.damaged-1.db` and the new one takes its place ([`swap`]); so is a copy put
//! aside in which something can't be read. It can be stopped after any step and goes on at the next start, as the new file's own
//! name says what is under way.
//!
//! **my-mail never deletes a file that it couldn't read in full**, whatever is seen in it: it may have the only copy of another key.
//! So one with a key that the user removed stays too, and he is told that the key may still be in it ([`damaged`]).
//!
//! SQLite notices when its pages don't fit together, not when a byte in one is another. So what must not be lost has a check sum.
//!
//! A file is mended by one my-mail alone. Each holds `keys.lock` shared as long as it has the database open, and mending
//! needs it alone. `keys.copy.lock` is held by whoever changes something, until the copy is in its place.

use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use my_mail_system::ours::Precious;
use rusqlite::{Connection, OpenFlags, Row};
use sha2::{Digest as _, Sha256};
use tracing::{info, warn};

use super::records::{All, Dropped, Found};
use super::{DamagedFile, KeyRef, MIGRATIONS, split};
use crate::database::{self, BUSY_TIMEOUT};
use crate::db::Db;
use crate::files::{self, DataDirectory};
use crate::schema::{self, Recognised};
use crate::{StoreError, actions, system};

/// The name of the database of the keys, beside the mail's.
pub(crate) const FILE: &str = "keys.db";
pub(super) const COPY: &str = "keys.copy.db";
/// The copy while it is written.
const NEW_COPY: &str = "keys.copy.new";
/// How the name of everything here begins.
const OURS: &str = "keys.";
/// The mended file while it is written, and then until it is in its place: with a number, and an ending.
const NEW_FILE: &str = "keys.mended.new";
const MENDED: &str = "keys.mended-";
/// A copy of the copy, to read it in: a file is brought to the newest form of the tables when it is opened.
const READING: &str = "keys.reading.new";
/// A file that was damaged; with a number.
const DAMAGED: &str = "keys.damaged-";
const ENDING: &str = ".db";
const OF_COPY: &str = ".copy.db";
const LOCK: &str = "keys.lock";
const COPY_LOCK: &str = "keys.copy.lock";

/// Whether a file with this name in the folder of the keys is ours.
pub(crate) fn is_name(name: &str) -> bool {
    name.starts_with(OURS) && my_mail_system::ours::is_name(name)
}

/// Whether there is a private key of the user's in this folder of the keys, for a removal of my-mail: nobody could bring it back.
///
/// **None only if every file here says so.** Of one that is damaged, or was being made, nobody knows. No my-mail may run.
pub(crate) fn has_own_keys(folder: &Path) -> Precious {
    // SQLite refuses a link anywhere in the path, and there may be one above our folders: `/home` is one on some systems.
    let above = folder.parent().zip(folder.file_name());
    let folder = match above.map(|(above, name)| Ok(above.canonicalize()?.join(name))) {
        Some(Ok(folder)) => folder,
        Some(Err::<_, io::Error>(error)) if error.kind() == io::ErrorKind::NotFound => {
            return Precious::None;
        }
        Some(Err(_)) | None => return Precious::Unknown,
    };
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Precious::None,
        Err(_) => return Precious::Unknown,
    };
    let names: Option<BTreeSet<String>> = entries
        .map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let Some(names) = names else {
        return Precious::Unknown;
    };
    let of_file = |name: &String| match name.as_str() {
        FILE | COPY => has_own(&folder.join(name)),
        LOCK | COPY_LOCK => Precious::None,
        // The log of a database that is gone may have a key as well.
        other => {
            let is_side = files::SIDE_FILE_SUFFIXES
                .iter()
                .any(|suffix| other.strip_suffix(suffix) == Some(FILE) && names.contains(FILE));
            if is_side {
                Precious::None
            } else {
                Precious::Unknown
            }
        }
    };
    let ours = names.iter().filter(|name| is_name(name));
    ours.map(of_file).max().unwrap_or(Precious::None)
}

/// Whether one of our own keys is in this database.
fn has_own(path: &Path) -> Precious {
    // With its log, which is taken in: it goes, or stays, with it.
    let Some(connection) = connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE) else {
        return Precious::Unknown;
    };
    let count = |sql: &str| connection.query_row(sql, [], |row| row.get::<_, i64>(0));
    // my-mail ended before it had made any table.
    if matches!(count("SELECT count(*) FROM sqlite_schema"), Ok(0)) {
        return Precious::None;
    }
    let own = "SELECT (SELECT count(*) FROM own_keys) + (SELECT count(*) FROM own_key_forms)";
    match count(own) {
        Ok(0) if is_sound(&connection) => Precious::None,
        Ok(0) | Err(_) => Precious::Unknown,
        Ok(_) => Precious::There,
    }
}

/// Whether SQLite finds nothing wrong with the file: a damaged one may show fewer rows than it has.
fn is_sound(connection: &Connection) -> bool {
    let checked = connection.query_row("PRAGMA integrity_check(1)", [], |row| {
        row.get::<_, String>(0)
    });
    checked.is_ok_and(|said| said == "ok")
}

/// The open database.
pub(super) struct Opened {
    pub(super) connection: Connection,
    pub(super) data: DataDirectory,
    /// Held as long as the database is open.
    pub(super) lock: File,
    /// See [`Held`].
    pub(super) copy_lock: File,
}

/// Nobody else changes the keys or writes their copy while this is here.
pub(super) struct Held<'a>(&'a File);

impl<'a> Held<'a> {
    pub(super) fn take(data: &DataDirectory, lock: &'a File) -> Result<Self, StoreError> {
        until_free(data, || lock.try_lock())?;
        Ok(Self(lock))
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            warn!(%error, "the copy of the keys stays locked until my-mail ends");
        }
    }
}

/// Opens the keys in `directory`. See the head of this file.
pub(super) fn open(directory: &Path) -> Result<Opened, StoreError> {
    let data = files::prepare_for(directory, FILE)?;
    let locks = |name| {
        system::open_or_create(&data.join(name))
            .map_err(|error| data.name(files::refuse_link(&data.join(name), error)))
    };
    let (lock, copy_lock) = (locks(LOCK)?, locks(COPY_LOCK)?);
    make_private(&data)?;
    let mut mended = false;
    let connection = loop {
        until_free(&data, || lock.try_lock_shared())?;
        if mended_file(&data)?.is_none()
            && let Some(mut connection) = whole(&data)?
        {
            let _held = Held::take(&data, &copy_lock)?;
            settle(&mut connection, &data)?;
            break connection;
        }
        if mended {
            // It was written and read back a moment ago: the disk itself fails.
            return Err(StoreError::from_sqlite(
                &data.given_database(),
                rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                    None,
                ),
            ));
        }
        lock.unlock()
            .map_err(|error| StoreError::from_io(&data.given_database(), error))?;
        until_free(&data, || lock.try_lock())?;
        swap(&data)?;
        // Another my-mail may have mended it meanwhile.
        if whole(&data)?.is_none() {
            mend(&data)?;
            swap(&data)?;
        }
        mended = true;
        lock.unlock()
            .map_err(|error| StoreError::from_io(&data.given_database(), error))?;
    };
    remove(&data, NEW_FILE)?;
    remove(&data, READING)?;
    Ok(Opened {
        connection,
        data,
        lock,
        copy_lock,
    })
}

/// Takes every right from others on whatever is here with keys: a file that was brought back from a backup has the rights it was
/// given there. What can't be made private is no reason to be without the keys; it is only said.
fn make_private(data: &DataDirectory) -> Result<(), StoreError> {
    let tightened = |path: &Path| {
        // A link is no file with keys. Where one stands in the place of one, it is refused or replaced there.
        if !fs::symlink_metadata(path)?.is_file() {
            return Ok(());
        }
        let file = system::open(path)?;
        system::tighten(&file, &file.metadata()?)
    };
    for (path, _) in named(data, OURS)? {
        if let Err(error) = tightened(&path) {
            warn!(%error, "a file with keys keeps the rights it has");
        }
    }
    Ok(())
}

/// Joins the database and its copy. With [`Held`].
///
/// If the copy can't be read for another reason than damage, the keys are not opened: something may be missing.
pub(super) fn settle(connection: &mut Connection, data: &DataDirectory) -> Result<(), StoreError> {
    let path = data.given_database();
    if let Err(error) = remove(data, NEW_COPY) {
        warn!(%error, "what is left of an unfinished copy stays");
    }
    step();
    let (both, built) = actions::transaction(connection, &path, |db| {
        let both = Both::read(db, data, &Dropped::default())?;
        both.write(db)?;
        if both.there != both.all {
            super::note_remains(db)?;
        }
        let built = both.build(data);
        step();
        Ok((both, built))
    })?;
    step();
    if let Err(error) = built.and_then(|()| both.put_copy(data, false)) {
        warn!(%error, "the copy of the keys is written later");
    }
    super::wipe_remains(connection);
    Ok(())
}

/// Waits for the lock as long as SQLite waits for one.
fn until_free(
    data: &DataDirectory,
    lock: impl Fn() -> Result<(), TryLockError>,
) -> Result<(), StoreError> {
    let started = Instant::now();
    loop {
        match lock() {
            Ok(()) => return Ok(()),
            // There are network file systems without any locks. There nobody can be kept out.
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {
                warn!("this file system has no locks");
                return Ok(());
            }
            Err(TryLockError::Error(error)) => {
                return Err(StoreError::from_io(&data.given_database(), error));
            }
            Err(TryLockError::WouldBlock) if started.elapsed() >= BUSY_TIMEOUT => {
                return Err(StoreError::Busy {
                    path: data.given_database(),
                    source: "another my-mail uses the file of the keys".into(),
                });
            }
            Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn length(path: &Path) -> u64 {
    fs::symlink_metadata(path).map_or(0, |about| about.len())
}

/// Whether there is a copy. A link in its place is none: it is replaced.
fn has_copy(data: &DataDirectory) -> bool {
    fs::symlink_metadata(data.join(COPY)).is_ok_and(|about| about.is_file() && about.len() > 0)
}

/// The number of the next file that is kept.
fn next_number(data: &DataDirectory) -> Result<u32, StoreError> {
    let kept = named(data, DAMAGED)?;
    let numbers = kept
        .iter()
        .filter_map(|(_, rest)| rest.split('.').next()?.parse::<u32>().ok());
    Ok(numbers.max().map_or(1, |last| last.saturating_add(1)))
}

/// The open database, if everything in it can be read.
fn whole(data: &DataDirectory) -> Result<Option<Connection>, StoreError> {
    if length(&data.database()) == 0 && has_copy(data) {
        // It is gone, and this isn't the first start.
        return Ok(None);
    }
    let connection = match database::open_beside(data, MIGRATIONS) {
        Ok(connection) => connection,
        Err(StoreError::Corrupt { .. } | StoreError::NotMyMail { .. }) => return Ok(None),
        Err(error) if is_of_the_tables(&error) => return Ok(None),
        Err(StoreError::TooNew { .. }) if !is_newer(&data.database()) => return Ok(None),
        Err(error) => return Err(error),
    };
    let path = data.given_database();
    let set = |name: &str, value: i64| {
        connection
            .pragma_update_and_check(None, name, value, |_| Ok(()))
            .or_else(|error| match error {
                // Some of these answer, some don't.
                rusqlite::Error::QueryReturnedNoRows => Ok(()),
                error => Err(error),
            })
            .map_err(|error| StoreError::from_sqlite(&path, error))
    };
    let flushing: i64 = connection
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .map_err(|error| StoreError::from_sqlite(&path, error))?;
    // FULL: a change is on the disk when it is answered. Without a write-ahead log it is EXTRA already.
    set("synchronous", flushing.max(2))?;
    set("secure_delete", 1)?;
    // What SQLite puts aside while it writes the file anew stays in memory: it has the keys in it.
    set("temp_store", 2)?;
    // Without it `REPLACE` deletes a withdrawal and asks no trigger.
    set("recursive_triggers", 1)?;
    let is_whole = read_all(Db::new(&connection, &path))?.is_whole;
    Ok(is_whole.then_some(connection))
}

/// `None` for what can't be read any more, as the rows around it are not to suffer for it. Every other error stays one.
pub(super) fn unreadable<T>(read: Result<T, StoreError>) -> Result<Option<T>, StoreError> {
    match read {
        Ok(read) => Ok(Some(read)),
        Err(StoreError::Corrupt { .. } | StoreError::InvalidRow { .. }) => Ok(None),
        Err(StoreError::Sqlite { source, .. }) if is_of_the_row(&source) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether a file that says so in its first bytes was really written by a newer my-mail. It says it a second time, in a row: if that has
/// a version we know, a byte is wrong. **If nobody can tell, it is newer**, and is not touched.
fn is_newer(path: &Path) -> bool {
    let read = connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map(|connection| {
        connection.query_row("SELECT version FROM key_steps WHERE id = 1", [], |row| {
            row.get::<_, i64>(0)
        })
    });
    !matches!(read, Some(Ok(version)) if usize::try_from(version).is_ok_and(|version| version <= MIGRATIONS.len()))
}

/// Whether SQLite doesn't understand what it is asked. What is asked here is always the same and right, so it is the words with which the
/// tables are described in the file that are damaged: SQLite takes a wrong letter there for a mistake of ours.
fn is_of_the_tables(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Sqlite {
            source: rusqlite::Error::SqliteFailure(why, _) | rusqlite::Error::SqlInputError { error: why, .. },
            ..
        } if why.extended_code.get() & 0xff == rusqlite::ffi::SQLITE_ERROR
    )
}

/// Whether it says that a value isn't what belongs there.
fn is_of_the_row(error: &rusqlite::Error) -> bool {
    use rusqlite::Error;
    matches!(
        error,
        Error::FromSqlConversionFailure(..)
            | Error::InvalidColumnType(..)
            | Error::IntegralValueOutOfRange(..)
            | Error::Utf8Error(..)
    )
}

/// The row, or `None` with a word in the log, without what is in it.
pub(super) fn passed_over<T>(table: &str, read: rusqlite::Result<T>) -> Option<T> {
    read.inspect_err(|_| warn!(table, "a row of the keys can't be read and is passed over"))
        .ok()
}

/// A file name with a number.
fn numbered(start: &str, number: u32, ending: &str) -> String {
    format!("{start}{number}{ending}")
}

/// The files whose names start like this, in the resolved directory, with the rest of their names.
fn named(data: &DataDirectory, start: &str) -> Result<Vec<(PathBuf, String)>, StoreError> {
    let failed = |error| data.name(StoreError::from_io(&data.join(""), error));
    let mut found = Vec::new();
    for entry in fs::read_dir(data.join("")).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if let Some(rest) = name.to_str().and_then(|name| name.strip_prefix(start)) {
            found.push((entry.path(), rest.to_owned()));
        }
    }
    found.sort();
    Ok(found)
}

/// Every file that is kept.
pub(super) fn damaged(data: &DataDirectory) -> Result<Vec<PathBuf>, StoreError> {
    let found = named(data, DAMAGED)?;
    Ok(found.into_iter().map(|(path, _)| path).collect())
}

/// The same, as they are now.
pub(super) fn look_at_damaged(data: &DataDirectory) -> Result<Vec<DamagedFile>, StoreError> {
    let mut found = Vec::new();
    for path in damaged(data)? {
        match DamagedFile::look(&path) {
            Ok(file) => found.push(file),
            // It went since the folder was read.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(data.name(StoreError::from_io(&path, error))),
        }
    }
    Ok(found)
}

/// Deletes these, if they are all that is kept and still what they were. False when they aren't: nothing was deleted then.
pub(super) fn delete_damaged(
    data: &DataDirectory,
    files: &[DamagedFile],
) -> Result<bool, StoreError> {
    if look_at_damaged(data)? != files {
        return Ok(false);
    }
    for file in files {
        let path = data.join(&file.name);
        fs::remove_file(&path).map_err(|error| data.name(StoreError::from_io(&path, error)))?;
    }
    flush(data)?;
    Ok(true)
}

impl DamagedFile {
    fn look(path: &Path) -> io::Result<Self> {
        let about = fs::symlink_metadata(path)?;
        let print = about.is_file().then(|| print_of(path).ok()).flatten();
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            size: about.len(),
            changed_at: about.modified().ok(),
            print,
        })
    }
}

fn print_of(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    loop {
        match file.read(&mut part) {
            Ok(0) => return Ok(hash.finalize().into()),
            Ok(read) => hash.update(&part[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn flush(data: &DataDirectory) -> Result<(), StoreError> {
    system::flush_directory(&data.join(""))
        .map_err(|error| data.name(StoreError::from_io(&data.join(""), error)))
}

/// A mended file that waits for its place, and what its name says.
struct Mended {
    path: PathBuf,
    number: u32,
}

impl Mended {
    fn name(number: u32) -> String {
        format!("{MENDED}{number}{ENDING}")
    }

    fn read(path: PathBuf, rest: &str) -> Option<Self> {
        Some(Self {
            path,
            number: rest.strip_suffix(ENDING)?.parse().ok()?,
        })
    }
}

fn mended_file(data: &DataDirectory) -> Result<Option<Mended>, StoreError> {
    let found = named(data, MENDED)?;
    Ok(found
        .into_iter()
        .find_map(|(path, rest)| Mended::read(path, &rest)))
}

/// Removes one of our own files that is only for a moment. One that isn't there is fine.
fn remove(data: &DataDirectory, name: &str) -> Result<(), StoreError> {
    match fs::remove_file(data.join(name)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(data.name(StoreError::from_io(&data.join(name), error)))
        }
        _ => Ok(()),
    }
}

fn rename(data: &DataDirectory, from: &Path, to: &str) -> Result<(), StoreError> {
    step();
    fs::rename(from, data.join(to)).map_err(|error| data.name(StoreError::from_io(from, error)))?;
    step();
    Ok(())
}

/// Puts a mended file into its place, if there is one, and what was there under another name. With the lock held alone.
///
/// The log of the damaged file goes away before the new one comes: SQLite would take it for the new one's.
fn swap(data: &DataDirectory) -> Result<(), StoreError> {
    let Some(mended) = mended_file(data)? else {
        return Ok(());
    };
    // The shared memory has nothing that isn't in the log.
    remove(data, &format!("{FILE}-shm"))?;
    let suffixes = files::SIDE_FILE_SUFFIXES;
    let suffixes = suffixes.into_iter().filter(|suffix| *suffix != "-shm");
    let mut there = Vec::new();
    for suffix in std::iter::once("").chain(suffixes) {
        let path = data.join(&format!("{FILE}{suffix}"));
        if length(&path) > 0 {
            there.push((suffix, path));
        } else {
            remove(data, &format!("{FILE}{suffix}"))?;
        }
    }
    // Under this number may be one that was put aside before my-mail was ended here, and then somebody brought another.
    let kept = |number, suffix| format!("{}{suffix}", numbered(DAMAGED, number, ENDING));
    let is_taken = |name: &str| fs::symlink_metadata(data.join(name)).is_ok();
    let number = if there
        .iter()
        .any(|(suffix, _)| is_taken(&kept(mended.number, suffix)))
    {
        next_number(data)?
    } else {
        mended.number
    };
    for (suffix, path) in &there {
        rename(data, path, &kept(number, suffix))?;
    }
    flush(data)?;
    rename(data, &mended.path, FILE)?;
    flush(data)
}

/// Copies one of our files, of which no link is followed.
fn duplicate(data: &DataDirectory, from: &str, to: &str) -> Result<(), StoreError> {
    remove(data, to)?;
    let copy = || {
        let mut from = system::open(&data.join(from))?;
        let mut to = system::create_new(&data.join(to))?;
        io::copy(&mut from, &mut to)?;
        to.sync_all()
    };
    copy().map_err(|error| data.name(files::refuse_link(&data.join(from), error)))
}

/// Makes a file with what can be read of both. With the lock held alone. The copy itself is seen to when that file is opened.
fn mend(data: &DataDirectory) -> Result<(), StoreError> {
    let path = data.given_database();
    let number = next_number(data)?;
    let main = connect(&data.database(), OpenFlags::SQLITE_OPEN_READ_WRITE);
    let of_main = match &main {
        Some(main) => read_all(Db::new(main, &path))?,
        None => Found::default(),
    };
    let copy = read_copy(data)?;
    let mut all = of_main.all.clone().join(copy.all.clone());
    all.note_entries_of([&of_main.all, &copy.all]);
    warn!(
        "something in the file of the keys can't be read; it is made anew of what can, and of its copy"
    );
    build(data, NEW_FILE, &all, |to| match &main {
        Some(main) => carry_others(Db::new(main, &path), to),
        None => Ok(()),
    })?;
    drop(main);
    rename(data, &data.join(NEW_FILE), &Mended::name(number))?;
    flush(data)?;
    info!("the file of the keys is mended");
    Ok(())
}

/// Opens a file as it is. `None` if that can't be done.
fn connect(path: &Path, more: OpenFlags) -> Option<Connection> {
    let flags = more | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    Connection::open_with_flags(path, flags).ok()
}

/// Has SQLite pass over what it doesn't understand in the words that describe the tables, instead of answering nothing at all: one wrong
/// letter there says nothing about the keys. Only for a file that is read once more and then made anew.
fn read_past_wrong_words(db: Db<'_>) {
    // The first forgets what was understood of them so far.
    for how in ["RESET", "ON"] {
        let sql = format!("PRAGMA writable_schema = {how}");
        if let Err(error) = db.connection.execute_batch(&sql) {
            warn!(%error, "less can be read of a damaged file with keys");
        }
    }
}

/// The records of a file, and whether it is as SQLite and we wrote it.
///
/// Damage is no error, but a disk that can't be read is one: it may be a cable.
pub(super) fn read_all(db: Db<'_>) -> Result<Found, StoreError> {
    let checked = db.first("PRAGMA integrity_check(1)", [], |row| {
        row.get::<_, String>(0)
    });
    let is_sound = match unreadable(checked) {
        Ok(said) => said.flatten().as_deref() == Some("ok"),
        Err(error) if is_of_the_tables(&error) => false,
        Err(error) => return Err(error),
    };
    if !is_sound {
        read_past_wrong_words(db);
    }
    let mut found = Found::read(db);
    found.is_whole &= is_sound;
    Ok(found)
}

/// Whether the tables are described as we do it, and the one row without a check sum has what may be in it.
///
/// **SQLite passes over every `CHECK` of a file that it may only read**, already when it reads what the tables are: there its own check
/// of the file says nothing about a wrong letter in one, or a value that one forbids.
fn is_described_rightly(db: Db<'_>) -> Result<bool, StoreError> {
    let words = |db: Db<'_>| {
        db.all(
            "SELECT name, sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY name",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
    };
    let sqlite = |error| StoreError::from_sqlite(db.path, error);
    let mut ours = Connection::open_in_memory().map_err(sqlite)?;
    schema::migrate(&mut ours, db.path, MIGRATIONS)?;
    let ours = words(Db::new(&ours, db.path))?;
    let steps = db.first(
        "SELECT 1 FROM key_steps WHERE id = 1 AND count >= 0 AND has_remains IN (0, 1) \
         AND version = (SELECT user_version FROM pragma_user_version)",
        [],
        |_| Ok(()),
    );
    let right = |found| match unreadable(found) {
        Ok(found) => Ok(found == Some(true)),
        Err(error) if is_of_the_tables(&error) => Ok(false),
        Err(error) => Err(error),
    };
    Ok(right(words(db).map(|found| found == ours))? && right(steps.map(|row| row.is_some()))?)
}

/// What can be read of the copy. One of an earlier my-mail is read in a further copy, which is brought to the newest form of the tables.
fn read_copy(data: &DataDirectory) -> Result<Found, StoreError> {
    if !has_copy(data) {
        return Ok(Found::nothing());
    }
    let path = data.given_database();
    let latest = u32::try_from(MIGRATIONS.len()).unwrap_or(u32::MAX);
    let read = |copy: &Connection| read_all(Db::new(copy, &path));
    if let Some(copy) = connect(&data.join(COPY), OpenFlags::SQLITE_OPEN_READ_ONLY) {
        match schema::recognise(&copy, &path, latest) {
            // A newer my-mail wrote it, and knows what is in it.
            Err(error @ StoreError::TooNew { .. }) if is_newer(&data.join(COPY)) => {
                return Err(error);
            }
            Ok(Recognised::MyMail(version)) if version == latest => {
                let mut found = read(&copy)?;
                found.is_whole = found.is_whole && is_described_rightly(Db::new(&copy, &path))?;
                return Ok(found);
            }
            _ => {}
        }
    }
    duplicate(data, COPY, READING)?;
    let found = connect(&data.join(READING), OpenFlags::SQLITE_OPEN_READ_WRITE).map(|mut copy| {
        let is_known = schema::migrate(&mut copy, &path, MIGRATIONS).is_ok();
        read(&copy).map(|mut found| {
            found.is_whole &= is_known;
            found
        })
    });
    remove(data, READING)?;
    remove(data, &format!("{READING}-journal"))?;
    found.unwrap_or_else(|| Ok(Found::default()))
}

/// How often something was changed that the copy has too.
pub(super) fn steps(db: Db<'_>) -> Result<i64, StoreError> {
    db.first("SELECT count FROM key_steps WHERE id = 1", [], |row| {
        row.get(0)
    })?
    .ok_or_else(|| db.invalid("key_steps", "count"))
}

/// Notes a change of what the copy has too, in its own transaction.
pub(super) fn touch(db: Db<'_>) -> Result<(), StoreError> {
    db.run("UPDATE key_steps SET count = count + 1", [])?;
    Ok(())
}

/// What the database and its copy say, and what they say together.
pub(super) struct Both {
    /// All of the database.
    there: All,
    copy: Found,
    all: All,
}

impl Both {
    /// Reads and joins them, within a transaction and with [`Held`]. **A database that can't be read as a whole is an error**: it is not
    /// to write over a copy, which may be the better one. What this step `dropped` doesn't come back from the copy.
    pub(super) fn read(
        db: Db<'_>,
        data: &DataDirectory,
        dropped: &Dropped,
    ) -> Result<Self, StoreError> {
        let main = Found::read(db);
        if !main.is_whole {
            return Err(db.invalid("own_key_forms", "check_sum"));
        }
        let copy = read_copy(data)?;
        let mut all = main.all.clone().join(copy.without(dropped));
        all.note_entries_of([&main.all, &copy.all]);
        Ok(Self {
            there: main.all,
            copy,
            all,
        })
    }

    /// Writes into the database what it hasn't.
    pub(super) fn write(&self, db: Db<'_>) -> Result<(), StoreError> {
        self.all.write(db, &self.there)
    }

    /// Whether all of the copy could be read, so that nothing is lost when another takes its place.
    pub(super) const fn has_whole_copy(&self) -> bool {
        self.copy.is_whole
    }

    /// Whether the copy is as it has to be. One that was another computer's database may have more in it than its records.
    fn is_copied(&self) -> bool {
        self.copy.is_whole && !self.copy.has_remains && self.all.is_copied_by(&self.copy.all)
    }

    /// Writes the new copy, if there has to be one, and leaves it beside the old one for [`Both::put_copy`].
    pub(super) fn build(&self, data: &DataDirectory) -> Result<(), StoreError> {
        if self.is_copied() && has_copy(data) {
            return Ok(());
        }
        build(data, NEW_COPY, &self.all.for_copy(), |_| Ok(()))
    }

    /// Puts the new copy into its place, once the database has what is in it. With [`Held`]. One in which something couldn't be read is
    /// kept, whatever is seen in it.
    ///
    /// If that fails, the old one is written over later. **One that was read in full, and has a key that was removed, goes instead**, and
    /// so it does if something in it `must_go`: all else in it is in the database.
    pub(super) fn put_copy(&self, data: &DataDirectory, must_go: bool) -> Result<(), StoreError> {
        if self.is_copied() && has_copy(data) {
            return Ok(());
        }
        let goes = self.copy.is_whole && (must_go || self.copy.has_removed(&self.all));
        let refused = |error| data.name(StoreError::from_io(&data.join(COPY), error));
        let put = || {
            if !self.copy.is_whole && has_copy(data) {
                warn!(
                    "something in the copy of the keys can't be read; it is kept, and written again"
                );
                is_moved().map_err(refused)?;
                let kept = numbered(DAMAGED, next_number(data)?, OF_COPY);
                rename(data, &data.join(COPY), &kept)?;
                flush(data)?;
            }
            is_placed().map_err(refused)?;
            rename(data, &data.join(NEW_COPY), COPY)?;
            flush(data)
        };
        match put() {
            Ok(()) => Ok(()),
            Err(error) if goes => {
                warn!(%error, "the copy of the keys is written later, and the old one goes");
                remove(data, COPY)?;
                flush(data)
            }
            Err(error) => {
                warn!(%error, "the copy of the keys is written later");
                Ok(())
            }
        }
    }
}

/// Whether the copy is whole and has what the database has.
#[cfg(test)]
pub(super) fn is_copy_right(db: Db<'_>, data: &DataDirectory) -> Result<bool, StoreError> {
    let both = Both::read(db, data, &Dropped::default())?;
    Ok(has_copy(data) && both.all == both.there && both.is_copied())
}

/// Writes a file with all this, and what `more` adds; flushes it, and reads it back.
fn build(
    data: &DataDirectory,
    name: &str,
    all: &All,
    more: impl FnOnce(Db<'_>) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    remove(data, name)?;
    let path = data.join(name);
    let given = data.given_database();
    let sqlite = |error| StoreError::from_sqlite(&given, error);
    let failed = |error| data.name(StoreError::from_io(&path, error));
    drop(system::create_new(&path).map_err(failed)?);
    let refused = || StoreError::Io {
        path: given.clone(),
        source: io::Error::other("a file beside the keys can't be opened"),
    };
    step();
    let mut to = connect(&path, OpenFlags::SQLITE_OPEN_READ_WRITE).ok_or_else(refused)?;
    // Nobody reads it before it is whole, so it needs no journal. It is flushed at the end.
    to.pragma_update_and_check(None, "journal_mode", "MEMORY", |_| Ok(()))
        .map_err(sqlite)?;
    to.pragma_update(None, "synchronous", 0).map_err(sqlite)?;
    // Where a row is moved from page to page while this is written, nothing of it stays: nobody would find it when the row is deleted.
    to.pragma_update_and_check(None, "secure_delete", 1, |_| Ok(()))
        .map_err(sqlite)?;
    schema::migrate(&mut to, &given, MIGRATIONS)?;
    step();
    actions::transaction(&mut to, &given, |db| {
        all.write(db, &All::default())?;
        more(db)
    })?;
    to.close().map_err(|(_, error)| sqlite(error))?;
    step();
    // Windows flushes only a file that may be written to.
    let written = system::open_or_create(&path).map_err(failed)?;
    written.sync_all().map_err(failed)?;
    drop(written);
    #[cfg(test)]
    stops::written(&path);
    step();
    let back = connect(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok_or_else(refused)?;
    let back = read_all(Db::new(&back, &given))?;
    if !(back.is_whole && back.all == *all) {
        return Err(StoreError::Io {
            path: given.clone(),
            source: io::Error::other("the keys were not written as they were given"),
        });
    }
    Ok(())
}

/// Others' keys, as far as they can be read. They are no loss: they come again.
fn carry_others(from: Db<'_>, to: Db<'_>) -> Result<(), StoreError> {
    const COLUMNS: &str = "kind, name, certificate, source, first_seen, last_seen, is_chosen, used_at, \
        needed_at, revision, public, above";
    let mut passed = 0_usize;
    let mut failure = None;
    let read = |row: &Row<'_>| {
        let key = KeyRef::read(row, 0)?;
        let public: Vec<u8> = row.get(10)?;
        let above: Vec<u8> = row.get(11)?;
        let is_fine = key.fits(&public) && split(&above).is_some();
        let all: Vec<rusqlite::types::Value> =
            (0..12).map(|at| row.get(at)).collect::<Result<_, _>>()?;
        Ok(is_fine.then_some(all))
    };
    let sql = format!("SELECT {COLUMNS} FROM peer_keys");
    let is_whole = scan(from, &sql, "rowid", read, |key| {
        let Some(key) = key else {
            passed += 1;
            return;
        };
        let written = to.run(
            &format!(
                "INSERT OR IGNORE INTO peer_keys ({COLUMNS}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"
            ),
            rusqlite::params_from_iter(key),
        );
        match written {
            Err(error @ StoreError::DiskFull { .. }) => failure = Some(error),
            // Something in it is not as it has to be.
            Err(_) => passed += 1,
            Ok(_) => {}
        }
    });
    if !is_whole || passed > 0 {
        warn!(passed, "some keys of others could not be read any more");
    }
    failure.map_or(Ok(()), Err)
}

/// Reads a table from its start, and if that ends at something damaged also from its end: a damaged page takes with it only the
/// rows on it. False if there was something that couldn't be read. A row may be given twice.
pub(super) fn scan<T>(
    db: Db<'_>,
    sql: &str,
    order: &str,
    read: impl Fn(&Row<'_>) -> rusqlite::Result<T>,
    mut give: impl FnMut(T),
) -> bool {
    let mut is_whole = true;
    let mut pass = |direction: &str| {
        let order: Vec<_> = (order.split(", "))
            .map(|column| format!("{column} {direction}"))
            .collect();
        let sql = format!("{sql} ORDER BY {}", order.join(", "));
        let mut statement = db.connection.prepare(&sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            match read(row) {
                Ok(row) => give(row),
                Err(_) => is_whole = false,
            }
        }
        Ok::<_, rusqlite::Error>(())
    };
    if pass("ASC").is_ok() {
        return is_whole;
    }
    let _ = pass("DESC");
    false
}

/// A place where a test can end my-mail.
#[cfg(not(test))]
fn step() {}

#[cfg(not(test))]
#[allow(clippy::unnecessary_wraps)] // The tests let it fail.
fn is_placed() -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(test))]
#[allow(clippy::unnecessary_wraps)] // The tests let it fail.
fn is_moved() -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
pub(super) use stops::{NO_MOVE, NO_PLACE, STOP, WRONG, step};
#[cfg(test)]
use stops::{is_moved, is_placed};

#[cfg(test)]
mod stops {
    use std::cell::Cell;
    use std::path::Path;

    thread_local! {
        /// After how many steps this thread ends what it does.
        pub(in crate::keys) static STOP: Cell<Option<usize>> = const { Cell::new(None) };
        /// Whether the disk of this thread keeps something else than what it was given.
        pub(in crate::keys) static WRONG: Cell<bool> = const { Cell::new(false) };
        /// Whether the system refuses this thread to put a new copy into its place.
        pub(in crate::keys) static NO_PLACE: Cell<bool> = const { Cell::new(false) };
        /// Whether the system refuses this thread to put a damaged copy aside.
        pub(in crate::keys) static NO_MOVE: Cell<bool> = const { Cell::new(false) };
    }

    fn is_allowed(refused: bool) -> std::io::Result<()> {
        if refused {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }

    pub(super) fn is_placed() -> std::io::Result<()> {
        is_allowed(NO_PLACE.get())
    }

    pub(super) fn is_moved() -> std::io::Result<()> {
        is_allowed(NO_MOVE.get())
    }

    pub(super) fn written(path: &Path) {
        if WRONG.get() {
            let mut bytes = std::fs::read(path).unwrap();
            bytes[4096..8192].fill(0);
            std::fs::write(path, bytes).unwrap();
        }
    }

    pub(in crate::keys) fn step() {
        STOP.with(|stop| match stop.get() {
            Some(0) => panic!("stopped, as the test wants it"),
            Some(left) => stop.set(Some(left - 1)),
            None => {}
        });
    }
}
