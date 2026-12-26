//! A cut whose new series was made and is deleted again, and is asked for once more.
//!
//! The series has the key its change was made with, so that a lost answer can be looked into. Once it was **certainly** deleted again, that name
//! is used up: Google takes no id twice, what Exchange does with the name of a deleted event is said nowhere, and to guests' programs a second
//! invitation under the name of a meeting that was called off can be an old one. So the next try goes out under another key, and nothing else
//! ever does: what may be there is only found by its key.

use my_mail_model::{NewItemKey, Timestamp};
use rusqlite::params;

use super::changes::ItemCall;
use super::outcomes;
use super::rows::ChangeRow;
use super::shown::{self, Touched};
use crate::StoreError;
use crate::db::Db;

/// `taken_back`: what was made under `new_key` is certainly deleted again.
pub(crate) const TAKEN_BACK: &str = "ALTER TABLE item_changes ADD COLUMN taken_back INTEGER NOT NULL DEFAULT 0 CHECK (taken_back IN (0, 1));";

/// Notes that the new series of a cut is certainly deleted again.
pub(super) fn taken_back(db: Db<'_>, change: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE item_changes SET taken_back = 1 WHERE id = ?1",
        [change],
    )?;
    Ok(())
}

/// Gives a cut another key when its new series was taken back: the row of that series and every later change of it follow. `false` when there
/// was nothing to do. What was handed out under the old key stays written, as people may have heard of it.
pub(super) fn under_a_new_key(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    let is_taken_back = db.exists(
        "SELECT 1 FROM item_changes WHERE id = ?1 AND taken_back = 1",
        [change.id],
    )?;
    let ItemCall::Event(call) = &change.call else {
        return Ok(false);
    };
    let key = NewItemKey::random(Timestamp::now());
    let (true, Some(call)) = (is_taken_back, call.cut_under(key)) else {
        return Ok(false);
    };
    let bad = |column| db.invalid("item_changes", column);
    let name = key.as_id().ok_or_else(|| bad("new_key"))?;
    let text = ItemCall::Event(call).to_text().ok_or_else(|| bad("call"))?;
    db.run(
        "UPDATE item_changes SET call = ?2, new_key = ?3, taken_back = 0 WHERE id = ?1",
        params![change.id, text, key.id()],
    )?;
    if let Some(made) = change.makes {
        let mut touched = Touched::default();
        outcomes::rename(db, change, made, change.calendar, &name, &mut touched)?;
        shown::work_out(db, touched)?;
    }
    Ok(true)
}
