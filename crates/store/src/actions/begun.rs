//! What an adapter noted of a move before it began it, where the server moves in several steps (IMAP without `MOVE`: a copy, a mark, a
//! removal). When my-mail ends in between, only this note says that the copy is the user's move and not another message.
//!
//! The note belongs to the row of the message and not to its server id, so it stays with it when its folder is numbered anew. While there is
//! one the message is **unsure** (`overlay.rs`), whatever becomes of its changes, also when the user takes the move back: it goes with the
//! first certain word on the move, a report ([`super::queue::sent`]) or an answer ([`super::queue::learn`]).
//!
//! **A deletion for good can take several steps too** (Gmail over IMAP: into the bin, and out of it). Its message has no row any more, so the note
//! is with the deletion, and goes with it. While there is one, that the message left its folder says nothing: it is where the first step brought it
//! ([`super::deletions::left`]).

use std::collections::HashMap;

use my_mail_model::{AccountId, ServerId};
use rusqlite::params;

use super::{deletions, overlay, transaction};
use crate::accounts::durably;
use crate::db::Db;
use crate::error::StoreError;
use crate::store::Store;

/// Migration 45.
pub(crate) const OF_DELETIONS: &str =
    "ALTER TABLE message_deletions ADD COLUMN begun TEXT CHECK (octet_length(begun) <= 65536);";

/// What a note is written beside.
enum Beside {
    Message(i64),
    Deletion,
}

impl Store {
    /// Notes what is about to be begun with these messages of `account`, also those that wait to be deleted for good, one text for each, in place
    /// of an older one. They are on the disk when this returns. Answers `false`, with nothing noted, when one of the messages is not here any
    /// more: then nothing may be begun.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn begin_moves(
        &self,
        account: AccountId,
        moves: Vec<(ServerId, String)>,
    ) -> Result<bool, StoreError> {
        self.call(move |connection, path| {
            durably(connection, path, |connection| {
                transaction(connection, path, |db| begin(db, account, &moves))
            })
        })
        .await
    }

    /// What was noted with [`Store::begin_moves`] of these messages of `account` and had no certain word since.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn begun_moves(
        &self,
        account: AccountId,
        messages: Vec<ServerId>,
    ) -> Result<HashMap<ServerId, String>, StoreError> {
        self.call(move |connection, path| begun(Db::new(connection, path), account, messages))
            .await
    }
}

/// [`Store::begin_moves`], in the caller's transaction.
pub(crate) fn begin(
    db: Db<'_>,
    account: AccountId,
    moves: &[(ServerId, String)],
) -> Result<bool, StoreError> {
    let account = account.to_string();
    let mut found = Vec::with_capacity(moves.len());
    for (server_id, text) in moves {
        let beside = match overlay::find(db, &account, server_id.as_str())? {
            Some(id) => Beside::Message(id),
            None if deletions::waits(db, &account, server_id.as_str())? => Beside::Deletion,
            None => return Ok(false),
        };
        found.push((beside, server_id, text));
    }
    for (beside, server_id, text) in found {
        match beside {
            Beside::Message(id) => {
                overlay::doubt(db, id)?;
                db.run(
                    "UPDATE message_shadows SET begun = ?2 WHERE message_id = ?1",
                    params![id, text],
                )?;
            }
            Beside::Deletion => {
                db.run(
                    "UPDATE message_deletions SET begun = ?3 WHERE account_id = ?1 AND server_id = ?2",
                    params![account, server_id.as_str(), text],
                )?;
            }
        }
    }
    Ok(true)
}

/// [`Store::begun_moves`], on a connection.
pub(crate) fn begun(
    db: Db<'_>,
    account: AccountId,
    messages: Vec<ServerId>,
) -> Result<HashMap<ServerId, String>, StoreError> {
    let account = account.to_string();
    let mut all = HashMap::new();
    for message in messages {
        let text: Option<Option<String>> = db.first(
            "SELECT s.begun FROM messages AS m JOIN message_shadows AS s ON s.message_id = m.id \
             WHERE m.account_id = ?1 AND m.server_id = ?2 \
             UNION ALL SELECT begun FROM message_deletions WHERE account_id = ?1 AND server_id = ?2",
            [account.as_str(), message.as_str()],
            |row| row.get(0),
        )?;
        if let Some(text) = text.flatten() {
            all.insert(message, text);
        }
    }
    Ok(all)
}

/// What became of the move of message `id` is known.
pub(crate) fn ended(db: Db<'_>, id: i64) -> Result<(), StoreError> {
    db.run(
        "UPDATE message_shadows SET begun = NULL WHERE message_id = ?1 AND begun IS NOT NULL",
        [id],
    )?;
    Ok(())
}
