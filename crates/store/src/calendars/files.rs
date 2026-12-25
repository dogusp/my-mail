//! The files that go with events: copies my-mail made of what the user chose, beside those of mail being written
//! ([`draft_files`](crate::draft_files)).
//!
//! A copy belongs to the draft it was attached in and to the change it is sent with, for a while to both: what was sent can be taken
//! back, and is a draft again then. What neither needs any more is loose, and goes with [`Store::tidy_event_files`]. That is a step of
//! its own, as a draft that was thrown away can be brought back.

use my_mail_model::{EventCall, EventWish, EventWork};
use rusqlite::params;

use super::changes::ItemCall;
use super::keeps::{EventDraftRow, keep_draft};
use crate::db::Db;
use crate::draft_files::Copied;
use crate::{Store, StoreError};

/// `stored` is the name of the copy. What says how it is called and what it is for is the draft or the change.
pub(crate) const FILES: &str = "
    CREATE TABLE event_files (
        stored    TEXT    NOT NULL PRIMARY KEY CHECK (stored <> ''),
        draft_id  INTEGER REFERENCES event_drafts(id) ON DELETE SET NULL,
        change_id INTEGER REFERENCES item_changes(id) ON DELETE SET NULL
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX event_files_by_draft ON event_files (draft_id) WHERE draft_id IS NOT NULL;
    CREATE INDEX event_files_by_change ON event_files (change_id) WHERE change_id IS NOT NULL;";

/// What a call wishes of an event.
fn wish_of(call: &ItemCall) -> Option<&EventWish> {
    let ItemCall::Event(EventCall { work, .. }) = call else {
        return None;
    };
    match work {
        EventWork::Create { draft, .. } => Some(&draft.says),
        EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => Some(wish),
        EventWork::Answer { .. }
        | EventWork::Delete { .. }
        | EventWork::End { .. }
        | EventWork::Take { .. } => None,
    }
}

/// The copies `call` names are those of the change `id`, and no others. In the caller's transaction.
pub(super) fn go_with(db: Db<'_>, id: i64, call: &ItemCall) -> Result<(), StoreError> {
    db.run(
        "UPDATE event_files SET change_id = NULL WHERE change_id = ?1",
        [id],
    )?;
    let files = wish_of(call).and_then(|wish| wish.files.as_ref());
    for file in files.into_iter().flat_map(|files| &files.add) {
        db.run(
            "UPDATE event_files SET change_id = ?1 WHERE stored = ?2",
            params![id, file.copy],
        )?;
    }
    Ok(())
}

/// The copies a draft has are these, and no others. In the caller's transaction.
pub(super) fn stay_with(db: Db<'_>, draft: i64, files: &[String]) -> Result<(), StoreError> {
    db.run(
        "UPDATE event_files SET draft_id = NULL WHERE draft_id = ?1",
        [draft],
    )?;
    for file in files {
        db.run(
            "UPDATE event_files SET draft_id = ?1 WHERE stored = ?2",
            params![draft, file],
        )?;
    }
    Ok(())
}

/// The copies a draft has, by their names.
pub(super) fn of_draft(db: Db<'_>, draft: i64) -> Result<Vec<String>, StoreError> {
    db.all(
        "SELECT stored FROM event_files WHERE draft_id = ?1 ORDER BY stored",
        [draft],
        |row| row.get(0),
    )
}

/// Forgets the copies nothing needs any more: their names. In the caller's transaction, after which the files go.
fn forget_loose(db: Db<'_>) -> Result<Vec<String>, StoreError> {
    db.all(
        "DELETE FROM event_files WHERE draft_id IS NULL AND change_id IS NULL RETURNING stored",
        [],
        |row| row.get(0),
    )
}

/// The copies something needs, once the others are forgotten. In the caller's transaction; what is on the disk and is not among them goes.
pub(crate) fn needed(db: Db<'_>) -> Result<Vec<String>, StoreError> {
    forget_loose(db)?;
    db.all("SELECT stored FROM event_files", [], |row| row.get(0))
}

impl Copied {
    /// What a [`NewEventFile`](my_mail_model::NewEventFile) calls it by.
    #[must_use]
    pub fn stored(&self) -> &str {
        self.name()
    }
}

impl Store {
    /// Keeps an event that is being written, as [`Store::keep_event_draft`] does, with copies that were made for it since. The draft names
    /// them ([`EventDraftRow::files`]). Both are stored or neither, and copies that were not are gone when this returns.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_event_draft_with(
        &self,
        draft: EventDraftRow,
        copies: Vec<Copied>,
    ) -> Result<i64, StoreError> {
        self.call(move |connection, path| {
            let id = crate::writing::lasting(connection, path, |db| {
                for copy in &copies {
                    db.run(
                        "INSERT INTO event_files (stored) VALUES (?1)",
                        [copy.name()],
                    )?;
                }
                keep_draft(db, &draft)
            })?;
            for mut copy in copies {
                copy.keep();
            }
            Ok(id)
        })
        .await
    }

    /// Removes the copies of files that no draft and no change needs any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn tidy_event_files(&self) -> Result<(), StoreError> {
        let files = self.draft_files();
        self.call(move |connection, path| {
            let gone = crate::writing::lasting(connection, path, forget_loose)?;
            files.remove(&gone);
            Ok(())
        })
        .await
    }
}
