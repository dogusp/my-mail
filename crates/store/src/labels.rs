//! Labels as places of the folder pane (Gmail), and categories alike: a list of their own ([`ListScope::Label`](my_mail_model::ListScope)),
//! how many of its messages are unread, and whether the pane shows it.
//!
//! A label has a number of ours ([`LabelId`]). It stays when the label gets another name, here or elsewhere, and when it is deleted and that
//! is undone, so an open list stays open and a hidden label hidden. The triggers of the migration keep it: whatever writes `categories`
//! needs to know nothing of it. It goes with the server's next list in which the label is not.
//!
//! Which labels are shown is a matter of this computer. Gmail has a setting for its own page, and what one hides there one may want to see here.

use std::collections::HashMap;

use my_mail_model::{AccountId, CategoryName, LabelId};
use rusqlite::params;

use crate::db::Db;
use crate::{Store, StoreError, folders};

/// The migration. A category on a message gets the account and the date of the message, so that a label's messages are read in their order along
/// an index, however many there are. That index does what the one it replaces did.
pub(crate) const SCHEMA: &str = "ALTER TABLE message_categories ADD COLUMN account_id TEXT NOT NULL DEFAULT '';
    ALTER TABLE message_categories ADD COLUMN received_at INTEGER NOT NULL DEFAULT 0;
    UPDATE message_categories SET (account_id, received_at) =
        (SELECT m.account_id, m.received_at FROM messages AS m WHERE m.id = message_id);
    DROP INDEX message_categories_by_name;
    CREATE INDEX message_categories_by_label ON message_categories (account_id, name_key, received_at, message_id);
    CREATE TRIGGER message_categories_dated AFTER UPDATE OF received_at ON messages
        WHEN new.received_at <> old.received_at
    BEGIN
        UPDATE message_categories SET received_at = new.received_at WHERE message_id = new.id;
    END;
    CREATE TABLE labels (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        account_id TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        name_key   TEXT    NOT NULL,
        shown      INTEGER NOT NULL DEFAULT 1 CHECK (shown IN (0, 1)),
        UNIQUE (account_id, name_key)
    ) STRICT;
    INSERT INTO labels (account_id, name_key) SELECT account_id, name_key FROM categories;
    CREATE TRIGGER categories_numbered AFTER INSERT ON categories BEGIN
        INSERT INTO labels (account_id, name_key) VALUES (new.account_id, new.name_key) ON CONFLICT DO NOTHING;
    END;
    CREATE TRIGGER categories_renamed AFTER UPDATE OF name_key ON categories
        WHEN new.name_key <> old.name_key
    BEGIN
        DELETE FROM labels WHERE account_id = old.account_id AND name_key = new.name_key;
        UPDATE labels SET name_key = new.name_key WHERE account_id = old.account_id AND name_key = old.name_key;
    END;";

/// A label, or a category of an account's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// Its number.
    pub id: LabelId,
    /// Whose it is.
    pub account: AccountId,
    /// Its name.
    pub name: CategoryName,
    /// Whether the folder pane shows it.
    pub shown: bool,
}

impl Store {
    /// The label with this number; `None` when there is none (any more).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn label(&self, id: LabelId) -> Result<Option<Label>, StoreError> {
        self.call(move |connection, path| get(Db::new(connection, path), id))
            .await
    }

    /// Shows labels of `account` in the folder pane (`true`) or hides them there. Those that are gone meanwhile are left out.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`], and the write errors of [`Store::add_account`]. Nothing is changed then.
    pub async fn show_labels(
        &self,
        account: AccountId,
        labels: Vec<(LabelId, bool)>,
    ) -> Result<(), StoreError> {
        self.step(move |db| {
            folders::require_account(db.connection, db.path, account)?;
            for (label, shown) in &labels {
                db.run(
                    "UPDATE labels SET shown = ?3 WHERE id = ?1 AND account_id = ?2",
                    params![label.raw(), account.to_string(), shown],
                )?;
            }
            Ok(())
        })
        .await
    }
}

pub(crate) fn get(db: Db<'_>, id: LabelId) -> Result<Option<Label>, StoreError> {
    let row = db.first(
        "SELECT c.account_id, c.name, l.shown FROM labels AS l JOIN categories AS c \
         ON c.account_id = l.account_id AND c.name_key = l.name_key \
         JOIN accounts AS a ON a.id = l.account_id \
         WHERE l.id = ?1 AND c.wanted = 1 AND a.removal_pending = 0",
        [id.raw()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get(2)?,
            ))
        },
    )?;
    row.map(|(account, name, shown)| {
        Ok(Label {
            id,
            account: account.parse().map_err(|_| db.invalid("accounts", "id"))?,
            name: CategoryName::new(&name).ok_or_else(|| db.invalid("categories", "name"))?,
            shown,
        })
    })
    .transpose()
}

/// As [`Store::label`], for whoever reads its list.
pub(crate) fn require(db: Db<'_>, id: LabelId) -> Result<Label, StoreError> {
    get(db, id)?.ok_or(StoreError::LabelNotFound { id })
}

/// How many unread messages each label of `account` has in its list, by the key of its name. It goes by the unread messages, which are few.
pub(crate) fn unread(db: Db<'_>, account: &str) -> Result<HashMap<String, u32>, StoreError> {
    let counts = db.all(
        "SELECT x.name_key, count(*) FROM folders AS f \
         CROSS JOIN messages AS m ON m.folder_id = f.id AND m.is_read = 0 \
         CROSS JOIN message_categories AS x ON x.message_id = m.id \
         WHERE f.account_id = ?1 AND f.role NOT IN ('deleted_items', 'junk_email') GROUP BY x.name_key",
        [account],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(counts.into_iter().collect())
}

/// The server's list of `account`'s labels was written: the numbers of those that are neither there nor here are forgotten.
pub(crate) fn tidy(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM labels WHERE account_id = ?1 AND NOT EXISTS (SELECT 1 FROM categories AS c \
         WHERE c.account_id = labels.account_id AND c.name_key = labels.name_key)",
        [account],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "labels_tests.rs"]
mod tests;
