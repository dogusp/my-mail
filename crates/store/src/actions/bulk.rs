//! One value for many messages at once: what [`overlay::change`] does to each of them, done by a few
//! statements over all. A whole folder is archived in one transaction, and the store answers nobody
//! else meanwhile.
//!
//! Two kinds of messages go this way, which are nearly all of them: those nobody is changing, and
//! those whose only change is taken back before it was sent. What is left (sent and unanswered, several
//! changes, snoozed) goes through [`overlay::change`] one by one; a property test holds both ways
//! against each other.

use my_mail_model::Places;
use rusqlite::params;

use super::labels::{Showing, Shown};
use super::overlay;
use super::value::{Field, Flag, Value};
use crate::StoreError;
use crate::db::Db;

/// What became of the messages given.
#[derive(Debug, Default)]
pub(crate) struct Changed {
    /// These have the value now, and had another.
    pub(crate) changed: Vec<i64>,
    /// These are to be changed one by one.
    pub(crate) rest: Vec<i64>,
}

fn number(value: Option<i64>) -> String {
    value.map_or_else(|| "NULL".to_owned(), |value| value.to_string())
}

/// What a value does to a row, in SQL. `{row}` stands for the row's name in the statement.
struct Columns {
    /// The columns with what they are to hold.
    set: Vec<(&'static str, String)>,
    /// The condition that a row has it already.
    is_so: String,
    /// The condition that its way back is one of its own ([`State::way_back`](super::value::State::way_back)).
    is_apart: String,
}

/// Moving into `folder`, or back into exactly `places`. In a mailbox that has labels that changes the places of a message, and the folder that
/// shows it follows.
fn move_into(db: Db<'_>, folder: i64, places: Option<u8>) -> Result<Columns, StoreError> {
    let in_folder = format!("{{row}}.folder_id IS {folder}");
    let account: Option<String> = db.first(
        "SELECT account_id FROM folders WHERE id = ?1",
        [folder],
        |row| row.get(0),
    )?;
    let shown = account
        .map(|account| Shown::of(db, &account))
        .transpose()?
        .and_then(|shown| Some((shown, shown.by(folder)?)));
    let Some((shown, Showing(place))) = shown else {
        return Ok(Columns {
            set: vec![("folder_id", folder.to_string())],
            is_so: in_folder,
            is_apart: "0".to_owned(),
        });
    };
    let exactly = places.and_then(Places::from_bits);
    let (on, off) = exactly.map_or_else(|| Places::of_move(place), Places::of_return);
    let lost = (0..=u8::MAX).map_while(Places::from_bits);
    let lost = lost.filter(|places| places.are_lost_by(places.without(off).with(on)));
    let lost: Vec<_> = lost.map(|places| places.bits().to_string()).collect();
    let moved = format!("(({{row}}.places & ~{}) | {})", off.bits(), on.bits());
    Ok(Columns {
        set: vec![
            (
                "folder_id",
                format!(
                    "CASE WHEN {{row}}.places IS NULL THEN {folder} ELSE {} END",
                    shown.sql(&moved, folder)
                ),
            ),
            ("places", moved.clone()),
        ],
        is_so: format!(
            "CASE WHEN {{row}}.places IS NULL THEN {in_folder} ELSE {{row}}.places = {moved} END"
        ),
        is_apart: format!("coalesce({{row}}.places IN ({}), 0)", lost.join(", ")),
    })
}

/// What `value` does; `None` for what is not one value for all.
fn columns(db: Db<'_>, value: &Value) -> Result<Option<Columns>, StoreError> {
    let set = match value {
        Value::Read(read) => vec![("is_read", i64::from(*read).to_string())],
        Value::Flag(flag) => vec![
            ("flag", flag.status.to_string()),
            ("flag_start", number(flag.start)),
            ("flag_due", number(flag.due)),
        ],
        Value::Focus(focus) => vec![("classification", focus.to_string())],
        Value::Place {
            folder: Some(folder),
            places,
        } => return move_into(db, *folder, *places).map(Some),
        Value::Place { folder: None, .. }
        | Value::Categories(_)
        | Value::Snooze { .. }
        | Value::Gone => return Ok(None),
    };
    let is_so = set
        .iter()
        .map(|(name, value)| format!("{{row}}.{name} IS {value}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(Some(Columns {
        set,
        is_so,
        is_apart: "0".to_owned(),
    }))
}

/// The condition that the row `alias` has `columns`.
fn has(alias: &str, columns: &Columns) -> String {
    columns.is_so.replace("{row}", alias)
}

/// The condition that the row `alias` is shown with `value`, one of [`values`].
fn is_shown_with(db: Db<'_>, alias: &str, value: &Value) -> Result<String, StoreError> {
    if let Value::Place {
        folder: Some(folder),
        ..
    } = value
    {
        return Ok(format!("{alias}.folder_id IS {folder}"));
    }
    Ok(columns(db, value)?.map_or_else(|| "0".to_owned(), |columns| has(alias, &columns)))
}

/// Puts `ids` into the temporary table `bulk`, which this connection keeps.
fn fill(db: Db<'_>, ids: &[i64]) -> Result<(), StoreError> {
    db.connection
        .execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS bulk (id INTEGER PRIMARY KEY) STRICT; \
             DELETE FROM bulk;",
        )
        .map_err(|error| StoreError::from_sqlite(db.path, error))?;
    for id in ids {
        db.run("INSERT OR IGNORE INTO bulk (id) VALUES (?1)", [id])?;
    }
    Ok(())
}

/// Those of `ids` that are shown with `value`.
pub(crate) fn having(db: Db<'_>, ids: &[i64], value: &Value) -> Result<Vec<i64>, StoreError> {
    let Some(columns) = columns(db, value)? else {
        return Ok(Vec::new());
    };
    fill(db, ids)?;
    db.all(
        &format!(
            "SELECT m.id FROM bulk AS b JOIN messages AS m ON m.id = b.id WHERE {} ORDER BY m.id",
            has("m", &columns)
        ),
        [],
        |row| row.get(0),
    )
}

/// The different values `field` has among the messages in `bulk`.
fn values(db: Db<'_>, field: Field) -> Result<Vec<Value>, StoreError> {
    let columns = match field {
        Field::Read => "is_read, 0, 0",
        Field::Flag => "flag, flag_start, flag_due",
        Field::Focus => "classification, 0, 0",
        _ => "folder_id, 0, 0",
    };
    let rows = db.all(
        &format!("SELECT DISTINCT {columns} FROM messages WHERE id IN (SELECT id FROM bulk)"),
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(rows
        .into_iter()
        .map(|(first, start, due)| match field {
            Field::Read => Value::Read(first != 0),
            Field::Flag => Value::Flag(Flag {
                status: first,
                start,
                due,
            }),
            Field::Focus => Value::Focus(first),
            _ => Value::place(first),
        })
        .collect())
}

/// Gives the messages `ids` `value`, for step `step`.
pub(crate) fn change(
    db: Db<'_>,
    ids: &[i64],
    value: &Value,
    step: i64,
) -> Result<Changed, StoreError> {
    let Some(columns) = columns(db, value)? else {
        return Ok(Changed {
            changed: Vec::new(),
            rest: ids.to_vec(),
        });
    };
    fill(db, ids)?;
    let rest = keep_simple(db, value.field(), &columns)?;
    let changed = db.all("SELECT id FROM bulk ORDER BY id", [], |row| row.get(0))?;
    if !changed.is_empty() {
        write(db, value, &columns, &changed, step)?;
    }
    Ok(Changed { changed, rest })
}

/// Leaves in `bulk` only what can be given `columns` together, and answers what has to be done one by
/// one. What has them already is in neither.
fn keep_simple(db: Db<'_>, field: Field, columns: &Columns) -> Result<Vec<i64>, StoreError> {
    db.run(
        &format!(
            "DELETE FROM bulk WHERE NOT EXISTS (SELECT 1 FROM messages AS m WHERE m.id = bulk.id) \
             OR EXISTS (SELECT 1 FROM messages AS m WHERE m.id = bulk.id AND {})",
            has("m", columns)
        ),
        [],
    )?;
    // Taken back before it was sent: the server has the value, and nothing else is on its way.
    let settled = format!(
        "s.unsure = 0 AND s.folder_id IS NOT NULL AND {} \
         AND NOT EXISTS (SELECT 1 FROM message_changes AS c \
                         WHERE c.message_id = s.message_id AND c.field <> {})",
        has("s", columns),
        field.column()
    );
    let snoozed = if field == Field::Place {
        "OR EXISTS (SELECT 1 FROM messages AS m JOIN snoozes AS z ON z.account_id = m.account_id \
         AND z.server_id = m.server_id WHERE m.id = bulk.id)"
    } else {
        ""
    };
    let mut rest = db.all(
        &format!(
            "DELETE FROM bulk WHERE EXISTS (SELECT 1 FROM message_shadows AS s \
             WHERE s.message_id = bulk.id AND NOT ({settled})) {snoozed} \
             OR EXISTS (SELECT 1 FROM messages AS m WHERE m.id = bulk.id AND {}) RETURNING id",
            columns.is_apart.replace("{row}", "m")
        ),
        [],
        |row| row.get::<_, i64>(0),
    )?;
    rest.sort_unstable();
    Ok(rest)
}

/// Gives all of `bulk`, which is `changed`, `value`.
fn write(
    db: Db<'_>,
    value: &Value,
    columns: &Columns,
    changed: &[i64],
    step: i64,
) -> Result<(), StoreError> {
    let field = value.field();
    let became = value.write();
    let before = values(db, field)?;
    for was in &before {
        let shown_so = is_shown_with(db, "m", was)?;
        db.run(
            &format!(
                "INSERT INTO step_changes \
                 (step_id, message_id, field, account_id, server_id, was, became) \
                 SELECT ?1, m.id, ?2, m.account_id, m.server_id, ?3, ?4 \
                 FROM bulk AS b JOIN messages AS m ON m.id = b.id WHERE {shown_so} \
                 ON CONFLICT (step_id, message_id, field) DO UPDATE SET became = excluded.became"
            ),
            params![step, field.column(), was.write(), became],
        )?;
    }
    db.run(
        "CREATE TEMP TABLE IF NOT EXISTS taken_back (id INTEGER PRIMARY KEY) STRICT",
        [],
    )?;
    db.run("DELETE FROM taken_back", [])?;
    db.run(
        "INSERT INTO taken_back SELECT b.id FROM bulk AS b \
         JOIN message_shadows AS s ON s.message_id = b.id",
        [],
    )?;
    let assign: Vec<String> = columns
        .set
        .iter()
        .map(|(name, value)| format!("{name} = {}", value.replace("{row}", "messages")))
        .collect();
    if field == Field::Place {
        // They have the value for the server, and are where it has them: the places can be others than a move there would leave.
        db.run(
            "UPDATE messages SET (folder_id, places) = (SELECT s.folder_id, s.places FROM message_shadows AS s \
               WHERE s.message_id = messages.id) WHERE id IN (SELECT id FROM taken_back)",
            [],
        )?;
    }
    // The shadow takes its changes with it.
    db.run(
        "DELETE FROM message_shadows WHERE message_id IN (SELECT id FROM taken_back)",
        [],
    )?;
    db.run(
        "INSERT INTO message_shadows (message_id, folder_id, is_read, flag, flag_start, flag_due, \
         classification, categories, places) \
         SELECT m.id, m.folder_id, m.is_read, m.flag, m.flag_start, m.flag_due, m.classification, \
         (SELECT json_group_array(x.name ORDER BY x.position) FROM message_categories AS x \
          WHERE x.message_id = m.id), m.places \
         FROM bulk AS b JOIN messages AS m ON m.id = b.id \
         WHERE b.id NOT IN (SELECT id FROM taken_back)",
        [],
    )?;
    db.run(
        "INSERT INTO message_changes (message_id, field, step_id, value) \
         SELECT id, ?1, ?2, ?3 FROM bulk WHERE id NOT IN (SELECT id FROM taken_back)",
        params![field.column(), step, became],
    )?;
    let others = if field == Field::Place {
        "AND id NOT IN (SELECT id FROM taken_back)"
    } else {
        ""
    };
    db.run(
        &format!(
            "UPDATE messages SET {} WHERE id IN (SELECT id FROM bulk) {others}",
            assign.join(", ")
        ),
        [],
    )?;
    let mut folders = before;
    if field == Field::Place {
        // Where there are labels, a move leads to more than one folder.
        folders.extend(values(db, field)?);
    }
    if are_of_both_kinds(db, &folders)? {
        for &id in changed {
            crate::messages::write_correspondent(db, id)?;
        }
    }
    Ok(())
}

/// Whether of these folders, where messages were and where they are now, some list senders and others recipients.
fn are_of_both_kinds(db: Db<'_>, folders: &[Value]) -> Result<bool, StoreError> {
    let mut first = None;
    for value in folders {
        if let Value::Place { folder, .. } = value {
            let recipients = overlay::shows_recipients(db, *folder)?;
            if *first.get_or_insert(recipients) != recipients {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{Classification, FolderRole, Timestamp};
    use proptest::prelude::*;
    use rusqlite::Connection;

    use super::*;
    use crate::testing::{add_account, add_folders, path, remote_folder, remote_message};

    /// Everything the two ways write, row by row (without the account's random id).
    fn dump(connection: &Connection) -> Vec<String> {
        [
            "SELECT id, folder_id, places, is_read, flag, flag_start, flag_due, classification, \
             correspondent_key FROM messages ORDER BY id",
            "SELECT message_id, folder_id, is_read, flag, flag_start, flag_due, classification, \
             categories, places, unsure, tries, retry_at FROM message_shadows ORDER BY message_id",
            "SELECT * FROM message_changes ORDER BY message_id, field",
            "SELECT step_id, message_id, field, server_id, was, became FROM step_changes \
             ORDER BY step_id, message_id, field",
        ]
        .into_iter()
        .flat_map(|sql| {
            let mut statement = connection.prepare(sql).unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| {
                    (0..columns)
                        .map(|index| Ok(format!("{:?}", row.get_ref(index)?)))
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
                .unwrap()
                .map(|row| format!("{sql:.30} {}", row.unwrap().join(" ")))
                .collect::<Vec<_>>()
        })
        .collect()
    }

    /// Six messages in two folders and in Sent Items, one with categories. With `labels` they have places, and one is in two of them.
    fn mailbox(labels: bool) -> (Connection, Vec<i64>, Vec<i64>) {
        let mut connection = crate::testing::database();
        let account = add_account(&mut connection, 1).id;
        let folders = add_folders(
            &mut connection,
            account,
            vec![
                remote_folder("inbox", FolderRole::Inbox),
                remote_folder(
                    "work",
                    if labels {
                        FolderRole::Archive
                    } else {
                        FolderRole::Regular
                    },
                ),
                remote_folder("sent", FolderRole::SentItems),
            ],
        );
        let mut ids = Vec::new();
        for number in 0..6_u8 {
            let folder = folders[usize::from(number % 3)];
            let mut message = remote_message(&format!("m{number}"), i64::from(number));
            message.read = number % 2 == 0;
            if number == 1 {
                message.categories = vec!["Red \"one\"".into(), "Blue".into()]
                    .into_iter()
                    .filter_map(|name: String| my_mail_model::CategoryName::new(&name))
                    .collect();
            }
            let page = crate::messages::MessagePage {
                changes: vec![crate::messages::MessageChange::Upsert(message)],
                cursor: my_mail_model::DeltaCursor::Done("m".parse().unwrap()),
            };
            let applied = crate::messages::apply(
                &mut connection,
                path(),
                folder,
                page,
                Timestamp::from_unix_millis(0),
            )
            .unwrap();
            ids.extend(applied.added.iter().map(|id| id.raw()));
        }
        assert_eq!(ids.len(), 6);
        if labels {
            // In the inbox, in none and in Sent, as their folders say; the fourth was sent to oneself.
            for (id, places) in ids.iter().zip([1, 0, 2, 3, 0, 2]) {
                connection
                    .execute(
                        "UPDATE messages SET places = ?2 WHERE id = ?1",
                        [*id, places],
                    )
                    .unwrap();
            }
        }
        (connection, ids, folders.iter().map(|id| id.raw()).collect())
    }

    fn value(what: u8, folders: &[i64]) -> Value {
        let flag = |status, due| {
            Value::Flag(Flag {
                status,
                start: due,
                due,
            })
        };
        match what % 11 {
            0 => Value::Read(true),
            1 => Value::Read(false),
            2 => flag(1, None),
            3 => flag(1, Some(20_000)),
            4 => flag(0, None),
            5 => Value::focus(Classification::Other),
            6 => Value::focus(Classification::Focused),
            n => Value::place(folders[usize::from(n) % 3]),
        }
    }

    proptest! {
        /// Together or one by one, the same comes of it; also over messages that are on their way.
        #[test]
        fn many_at_once_are_changed_as_one_by_one(
            labels in any::<bool>(),
            events in proptest::collection::vec(
                (any::<u8>(), 1_u8..64, proptest::option::weighted(0.2, 0_usize..6)), 1..12,
            )
        ) {
            let (one, ids, folders) = mailbox(labels);
            let (many, ..) = mailbox(labels);
            for (step, (what, chosen, unsure)) in (1_i64..).zip(events) {
                let value = value(what, &folders);
                let chosen: Vec<i64> = ids.iter().enumerate()
                    .filter(|(index, _)| chosen & (1 << index) != 0).map(|(_, id)| *id).collect();
                for connection in [&one, &many] {
                    connection.execute("INSERT INTO action_steps (kind) VALUES ('x')", []).unwrap();
                    if let Some(index) = unsure {
                        connection.execute(
                            "UPDATE message_shadows SET unsure = 1 - unsure WHERE message_id = ?1",
                            [ids[index]],
                        ).unwrap();
                    }
                }
                let db = Db::new(&one, path());
                let mut singly = Vec::new();
                for &id in &chosen {
                    if overlay::change(db, id, &value, step).unwrap() {
                        singly.push(id);
                    }
                }
                let db = Db::new(&many, path());
                let mut together = change(db, &chosen, &value, step).unwrap();
                for &id in &together.rest {
                    if overlay::change(db, id, &value, step).unwrap() {
                        together.changed.push(id);
                    }
                }
                together.changed.sort_unstable();
                prop_assert_eq!(singly, together.changed);
                for (singly, together) in dump(&one).into_iter().zip(dump(&many)) {
                    prop_assert_eq!(singly, together);
                }
                prop_assert_eq!(dump(&one).len(), dump(&many).len());
            }
        }
    }

    #[test]
    fn what_has_no_one_value_is_left_for_one_by_one() {
        let (connection, ids, _) = mailbox(false);
        let db = Db::new(&connection, path());
        let nowhere = Value::Place {
            folder: None,
            places: None,
        };
        let done = change(db, &ids, &nowhere, 1).unwrap();
        assert_eq!(done.changed, [0; 0]);
        assert_eq!(done.rest, ids);
        assert_eq!(having(db, &ids, &nowhere).unwrap(), [0; 0]);
        let gone = change(db, &[999], &Value::Read(true), 1).unwrap();
        assert!(gone.changed.is_empty() && gone.rest.is_empty());
    }
}
