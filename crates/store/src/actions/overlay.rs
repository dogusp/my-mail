//! What the server says of a message, and what the user changed over it.
//!
//! `messages` holds what is **shown**. A message nobody is changing is shown as the server has it.
//! From the first change on, the server's side is kept beside it (its *shadow*), and each changed
//! field has a row in `message_changes`: the value it is to have. At any time
//!
//! > shown = shadow, with the changes over it
//!
//! A page of the sync writes the shadow and leaves what is shown under a change alone, so an older
//! state never flickers back and a newer one of the server is never lost: it is what the message goes back
//! to when the change is refused, and what the next change is measured against.
//!
//! A change ends when the server has the value: it answered, or a page or a question showed it. A
//! change taken back before it was sent is measured against the shadow, found done, and never sent.
//! Between sending and the answer the shadow is **unsure**: the server may or may not have the
//! change, so nothing cancels out, and if the answer never comes (the network went, my-mail
//! stopped) the message is asked for before anything about it is sent again.
//!
//! **Where it is.** A message moved here from A to B is shown in B while the server has it in A. A page of
//! A may say that it left: moved by our own request whose answer was lost, moved by the user's
//! telephone, or deleted. The shadow then has no folder, and the message is asked for. Its row stays
//! meanwhile: nothing the user changed is lost because two pages came in an awkward order.
//!
//! When the server has moved it, a page of B will name it, unless it went on from there before B was
//! read: then no page ever says so. So a message that arrived in B is remembered until a page of B
//! names it, and asked for when a round of B ends without. (So is one an answer placed in B while all of B
//! is being read again.) The first round to end may have begun
//! before the move, so it takes a second one to forget it.

use rusqlite::params;

use super::value::{Delta, Field, Flag, State, Value};
use crate::StoreError;
use crate::db::Db;
use crate::{folders, messages};

/// What tells a message apart on both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    pub(crate) account: String,
    pub(crate) server_id: String,
}

/// The server's side of a message somebody is changing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shadow {
    pub(crate) state: State,
    pub(crate) unsure: bool,
}

/// A change waiting to reach the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) step: i64,
    pub(crate) value: Value,
}

fn names(db: Db<'_>, text: &str) -> Result<Vec<String>, StoreError> {
    serde_json::from_str(text).map_err(|_| db.invalid("message_shadows", "categories"))
}

fn names_column(names: &[String]) -> String {
    // Texts always have a JSON form.
    serde_json::to_string(names).unwrap_or_default()
}

/// Whether message `id` has a shadow: somebody is changing it.
pub(crate) fn is_changing(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    db.exists("SELECT 1 FROM message_shadows WHERE message_id = ?1", [id])
}

pub(crate) fn identity(db: Db<'_>, id: i64) -> Result<Option<Identity>, StoreError> {
    db.first(
        "SELECT account_id, server_id FROM messages WHERE id = ?1",
        [id],
        |row| {
            Ok(Identity {
                account: row.get(0)?,
                server_id: row.get(1)?,
            })
        },
    )
}

/// The categories of message `id` as shown.
pub(crate) fn categories(db: Db<'_>, id: i64) -> Result<Vec<String>, StoreError> {
    db.all(
        "SELECT name FROM message_categories WHERE message_id = ?1 ORDER BY position",
        [id],
        |row| row.get(0),
    )
}

/// Writes the categories of message `id` as shown.
pub(crate) fn write_categories(db: Db<'_>, id: i64, names: &[String]) -> Result<(), StoreError> {
    db.run("DELETE FROM message_categories WHERE message_id = ?1", [id])?;
    for (position, name) in (0_i64..).zip(names) {
        db.run(
            "INSERT INTO message_categories (message_id, position, name, name_key) \
             VALUES (?1, ?2, ?3, ?4)",
            params![id, position, name, name.to_lowercase()],
        )?;
    }
    Ok(())
}

/// Message `id` as shown; `None` when it is gone.
pub(crate) fn shown(db: Db<'_>, id: i64) -> Result<Option<State>, StoreError> {
    let state = db.first(
        "SELECT folder_id, is_read, flag, flag_start, flag_due, classification \
         FROM messages WHERE id = ?1",
        [id],
        |row| {
            Ok(State {
                folder: Some(row.get(0)?),
                read: row.get(1)?,
                flag: Flag {
                    status: row.get(2)?,
                    start: row.get(3)?,
                    due: row.get(4)?,
                },
                focus: row.get(5)?,
                categories: Vec::new(),
            })
        },
    )?;
    let Some(mut state) = state else {
        return Ok(None);
    };
    state.categories = categories(db, id)?;
    Ok(Some(state))
}

pub(crate) fn shadow(db: Db<'_>, id: i64) -> Result<Option<Shadow>, StoreError> {
    let read = db.first(
        "SELECT folder_id, is_read, flag, flag_start, flag_due, classification, categories, unsure \
         FROM message_shadows WHERE message_id = ?1",
        [id],
        |row| {
            Ok((
                State {
                    folder: row.get(0)?,
                    read: row.get(1)?,
                    flag: Flag {
                        status: row.get(2)?,
                        start: row.get(3)?,
                        due: row.get(4)?,
                    },
                    focus: row.get(5)?,
                    categories: Vec::new(),
                },
                row.get::<_, String>(6)?,
                row.get(7)?,
            ))
        },
    )?;
    read.map(|(mut state, text, unsure)| {
        state.categories = names(db, &text)?;
        Ok(Shadow { state, unsure })
    })
    .transpose()
}

/// Writes the shadow of message `id`: a new one is sure, one that is there stays as sure as it was.
pub(crate) fn write_shadow(db: Db<'_>, id: i64, state: &State) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO message_shadows (message_id, folder_id, is_read, flag, flag_start, flag_due, \
         classification, categories) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT (message_id) DO UPDATE SET folder_id = excluded.folder_id, \
         is_read = excluded.is_read, flag = excluded.flag, flag_start = excluded.flag_start, \
         flag_due = excluded.flag_due, classification = excluded.classification, \
         categories = excluded.categories",
        params![
            id,
            state.folder,
            state.read,
            state.flag.status,
            state.flag.start,
            state.flag.due,
            state.focus,
            names_column(&state.categories)
        ],
    )?;
    Ok(())
}

/// The changes of message `id`, by field.
pub(crate) fn changes(db: Db<'_>, id: i64) -> Result<Vec<Change>, StoreError> {
    let rows = db.all(
        "SELECT step_id, value FROM message_changes WHERE message_id = ?1 ORDER BY field",
        [id],
        |row| Ok((row.get(0)?, row.get::<_, String>(1)?)),
    )?;
    rows.into_iter()
        .map(|(step, value)| {
            Ok(Change {
                step,
                value: Value::read(db, "message_changes", "value", &value)?,
            })
        })
        .collect()
}

/// `state` with `changes` over it.
pub(crate) fn over(mut state: State, changes: &[Change]) -> State {
    for change in changes {
        state.set(&change.value);
    }
    state
}

/// Shows message `id`, shown as `now` until here, as `then`. Only what differs is written: the
/// indexes of the list hold most of these columns, and a whole mailbox is changed at once.
pub(crate) fn show(db: Db<'_>, id: i64, now: &State, then: &State) -> Result<(), StoreError> {
    if now.read != then.read {
        db.run(
            "UPDATE messages SET is_read = ?2 WHERE id = ?1",
            params![id, then.read],
        )?;
    }
    if now.flag != then.flag {
        db.run(
            "UPDATE messages SET flag = ?2, flag_start = ?3, flag_due = ?4 WHERE id = ?1",
            params![id, then.flag.status, then.flag.start, then.flag.due],
        )?;
    }
    if now.focus != then.focus {
        db.run(
            "UPDATE messages SET classification = ?2 WHERE id = ?1",
            params![id, then.focus],
        )?;
    }
    if now.categories != then.categories {
        write_categories(db, id, &then.categories)?;
    }
    if let Some(folder) = then.folder.filter(|_| now.folder != then.folder) {
        db.run(
            "UPDATE messages SET folder_id = ?2 WHERE id = ?1",
            [id, folder],
        )?;
        if shows_recipients(db, now.folder)? != shows_recipients(db, Some(folder))? {
            messages::write_correspondent(db, id)?;
        }
    }
    Ok(())
}

/// Whether `folder` is there still.
pub(crate) fn is_folder(db: Db<'_>, folder: Option<i64>) -> Result<bool, StoreError> {
    db.exists("SELECT 1 FROM folders WHERE id = ?1", [folder])
}

/// Whether the list of `folder` names whom its messages went to.
pub(crate) fn shows_recipients(db: Db<'_>, folder: Option<i64>) -> Result<bool, StoreError> {
    let role = db.first("SELECT role FROM folders WHERE id = ?1", [folder], |row| {
        row.get::<_, String>(0)
    })?;
    Ok(role.is_some_and(|role| folders::shows_recipients(&role)))
}

/// Notes in step `step` what it did to message `id`.
pub(crate) fn note(
    db: Db<'_>,
    step: i64,
    id: i64,
    was: &Value,
    became: &Value,
) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO step_changes (step_id, message_id, field, account_id, server_id, was, became) \
         SELECT ?1, id, ?3, account_id, server_id, ?4, ?5 FROM messages WHERE id = ?2 \
         ON CONFLICT (step_id, message_id, field) DO UPDATE SET became = excluded.became",
        params![
            step,
            id,
            became.field().column(),
            was.write(),
            became.write()
        ],
    )?;
    Ok(())
}

/// Changes one field of message `id` for step `step`: shown at once, noted for Undo, and waiting for
/// the server. Answers whether it changed anything; a message that is gone changes nothing.
pub(crate) fn change(db: Db<'_>, id: i64, value: &Value, step: i64) -> Result<bool, StoreError> {
    let Some(now) = shown(db, id)? else {
        return Ok(false);
    };
    let field = value.field();
    if now.has(value) {
        return Ok(false);
    }
    let (was, value) = match value {
        Value::Categories(delta) => (
            Value::Categories(Delta::default()),
            Value::Categories(delta.against(&now.categories)),
        ),
        value => (now.get(field), value.clone()),
    };
    note(db, step, id, &was, &value)?;
    if !is_changing(db, id)? {
        write_shadow(db, id, &now)?;
    }
    let waiting = match (&value, change_of(db, id, field)?) {
        (
            Value::Categories(later),
            Some(Change {
                value: Value::Categories(first),
                ..
            }),
        ) => Value::Categories(first.then(later)),
        _ => value.clone(),
    };
    db.run(
        "INSERT INTO message_changes (message_id, field, step_id, value) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (message_id, field) DO UPDATE SET step_id = excluded.step_id, \
         value = excluded.value",
        params![id, field.column(), step, waiting.write()],
    )?;
    // The user's newest word deserves its own tries.
    db.run(
        "UPDATE message_shadows SET tries = 0, retry_at = NULL WHERE message_id = ?1",
        [id],
    )?;
    let mut then = now.clone();
    then.set(&value);
    show(db, id, &now, &then)?;
    settle(db, id)?;
    Ok(true)
}

fn change_of(db: Db<'_>, id: i64, field: Field) -> Result<Option<Change>, StoreError> {
    let row = db.first(
        "SELECT step_id, value FROM message_changes WHERE message_id = ?1 AND field = ?2",
        params![id, field.column()],
        |row| Ok((row.get(0)?, row.get::<_, String>(1)?)),
    )?;
    row.map(|(step, value)| {
        Ok(Change {
            step,
            value: Value::read(db, "message_changes", "value", &value)?,
        })
    })
    .transpose()
}

pub(crate) fn drop_change(db: Db<'_>, id: i64, field: Field) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM message_changes WHERE message_id = ?1 AND field = ?2",
        params![id, field.column()],
    )?;
    Ok(())
}

/// Forgets the changes the server has already, and the shadow with the last one. While the shadow is
/// unsure nothing is: what the server has is not known.
pub(crate) fn settle(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    let Some(shadow) = shadow(db, id)? else {
        return Ok(());
    };
    if shadow.unsure {
        return Ok(());
    }
    let mut left = false;
    for change in changes(db, id)? {
        if shadow.state.has(&change.value) {
            drop_change(db, id, change.value.field())?;
        } else {
            left = true;
        }
    }
    if left {
        return Ok(());
    }
    if shadow.state.folder.is_some() {
        db.run("DELETE FROM message_shadows WHERE message_id = ?1", [id])?;
    } else {
        // It is in a folder that is not known here: reading that folder brings it back.
        messages::delete(db, id)?;
    }
    Ok(())
}

/// The server's word on a message that is stored: from now on it has `state`. Answers how it is
/// shown now. Without changes that is the same.
pub(crate) fn heard(db: Db<'_>, id: i64, state: &State) -> Result<State, StoreError> {
    if !is_changing(db, id)? {
        return Ok(state.clone());
    }
    write_shadow(db, id, state)?;
    Ok(over(state.clone(), &changes(db, id)?))
}

/// The server says that message `id` left the folder it had it in. Answers `false` when nobody is
/// changing the message: its row can go.
pub(crate) fn left_its_folder(db: Db<'_>, id: i64) -> Result<bool, StoreError> {
    let changing = db.run(
        "UPDATE message_shadows SET folder_id = NULL, unsure = 1 WHERE message_id = ?1",
        [id],
    )?;
    Ok(changing > 0)
}

/// The server moved message `id` into `folder` because it was asked to; no page of it says so yet.
pub(crate) fn arrived(db: Db<'_>, id: i64, folder: i64) -> Result<(), StoreError> {
    db.run(
        "INSERT INTO message_arrivals (message_id, folder_id) VALUES (?1, ?2) \
         ON CONFLICT (message_id) DO UPDATE SET folder_id = excluded.folder_id, rounds = 0",
        [id, folder],
    )?;
    Ok(())
}

/// Which folder a page has yet to name message `id` in.
pub(crate) fn arriving(db: Db<'_>, id: i64) -> Result<Option<(i64, i64)>, StoreError> {
    db.first(
        "SELECT folder_id, rounds FROM message_arrivals WHERE message_id = ?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// An answer, not a page, put message `id` in `folder`, where it was not known to be before
/// (`had`), or no page has said so yet (`arriving`, from before the answer was written).
pub(crate) fn answered(
    db: Db<'_>,
    id: i64,
    folder: i64,
    had: Option<i64>,
    arriving: Option<(i64, i64)>,
) -> Result<(), StoreError> {
    match arriving {
        Some((into, rounds)) if into == folder => {
            arrived(db, id, folder)?;
            db.run(
                "UPDATE message_arrivals SET rounds = ?2 WHERE message_id = ?1",
                [id, rounds],
            )?;
            Ok(())
        }
        _ if had != Some(folder) => arrived(db, id, folder),
        _ => Ok(()),
    }
}

/// The server itself said where message `id` is.
pub(crate) fn placed(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    db.run("DELETE FROM message_arrivals WHERE message_id = ?1", [id])?;
    Ok(())
}

/// A round of `folder` ended: what should have arrived in it and was not named is asked for.
/// After two of them the answer is the last word.
pub(crate) fn round_ended(db: Db<'_>, folder: i64) -> Result<(), StoreError> {
    let unnamed = db.all(
        "UPDATE message_arrivals SET rounds = rounds + 1 WHERE folder_id = ?1 RETURNING message_id",
        [folder],
        |row| row.get::<_, i64>(0),
    )?;
    db.run(
        "DELETE FROM message_arrivals WHERE folder_id = ?1 AND rounds >= 2",
        [folder],
    )?;
    for id in unnamed {
        if !is_changing(db, id)?
            && let Some(state) = shown(db, id)?
        {
            write_shadow(db, id, &state)?;
        }
        db.run(
            "UPDATE message_shadows SET unsure = 1 WHERE message_id = ?1",
            [id],
        )?;
    }
    Ok(())
}

/// Whether the server has message `id` (a row of `messages`) in `folder`, as far as is known.
pub(crate) const SERVER_FOLDER: &str = "CASE WHEN EXISTS (SELECT 1 FROM message_shadows AS s \
     WHERE s.message_id = m.id) THEN (SELECT s.folder_id FROM message_shadows AS s \
     WHERE s.message_id = m.id) ELSE m.folder_id END";

/// Our id of the message `server_id` of `account`, wherever it is.
pub(crate) fn find(db: Db<'_>, account: &str, server_id: &str) -> Result<Option<i64>, StoreError> {
    db.first(
        "SELECT id FROM messages WHERE account_id = ?1 AND server_id = ?2",
        [account, server_id],
        |row| row.get(0),
    )
}
