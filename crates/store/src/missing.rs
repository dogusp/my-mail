//! The messages a folder's sync heard of and could not read: the server names them in a page and
//! then fails to give them. The rest of the page is stored and the sync goes on, and these stay
//! noted here, durably, until one of them is read, or the server says that it is gone.

use std::path::Path;

use my_mail_model::{FolderId, ServerId, Timestamp};
use rusqlite::{Connection, params};

use crate::StoreError;
use crate::actions::pace::LONGEST_RETRY_MILLIS;

/// A message that is in a folder and could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingMessage {
    /// The server's id of it.
    pub server_id: ServerId,
    /// How many times it was given up, at least 1.
    pub tries: u32,
}

/// Notes that `server_id` is in `folder` and was given up (once more).
pub(crate) fn note(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
    server_id: &ServerId,
    retry_at: Timestamp,
) -> Result<(), StoreError> {
    connection
        .prepare_cached(
            "INSERT INTO missing_messages (folder_id, server_id, tries, retry_at) \
             VALUES (?1, ?2, 1, ?3) \
             ON CONFLICT DO UPDATE SET tries = tries + 1, retry_at = excluded.retry_at",
        )
        .and_then(|mut statement| {
            statement.execute(params![
                folder.raw(),
                server_id.as_str(),
                retry_at.unix_millis()
            ])
        })
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    Ok(())
}

/// The message was read, or is not in the folder any more.
pub(crate) fn forget(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
    server_id: &ServerId,
) -> Result<(), StoreError> {
    connection
        .prepare_cached("DELETE FROM missing_messages WHERE folder_id = ?1 AND server_id = ?2")
        .and_then(|mut statement| statement.execute(params![folder.raw(), server_id.as_str()]))
        .map_err(|error| StoreError::from_sqlite(path, error))?;
    Ok(())
}

/// The missing messages of `folder` whose time to try again has come by `now`, the longest
/// waiting first, at most `limit`. A time further ahead than any wait was noted while the clock was set ahead, and has come too.
pub(crate) fn due(
    connection: &Connection,
    path: &Path,
    folder: FolderId,
    now: Timestamp,
    limit: usize,
) -> Result<Vec<MissingMessage>, StoreError> {
    let sqlite = |error| StoreError::from_sqlite(path, error);
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut statement = connection
        .prepare_cached(
            "SELECT server_id, tries FROM missing_messages \
             WHERE folder_id = ?1 AND (retry_at <= ?2 OR retry_at > ?2 + ?4) ORDER BY retry_at, server_id LIMIT ?3",
        )
        .map_err(sqlite)?;
    let rows = statement
        .query_map(
            params![folder.raw(), now.unix_millis(), limit, LONGEST_RETRY_MILLIS],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)),
        )
        .map_err(sqlite)?;
    let mut due = Vec::new();
    for row in rows {
        let (server_id, tries) = row.map_err(sqlite)?;
        let server_id = server_id.parse().map_err(|_| StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: "missing_messages",
            column: "server_id",
        })?;
        due.push(MissingMessage { server_id, tries });
    }
    Ok(due)
}
