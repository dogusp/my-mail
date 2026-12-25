//! The versions of a draft at a server where each of them is a message of its own (a mail server), and the draft at Gmail, which has a
//! number of its own there (`draft_copies`; the table is in `parcels.rs`).
//!
//! - **A version is noted before the server is asked to take it**, as [`DraftCopyState::Asked`]: after a lost answer or a crash it is
//!   looked for by its `Message-ID`, and is never one that nobody here knows of.
//! - At most one is [`DraftCopyState::There`]: the draft as the server has it. `drafts.server_id` says the same, for the lists.
//! - One that another took the place of stays as [`DraftCopyState::Leaving`] until it is gone.
//! - A version of an encrypted draft is encrypted too, for its writer alone (`is_readable`). When a draft gets another protection it leaves its
//!   versions behind (`sealed_drafts.rs`), so that no draft ever has some of each.
//! - The files it was made with are noted with it, so that a file added or taken out makes the server's copy an old one.
//! - **One that is gone, and not through us, is forgotten in the same step in which that is written down of the draft** (`drafts.was_gone`).
//!   It may have been sent from another device: that stays known until the user was told, however often my-mail ends before.

use std::fmt;

use my_mail_model::{AccountId, DraftId, InternetId, ServerId, Timestamp};
use rusqlite::params;

use crate::db::Db;
use crate::writing::listed;
use crate::{Store, StoreError, draft_rows};

const TABLE: &str = "draft_copies";

/// What a draft at Gmail needs beside, the files a version was made with, and [`DraftRow::was_gone`](crate::DraftRow::was_gone).
pub(crate) const MORE: &str = "
    ALTER TABLE draft_copies ADD COLUMN remote TEXT;
    ALTER TABLE draft_copies ADD COLUMN files TEXT NOT NULL DEFAULT '';
    ALTER TABLE drafts ADD COLUMN was_gone INTEGER NOT NULL DEFAULT 0 CHECK (was_gone IN (0, 1));";

/// Whether the server has the draft `d` as it is here: its text and its files. SQL.
pub(crate) const HAS_ALL: &str = "(d.server_id IS NOT NULL AND d.saved_revision = d.revision \
     AND NOT EXISTS (SELECT 1 FROM draft_copies AS c WHERE c.draft_id = d.id AND c.state <> 'there') \
     AND CASE WHEN EXISTS (SELECT 1 FROM draft_copies AS c WHERE c.draft_id = d.id) \
       THEN EXISTS (SELECT 1 FROM draft_copies AS c WHERE c.draft_id = d.id AND c.files = \
         coalesce((SELECT group_concat(id, ',') FROM (SELECT f.id FROM draft_files AS f \
           WHERE f.draft_id = d.id AND f.dropped = 0 ORDER BY f.id)), '')) \
       ELSE NOT EXISTS (SELECT 1 FROM draft_files AS f WHERE f.draft_id = d.id \
         AND (f.server_id IS NULL OR f.dropped = 1)) END)";

/// Whether a server may have anything of the draft `d`. SQL.
pub(crate) const HAS_ANY: &str = "EXISTS (SELECT 1 FROM draft_copies AS c WHERE c.draft_id = d.id)";

/// How far a version is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftCopyState {
    /// The server was asked to take it, and nobody knows whether it did.
    Asked,
    /// It is the draft at the server.
    There,
    /// Another took its place, and it is still to be removed.
    Leaving,
}

impl DraftCopyState {
    const fn word(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::There => "there",
            Self::Leaving => "leaving",
        }
    }

    fn of(word: &str) -> Option<Self> {
        [Self::Asked, Self::There, Self::Leaving]
            .into_iter()
            .find(|state| state.word() == word)
    }
}

/// A version of a draft at a server.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftCopy {
    /// Its number here.
    pub id: i64,
    /// The account whose server it is at.
    pub account: AccountId,
    /// What the server calls it, once that is known.
    pub server_id: Option<ServerId>,
    /// Its `Message-ID`, which no other version has.
    pub internet_id: InternetId,
    /// Its size, as the server says it once it was seen there.
    pub size: u64,
    /// The [revision](crate::DraftRow::revision) that is in it.
    pub revision: i64,
    /// The numbers of the files that are in it, in their order.
    pub files: Vec<i64>,
    /// Whether whoever reads the mailbox can read it.
    pub is_readable: bool,
    /// How far it is.
    pub state: DraftCopyState,
    /// When it was asked for.
    pub asked_at: Timestamp,
    /// Where it stands at a server whose drafts have numbers of their own. The provider's text.
    pub remote: Option<String>,
}

impl fmt::Debug for DraftCopy {
    /// Without its `Message-ID`, which has the sender's domain.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftCopy")
            .field("id", &self.id)
            .field("revision", &self.revision)
            .field("size", &self.size)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// A version that a server is about to be given.
#[derive(Clone, PartialEq, Eq)]
pub struct NewDraftCopy {
    /// See [`DraftCopy::internet_id`].
    pub internet_id: InternetId,
    /// Its size as it is sent.
    pub size: u64,
    /// See [`DraftCopy::revision`].
    pub revision: i64,
    /// See [`DraftCopy::files`].
    pub files: Vec<i64>,
    /// See [`DraftCopy::is_readable`].
    pub is_readable: bool,
    /// See [`DraftCopy::remote`].
    pub remote: Option<String>,
}

impl fmt::Debug for NewDraftCopy {
    /// Without its `Message-ID`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewDraftCopy")
            .field("revision", &self.revision)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// How a version was seen at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDraftCopy {
    /// What the server calls it.
    pub server_id: ServerId,
    /// Its size there.
    pub size: u64,
    /// See [`DraftCopy::remote`].
    pub remote: Option<String>,
}

/// What became of the version before one that is there now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftBefore {
    /// It is still there, and is to be removed.
    Stays,
    /// It was removed, or is somebody else's.
    Done,
    /// It was gone, and not through us.
    Gone,
}

/// Writes down that a version of the draft `?1` was gone, which the user has to hear. SQL.
const WAS_GONE: &str = "UPDATE drafts SET was_gone = 1 WHERE id = ?1";

/// The versions of a draft, the oldest first.
pub(crate) fn of_draft(db: Db<'_>, draft: i64) -> Result<Vec<DraftCopy>, StoreError> {
    type Raw = (
        (i64, String, Option<String>, String),
        (i64, i64, String, bool),
        (String, i64, Option<String>),
    );
    let rows: Vec<Raw> = db.all(
        "SELECT id, account_id, server_id, internet_id, size, revision, files, is_readable, state, asked_at, remote \
         FROM draft_copies WHERE draft_id = ?1 ORDER BY id",
        [draft],
        |row| {
            Ok((
                (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?),
                (row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?),
                (row.get(8)?, row.get(9)?, row.get(10)?),
            ))
        },
    )?;
    let invalid = |column| db.invalid(TABLE, column);
    rows.into_iter()
        .map(
            |(
                (id, account, server_id, internet_id),
                (size, revision, files, is_readable),
                (state, asked_at, remote),
            )| {
                let files = files.split_terminator(',').map(str::parse);
                Ok(DraftCopy {
                    id,
                    account: account.parse().map_err(|_| invalid("account_id"))?,
                    server_id: server_id
                        .map(|id| id.parse())
                        .transpose()
                        .map_err(|_| invalid("server_id"))?,
                    internet_id: InternetId::new(&internet_id)
                        .ok_or_else(|| invalid("internet_id"))?,
                    size: u64::try_from(size).map_err(|_| invalid("size"))?,
                    revision,
                    files: files
                        .collect::<Result<_, _>>()
                        .map_err(|_| invalid("files"))?,
                    is_readable,
                    state: DraftCopyState::of(&state).ok_or_else(|| invalid("state"))?,
                    asked_at: Timestamp::from_unix_millis(asked_at),
                    remote,
                })
            },
        )
        .collect()
}

/// Hands what the servers have of the draft `from` to the draft `to`, which is what stays behind of it. That one is new, and counts its
/// revisions from the beginning: a version of a later one could not be written down as found.
pub(crate) fn hand_over(db: Db<'_>, from: DraftId, to: DraftId) -> Result<(), StoreError> {
    db.run(
        "UPDATE draft_copies SET draft_id = ?2, revision = 1 WHERE draft_id = ?1",
        [from.raw(), to.raw()],
    )?;
    Ok(())
}

/// The draft is no longer the one that is there, which stays as it is. What is still to be removed is so.
pub(crate) fn forget_there(db: Db<'_>, draft: DraftId) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM draft_copies WHERE draft_id = ?1 AND state = 'there'",
        [draft.raw()],
    )?;
    Ok(())
}

/// Forgets these versions of a draft. Whether it had one of them.
pub(crate) fn forget(db: Db<'_>, draft: DraftId, copies: &[i64]) -> Result<bool, StoreError> {
    let mut had_one = false;
    for copy in copies {
        let of_it = [*copy, draft.raw()];
        db.run(
            "UPDATE drafts SET server_id = NULL, saved_revision = 0, saved_at = NULL WHERE id = \
             (SELECT draft_id FROM draft_copies WHERE id = ?1 AND draft_id = ?2 AND state = 'there')",
            of_it,
        )?;
        had_one |= db.run(
            "DELETE FROM draft_copies WHERE id = ?1 AND draft_id = ?2",
            of_it,
        )? > 0;
    }
    Ok(had_one)
}

/// The draft was read from the message `server_id`, which is this version of it.
pub(crate) fn was_opened(
    db: Db<'_>,
    draft: DraftId,
    account: AccountId,
    copy: &NewDraftCopy,
    server_id: &ServerId,
) -> Result<(), StoreError> {
    let there = (DraftCopyState::There, Some(server_id));
    insert(db, draft, account, copy, there).map(|_| ())
}

fn insert(
    db: Db<'_>,
    draft: DraftId,
    account: AccountId,
    new: &NewDraftCopy,
    (state, server_id): (DraftCopyState, Option<&ServerId>),
) -> Result<Option<i64>, StoreError> {
    db.first(
        "INSERT INTO draft_copies (draft_id, account_id, server_id, internet_id, size, revision, files, is_readable, \
         state, asked_at, remote) SELECT id, account_id, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11 FROM drafts \
         WHERE id = ?1 AND account_id = ?2 AND protection = CASE ?8 WHEN 1 THEN 'none' ELSE 'encrypted' END RETURNING id",
        params![
            draft.raw(),
            account.to_string(),
            server_id.map(ServerId::as_str),
            new.internet_id.as_str(),
            i64::try_from(new.size).unwrap_or(i64::MAX),
            new.revision,
            listed(&new.files),
            new.is_readable,
            state.word(),
            Timestamp::now().unix_millis(),
            new.remote,
        ],
        |row| row.get(0),
    )
}

impl Store {
    /// Notes that the server of `account` is about to be given this version of a draft; its number. `None` when the draft is gone, is in
    /// another account by now, or this version doesn't suit it any more: a readable one is only for a draft that isn't protected, and one that is
    /// encrypted only for one that is encrypted. Then the server is not asked.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn ask_draft_copy(
        &self,
        draft: DraftId,
        account: AccountId,
        copy: NewDraftCopy,
    ) -> Result<Option<i64>, StoreError> {
        self.durable_step(move |db| {
            insert(db, draft, account, &copy, (DraftCopyState::Asked, None))
        })
        .await
    }

    /// Notes where a version stands at a server whose drafts have numbers. `false` when nobody knows of the version any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_draft_copy_remote(
        &self,
        copy: i64,
        remote: String,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            Ok(db.run(
                "UPDATE draft_copies SET remote = ?2 WHERE id = ?1",
                params![copy, remote],
            )? > 0)
        })
        .await
    }

    /// Notes that this version is the draft at the server. The one before is [`DraftCopyState::Leaving`] from now on when it
    /// [stays](DraftBefore::Stays) there, and forgotten when it does not; that it was gone is written down with it. An older version than the
    /// one that is there takes no place: it is leaving itself.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_copy_there(
        &self,
        copy: i64,
        seen: SeenDraftCopy,
        before: DraftBefore,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let known: Option<(i64, i64, bool)> = db.first(
                "SELECT draft_id, revision, EXISTS (SELECT 1 FROM draft_copies AS o WHERE o.draft_id = c.draft_id \
                 AND o.account_id = c.account_id AND o.id > c.id AND o.state = 'there') \
                 FROM draft_copies AS c WHERE id = ?1",
                [copy],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            let Some((draft, revision, is_old)) = known else {
                return Ok(());
            };
            if before == DraftBefore::Gone {
                db.run(WAS_GONE, [draft])?;
            }
            let size = i64::try_from(seen.size).unwrap_or(i64::MAX);
            let state = if is_old {
                DraftCopyState::Leaving
            } else {
                let others = "draft_id = ?1 AND id <> ?2 AND state = 'there'";
                if before == DraftBefore::Stays {
                    db.run(
                        &format!("UPDATE draft_copies SET state = 'leaving' WHERE {others}"),
                        [draft, copy],
                    )?;
                } else {
                    db.run(
                        &format!("DELETE FROM draft_copies WHERE {others}"),
                        [draft, copy],
                    )?;
                }
                DraftCopyState::There
            };
            db.run(
                "UPDATE draft_copies SET server_id = ?2, size = ?3, remote = ?4, state = ?5 WHERE id = ?1",
                params![copy, seen.server_id.as_str(), size, seen.remote, state.word()],
            )?;
            if is_old {
                return Ok(());
            }
            db.run(
                "UPDATE drafts SET server_id = ?2, seen_at = NULL, seen = NULL, saved_revision = ?3, saved_at = ?4 \
                 WHERE id = ?1",
                params![
                    draft,
                    seen.server_id.as_str(),
                    revision,
                    Timestamp::now().unix_millis()
                ],
            )?;
            let draft = DraftId::from_raw(draft).ok_or_else(|| db.invalid(TABLE, "draft_id"))?;
            draft_rows::taken_over(db, draft, &seen.server_id)
        })
        .await
    }

    /// Nothing is at the server any more of this version, or nobody knows what is. When it was the draft there, the draft is on this
    /// computer only from now on.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn forget_draft_copy(&self, copy: i64) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE drafts SET server_id = NULL, saved_revision = 0, saved_at = NULL WHERE id = \
                 (SELECT draft_id FROM draft_copies WHERE id = ?1 AND state = 'there')",
                [copy],
            )?;
            db.run("DELETE FROM draft_copies WHERE id = ?1", [copy])?;
            Ok(())
        })
        .await
    }

    /// These versions of a draft are gone, and not through us: they are forgotten, and that is written down in the same step
    /// ([`DraftRow::was_gone`](crate::DraftRow::was_gone)). Others may still be there. Nothing is written when the draft has none of them any
    /// more, as when it was moved meanwhile.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_copies_gone(
        &self,
        draft: DraftId,
        copies: Vec<i64>,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            if forget(db, draft, &copies)? {
                db.run(WAS_GONE, [draft.raw()])?;
            }
            Ok(())
        })
        .await
    }

    /// The same of a draft that was left behind when this one took its place ([`DraftRow::left_for`](crate::DraftRow::left_for)), whose
    /// versions are gone.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_was_gone(&self, draft: DraftId) -> Result<(), StoreError> {
        self.durable_step(move |db| db.run(WAS_GONE, [draft.raw()]).map(|_| ()))
            .await
    }

    /// The user was told that a version of the draft was gone, or has answered what becomes of the draft.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_gone_was_told(&self, draft: DraftId) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE drafts SET was_gone = 0 WHERE id = ?1",
                [draft.raw()],
            )
            .map(|_| ())
        })
        .await
    }

    /// The draft at Gmail becomes the place of the sealed mail `parcel` of the same draft, which is laid into it: from now on what lies
    /// there belongs to that alone, and `remote` says where. `false` when the parcel is gone or has a place.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn draft_copies_to_parcel(
        &self,
        parcel: i64,
        remote: String,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| {
            let draft: Option<i64> = db.first(
                "UPDATE parcels SET remote = ?2 WHERE id = ?1 AND remote IS NULL AND draft_id IS NOT NULL \
                 RETURNING draft_id",
                params![parcel, remote],
                |row| row.get(0),
            )?;
            let Some(draft) = draft else {
                return Ok(false);
            };
            db.run(
                "DELETE FROM draft_copies WHERE draft_id = ?1 AND remote IS NOT NULL",
                [draft],
            )?;
            db.run(
                "UPDATE drafts SET server_id = NULL, saved_revision = 0, saved_at = NULL WHERE id = ?1",
                [draft],
            )?;
            Ok(true)
        })
        .await
    }
}

#[cfg(test)]
mod tests;
