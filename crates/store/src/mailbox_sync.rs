//! The news of a mailbox that is followed as a whole, with **one cursor for all of it** (`mailbox_sync`), as Gmail's history is
//! ([`SyncScope::Mailbox`](my_mail_model::SyncScope::Mailbox)). The others have a cursor for each folder (`messages.rs`).
//!
//! **A full pass deletes nothing by itself.** It reads lists while mail moves between them, so a message it did not name proves nothing.
//! It is only *in doubt*: it stays, and the server is asked about it ([`Work::Ask`](crate::Work::Ask)), as about any message whose
//! state is not known. The answer writes it again or takes it away. The doubt is noted in the transaction that ends the pass, so a
//! crash forgets none of them.
//!
//! What a page removes is gone for good, wherever it was.
//!
//! An account has either kind of cursor and never both: the first page of one kind forgets the other.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use my_mail_model::{
    AccountId, DeltaCursor, Folder, FolderId, InternetId, Marks, MessageId, MessagePatch, Place,
    Places, RemoteMessage, ServerId, Timestamp, Whereabouts,
};
use rusqlite::{Connection, params};

use crate::actions::labels::Labels;
use crate::actions::{self, deletions, overlay, pace};
use crate::db::Db;
use crate::messages::{self, At, AtServer, Written};
use crate::missing::MissingMessage;
use crate::sync::{self, Scope, SyncState};
use crate::{Store, StoreError, folders};

/// Migration 21.
///
/// `mailbox_sync` is `message_sync` for an account. `mailbox_missing` are the messages the server named and could not give: which
/// folder they are in was not said, so they are no `missing_messages`.
pub(crate) const SCHEMA: &str = "CREATE TABLE mailbox_sync (
        account_id  TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        cursor_kind TEXT    CHECK (cursor_kind IN ('next', 'done')),
        cursor      TEXT,
        pass        INTEGER NOT NULL CHECK (pass >= 0),
        pass_open   INTEGER NOT NULL CHECK (pass_open IN (0, 1)),
        synced_at   INTEGER,
        CHECK ((cursor IS NULL) = (cursor_kind IS NULL))
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE mailbox_missing (
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        server_id  TEXT    NOT NULL CHECK (length(server_id) BETWEEN 1 AND 1024),
        tries      INTEGER NOT NULL CHECK (tries > 0),
        retry_at   INTEGER NOT NULL,
        PRIMARY KEY (account_id, server_id)
    ) STRICT, WITHOUT ROWID;";

/// One thing a page of the mailbox says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailboxChange {
    /// The message is there, and this is all of it. When the folder it is in is not stored yet, it is noted as missing.
    Upsert {
        /// The message.
        message: Box<RemoteMessage>,
        /// Its `Message-ID`, when it was said.
        internet_id: Option<InternetId>,
        /// Where it is.
        place: Whereabouts,
    },
    /// Part of the message changed. Only for one that is stored ([`Store::known_in_mailbox`]); any other is skipped
    /// ([`MailboxApplied::skipped`]).
    Update {
        /// The message.
        server_id: ServerId,
        /// What changed.
        patch: Box<MessagePatch>,
        /// Where it is now, when that is said.
        place: Option<Whereabouts>,
    },
    /// Marks were put on the message and taken off it, and the rest of it is as it was. Skipped when it is not stored. When what it had
    /// before is not known here, or it is a draft now or no more, the server is asked for all of it.
    Marked {
        /// The message.
        server_id: ServerId,
        /// What it has now.
        on: Marks,
        /// What it has no more.
        off: Marks,
    },
    /// The lists of a full pass name the message with these marks. It gets those it lacks; one it is stored with and that is not among them
    /// can be gone, or the lists were read while it moved, so then the server is asked. Skipped when it is not stored.
    Listed {
        /// The message.
        server_id: ServerId,
        /// The marks it has at least.
        marks: Marks,
    },
    /// A list names the message, and nothing in it speaks against what is stored: a full pass has seen it. Skipped when it is
    /// not stored.
    Seen(ServerId),
    /// The message is there, and what is stored of it cannot all be true: the server is asked. Skipped when it is not stored.
    Doubt(ServerId),
    /// The message is gone for good.
    Remove(ServerId),
    /// The server names the message and fails to give it: [`Store::missing_in_mailbox`] has it from `retry_at` on, until it is
    /// written or removed. One that is stored stays as it is meanwhile.
    Missing {
        /// The message.
        server_id: ServerId,
        /// When to ask for it again.
        retry_at: Timestamp,
    },
}

/// A page of what is new in a mailbox, in the server's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailboxPage {
    /// The changes, applied in this order.
    pub changes: Vec<MailboxChange>,
    /// Where the sync goes on from after this page.
    pub cursor: DeltaCursor,
}

/// What applying a page of a mailbox changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MailboxApplied {
    /// Messages that were not there before.
    pub added: Vec<MessageId>,
    /// Messages that were there and were written again.
    pub changed: Vec<MessageId>,
    /// Messages that are gone.
    pub removed: Vec<MessageId>,
    /// Every folder whose list may show something else now.
    pub folders: Vec<FolderId>,
    /// Changes of messages that are not stored, which were skipped.
    pub skipped: usize,
    /// Whether the page was of a full pass: then what is new here may be old mail.
    pub in_full_pass: bool,
    /// Whether the page ended a full pass.
    pub completed_full_pass: bool,
    /// Whether there are messages the server has to be asked for ([`Work::Ask`](crate::Work::Ask)).
    pub asks: bool,
}

/// Applies the changes of one page.
struct Page<'a> {
    db: Db<'a>,
    key: String,
    pass: i64,
    now: Timestamp,
    /// The folders that were named so far.
    known: HashMap<Whereabouts, Option<Folder>>,
    touched: BTreeSet<FolderId>,
    applied: MailboxApplied,
}

impl Page<'_> {
    fn folder(&mut self, place: &Whereabouts) -> Result<Option<Folder>, StoreError> {
        if let Some(known) = self.known.get(place) {
            return Ok(known.clone());
        }
        let folder = folders::at(self.db, &self.key, place)?;
        self.known.insert(place.clone(), folder.clone());
        Ok(folder)
    }

    fn find(&self, server_id: &ServerId) -> Result<Option<i64>, StoreError> {
        overlay::find(self.db, &self.key, server_id.as_str())
    }

    /// The folder that shows message `id` shows something else.
    fn touch(&mut self, id: i64) -> Result<(), StoreError> {
        let folder = overlay::shown(self.db, id)?.and_then(|state| state.folder);
        self.touched.extend(folder.and_then(FolderId::from_raw));
        Ok(())
    }

    fn write(
        &mut self,
        message: &RemoteMessage,
        internet_id: Option<InternetId>,
        folder: Option<Folder>,
        places: Option<Places>,
    ) -> Result<(), StoreError> {
        let Some(folder) = folder else {
            // The folder list is read before the next round.
            return self.note_missing(&message.server_id, self.now);
        };
        let (db, pass) = (self.db, self.pass);
        let at = At {
            folder: &folder,
            places,
        };
        let names = internet_id.into();
        let (written, joined) = messages::write_whole(db, &self.key, at, message, &names, pass)?;
        self.touched.extend(joined);
        match written {
            Written::Added(id) => {
                self.applied.added.push(id);
                self.touch(id.raw())?;
            }
            Written::Changed(id, from) => {
                self.applied.changed.push(id);
                self.touched.extend(from);
                self.touch(id.raw())?;
            }
            Written::Deleted => {}
        }
        Ok(())
    }

    fn update(
        &mut self,
        server_id: &ServerId,
        patch: &MessagePatch,
        place: Option<&Whereabouts>,
    ) -> Result<(), StoreError> {
        let Some(id) = self.find(server_id)? else {
            self.applied.skipped += 1;
            return Ok(());
        };
        let Some(AtServer {
            mut message,
            folder: there,
            places,
        }) = messages::as_the_server_has_it(self.db, id)?
        else {
            self.applied.skipped += 1;
            return Ok(());
        };
        patch.apply_to(&mut message);
        let folder = match (place, there) {
            (Some(place), _) => self.folder(place)?,
            (None, Some(there)) => Some(folders::require(self.db.connection, self.db.path, there)?),
            // Nobody knows where it is, and it is asked for.
            (None, None) => return overlay::doubt(self.db, id),
        };
        self.write(
            &message,
            None,
            folder,
            place.map_or(places, Whereabouts::places),
        )
    }

    /// The lists have message `server_id` in `places`. From before places were noted only the folder is known that shows it: when those would be
    /// shown there too, they are the message's, and the server need not be asked for a whole mailbox.
    fn place(&self, server_id: &ServerId, places: Places) -> Result<(), StoreError> {
        let Some(id) = self.find(server_id)? else {
            return Ok(());
        };
        let Some(mut state) =
            overlay::at_server(self.db, id)?.filter(|state| state.labels.is_none())
        else {
            return Ok(());
        };
        let labels = Labels::of(self.db, &self.key, Some(places))?;
        if state.folder.is_none() || labels.and_then(|labels| labels.folder()) != state.folder {
            return Ok(());
        }
        state.labels = labels;
        let Some(before) = overlay::shown(self.db, id)? else {
            return Ok(());
        };
        let then = overlay::heard(self.db, id, &state)?;
        overlay::show(self.db, id, &before, &then)
    }

    /// What a page says of the marks of message `server_id`: `change` makes what it has now of what it had, or `None` when that cannot be
    /// said, and then the server is asked.
    fn mark_as(
        &mut self,
        server_id: &ServerId,
        change: impl FnOnce(&Marks) -> Option<Marks>,
    ) -> Result<(), StoreError> {
        let Some(id) = self.seen(server_id)? else {
            return Ok(());
        };
        let (Some(server), Some(before)) = (
            overlay::at_server(self.db, id)?,
            overlay::shown(self.db, id)?,
        ) else {
            return Ok(());
        };
        let had = server.marks();
        let Some(now) = had.as_ref().and_then(change) else {
            return overlay::doubt(self.db, id);
        };
        let mut state = server;
        state.mark(&now);
        let then = overlay::heard(self.db, id, &state)?;
        if then != before {
            self.touch(id)?;
            overlay::show(self.db, id, &before, &then)?;
            self.touch(id)?;
            self.applied.changed.extend(MessageId::from_raw(id));
        }
        overlay::settle(self.db, id)
    }

    fn apply(&mut self, change: MailboxChange) -> Result<(), StoreError> {
        match change {
            MailboxChange::Upsert {
                message,
                internet_id,
                place,
            } => {
                let folder = self.folder(&place)?;
                if folder.is_some() {
                    // Only all of it makes up for what could not be had.
                    self.forget_missing(&message.server_id)?;
                }
                self.write(&message, internet_id, folder, place.places())?;
            }
            MailboxChange::Update {
                server_id,
                patch,
                place,
            } => self.update(&server_id, &patch, place.as_ref())?,
            MailboxChange::Marked { server_id, on, off } => {
                let is_draft_or_not = [&on, &off]
                    .iter()
                    .any(|marks| marks.places.contains(Place::Drafts));
                self.mark_as(&server_id, |had| {
                    let mut now = had.clone();
                    now.put(&on);
                    now.take(&off);
                    (!is_draft_or_not).then_some(now)
                })?;
            }
            MailboxChange::Listed { server_id, marks } => {
                self.place(&server_id, marks.places)?;
                let mut may_have_lost = false;
                self.mark_as(&server_id, |had| {
                    may_have_lost = !marks.has_all(had);
                    let is_draft = |marks: &Marks| marks.places.contains(Place::Drafts);
                    let mut now = had.clone();
                    now.put(&marks);
                    (is_draft(had) == is_draft(&now)).then_some(now)
                })?;
                if may_have_lost && let Some(id) = self.find(&server_id)? {
                    overlay::doubt(self.db, id)?;
                }
            }
            MailboxChange::Seen(server_id) => {
                self.seen(&server_id)?;
            }
            MailboxChange::Doubt(server_id) => {
                if let Some(id) = self.seen(&server_id)? {
                    overlay::doubt(self.db, id)?;
                }
            }
            MailboxChange::Remove(server_id) => {
                self.forget_missing(&server_id)?;
                deletions::left(self.db, &self.key, server_id.as_str())?;
                if let Some(id) = self.find(&server_id)? {
                    self.touch(id)?;
                    self.applied.removed.extend(messages::delete(self.db, id)?);
                }
            }
            MailboxChange::Missing {
                server_id,
                retry_at,
            } => self.note_missing(&server_id, retry_at)?,
        }
        Ok(())
    }

    /// The pass has seen the message, if it is stored.
    fn mark(&self, server_id: &ServerId) -> Result<Option<i64>, StoreError> {
        self.db.first(
            "UPDATE messages SET sync_mark = max(sync_mark, ?3) WHERE account_id = ?1 AND server_id = ?2 RETURNING id",
            params![self.key, server_id.as_str(), self.pass],
            |row| row.get(0),
        )
    }

    fn seen(&mut self, server_id: &ServerId) -> Result<Option<i64>, StoreError> {
        let found = self.mark(server_id)?;
        if found.is_none() {
            self.applied.skipped += 1;
        }
        Ok(found)
    }

    fn note_missing(&self, server_id: &ServerId, retry_at: Timestamp) -> Result<(), StoreError> {
        // One that is stored was named all the same.
        self.mark(server_id)?;
        note(self.db, &self.key, server_id, retry_at)
    }

    fn forget_missing(&self, server_id: &ServerId) -> Result<(), StoreError> {
        self.db.run(
            "DELETE FROM mailbox_missing WHERE account_id = ?1 AND server_id = ?2",
            [&self.key, server_id.as_str()],
        )?;
        Ok(())
    }

    /// The full pass ended. What it did not name is in doubt. The rows of drafts of this computer have the highest mark of all.
    fn end_full_pass(&self) -> Result<(), StoreError> {
        let unseen: Vec<i64> = self.db.all(
            "SELECT id FROM messages WHERE account_id = ?1 AND sync_mark < ?2",
            params![self.key, self.pass],
            |row| row.get(0),
        )?;
        for id in unseen {
            overlay::doubt(self.db, id)?;
        }
        // What came in while the mailbox was read is read; from here on, new mail is new.
        self.db.run(
            "DELETE FROM read_marks WHERE folder_id IN (SELECT id FROM folders WHERE account_id = ?1)",
            [&self.key],
        )?;
        Ok(())
    }
}

/// Message `server_id` is there and could not be had. One the user deleted for good is not missed.
fn note(
    db: Db<'_>,
    account: &str,
    server_id: &ServerId,
    retry_at: Timestamp,
) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO mailbox_missing (account_id, server_id, tries, retry_at) SELECT ?1, ?2, 1, ?3 \
         WHERE NOT EXISTS (SELECT 1 FROM message_deletions WHERE account_id = ?1 AND server_id = ?2) \
         ON CONFLICT DO UPDATE SET tries = tries + 1, retry_at = excluded.retry_at",
        params![account, server_id.as_str(), retry_at.unix_millis()],
    )?;
    Ok(())
}

/// An answer has message `server_id` in a folder that is not known here (yet). Where each folder is read by itself, that folder will name
/// it. A mailbox names it no more, so it is asked for again.
pub(crate) fn is_nowhere(
    db: Db<'_>,
    account: &str,
    server_id: &ServerId,
    now: Timestamp,
) -> Result<(), StoreError> {
    if sync::read(db.connection, db.path, Scope::Mailbox, &account)?.is_some() {
        note(db, account, server_id, now)?;
    }
    Ok(())
}

/// `account` is followed folder by folder: forgets what is kept for a mailbox. In the caller's transaction.
pub(crate) fn forget(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    for table in ["mailbox_sync", "mailbox_missing"] {
        db.run(
            &format!("DELETE FROM {table} WHERE account_id = ?1"),
            [account],
        )?;
    }
    Ok(())
}

/// `account` is followed as a whole: when that is new, forgets where its folders stood.
fn forget_folders(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    if sync::read(db.connection, db.path, Scope::Mailbox, &account)?.is_some() {
        return Ok(());
    }
    for table in ["message_sync", "message_arrivals", "missing_messages"] {
        db.run(
            &format!(
                "DELETE FROM {table} WHERE folder_id IN (SELECT id FROM folders WHERE account_id = ?1)"
            ),
            [account],
        )?;
    }
    Ok(())
}

pub(crate) fn apply(
    connection: &mut Connection,
    path: &Path,
    account: AccountId,
    page: MailboxPage,
    now: Timestamp,
) -> Result<MailboxApplied, StoreError> {
    actions::transaction(connection, path, |db| {
        folders::require_account(db.connection, db.path, account)?;
        let key = account.to_string();
        pace::heard(db, &key)?;
        forget_folders(db, &key)?;
        let state = sync::begin_page(db.connection, db.path, Scope::Mailbox, &key)?;
        let mut work = Page {
            db,
            pass: state.pass,
            now,
            known: HashMap::new(),
            touched: BTreeSet::new(),
            applied: MailboxApplied {
                in_full_pass: state.state.full_pass,
                ..MailboxApplied::default()
            },
            key,
        };
        for change in page.changes {
            work.apply(change)?;
        }
        let ends = sync::end_page(
            db.connection,
            db.path,
            Scope::Mailbox,
            &work.key,
            state,
            page.cursor,
            now,
        )?;
        if ends {
            work.end_full_pass()?;
        }
        let mut applied = work.applied;
        applied.completed_full_pass = ends;
        applied.asks = overlay::asks(db)?;
        applied.folders = work.touched.into_iter().collect();
        tracing::debug!(
            added = applied.added.len(),
            changed = applied.changed.len(),
            removed = applied.removed.len(),
            skipped = applied.skipped,
            completed = ends,
            "changes of a mailbox applied"
        );
        Ok(applied)
    })
}

pub(crate) fn restart(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    folders::require_account(db.connection, db.path, account)?;
    let key = account.to_string();
    forget_folders(db, &key)?;
    sync::restart(db.connection, db.path, Scope::Mailbox, &key)
}

pub(crate) fn due(
    db: Db<'_>,
    account: AccountId,
    now: Timestamp,
    limit: usize,
) -> Result<Vec<MissingMessage>, StoreError> {
    db.all(
        "SELECT server_id, tries FROM mailbox_missing WHERE account_id = ?1 AND (retry_at <= ?2 OR retry_at > ?2 + ?4) \
         ORDER BY retry_at, server_id LIMIT ?3",
        params![
            account.to_string(),
            now.unix_millis(),
            i64::try_from(limit).unwrap_or(i64::MAX),
            // Noted while the clock was set ahead.
            pace::DOUBTED_RETRY_MILLIS
        ],
        |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
    )?
    .into_iter()
    .map(|(server_id, tries)| {
        let server_id = server_id
            .parse()
            .map_err(|_| db.invalid("mailbox_missing", "server_id"))?;
        Ok(MissingMessage { server_id, tries })
    })
    .collect()
}

impl Store {
    /// Where the sync of the whole mailbox of `account` stands. Until its first page the next one starts from nothing.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn mailbox_sync_state(&self, account: AccountId) -> Result<SyncState, StoreError> {
        self.call(move |connection, path| {
            let row = sync::read(connection, path, Scope::Mailbox, &account.to_string())?;
            Ok(row.map(|row| row.state).unwrap_or_default())
        })
        .await
    }

    /// Applies a page of what is new in the mailbox of `account` in one transaction, with the cursor it ends at. When it ends a full
    /// pass, the messages the pass did not name are asked for, and none is removed.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account; nothing is changed. And the write errors of [`Store::add_account`].
    pub async fn apply_mailbox_page(
        &self,
        account: AccountId,
        page: MailboxPage,
    ) -> Result<MailboxApplied, StoreError> {
        self.call(move |connection, path| apply(connection, path, account, page, Timestamp::now()))
            .await
    }

    /// Starts the sync of the mailbox of `account` over, as when the server does not know the cursor any more. Everything stays, with
    /// its ids, until the server was asked about what the new pass did not name.
    ///
    /// # Errors
    ///
    /// As [`Store::apply_mailbox_page`].
    pub async fn restart_mailbox_sync(&self, account: AccountId) -> Result<(), StoreError> {
        self.step(move |db| restart(db, account)).await
    }

    /// Which of `server_ids` are stored of `account`, in whatever folder: an update of any other has to be fetched whole.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn known_in_mailbox(
        &self,
        account: AccountId,
        server_ids: Vec<ServerId>,
    ) -> Result<Vec<ServerId>, StoreError> {
        self.call(move |connection, path| {
            let (db, key) = (Db::new(connection, path), account.to_string());
            let mut known = Vec::new();
            for id in server_ids {
                if overlay::find(db, &key, id.as_str())?.is_some() {
                    known.push(id);
                }
            }
            Ok(known)
        })
        .await
    }

    /// The messages of `account` that are missing ([`MailboxChange::Missing`]) and due to be asked for again at `now`, the longest
    /// waiting first, at most `limit`. What became of them is said in a page.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn missing_in_mailbox(
        &self,
        account: AccountId,
        now: Timestamp,
        limit: usize,
    ) -> Result<Vec<MissingMessage>, StoreError> {
        self.call(move |connection, path| due(Db::new(connection, path), account, now, limit))
            .await
    }
}

#[cfg(test)]
#[path = "mailbox_sync_tests.rs"]
mod tests;
