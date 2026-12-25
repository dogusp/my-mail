//! What there was with somebody lately, and when one meets them next: out of the mail and the calendars on this computer, by their
//! addresses. Nobody is asked for it.

use my_mail_model::{MessageId, Subject, Timestamp};
use rusqlite::params;

use super::rows;
use crate::address;
use crate::calendars::{FoundEvent, events_with};
use crate::db::Db;
use crate::{Store, StoreError};

/// Mail that says nothing of whom one knows.
const LEFT_OUT: &str = "('junk_email', 'deleted_items', 'drafts')";

/// A message from somebody, or to them. `Debug` shows no subject.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageWith {
    /// Which.
    pub message: MessageId,
    /// Its subject.
    pub subject: Subject,
    /// When it came or went.
    pub at: Timestamp,
    /// The user wrote it.
    pub is_sent: bool,
}

/// A file somebody sent. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq)]
pub struct FileFrom {
    /// The message it came with.
    pub message: MessageId,
    /// Its place among the message's attachments.
    pub position: u32,
    /// Its name.
    pub name: String,
    /// When it came.
    pub at: Timestamp,
}

macro_rules! hidden {
    ($($type:ident),*) => {$(
        impl std::fmt::Debug for $type {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter
                    .debug_struct(stringify!($type))
                    .field("message", &self.message)
                    .field("at", &self.at)
                    .finish_non_exhaustive()
            }
        }
    )*};
}
hidden!(MessageWith, FileFrom);

/// What there was with somebody, the latest first in each list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lately {
    /// Messages from them, and to them.
    pub messages: Vec<MessageWith>,
    /// Files they sent.
    pub files: Vec<FileFrom>,
    /// Meetings that are over; a series once.
    pub meetings: Vec<FoundEvent>,
    /// The next meeting, or the one going on.
    pub next: Option<FoundEvent>,
    /// The first mail from them that is on this computer.
    pub first_mail: Option<Timestamp>,
}

impl Store {
    /// What there was with whoever has these addresses, at most `most` of each kind.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn lately_with(
        &self,
        addresses: Vec<String>,
        now: Timestamp,
        most: u32,
    ) -> Result<Lately, StoreError> {
        self.views()
            .read(move |connection, path| lately(Db::new(connection, path), &addresses, now, most))
            .await
    }
}

fn lately(
    db: Db<'_>,
    addresses: &[String],
    now: Timestamp,
    most: u32,
) -> Result<Lately, StoreError> {
    let mut keys: Vec<String> = addresses.iter().map(|one| rows::address_key(one)).collect();
    keys.retain(|key| !key.is_empty());
    keys.sort_unstable();
    keys.dedup();
    let mut found = Lately::default();
    for key in keys.iter().flat_map(|key| address::written(key)) {
        let key = &key;
        found.messages.extend(messages(db, key, most)?);
        found.files.extend(files(db, key, most)?);
        let first: Option<i64> = db
            .first(
                &format!(
                    "SELECT min(m.received_at) FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
                     JOIN accounts AS a ON a.id = m.account_id WHERE lower(m.from_address) = ?1 AND m.is_draft = 0 \
                       AND f.role NOT IN {LEFT_OUT} AND a.removal_pending = 0"
                ),
                [key],
                |row| row.get(0),
            )?
            .flatten();
        let first = first.map(Timestamp::from_unix_millis);
        found.first_mail = [found.first_mail, first].into_iter().flatten().min();
    }
    found
        .messages
        .sort_by_key(|one| (std::cmp::Reverse(one.at), one.message));
    found.messages.dedup_by_key(|one| one.message);
    found
        .files
        .sort_by_key(|one| (std::cmp::Reverse(one.at), one.message, one.position));
    let most_of_each = usize::try_from(most).unwrap_or(usize::MAX);
    found.messages.truncate(most_of_each);
    found.files.truncate(most_of_each);
    let meetings = events_with(db, &keys, now, most)?;
    found.next = meetings.coming.into_iter().next();
    found.meetings = meetings.earlier;
    Ok(found)
}

fn message_id(db: Db<'_>, id: i64) -> Result<MessageId, StoreError> {
    MessageId::from_raw(id).ok_or_else(|| db.invalid("messages", "id"))
}

fn messages(db: Db<'_>, key: &str, most: u32) -> Result<Vec<MessageWith>, StoreError> {
    let from = format!(
        "SELECT m.id, m.subject, m.received_at, 0 FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
         JOIN accounts AS a ON a.id = m.account_id WHERE lower(m.from_address) = ?1 AND m.is_draft = 0 \
           AND f.role NOT IN {LEFT_OUT} AND f.role <> 'sent_items' AND a.removal_pending = 0 \
         ORDER BY m.received_at DESC, m.id LIMIT ?2"
    );
    let to = "SELECT m.id, m.subject, m.received_at, 1 FROM (SELECT DISTINCT message_id FROM recipients WHERE address_key = ?1) AS r \
              JOIN messages AS m ON m.id = r.message_id JOIN folders AS f ON f.id = m.folder_id \
              JOIN accounts AS a ON a.id = m.account_id \
              WHERE f.role = 'sent_items' AND m.is_draft = 0 AND a.removal_pending = 0 \
              ORDER BY m.received_at DESC, m.id LIMIT ?2";
    let mut found = Vec::new();
    for sql in [from.as_str(), to] {
        let rows: Vec<(i64, String, i64, bool)> = db.all(sql, params![key, most], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        for (id, subject, at, is_sent) in rows {
            found.push(MessageWith {
                message: message_id(db, id)?,
                subject: Subject::new(&subject),
                at: Timestamp::from_unix_millis(at),
                is_sent,
            });
        }
    }
    Ok(found)
}

fn files(db: Db<'_>, key: &str, most: u32) -> Result<Vec<FileFrom>, StoreError> {
    let rows: Vec<(i64, u32, String, i64)> = db.all(
        &format!(
            "SELECT m.id, t.position, t.name, m.received_at FROM messages AS m JOIN folders AS f ON f.id = m.folder_id \
             JOIN accounts AS a ON a.id = m.account_id JOIN message_attachments AS t ON t.message_id = m.id \
             WHERE lower(m.from_address) = ?1 AND m.is_draft = 0 AND m.has_attachments = 1 AND t.is_inline = 0 AND t.kind = 0 \
               AND f.role NOT IN {LEFT_OUT} AND a.removal_pending = 0 \
             ORDER BY m.received_at DESC, m.id, t.position LIMIT ?2"
        ),
        params![key, most],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    rows.into_iter()
        .map(|(id, position, name, at)| {
            Ok(FileFrom {
                message: message_id(db, id)?,
                position,
                name,
                at: Timestamp::from_unix_millis(at),
            })
        })
        .collect()
}
