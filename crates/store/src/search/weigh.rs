//! The best matches, weighed side by side when they are many.
//!
//! How well a message matches depends on every word in it that was looked for, so each match has to be read: about a microsecond for each, on one
//! thread a quarter of a second for a word that is in all of 200 000 messages. The result is the same, to the last place, as when one thread weighs
//! them all.

use std::thread::available_parallelism;

use my_mail_search::{Hit, LocalQuery, best_of, search_best, spans, weigh};

use super::fill::problem;
use super::reader::Beside;
use crate::StoreError;
use crate::db::Db;

/// The most connections that weigh at the same time. More are hardly faster, and the rest of the computer has work too.
const MOST_BESIDE: usize = 4;

/// The best `limit` matches of `query`, the best first.
pub(super) fn best(
    db: Db<'_>,
    query: &LocalQuery,
    limit: u32,
    beside: &Beside<'_>,
) -> Result<Vec<Hit>, StoreError> {
    let wrong = |error| problem(db.path, error);
    let most = available_parallelism().map_or(1, |cores| cores.get().min(MOST_BESIDE));
    let most = u32::try_from(most).unwrap_or(1);
    let parts = spans(db.connection, query, most).map_err(wrong)?;
    if parts.len() > 1 {
        let weighed = beside.each(&parts, |connection, part| {
            weigh(connection, query, part, limit).map_err(wrong)
        })?;
        if let Some(weighed) = weighed {
            return Ok(best_of(&weighed, limit));
        }
    }
    search_best(db.connection, query, limit).map_err(wrong)
}
