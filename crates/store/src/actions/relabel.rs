//! The user's labels, where the categories of an account are labels (Gmail): there a label is one thing, and the messages only point at it.
//!
//! So one that gets another name has it on every message at once, and one that is deleted is off all of them, and the server says neither of
//! any message. At Outlook a category on a message is only a name, which stays whatever becomes of the list.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use my_mail_model::{AccountId, MessageId, Tags};
use rusqlite::params;

use super::organise::RemoteCategory;
use super::overlay;
use super::value::{Delta, Field, Value};
use crate::StoreError;
use crate::db::Db;
use crate::providers;

/// What became of labels.
#[derive(Debug, Default, PartialEq, Eq)]
struct News {
    /// Labels by the key they had, with the name they have now.
    renamed: BTreeMap<String, String>,
    /// The keys of labels that are no more.
    gone: BTreeSet<String>,
    /// The keys under which there is a label still, or again, and it is another one than before: which messages have it nobody can say.
    unclear: BTreeSet<String>,
}

impl News {
    fn is_empty(&self) -> bool {
        self.renamed.is_empty() && self.gone.is_empty() && self.unclear.is_empty()
    }

    /// `names` as they are now, each once; `None` when they are the same.
    fn of(&self, names: &[String]) -> Option<Vec<String>> {
        let mut seen = HashSet::new();
        let now: Vec<String> = names
            .iter()
            .filter(|name| !self.gone.contains(&name.to_lowercase()))
            .map(|name| {
                self.renamed
                    .get(&name.to_lowercase())
                    .unwrap_or(name)
                    .clone()
            })
            .filter(|name| seen.insert(name.to_lowercase()))
            .collect();
        (now != names).then_some(now)
    }
}

/// Whether the categories of `account` are labels.
pub(crate) fn has_labels(db: Db<'_>, account: &str) -> Result<bool, StoreError> {
    let id: AccountId = account.parse().map_err(|_| db.invalid("accounts", "id"))?;
    Ok(providers::capabilities(db, id)?.tags == Tags::Labels)
}

/// The names in `value`, which a step gave or took, as they are now. What is gone stays in it: it is what the user said.
fn said(value: &Value, news: &News) -> Option<Value> {
    let Value::Categories(delta) = value else {
        return None;
    };
    let only_names = News {
        renamed: news.renamed.clone(),
        ..News::default()
    };
    let (add, remove) = (only_names.of(&delta.add), only_names.of(&delta.remove));
    (add.is_some() || remove.is_some()).then(|| {
        Value::Categories(Delta {
            add: add.unwrap_or_else(|| delta.add.clone()),
            remove: remove.unwrap_or_else(|| delta.remove.clone()),
        })
    })
}

/// Renames what the user said of categories: what waits, and what Undo goes by.
fn rename_said(db: Db<'_>, account: &str, news: &News) -> Result<(), StoreError> {
    if news.renamed.is_empty() {
        return Ok(());
    }
    let field = Field::Categories.column();
    for (id, value) in db.all(
        "SELECT c.message_id, c.value FROM message_changes AS c JOIN messages AS m ON m.id = c.message_id \
         WHERE m.account_id = ?1 AND c.field = ?2",
        params![account, field],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )? {
        if let Some(now) = said(&Value::read(db, "message_changes", "value", &value)?, news) {
            db.run(
                "UPDATE message_changes SET value = ?3 WHERE message_id = ?1 AND field = ?2",
                params![id, field, now.write()],
            )?;
        }
    }
    for value in db.all(
        "SELECT DISTINCT became FROM step_changes WHERE account_id = ?1 AND field = ?2",
        params![account, field],
        |row| row.get::<_, String>(0),
    )? {
        if let Some(now) = said(&Value::read(db, "step_changes", "became", &value)?, news) {
            db.run(
                "UPDATE step_changes SET became = ?4 WHERE account_id = ?1 AND field = ?2 AND became = ?3",
                params![account, field, value, now.write()],
            )?;
        }
    }
    Ok(())
}

/// The messages of `account` with a category of `keys`, as shown or as the server has them.
fn having(
    db: Db<'_>,
    account: &str,
    keys: &BTreeSet<&String>,
) -> Result<BTreeSet<i64>, StoreError> {
    let mut found = BTreeSet::new();
    for key in keys {
        found.extend(db.all(
            "SELECT m.id FROM message_categories AS c JOIN messages AS m ON m.id = c.message_id \
             WHERE c.name_key = ?1 AND m.account_id = ?2",
            [key.as_str(), account],
            |row| row.get::<_, i64>(0),
        )?);
    }
    // Where the user changes something, what the server has can be another thing than what is shown.
    for id in db.all(
        "SELECT s.message_id FROM message_shadows AS s JOIN messages AS m ON m.id = s.message_id \
         WHERE m.account_id = ?1 AND s.categories <> '[]'",
        [account],
        |row| row.get::<_, i64>(0),
    )? {
        let has_one = overlay::shadow(db, id)?.is_some_and(|shadow| {
            let names = shadow.state.categories;
            names.iter().any(|name| keys.contains(&name.to_lowercase()))
        });
        if has_one {
            found.insert(id);
        }
    }
    Ok(found)
}

/// Does on the messages of `account` what became of its labels.
fn carry_out(db: Db<'_>, account: &str, news: &News) -> Result<Vec<MessageId>, StoreError> {
    // Before the others: one that gets the name of these today is none of them.
    for id in having(db, account, &news.unclear.iter().collect())? {
        overlay::doubt(db, id)?;
    }
    rename_said(db, account, news)?;
    let keys = news.renamed.keys().chain(&news.gone).collect();
    let mut changed = Vec::new();
    for id in having(db, account, &keys)? {
        let (Some(mut server), Some(before)) =
            (overlay::at_server(db, id)?, overlay::shown(db, id)?)
        else {
            continue;
        };
        if let Some(now) = news.of(&server.categories) {
            server.categories = now;
        }
        let then = overlay::heard(db, id, &server)?;
        overlay::show(db, id, &before, &then)?;
        overlay::settle(db, id)?;
        changed.extend(MessageId::from_raw(id));
    }
    Ok(changed)
}

/// `list` is every label `account` has now: what was renamed is so on the messages, and what is gone comes off them. Before the list is
/// written. Answers which messages changed.
pub(crate) fn heard(
    db: Db<'_>,
    account: &str,
    list: &[RemoteCategory],
) -> Result<Vec<MessageId>, StoreError> {
    if !has_labels(db, account)? {
        return Ok(Vec::new());
    }
    let now: HashMap<&str, &RemoteCategory> = list
        .iter()
        .map(|label| (label.server_id.as_str(), label))
        .collect();
    let taken: HashSet<String> = list.iter().map(|label| label.name.key()).collect();
    let known = db.all(
        "SELECT name_key, name, server_id FROM categories WHERE account_id = ?1 AND server_id IS NOT NULL",
        [account],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        },
    )?;
    let mut news = News::default();
    for (key, name, id) in known {
        match now.get(id.as_str()) {
            Some(label) if label.name.as_str() == name => {}
            // Written in another way, it is the same name.
            Some(label) if label.name.key() == key || !taken.contains(&key) => {
                news.renamed.insert(key, label.name.as_str().to_owned());
            }
            None if !taken.contains(&key) => {
                news.gone.insert(key);
            }
            _ => {
                news.unclear.insert(key);
            }
        }
    }
    for (key, name) in &news.renamed {
        follow(db, account, key, name)?;
    }
    if news.is_empty() {
        return Ok(Vec::new());
    }
    carry_out(db, account, &news)
}

/// The label `key` of `account` is called `name` now: what the user is changing about it goes with it, unless something waits for a label
/// of that name already, which this is then.
fn follow(db: Db<'_>, account: &str, key: &str, name: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE OR IGNORE categories SET name_key = ?3, name = ?4 WHERE account_id = ?1 AND name_key = ?2",
        params![account, key, name.to_lowercase(), name],
    )?;
    Ok(())
}

/// The label `key` of `account` was deleted, as the user asked: it is off every message.
pub(crate) fn gone(db: Db<'_>, account: &str, key: &str) -> Result<(), StoreError> {
    if has_labels(db, account)? {
        let news = News {
            gone: [key.to_owned()].into(),
            ..News::default()
        };
        carry_out(db, account, &news)?;
    }
    Ok(())
}
