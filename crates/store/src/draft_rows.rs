//! The rows that drafts only this computer has take in Drafts (ARCHITECTURE §5, "A draft that is only on
//! this computer").
//!
//! Such a draft has a row in `messages` like any other, under a server id of our own
//! ([`ServerId::of_draft`]), so every list, count and search holds it without knowing of it. Triggers note
//! in `drafts_to_list` which drafts changed, in the transaction of the change. What they say is the core's
//! business, so it reads them ([`Store::drafts_to_list`]) and hands back what the row shows
//! ([`Store::list_drafts`]). When the server has the draft, the same row gets the server's id.

use std::fmt;

use my_mail_model::{
    DraftId, FolderRole, Importance, MAX_RECIPIENTS, Mailbox, MessageId, Preview, ServerId, Subject,
};
use rusqlite::{TransactionBehavior, params};

use crate::db::Db;
use crate::messages::{self, importance_to_column};
use crate::{Store, StoreError, Touched, folders, sync};

/// The queue and its triggers (migration 15).
///
/// Deleting a draft deletes its files and its place in the outbox after it: the triggers look for it in
/// `drafts` and then find nothing to note. Its row goes with it.
pub(crate) const KEEPING: &str = "
    CREATE TABLE drafts_to_list (
        draft_id INTEGER NOT NULL PRIMARY KEY REFERENCES drafts(id) ON DELETE CASCADE,
        news     INTEGER NOT NULL DEFAULT 1
    ) STRICT;
    INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts WHERE server_id IS NULL;

    CREATE TRIGGER drafts_list_added AFTER INSERT ON drafts WHEN new.server_id IS NULL BEGIN
        INSERT INTO drafts_to_list (draft_id) VALUES (new.id)
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER drafts_list_changed
        AFTER UPDATE OF account_id, fields, body, server_id, dropped ON drafts
        WHEN new.server_id IS NULL OR old.server_id IS NOT new.server_id BEGIN
        INSERT INTO drafts_to_list (draft_id) VALUES (new.id)
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER drafts_list_gone AFTER DELETE ON drafts BEGIN
        DELETE FROM messages WHERE account_id IN (SELECT id FROM accounts)
            AND server_id = 'my-mail:draft:' || old.id;
    END;
    CREATE TRIGGER draft_files_list_added AFTER INSERT ON draft_files BEGIN
        INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts
            WHERE id = new.draft_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER draft_files_list_changed AFTER UPDATE OF dropped ON draft_files BEGIN
        INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts
            WHERE id = new.draft_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER draft_files_list_gone AFTER DELETE ON draft_files BEGIN
        INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts
            WHERE id = old.draft_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER outbox_list_added AFTER INSERT ON outbox BEGIN
        INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts
            WHERE id = new.draft_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER outbox_list_gone AFTER DELETE ON outbox BEGIN
        INSERT INTO drafts_to_list (draft_id) SELECT id FROM drafts
            WHERE id = old.draft_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    -- Drafts can be written before the folder list was ever read.
    CREATE TRIGGER folders_list_added AFTER INSERT ON folders WHEN new.role = 'drafts' BEGIN
        INSERT INTO drafts_to_list (draft_id)
            SELECT id FROM drafts WHERE account_id = new.account_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
    CREATE TRIGGER folders_list_changed AFTER UPDATE OF role ON folders
        WHEN new.role = 'drafts' AND old.role <> 'drafts' BEGIN
        INSERT INTO drafts_to_list (draft_id)
            SELECT id FROM drafts WHERE account_id = new.account_id AND server_id IS NULL
            ON CONFLICT (draft_id) DO UPDATE SET news = news + 1;
    END;
";

/// The ids of the messages that stand for drafts of this computer only. By way of the drafts, which are
/// few; the account is any, since a draft may just have moved.
pub(crate) const ROWS_HERE: &str = "SELECT x.id FROM drafts AS d CROSS JOIN accounts AS a \
     CROSS JOIN messages AS x ON x.account_id = a.id AND x.server_id = 'my-mail:draft:' || d.id";

/// How many drafts are listed at once.
const PIECE: i64 = 20;

/// A draft whose row in Drafts is to be looked at.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftToList {
    /// The draft.
    pub draft: DraftId,
    /// The number of its news, to be handed back in [`ListedDraft::news`].
    pub news: i64,
    /// Its fields and its text, as in [`NewDraft`](crate::NewDraft), when it is to have a row.
    pub written: Option<(String, String)>,
}

impl fmt::Debug for DraftToList {
    /// Without what the user wrote.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftToList")
            .field("draft", &self.draft)
            .field("news", &self.news)
            .field("is_listed", &self.written.is_some())
            .finish_non_exhaustive()
    }
}

/// What the row of a draft shows.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftListing {
    /// The To line, without what is no address.
    pub to: Vec<Mailbox>,
    /// The Cc line, the same way.
    pub cc: Vec<Mailbox>,
    /// The subject.
    pub subject: Subject,
    /// The start of the text.
    pub preview: Preview,
    /// The importance.
    pub importance: Importance,
    /// The message it answers: the draft is in its conversation.
    pub answers: Option<MessageId>,
}

impl fmt::Debug for DraftListing {
    /// Without what the user wrote.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftListing")
            .field("answers", &self.answers)
            .finish_non_exhaustive()
    }
}

/// A [`DraftToList`] that was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDraft {
    /// The draft.
    pub draft: DraftId,
    /// [`DraftToList::news`].
    pub news: i64,
    /// What its row shows; `None` when there was nothing to read.
    pub listing: Option<DraftListing>,
}

/// A draft as it decides what becomes of its row.
struct Standing {
    account: String,
    server_id: Option<String>,
    is_dropped: bool,
    is_in_outbox: bool,
    changed_at: i64,
}

impl Store {
    /// Drafts that changed since their rows in Drafts were last looked at; none when all are as they should
    /// be. Not all of them at once: whoever lists them asks again.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::accounts`].
    pub async fn drafts_to_list(&self) -> Result<Vec<DraftToList>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows = db.all(
                "SELECT q.draft_id, q.news, CASE WHEN s.is_listed THEN d.fields END, \
                 CASE WHEN s.is_listed THEN d.body END \
                 FROM drafts_to_list AS q JOIN drafts AS d ON d.id = q.draft_id \
                 JOIN (SELECT id, server_id IS NULL AND dropped = 0 AND purpose = 'mail' \
                   AND id NOT IN (SELECT draft_id FROM outbox) AS is_listed FROM drafts) AS s \
                   ON s.id = d.id ORDER BY q.draft_id LIMIT ?1",
                [PIECE],
                |row| {
                    let fields: Option<String> = row.get(2)?;
                    let body: Option<String> = row.get(3)?;
                    Ok((row.get(0)?, row.get(1)?, fields.zip(body)))
                },
            )?;
            rows.into_iter()
                .map(|(id, news, written)| {
                    Ok(DraftToList {
                        draft: DraftId::from_raw(id)
                            .ok_or_else(|| db.invalid("drafts_to_list", "draft_id"))?,
                        news,
                        written,
                    })
                })
                .collect()
        })
        .await
    }

    /// Brings the rows of these drafts up to date, and answers what of the lists that touched. One that
    /// changed after it was read is left for the next time.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn list_drafts(&self, drafts: Vec<ListedDraft>) -> Result<Touched, StoreError> {
        self.call(move |connection, path| {
            let failed = |error| StoreError::from_sqlite(path, error);
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(failed)?;
            let db = Db::new(&transaction, path);
            let mut touched = Touched::default();
            for draft in &drafts {
                let is_current = db.run(
                    "DELETE FROM drafts_to_list WHERE draft_id = ?1 AND news = ?2",
                    [draft.draft.raw(), draft.news],
                )? > 0;
                if is_current {
                    settle(db, draft.draft, draft.listing.as_ref(), &mut touched)?;
                }
            }
            transaction.commit().map_err(failed)?;
            Ok(touched)
        })
        .await
    }
}

/// The row that stands for `draft` while only this computer has it, and its account.
pub(crate) fn row_of(db: Db<'_>, draft: DraftId) -> Result<Option<(String, i64)>, StoreError> {
    db.first(
        "SELECT m.account_id, m.id FROM accounts AS a \
         CROSS JOIN messages AS m ON m.account_id = a.id AND m.server_id = ?1",
        [ServerId::of_draft(draft).as_str()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

fn drafts_folder(db: Db<'_>, account: &str) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT id FROM folders WHERE account_id = ?1 AND role = ?2",
        [account, folders::role_to_column(FolderRole::Drafts)],
        |row| row.get(0),
    )
}

fn remove(
    db: Db<'_>,
    (account, row): &(String, i64),
    touched: &mut Touched,
) -> Result<(), StoreError> {
    touched.removed.extend(messages::delete(db, *row)?);
    touched.account(account);
    Ok(())
}

fn settle(
    db: Db<'_>,
    draft: DraftId,
    listing: Option<&DraftListing>,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let standing = db.first(
        "SELECT account_id, server_id, dropped, changed_at, \
         purpose = 'meeting' OR EXISTS (SELECT 1 FROM outbox WHERE draft_id = id) FROM drafts WHERE id = ?1",
        [draft.raw()],
        |row| {
            Ok(Standing {
                account: row.get(0)?,
                server_id: row.get(1)?,
                is_dropped: row.get(2)?,
                changed_at: row.get(3)?,
                is_in_outbox: row.get(4)?,
            })
        },
    )?;
    let Some(standing) = standing else {
        return Ok(());
    };
    let row = row_of(db, draft)?;
    if let Some(server_id) = &standing.server_id {
        return match row {
            Some(row) => unite(db, &standing.account, server_id, &row, touched),
            None => told(db, &standing.account, server_id, touched),
        };
    }
    if standing.is_in_outbox {
        return row.map_or(Ok(()), |row| remove(db, &row, touched));
    }
    // One that was thrown away keeps the row it has, for Undo; the lists leave it out.
    let Some(listing) = listing.filter(|_| !standing.is_dropped) else {
        return Ok(());
    };
    let Some(folder) = drafts_folder(db, &standing.account)? else {
        // It is noted again when the folder is known.
        return Ok(());
    };
    if let Some((before, _)) = &row
        && *before != standing.account
    {
        touched.account(before);
    }
    let id = write(db, draft, &standing, folder, listing, row.map(|(_, id)| id))?;
    touched.messages.extend(MessageId::from_raw(id));
    touched.account(&standing.account);
    Ok(())
}

/// The server has the draft and its row says so already: it is to be drawn again.
fn told(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let row: Option<i64> = db.first(
        "SELECT id FROM messages WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
        |row| row.get(0),
    )?;
    if let Some(row) = row {
        touched.messages.extend(MessageId::from_raw(row));
        touched.account(account);
    }
    Ok(())
}

/// Writes the row of a draft, over `row` when it has one; its id.
fn write(
    db: Db<'_>,
    draft: DraftId,
    standing: &Standing,
    folder: i64,
    listing: &DraftListing,
    row: Option<i64>,
) -> Result<i64, StoreError> {
    // The highest mark: no pass over the folder takes it for a message the server no longer has.
    let written: Option<i64> = db.first(
        "INSERT INTO messages (id, account_id, folder_id, server_id, conversation_id, from_name, \
         from_address, subject, preview, correspondent_key, subject_key, received_at, is_read, \
         is_draft, flag, importance, has_attachments, classification, size, sync_mark) \
         SELECT ?1, a.id, ?3, ?4, \
           (SELECT conversation_id FROM messages WHERE id = ?5 AND account_id = a.id), \
           a.display_name, a.address, ?6, ?7, ?8, ?9, ?10, 1, 1, 0, ?11, \
           EXISTS (SELECT 1 FROM draft_files WHERE draft_id = ?12 AND dropped = 0 \
             AND content_id IS NULL), 0, -1, ?13 FROM accounts AS a WHERE a.id = ?2 \
         ON CONFLICT (id) DO UPDATE SET account_id = excluded.account_id, \
           folder_id = excluded.folder_id, \
           conversation_id = coalesce(excluded.conversation_id, CASE \
             WHEN account_id = excluded.account_id AND ?5 IS NOT NULL THEN conversation_id END), \
           from_name = excluded.from_name, from_address = excluded.from_address, \
           subject = excluded.subject, preview = excluded.preview, \
           correspondent_key = excluded.correspondent_key, subject_key = excluded.subject_key, \
           received_at = excluded.received_at, importance = excluded.importance, \
           has_attachments = excluded.has_attachments RETURNING id",
        params![
            row,
            standing.account,
            folder,
            ServerId::of_draft(draft).as_str(),
            listing.answers.map(MessageId::raw),
            listing.subject.as_str(),
            listing.preview.as_str(),
            listing
                .to
                .first()
                .map(Mailbox::sort_key)
                .unwrap_or_default(),
            listing.subject.sort_key(),
            standing.changed_at,
            importance_to_column(listing.importance),
            draft.raw(),
            i64::MAX,
        ],
        |row| row.get(0),
    )?;
    let id = written.ok_or_else(|| db.invalid("messages", "id"))?;
    db.run("DELETE FROM recipients WHERE message_id = ?1", [id])?;
    for (kind, people) in [(0_i64, &listing.to), (1, &listing.cc)] {
        for (position, person) in (0_i64..).zip(people.iter().take(MAX_RECIPIENTS)) {
            db.run(
                "INSERT INTO recipients (message_id, kind, position, name, address, address_key) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    kind,
                    position,
                    person.name.as_str(),
                    person.address.as_str(),
                    person.address.key()
                ],
            )?;
        }
    }
    // Its text may have changed and nothing else.
    db.run(
        "INSERT INTO search_queue (message_id, received_at) VALUES (?1, ?2) \
         ON CONFLICT (message_id) DO UPDATE SET news = news + 1",
        [id, standing.changed_at],
    )?;
    Ok(id)
}

/// The server has just taken the draft as `server_id`: its row becomes the row of that message. When a look
/// at the folder brought that message first, [`settle`] makes one of the two.
pub(crate) fn taken_over(
    db: Db<'_>,
    draft: DraftId,
    server_id: &ServerId,
) -> Result<(), StoreError> {
    let Some((_, row)) = row_of(db, draft)? else {
        return Ok(());
    };
    db.run(
        &format!(
            "UPDATE messages SET (account_id, folder_id, server_id, sync_mark) = \
           (SELECT f.account_id, f.id, ?3, coalesce((SELECT answered FROM {} \
              WHERE folder_id = f.id), 0) FROM drafts AS d \
            JOIN folders AS f ON f.account_id = d.account_id AND f.role = 'drafts' WHERE d.id = ?2) \
         WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM drafts AS d JOIN messages AS m \
           ON m.account_id = d.account_id AND m.server_id = ?3 WHERE d.id = ?2) \
         AND EXISTS (SELECT 1 FROM drafts AS d JOIN folders AS f ON f.account_id = d.account_id \
           AND f.role = 'drafts' WHERE d.id = ?2)",
            sync::OF_FOLDERS
        ),
        params![row, draft.raw(), server_id.as_str()],
    )?;
    Ok(())
}

/// Everything of a message but its ids, which [`unite`] copies.
const SAID: &str = "folder_id, conversation_id, from_name, from_address, sender_name, sender_address, \
     subject, preview, correspondent_key, subject_key, received_at, sent_at, is_read, is_draft, flag, \
     importance, has_attachments, meeting, classification, size, sync_mark, flag_start, flag_due, \
     stands_at, arrived_at, internet_id, places";

/// The message `server_id` came in by itself while `row` still stood for the draft. They become one: under
/// the id of `row`, which may be selected, unless the user did something to the other already or it is not in
/// Drafts any more.
fn unite(
    db: Db<'_>,
    account: &str,
    server_id: &str,
    row: &(String, i64),
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let other: Option<(i64, bool)> = db.first(
        "SELECT m.id, f.role = 'drafts' AND NOT EXISTS (SELECT 1 FROM message_shadows AS s \
         WHERE s.message_id = m.id) FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
         WHERE m.account_id = ?1 AND m.server_id = ?2",
        [account, server_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((other, true)) = other else {
        // Without the other there is no folder it could be in.
        return remove(db, row, touched);
    };
    let ours = row.1;
    db.run(
        &format!(
            "UPDATE messages SET (account_id, {SAID}) = \
             (SELECT account_id, {SAID} FROM messages WHERE id = ?2) WHERE id = ?1"
        ),
        [ours, other],
    )?;
    db.run("DELETE FROM recipients WHERE message_id = ?1", [ours])?;
    for table in ["recipients", "message_categories"] {
        db.run(
            &format!("UPDATE {table} SET message_id = ?1 WHERE message_id = ?2"),
            [ours, other],
        )?;
    }
    touched.removed.extend(messages::delete(db, other)?);
    db.run(
        "UPDATE messages SET server_id = ?2 WHERE id = ?1",
        params![ours, server_id],
    )?;
    touched.messages.extend(MessageId::from_raw(ours));
    touched.account(account);
    touched.account(&row.0);
    Ok(())
}

#[cfg(test)]
#[path = "draft_rows_tests.rs"]
mod tests;
