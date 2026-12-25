//! Ids that change. At an IMAP server a message has another id once it is moved, and every message of a folder has once the
//! server numbers it anew (`UIDVALIDITY`). **Our own number of a message never changes**, and nothing but the tables here goes
//! by the server's id, so this is where a message gets another one: everywhere at once, in one transaction.
//!
//! What a forgotten table would do is undo, snooze or delete the wrong mail, or none. So a test goes through every table and fails for
//! one with a server's id that is neither renamed here nor named as an exception.
//!
//! **The new id can be there already**, when a page of the sync was faster than the answer to the move. Then two rows are one
//! message, and they become one, **when everything says that they are**: the `Message-ID`, the date the server received it and the size
//! ([`MailFacts`]), and that the row under the new id came later. Anybody can write a mail with the `Message-ID` of another, so that alone
//! is a stranger's word: such rows stay two, and nothing the user did to one of them goes over to the other. The one row is under the number that was there first, which snoozes, steps and the interface know. The server's side is
//! what the page said; what the user did to either of them holds, the later over the earlier.
//!
//! **Ids never come back.** A new id is one the mailbox never had for another message; the numbering in it sees to that.

use std::collections::HashMap;

use my_mail_model::{AccountId, FolderId, InternetId, MessageId, ServerId, Timestamp};
use rusqlite::params;

use crate::actions::value::Value;
use crate::actions::{deletions, overlay, snooze};
use crate::db::Db;
use crate::messages::{At, AtServer};
use crate::{Store, StoreError, Touched, bodies, folders, messages, writing};

/// Migration 20.
///
/// `folders.address` is a folder's path at an IMAP server, whose `server_id` is a token of ours: a rename changes one value and
/// no message. `internet_id` is the `Message-ID`; a deletion keeps it with the date and the size, as its message has no row any more.
/// `draft_answers` is the message a draft answers. The steps are found by a message's id at once, however many they changed: a folder
/// that is numbered anew asks for each.
pub(crate) const SCHEMA: &str = "ALTER TABLE folders ADD COLUMN address TEXT CHECK (length(address) BETWEEN 1 AND 1024);
    CREATE UNIQUE INDEX folders_by_address ON folders (account_id, address) WHERE address IS NOT NULL;
    ALTER TABLE messages ADD COLUMN internet_id TEXT CHECK (length(internet_id) BETWEEN 1 AND 998);
    CREATE INDEX messages_by_internet_id ON messages (account_id, internet_id) WHERE internet_id IS NOT NULL;
    DROP INDEX step_changes_by_account;
    CREATE INDEX step_changes_by_server_id ON step_changes (account_id, server_id);
    ALTER TABLE message_deletions ADD COLUMN internet_id TEXT CHECK (length(internet_id) BETWEEN 1 AND 998);
    ALTER TABLE message_deletions ADD COLUMN received_at INTEGER;
    ALTER TABLE message_deletions ADD COLUMN size INTEGER;
    CREATE TABLE draft_answers (
        draft_id    INTEGER NOT NULL PRIMARY KEY REFERENCES drafts(id) ON DELETE CASCADE,
        account_id  TEXT    NOT NULL,
        message_id  INTEGER NOT NULL CHECK (message_id > 0),
        server_id   TEXT    NOT NULL CHECK (length(server_id) BETWEEN 1 AND 1024),
        internet_id TEXT    CHECK (length(internet_id) BETWEEN 1 AND 998),
        refs        TEXT    NOT NULL CHECK (length(refs) <= 16384)
    ) STRICT;";

/// A message of a folder the server numbered anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renumbered {
    /// Its id now.
    pub server_id: ServerId,
    /// Its `Message-ID`.
    pub internet_id: InternetId,
    /// When the server received it.
    pub received_at: Timestamp,
    /// Its size in bytes.
    pub size: u64,
}

/// By what a mail is known again under another id. All of it has to agree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailFacts {
    /// Its `Message-ID`, which anybody can give to another mail.
    pub internet_id: InternetId,
    /// When the server received it.
    pub received_at: Timestamp,
    /// Its size in bytes.
    pub size: u64,
}

/// What became of a message's other id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Renamed {
    /// It has it.
    Done,
    /// It has it, and the row that had it before is one with it.
    United,
    /// What has that id already is another mail, as far as anybody can say. Nothing was changed.
    Another,
}

impl Store {
    /// By what these messages of `account` are known again when they are not where they were. One of which not everything is known
    /// is left out: it cannot be told from another. Those that wait to be deleted for good are among them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn mail_facts(
        &self,
        account: AccountId,
        ids: Vec<ServerId>,
    ) -> Result<HashMap<ServerId, MailFacts>, StoreError> {
        self.call(move |connection, path| {
            let (db, key) = (Db::new(connection, path), account.to_string());
            let mut known = HashMap::new();
            for id in ids {
                if let Known::All(facts) = known_of(db, &key, id.as_str())? {
                    known.insert(id, facts);
                }
            }
            Ok(known)
        })
        .await
    }

    /// Gives messages of `account` other ids: `(old, new)`, everywhere, in one transaction. A message that is not stored any more
    /// can still be waited for (a deletion, a snooze, a draft that answers it), so its id is changed as well. Doing it again changes nothing.
    /// An id that another mail has already is not given.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. Nothing is changed then.
    pub async fn rename_messages(
        &self,
        account: AccountId,
        ids: Vec<(ServerId, ServerId)>,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| {
            let key = account.to_string();
            for (old, new) in &ids {
                rename(db, &key, old, new, touched)?;
            }
            Ok(())
        })
        .await
    }

    /// Finds the messages stored of `folder` again after the server numbered it anew, and gives them their new ids. `numbering` is
    /// what every id of the new numbering begins with, `found` a part of the folder (at most a thousand, so that others can write in
    /// between). A message is the same when its `Message-ID`, its date and its size are, and only one there and one here has them. The others
    /// are left: the new ones come with the pages, the old ones go with the end of the full pass.
    ///
    /// Cut off in between, it goes on with the parts that are left, or with all of them: what has an id of the new numbering is done.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`], and the write errors of [`Store::add_account`].
    pub async fn match_renumbered(
        &self,
        folder: FolderId,
        numbering: String,
        found: Vec<Renumbered>,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| match_renumbered(db, folder, &numbering, &found, touched))
            .await
    }

    /// All of `folder` was looked through ([`Store::match_renumbered`]) after the server numbered it anew. What still waits to be deleted for
    /// good under an id of an older numbering can't be: nobody can say any more which message that was, or whether it is gone already. It ends,
    /// and the user is told. The same holds for one that comes later: a message whose move nobody heard of is here under its old id for a while, and
    /// can be deleted for good meanwhile. That one ends when the server can't say where it is. `every` is what all ids of the folder begin with, whatever its numbering; `numbering` is what they begin with now.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`], and the write errors of [`Store::add_account`].
    pub async fn numbered_anew(
        &self,
        folder: FolderId,
        every: String,
        numbering: String,
    ) -> Result<Touched, StoreError> {
        self.touching(move |db, touched| numbered_anew(db, folder, &every, &numbering, touched))
            .await
    }

    /// Whether anything here goes by an id `folder` gave: a message of it, or one that waits to be deleted for good and was there, or can have
    /// been.
    ///
    /// # Errors
    ///
    /// [`StoreError::FolderNotFound`], and the read errors of [`Store::accounts`].
    pub async fn has_ids_of(&self, folder: FolderId) -> Result<bool, StoreError> {
        self.call(move |connection, path| has_ids_of(Db::new(connection, path), folder))
            .await
    }

    /// The `Message-ID`s of these messages of `account`, as far as they are known, by which one that is not where it was can be looked
    /// for. Those that wait to be deleted for good are among them.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn internet_ids(
        &self,
        account: AccountId,
        ids: Vec<ServerId>,
    ) -> Result<HashMap<ServerId, InternetId>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let key = account.to_string();
            let mut known = HashMap::new();
            for id in ids {
                let text: Option<String> = db.first(
                    "SELECT internet_id FROM messages WHERE account_id = ?1 AND server_id = ?2 \
                     AND internet_id IS NOT NULL UNION ALL SELECT internet_id FROM message_deletions \
                     WHERE account_id = ?1 AND server_id = ?2 AND internet_id IS NOT NULL",
                    [&key, id.as_str()],
                    |row| row.get(0),
                )?;
                if let Some(text) = text {
                    let internet_id = InternetId::new(&text)
                        .ok_or_else(|| db.invalid("messages", "internet_id"))?;
                    known.insert(id, internet_id);
                }
            }
            Ok(known)
        })
        .await
    }
}

/// What is known of a mail, stored or waiting to be deleted for good.
pub(crate) enum Known {
    /// Nothing: there is no such mail.
    Nothing,
    /// Not enough to know it again.
    Part,
    /// Everything.
    All(MailFacts),
}

pub(crate) fn known_of(db: Db<'_>, account: &str, server_id: &str) -> Result<Known, StoreError> {
    let row = db.first(
        "SELECT internet_id, coalesce(arrived_at, received_at), size FROM messages \
         WHERE account_id = ?1 AND server_id = ?2 \
         UNION ALL SELECT internet_id, received_at, size FROM message_deletions \
         WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
        |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        },
    )?;
    let Some((name, received_at, size)) = row else {
        return Ok(Known::Nothing);
    };
    // A size nobody said is stored as a negative one.
    let (Some(name), Some(received_at), Some(size)) = (
        name,
        received_at,
        size.and_then(|size| u64::try_from(size).ok()),
    ) else {
        return Ok(Known::Part);
    };
    Ok(Known::All(MailFacts {
        internet_id: InternetId::new(&name).ok_or_else(|| db.invalid("messages", "internet_id"))?,
        received_at: Timestamp::from_unix_millis(received_at),
        size,
    }))
}

/// Whether `new` is, or can be, the mail `old`: nothing is known of one of them, or everything agrees, and `new` did not come first. A row
/// that got the id `new` after the other was there did not: it can be the same mail, which went on from there.
fn is_same(db: Db<'_>, account: &str, old: &str, new: &str) -> Result<bool, StoreError> {
    let ours = overlay::find(db, account, old)?;
    let theirs = overlay::find(db, account, new)?;
    if let (Some(ours), Some(theirs)) = (ours, theirs)
        && theirs < ours
        && !db.exists(
            "SELECT 1 FROM messages WHERE id = ?1 AND named_after >= ?2",
            [theirs, ours],
        )?
    {
        return Ok(false);
    }
    Ok(
        match (known_of(db, account, old)?, known_of(db, account, new)?) {
            (Known::Nothing, _) | (_, Known::Nothing) => true,
            (Known::All(ours), Known::All(theirs)) => ours == theirs,
            _ => false,
        },
    )
}

/// The message `old` of the account keyed `account` has the id `new` from now on, unless that is another mail's.
pub(crate) fn rename(
    db: Db<'_>,
    account: &str,
    old: &ServerId,
    new: &ServerId,
    touched: &mut Touched,
) -> Result<Renamed, StoreError> {
    // A row that stands for a draft of this computer has no id of the server's.
    if old == new || old.as_draft().is_some() || new.as_draft().is_some() {
        return Ok(Renamed::Done);
    }
    let (old, new) = (old.as_str(), new.as_str());
    if !is_same(db, account, old, new)? {
        tracing::warn!("a mail has the id already that another was to have; they stay two");
        return Ok(Renamed::Another);
    }
    let ours = overlay::find(db, account, old)?;
    let theirs = overlay::find(db, account, new)?;
    let later = match (ours, theirs) {
        (Some(ours), Some(theirs)) => Some(take_in(db, ours, theirs, touched)?),
        _ => None,
    };
    everywhere(db, account, old, new)?;
    if let (Some(ours), Some(later)) = (ours, later) {
        put_on(db, account, ours, &later)?;
        touched.message(db, ours)?;
    } else if let Some(id) = ours.or(theirs) {
        touched.message(db, id)?;
    }
    if let Some(id) = ours.or(theirs) {
        deleted_meanwhile(db, account, new, id, touched)?;
    }
    Ok(if ours.is_some() && theirs.is_some() {
        Renamed::United
    } else {
        Renamed::Done
    })
}

/// What the row that goes had, to be written to the one that stays.
pub(crate) struct Later {
    word: AtServer,
    sync_mark: i64,
    internet_id: Option<String>,
    snoozed: Option<Value>,
}

impl Later {
    /// Where it stood in a list by date, when not where it was received.
    pub(crate) fn stands(&self) -> Option<i64> {
        match self.snoozed {
            Some(Value::Snooze { stands, .. }) => stands,
            _ => None,
        }
    }
}

/// Reads everything of row `theirs` that counts, hands what the user did to it over to `ours`, and deletes it.
pub(crate) fn take_in(
    db: Db<'_>,
    ours: i64,
    theirs: i64,
    touched: &mut Touched,
) -> Result<Later, StoreError> {
    let gone = || db.invalid("messages", "id");
    let word = messages::as_the_server_has_it(db, theirs)?.ok_or_else(gone)?;
    let (sync_mark, internet_id) = db
        .first(
            "SELECT sync_mark, internet_id FROM messages WHERE id = ?1",
            [theirs],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?
        .ok_or_else(gone)?;
    let snoozed = snooze::kept(db, theirs)?;
    overlay::hand_over(db, theirs, ours)?;
    bodies::hand_over(db, theirs, ours)?;
    for table in [
        "step_changes",
        "meeting_answers",
        "draft_answers",
        "message_refs",
    ] {
        // One step that changed both did the same to them.
        db.run(
            &format!("UPDATE OR IGNORE {table} SET message_id = ?1 WHERE message_id = ?2"),
            [ours, theirs],
        )?;
    }
    db.run("DELETE FROM step_changes WHERE message_id = ?1", [theirs])?;
    // What no page has named under the id that stays is still waited for.
    db.run(
        "UPDATE OR REPLACE message_arrivals SET message_id = ?1 WHERE message_id = ?2",
        [ours, theirs],
    )?;
    db.run(
        "UPDATE drafts SET fields = json_set(fields, '$.answers.message', ?1) \
         WHERE json_valid(fields) AND json_extract(fields, '$.answers.message') = ?2",
        [ours, theirs],
    )?;
    touched.removed.extend(messages::delete(db, theirs)?);
    if let Some(id) = MessageId::from_raw(theirs) {
        touched.messages.remove(&id);
    }
    Ok(Later {
        word,
        sync_mark,
        internet_id,
        snoozed,
    })
}

/// Writes what the server said of the row that went to `ours`, which has its id by now.
fn put_on(db: Db<'_>, account: &str, ours: i64, later: &Later) -> Result<(), StoreError> {
    db.run(
        "UPDATE messages SET internet_id = coalesce(?2, internet_id) WHERE id = ?1",
        params![ours, later.internet_id],
    )?;
    let AtServer {
        message,
        folder,
        places,
    } = &later.word;
    if let Some(folder) = *folder {
        let folder = folders::require(db.connection, db.path, folder)?;
        messages::upsert(
            db.connection,
            db.path,
            account,
            At {
                folder: &folder,
                places: *places,
            },
            message,
            later.sync_mark,
        )?;
    } else {
        // It left where the page had it, and is being asked for.
        let word = messages::state_of(message, None);
        overlay::write_shadow(db, ours, &word)?;
        let then = overlay::over(word, &overlay::changes(db, ours)?);
        if let Some(now) = overlay::shown(db, ours)? {
            overlay::show(db, ours, &now, &then)?;
        }
        overlay::left_its_folder(db, ours)?;
    }
    keep_stand(db, ours, later.stands())?;
    snooze::ends_with_the_other(db, ours)
}

/// Message `ours` stands where the other row of it stood, when it has no such place of its own.
pub(crate) fn keep_stand(db: Db<'_>, ours: i64, stands: Option<i64>) -> Result<(), StoreError> {
    if let Some(stands) = stands
        && let Some(Value::Snooze {
            until,
            stands: None,
        }) = snooze::kept(db, ours)?
    {
        snooze::write(db, ours, until, Some(stands))?;
    }
    Ok(())
}

/// Every place that keeps a message's id, but its own row's number.
pub(crate) fn everywhere(
    db: Db<'_>,
    account: &str,
    old: &str,
    new: &str,
) -> Result<(), StoreError> {
    let ids = [account, old, new];
    db.run(
        "UPDATE messages SET server_id = ?3, named_after = (SELECT max(id) FROM messages) WHERE account_id = ?1 AND server_id = ?2 \
         AND NOT EXISTS (SELECT 1 FROM messages WHERE account_id = ?1 AND server_id = ?3)",
        ids,
    )?;
    db.run(
        "UPDATE step_changes SET server_id = ?3 WHERE account_id = ?1 AND server_id = ?2",
        ids,
    )?;
    // Snoozed under both: it comes back at the earlier time, which is the one nobody misses.
    db.run(
        "UPDATE snoozes SET until = min(until, coalesce((SELECT o.until FROM snoozes AS o \
           WHERE o.account_id = ?1 AND o.server_id = ?2), until)) \
         WHERE account_id = ?1 AND server_id = ?3",
        ids,
    )?;
    for (table, whose) in [
        ("snoozes", "account_id = ?1"),
        ("message_deletions", "account_id = ?1"),
        ("mailbox_missing", "account_id = ?1"),
        (
            "missing_messages",
            "folder_id IN (SELECT id FROM folders WHERE account_id = ?1)",
        ),
    ] {
        db.run(
            &format!(
                "UPDATE OR IGNORE {table} SET server_id = ?3 WHERE {whose} AND server_id = ?2"
            ),
            ids,
        )?;
        db.run(
            &format!("DELETE FROM {table} WHERE {whose} AND server_id = ?2"),
            [account, old],
        )?;
    }
    writing::renamed(db, account, old, new)
}

/// Message `id` waits to be deleted for good under the id it has now: the user said yes to it under its other id. It goes, when
/// it is where the user saw it; otherwise it stays, and the step says why.
pub(crate) fn deleted_meanwhile(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    id: i64,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    if !db.exists(
        "SELECT 1 FROM message_deletions WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
    )? {
        return Ok(());
    }
    let shown = overlay::shown(db, id)?.and_then(|state| state.folder);
    if let Some(folder) = shown
        && deletions::covers_or_ends(db, account, server_id, folder)?
    {
        messages::delete(db, id)?;
    }
    touched.message(db, id)?;
    touched.account(account);
    Ok(())
}

pub(crate) fn match_renumbered(
    db: Db<'_>,
    folder: FolderId,
    numbering: &str,
    found: &[Renumbered],
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let account = folders::require(db.connection, db.path, folder)?
        .account
        .to_string();
    let same = |one: &Renumbered, other: &Renumbered| {
        (&one.internet_id, one.received_at, one.size)
            == (&other.internet_id, other.received_at, other.size)
    };
    for one in found {
        if found.iter().filter(|other| same(one, other)).count() > 1 {
            continue;
        }
        let candidates: Vec<String> = db.all(
            &format!(
                "SELECT m.server_id FROM messages AS m WHERE m.account_id = ?1 AND m.internet_id = ?3 \
                   AND {} = ?2 AND coalesce(m.arrived_at, m.received_at) = ?4 AND m.size = ?5 \
                   AND substr(m.server_id, 1, length(?6)) <> ?6 \
                 UNION SELECT server_id FROM message_deletions WHERE account_id = ?1 AND internet_id = ?3 \
                   AND (was_in = ?2 OR shown_in = ?2) AND received_at = ?4 AND size = ?5 \
                   AND substr(server_id, 1, length(?6)) <> ?6 LIMIT 2",
                overlay::SERVER_FOLDER
            ),
            params![
                account,
                folder.raw(),
                one.internet_id.as_str(),
                one.received_at.unix_millis(),
                i64::try_from(one.size).unwrap_or(i64::MAX),
                numbering
            ],
            |row| row.get(0),
        )?;
        if let [only] = candidates.as_slice() {
            let old = only
                .parse()
                .map_err(|_| db.invalid("messages", "server_id"))?;
            rename(db, &account, &old, &one.server_id, touched)?;
        }
    }
    Ok(())
}

/// See [`Store::numbered_anew`].
pub(crate) fn numbered_anew(
    db: Db<'_>,
    folder: FolderId,
    every: &str,
    numbering: &str,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let account = folders::require(db.connection, db.path, folder)?
        .account
        .to_string();
    db.run(
        "INSERT INTO folder_numberings (folder_id, every, numbering) VALUES (?1, ?2, ?3) \
         ON CONFLICT (folder_id) DO UPDATE SET every = excluded.every, numbering = excluded.numbering, \
         counts_up = folder_numberings.counts_up = 1 \
           AND CAST(substr(excluded.numbering, length(excluded.every) + 1) AS INTEGER) \
           >= CAST(substr(folder_numberings.numbering, length(folder_numberings.every) + 1) AS INTEGER)",
        params![folder.raw(), every, numbering],
    )?;
    let left: Vec<String> = db.all(
        "SELECT server_id FROM message_deletions WHERE account_id = ?1 \
         AND substr(server_id, 1, length(?2)) = ?2 AND substr(server_id, 1, length(?3)) <> ?3",
        [&account, every, numbering],
        |row| row.get(0),
    )?;
    for id in left {
        deletions::end_unknown(db, &account, &id)?;
        touched.account(&account);
    }
    Ok(())
}

/// Whether `server_id` is an id a folder gave before it was numbered anew, and the folder was looked through since ([`Store::numbered_anew`]).
/// Numberings count upwards (RFC 9051, 2.3.1.1), so an id of a later one came after that look, and the next look finds it. A server that was seen
/// to count downwards once is not believed: there every other numbering is an older one.
pub(crate) fn is_of_an_older_numbering(
    db: Db<'_>,
    account: &str,
    server_id: &str,
) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM folder_numberings AS n JOIN folders AS f ON f.id = n.folder_id \
         WHERE f.account_id = ?1 AND substr(?2, 1, length(n.every)) = n.every \
         AND substr(?2, 1, length(n.numbering)) <> n.numbering \
         AND (n.counts_up = 0 OR CAST(substr(?2, length(n.every) + 1) AS INTEGER) \
              < CAST(substr(n.numbering, length(n.every) + 1) AS INTEGER))",
        [account, server_id],
    )
}

/// See [`Store::has_ids_of`].
fn has_ids_of(db: Db<'_>, folder: FolderId) -> Result<bool, StoreError> {
    let account = folders::require(db.connection, db.path, folder)?
        .account
        .to_string();
    db.exists(
        "SELECT 1 WHERE EXISTS (SELECT 1 FROM messages WHERE folder_id = ?2) \
         OR EXISTS (SELECT 1 FROM message_deletions WHERE account_id = ?1 \
           AND (was_in IS NULL OR was_in = ?2 OR shown_in = ?2))",
        params![account, folder.raw()],
    )
}

/// Gives folders their addresses. Two of them can change places: first nobody has any of these addresses.
pub(crate) fn write_address(
    db: Db<'_>,
    account: &str,
    folder: &str,
    address: &str,
) -> Result<(), StoreError> {
    db.run(
        "UPDATE folders SET address = NULL WHERE account_id = ?1 AND address = ?3 AND server_id <> ?2",
        [account, folder, address],
    )?;
    db.run(
        "UPDATE folders SET address = ?3 WHERE account_id = ?1 AND server_id = ?2 AND address IS NOT ?3",
        [account, folder, address],
    )?;
    Ok(())
}

impl Store {
    /// Where the folders of `account` are at the server, by their ids: those that have an address.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn folder_addresses(
        &self,
        account: AccountId,
    ) -> Result<HashMap<ServerId, String>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            db.all(
                "SELECT server_id, address FROM folders WHERE account_id = ?1 AND address IS NOT NULL",
                [account.to_string()],
                |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
            )?
            .into_iter()
            .map(|(id, address)| {
                let id = id
                    .parse()
                    .map_err(|_| db.invalid("folders", "server_id"))?;
                Ok((id, address))
            })
            .collect()
        })
        .await
    }

    /// Notes that these folders of `account` are somewhere else at the server: one that was renamed, and those inside it. No message
    /// changes.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_folder_addresses(
        &self,
        account: AccountId,
        addresses: Vec<(ServerId, String)>,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            let key = account.to_string();
            for (folder, address) in &addresses {
                write_address(db, &key, folder.as_str(), address)?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;
