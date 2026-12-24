//! Whose database a folder has, without opening it: whoever removes my-mail asks, and the folder may be somebody else's.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read as _};
use std::path::Path;

use rusqlite::{Connection, ErrorCode};

use crate::paths::{Beside, DATABASE_FILE_NAME};
use crate::schema::APPLICATION_ID;

/// Where the header of an `SQLite` database has the mark of the program it belongs to
/// (<https://www.sqlite.org/fileformat2.html#application_id>).
const MARK_AT: usize = 68;

/// The largest page there is. The header is in the first.
const LARGEST_PAGE: u64 = 65_536;

/// How much of the log is looked at. While the database has no mark, nothing of the log has come into it, so the log begins with what
/// was written first: the switch to it, and the first migration, which sets the mark.
const START_OF_THE_LOG: u64 = 16 * 1024 * 1024;

/// Whether the database in `folder` has my-mail's mark ([`APPLICATION_ID`]). Neither it nor what lies beside it is changed, whosever it is.
///
/// A my-mail that was killed soon after its first start leaves the mark in the write-ahead log alone. What the two together say is
/// `SQLite`'s to know, and it is asked about a copy: opening the database itself would write beside it, and take the log in.
///
/// An empty file is nobody's, and so is a log that says nothing of the first page: my-mail has written no mail then.
///
/// # Errors
///
/// When it can't be read, or copied.
pub fn has_our_database(folder: &Path) -> io::Result<bool> {
    let Some(first) = start(&folder.join(DATABASE_FILE_NAME), LARGEST_PAGE)? else {
        return Ok(false);
    };
    let mark = first.get(MARK_AT..MARK_AT + 4);
    if !first.starts_with(b"SQLite format 3\0") || mark.is_none() {
        return Ok(false);
    }
    if mark != Some(&[0; 4]) {
        return Ok(mark == Some(&APPLICATION_ID.to_be_bytes()));
    }
    let Some(log) = start(&folder.join(Beside::Log.name()), START_OF_THE_LOG)? else {
        return Ok(false);
    };
    // For the user alone, and gone at the end.
    let copy = tempfile::tempdir()?;
    let database = copy.path().join(DATABASE_FILE_NAME);
    fs::write(&database, first)?;
    fs::write(copy.path().join(Beside::Log.name()), log)?;
    match mark_of(&database) {
        Ok(mark) => Ok(mark == APPLICATION_ID),
        // What is damaged, or no whole database without the rest of it, says nothing.
        Err(error)
            if matches!(
                error.sqlite_error_code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(io::Error::other(error)),
    }
}

/// Has the database itself say that it is ours, where only its log does ([`has_our_database`]): it is about to be removed file by
/// file, and if that is cut off, what is left has to be known the next time.
///
/// # Errors
///
/// When it can't be opened or written.
pub fn mark_our_database(folder: &Path) -> io::Result<()> {
    let database = folder.join(DATABASE_FILE_NAME);
    let first = start(&database, LARGEST_PAGE)?.unwrap_or_default();
    if first.get(MARK_AT..MARK_AT + 4) != Some(&[0; 4]) {
        return Ok(());
    }
    Connection::open(database)
        .and_then(|connection| {
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        })
        .map_err(io::Error::other)
}

fn mark_of(database: &Path) -> rusqlite::Result<i32> {
    Connection::open(database)?.pragma_query_value(None, "application_id", |row| row.get(0))
}

/// The first bytes of a file, `most` of them; `None` without the file, or when it is something else.
fn start(path: &Path, most: u64) -> io::Result<Option<Vec<u8>>> {
    let found = match fs::metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        found => found?,
    };
    // Opening a pipe would wait for its other end.
    if !found.is_file() {
        return Ok(None);
    }
    let mut read = Vec::new();
    File::open(path)?.take(most).read_to_end(&mut read)?;
    Ok(Some(read))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::SystemTime;

    use super::*;
    use crate::Store;

    /// Every file with its time and content. The shared memory has no time: who has the database open writes there without a call,
    /// and the system sets the time when it likes.
    ///
    /// The file itself is asked for its time. Windows keeps another in the folder, and brings that up to date only when somebody
    /// opens or closes the file, if only to read it.
    fn all(folder: &Path) -> BTreeMap<String, (Option<SystemTime>, Vec<u8>)> {
        let mut found = BTreeMap::new();
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                let content = fs::read(&path).unwrap();
                let time = fs::metadata(&path).unwrap().modified().unwrap();
                let time = (name != Beside::Shared.name()).then_some(time);
                found.insert(name, (time, content));
            }
        }
        found
    }

    /// What is found, and that nothing was touched.
    fn asked(folder: &Path) -> bool {
        let before = all(folder);
        let ours = has_our_database(folder).unwrap();
        let after = all(folder);
        let names = |all: &BTreeMap<String, _>| all.keys().cloned().collect::<Vec<_>>();
        assert_eq!(names(&after), names(&before), "a file came or went");
        for (name, (time, content)) in after {
            let (time_before, content_before) = &before[&name];
            assert!(content == *content_before, "{name} was changed");
            assert_eq!(time, *time_before, "{name} was written");
        }
        ours
    }

    fn mark_in_the_file(folder: &Path) -> [u8; 4] {
        let file = fs::read(folder.join(DATABASE_FILE_NAME)).unwrap();
        file[MARK_AT..MARK_AT + 4].try_into().unwrap()
    }

    /// Another program's database with a log, open, and with this mark written after its tables.
    fn foreign(folder: &Path, mark: i32) -> Connection {
        let connection = Connection::open(folder.join(DATABASE_FILE_NAME)).unwrap();
        connection
            .execute_batch(&format!(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE notes (text TEXT);
                 INSERT INTO notes VALUES ('theirs');
                 PRAGMA application_id = {mark};"
            ))
            .unwrap();
        connection
    }

    /// The database and its log as they are now, without the shared memory: as after a crash of the computer.
    fn crashed(from: &Path) -> tempfile::TempDir {
        let to = tempfile::tempdir().unwrap();
        for name in [DATABASE_FILE_NAME, Beside::Log.name()] {
            fs::copy(from.join(name), to.path().join(name)).unwrap();
        }
        to
    }

    #[tokio::test]
    async fn a_database_of_ours_is_known_while_it_is_open_after_a_crash_and_when_it_was_closed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        let store = Store::open(&folder).await.unwrap();
        assert_eq!(mark_in_the_file(&folder), [0; 4], "only the log has it");
        assert!(asked(&folder));
        let crash = crashed(&folder);
        assert!(asked(crash.path()));
        mark_our_database(crash.path()).unwrap();
        assert!(!crash.path().join(Beside::Log.name()).exists());
        assert!(asked(crash.path()));
        mark_our_database(crash.path()).unwrap();
        // Nothing is lost by the question.
        let crash = crashed(&folder);
        assert!(asked(crash.path()));
        Store::open(crash.path())
            .await
            .unwrap()
            .close()
            .await
            .unwrap();
        store.close().await.unwrap();
        assert_eq!(mark_in_the_file(&folder), APPLICATION_ID.to_be_bytes());
        assert!(asked(&folder));
    }

    #[test]
    fn another_programs_database_is_not_ours_and_stays_as_it_was() {
        for mark in [0, 1234] {
            let folder = tempfile::tempdir().unwrap();
            let open = foreign(folder.path(), mark);
            assert_eq!(mark_in_the_file(folder.path()), [0; 4]);
            assert!(!asked(folder.path()), "held open by the other");
            let crash = crashed(folder.path());
            assert!(!asked(crash.path()));
            let after = Connection::open(crash.path().join(DATABASE_FILE_NAME)).unwrap();
            let text: String = after
                .query_row("SELECT text FROM notes", [], |row| row.get(0))
                .unwrap();
            assert_eq!(text, "theirs", "its log was not taken away");
            drop(open);
            assert!(!asked(folder.path()));
        }
        // One that is longer than what is looked at.
        let folder = tempfile::tempdir().unwrap();
        let open = foreign(folder.path(), 0);
        open.execute_batch(
            "PRAGMA wal_checkpoint(TRUNCATE);
             INSERT INTO notes SELECT hex(randomblob(500000)) FROM notes;
             PRAGMA wal_checkpoint(TRUNCATE);
             INSERT INTO notes VALUES ('more');",
        )
        .unwrap();
        assert!(
            fs::metadata(folder.path().join(DATABASE_FILE_NAME))
                .unwrap()
                .len()
                > LARGEST_PAGE
        );
        assert!(!asked(folder.path()));
    }

    #[tokio::test]
    async fn what_says_nothing_is_not_ours() {
        let nothing = tempfile::tempdir().unwrap();
        assert!(!asked(nothing.path()));
        assert!(!has_our_database(&nothing.path().join("nowhere")).unwrap());

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        let _store = Store::open(&folder).await.unwrap();
        let (database, log) = (DATABASE_FILE_NAME, Beside::Log.name());
        let good = fs::read(folder.join(log)).unwrap();
        // Damaged in the first page, which is the first of the log: the rest hangs on it.
        let mut damaged = good.clone();
        damaged[100] ^= 0xff;
        let cases: [(&str, &str, Option<Vec<u8>>); 7] = [
            // SQLite itself throws the log of an empty file away.
            ("an empty database", database, Some(Vec::new())),
            ("a short one", database, Some(b"SQLite format 3\0".to_vec())),
            ("no database", database, Some(vec![b'x'; 4096])),
            ("no log", log, None),
            ("an empty log", log, Some(Vec::new())),
            ("half a frame", log, Some(good[..2000].to_vec())),
            ("a damaged log", log, Some(damaged)),
        ];
        for (what, name, content) in cases {
            let crash = crashed(&folder);
            let file = crash.path().join(name);
            match content {
                Some(content) => fs::write(file, content).unwrap(),
                None => fs::remove_file(file).unwrap(),
            }
            assert!(!asked(crash.path()), "{what}");
        }
        // Folders with their names.
        for name in [database, log] {
            let crash = crashed(&folder);
            fs::remove_file(crash.path().join(name)).unwrap();
            fs::create_dir(crash.path().join(name)).unwrap();
            assert!(!asked(crash.path()), "{name}");
        }
    }
}
