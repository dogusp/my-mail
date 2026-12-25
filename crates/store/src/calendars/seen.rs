//! What the user saw when they wished a change (`change_kept`), while earlier changes of their own come to their end.
//!
//! **A change is compared with what the user saw when they made it, always.** When an earlier one of theirs is done, the server says
//! something else in the fields that one wrote. Only these are taken from its answer (`change_own`); everything else in it can be
//! somebody else's, and nobody has asked the user about it. The provider's side puts the two together
//! ([`Seen`](my_mail_model::Seen)), as nobody else can read what is kept.

use my_mail_model::{Kept, OwnFields, Seen};
use rusqlite::params;

use super::changes::keep;
use super::large::{columns, from_columns};
use crate::contents::Hash;
use crate::db::Db;
use crate::{Store, StoreError};

/// What goes with a change: texts that can be names of files.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Words {
    pub(crate) kept: Option<Kept>,
    own: Vec<OwnFields<String>>,
    unseen: Vec<String>,
}

impl From<Option<Kept>> for Words {
    fn from(kept: Option<Kept>) -> Self {
        Self {
            kept,
            ..Self::default()
        }
    }
}

fn fields(db: Db<'_>, text: &str) -> Result<Vec<String>, StoreError> {
    serde_json::from_str(text).map_err(|_| db.invalid("change_own", "fields"))
}

fn text(db: Db<'_>, fields: &[String]) -> Result<String, StoreError> {
    serde_json::to_string(fields).map_err(|_| db.invalid("change_own", "fields"))
}

impl Words {
    /// The text that says what the user saw in this field; `None` where they did not see what is there.
    pub(crate) fn sight_of(&self, field: &str) -> Option<&Kept> {
        if self.unseen.iter().any(|one| one == field) {
            return None;
        }
        let mut own = self.own.iter().rev();
        own.find(|one| one.fields.iter().any(|one| one == field))
            .map(|one| &one.answer)
            .or(self.kept.as_ref())
    }
}

/// What stands in the tables for a change.
pub(crate) fn of(db: Db<'_>, change: i64) -> Result<Words, StoreError> {
    type Row = (Option<String>, Option<[u8; 32]>, String);
    let first: Option<Row> = db.first(
        "SELECT text, file, unseen FROM change_kept WHERE change_id = ?1",
        [change],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let Some((kept, file, unseen)) = first else {
        return Ok(Words::default());
    };
    let own: Vec<Row> = db.all(
        "SELECT text, file, fields FROM change_own WHERE change_id = ?1 ORDER BY position",
        [change],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let own = own.into_iter().map(|(answer, file, names)| {
        let answer = from_columns(answer, file).ok_or_else(|| db.invalid("change_own", "text"))?;
        Ok(OwnFields {
            answer,
            fields: fields(db, &names)?,
        })
    });
    Ok(Words {
        kept: from_columns(kept, file),
        own: own.collect::<Result<_, StoreError>>()?,
        unseen: fields(db, &unseen)?,
    })
}

/// An earlier change of the user's own was done and wrote these fields, which are what `answer` says from now on. Nothing is written for a
/// change that goes with no text.
pub(crate) fn wrote(
    db: Db<'_>,
    change: i64,
    answer: &Kept,
    fields: &[String],
) -> Result<(), StoreError> {
    let words = of(db, change)?;
    let Some(first) = words.kept else {
        return Ok(());
    };
    let mut seen = Seen {
        first,
        own: words.own,
        unseen: words.unseen,
    };
    seen.wrote(answer, fields);
    db.run("DELETE FROM change_own WHERE change_id = ?1", [change])?;
    for (position, own) in (0_i64..).zip(&seen.own) {
        let (kept, file) = columns(Some(&own.answer));
        db.run(
            "INSERT INTO change_own (change_id, position, fields, text, file) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![change, position, text(db, &own.fields)?, kept, file],
        )?;
    }
    db.run(
        "UPDATE change_kept SET unseen = ?2 WHERE change_id = ?1",
        params![change, text(db, &seen.unseen)?],
    )?;
    Ok(())
}

/// What the change is about was made, and is read for the first time. In these fields it says something else than the user had made.
pub(crate) fn begin(
    db: Db<'_>,
    change: i64,
    first: &Kept,
    unseen: &[String],
) -> Result<(), StoreError> {
    keep(db, change, Some(first))?;
    not_seen(db, change, unseen)
}

/// The user did not see what the text that goes with a change says in these fields.
pub(crate) fn not_seen(db: Db<'_>, change: i64, unseen: &[String]) -> Result<(), StoreError> {
    db.run(
        "UPDATE change_kept SET unseen = ?2 WHERE change_id = ?1",
        params![change, text(db, unseen)?],
    )?;
    Ok(())
}

impl Store {
    /// The words themselves as one text. `Err` with the name of the file that is broken or gone.
    pub(crate) async fn whole_words(
        &self,
        words: Words,
    ) -> Result<Result<Option<Kept>, Hash>, StoreError> {
        let first = match self.whole(words.kept).await? {
            Ok(Some(first)) => first,
            other => return Ok(other),
        };
        let mut seen = Seen {
            first,
            own: Vec::new(),
            unseen: words.unseen,
        };
        for own in words.own {
            let answer = match self.whole(Some(own.answer)).await? {
                Ok(answer) => answer,
                Err(hash) => return Ok(Err(hash)),
            };
            seen.own.extend(answer.map(|answer| OwnFields {
                answer,
                fields: own.fields,
            }));
        }
        seen.to_kept()
            .map(|kept| Ok(Some(kept)))
            .map_err(|_| StoreError::Interrupted)
    }
}
