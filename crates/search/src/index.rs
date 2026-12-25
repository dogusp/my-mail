//! The full-text index: its tables, filling them, and searching.
//!
//! It lives in the same database as the messages, so a message and its place in the index change in
//! one transaction. This crate owns the tables of [`SCHEMA`] and only reads the `messages` table
//! (the one of my-mail-store); every function takes the caller's connection and works inside the
//! caller's transaction when there is one.
//!
//! - `search_index` is an FTS5 table that keeps no copy of the text (`content=''`), only which token is
//!   where. The text it is given was folded by [`crate::fold`], so SQLite's plainest tokenizer is
//!   enough: it splits at the spaces.
//! - `search_documents` says which message a row of the index is. The number of a row, the *docid*,
//!   begins with the time the message was received. FTS5 reads its rows in the order of their
//!   numbers, so the newest matches come first without sorting, a search stops as soon as the
//!   window is full, and a span of time is a span of docids (nearly: see `SLACK`).
//! - `search_categories` holds the names of the categories, folded, because they change without the
//!   text and are looked for as names, not as text.
//!
//! Deleting a message deletes its rows here, by foreign keys and a trigger: whoever deletes
//! messages does not have to know of the index.

use std::ops::Range;

use my_mail_model::{Mailbox, MessageId, Timestamp};
use my_mail_sanitize::Limits;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension as _, params, params_from_iter};

use crate::SearchError;
use crate::local::LocalQuery;
use crate::tokens::{fold, fold_file_name, fold_into};

/// The tables of the index, for a migration of the database that has the `messages` table.
///
/// The prefix index makes the first one and two letters of a word, which begin a great many words, as
/// fast as whole words; ARCHITECTURE §6 has the measurements behind each choice.
pub const SCHEMA: &str = "
    CREATE TABLE search_documents (
        docid       INTEGER PRIMARY KEY,
        message_id  INTEGER NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE,
        received_at INTEGER NOT NULL,
        has_body    INTEGER NOT NULL CHECK (has_body IN (0, 1))
    ) STRICT;
    CREATE VIRTUAL TABLE search_index USING fts5 (
        subject, sender, to_people, cc_people, body, attachments,
        content = '', contentless_delete = 1, tokenize = 'ascii', prefix = '1 2'
    );
    CREATE TRIGGER search_documents_deleted AFTER DELETE ON search_documents BEGIN
        DELETE FROM search_index WHERE rowid = old.docid;
    END;
    CREATE TABLE search_categories (
        message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        name       TEXT    NOT NULL,
        PRIMARY KEY (message_id, name)
    ) STRICT, WITHOUT ROWID;
";

/// The first three letters of a word too, after [`SCHEMA`]: they begin nearly as many words as two do, and had to be gathered from all of them.
///
/// The prefix index of an FTS5 table that keeps no text can't be changed or built anew, so everything is taken out: the caller has every message
/// indexed again.
///
/// A macro, so that what has to happen with it can stand in the same migration.
#[macro_export]
macro_rules! three_letters {
    () => {
        "
    DROP TRIGGER search_documents_deleted;
    DROP TABLE search_index;
    DELETE FROM search_documents;
    CREATE VIRTUAL TABLE search_index USING fts5 (
        subject, sender, to_people, cc_people, body, attachments,
        content = '', contentless_delete = 1, tokenize = 'ascii', prefix = '1 2 3'
    );
    CREATE TRIGGER search_documents_deleted AFTER DELETE ON search_documents BEGIN
        DELETE FROM search_index WHERE rowid = old.docid;
    END;
"
    };
}

/// [`three_letters!`], for whoever has nothing to add.
pub const THREE_LETTERS: &str = three_letters!();

/// How much of a body is indexed, in bytes of its text. The longest messages people write are a tenth
/// of it; what is longer is exported data.
pub const MAX_BODY_BYTES: usize = 1 << 20;

/// The bits of a docid below the second a message was received in: eight messages of one second have a
/// number in it. Every bit makes the index larger, because it stores the distances between docids.
const SECOND_BITS: u32 = 3;

/// How many docids after its own second a message can be given when that is full: a day of them. When
/// a server moved a mailbox, thousands of messages can carry the same second.
const SLACK: i64 = 86_400 << SECOND_BITS;

/// The furthest second a docid can hold, in either direction: far beyond the years people use.
const MAX_SECOND: i64 = (i64::MAX >> SECOND_BITS) - 100_000;

/// How much each column counts when the best matches are asked for: the subject and the people
/// say what a message is about, its text may only mention it.
const SCORE: &str = "bm25(search_index, 8.0, 6.0, 3.0, 2.0, 1.0, 4.0)";

/// Every docid.
const EVERYWHERE: Range<i64> = i64::MIN..i64::MAX;

/// From how many matches on it is worth weighing them side by side. Fewer take one thread a few hundredths of a second.
const MANY: u32 = 20_000;

/// The text of a message.
#[derive(Clone, Copy)]
pub enum Body<'a> {
    /// It is not here yet; the message is found by the rest until it is indexed again with it.
    Missing,
    /// It is not here yet, but its beginning is: what the list shows of it is found.
    Preview(&'a str),
    /// Plain text.
    Text(&'a str),
    /// HTML, as it came: only the text it shows is indexed.
    Html(&'a str),
}

/// What is indexed of a message.
#[derive(Clone, Copy)]
pub struct Document<'a> {
    /// The message, a row of `messages`.
    pub message: MessageId,
    /// When it was received.
    pub received_at: Timestamp,
    /// Its subject.
    pub subject: &'a str,
    /// Who it is from; its sender too when that is someone else.
    pub from: &'a [Mailbox],
    /// Who is on the To line.
    pub to: &'a [Mailbox],
    /// Who is on the Cc line.
    pub cc: &'a [Mailbox],
    /// Its text.
    pub body: Body<'a>,
    /// The names of its attachments.
    pub attachments: &'a [&'a str],
}

/// A place in the order of the results, newest first. It stays a place when the message that was
/// there is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position(i64);

/// A message that was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hit {
    /// The message.
    pub message: MessageId,
    /// Its place, to continue after.
    pub position: Position,
}

/// How far the index is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Indexed {
    /// The message is not in it.
    No,
    /// It is, without its body.
    WithoutBody,
    /// All of it is.
    Fully,
}

/// The first docid of the messages received at `time` or later, give or take a second.
fn first_docid(time: Timestamp) -> i64 {
    let second = time.unix_millis().div_euclid(1000);
    second.clamp(-MAX_SECOND, MAX_SECOND) << SECOND_BITS
}

/// Where the documents of the messages received in a span of time are: none is outside, a few inside may
/// be of another time.
pub(crate) fn docids_near(span: &Range<Timestamp>) -> Range<i64> {
    first_docid(span.start)..first_docid(span.end) + SLACK
}

/// Runs `work` in the caller's transaction, or in one of its own when there is none.
fn in_transaction<T>(
    connection: &Connection,
    work: impl FnOnce() -> Result<T, SearchError>,
) -> Result<T, SearchError> {
    if !connection.is_autocommit() {
        return work();
    }
    let transaction = connection.unchecked_transaction()?;
    let done = work()?;
    transaction.commit()?;
    Ok(done)
}

/// Puts messages into the index, or replaces what it has of them.
///
/// Give it many at once: FTS5 collects what it is given in the order of docids and has to write that
/// out whenever a message is older than the one before, so they are sorted here first, and a first
/// sync that went from the newest message to the oldest one by one would write for each.
///
/// # Errors
///
/// SQLite's, among them a message that is not in the database.
pub fn index(connection: &Connection, documents: &[Document<'_>]) -> Result<(), SearchError> {
    let mut ordered: Vec<&Document<'_>> = documents.iter().collect();
    ordered.sort_by_key(|document| (document.received_at, document.message.raw()));
    in_transaction(connection, || {
        for document in ordered {
            index_one(connection, document)?;
        }
        Ok(())
    })
}

fn index_one(connection: &Connection, document: &Document<'_>) -> Result<(), SearchError> {
    connection
        .prepare_cached("DELETE FROM search_documents WHERE message_id = ?")?
        .execute([document.message.raw()])?;
    let docid = free_docid(connection, document.received_at)?;
    let body = match document.body {
        Body::Missing => String::new(),
        Body::Preview(text) | Body::Text(text) => {
            fold(&text[..text.floor_char_boundary(MAX_BODY_BYTES)])
        }
        Body::Html(html) => {
            let limits = Limits {
                max_output_bytes: MAX_BODY_BYTES,
                ..Limits::default()
            };
            fold(&my_mail_sanitize::plain_text(html, &limits))
        }
    };
    let mut attachments = String::new();
    for name in document.attachments {
        fold_file_name(name, &mut attachments);
    }
    connection
        .prepare_cached(
            "INSERT INTO search_documents (docid, message_id, received_at, has_body)
             VALUES (?, ?, ?, ?)",
        )?
        .execute(params![
            docid,
            document.message.raw(),
            document.received_at.unix_millis(),
            !matches!(document.body, Body::Missing | Body::Preview(_))
        ])?;
    connection
        .prepare_cached(
            "INSERT INTO search_index (rowid, subject, sender, to_people, cc_people, body, attachments)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )?
        .execute(params![
            docid,
            fold(document.subject),
            fold_people(document.from),
            fold_people(document.to),
            fold_people(document.cc),
            body,
            attachments,
        ])?;
    Ok(())
}

pub(crate) fn fold_people(people: &[Mailbox]) -> String {
    let mut folded = String::new();
    for person in people {
        fold_into(person.name.as_str(), &mut folded);
        fold_into(person.address.as_str(), &mut folded);
    }
    folded
}

/// A number no document has: the first free one from the second the message was received in.
fn free_docid(connection: &Connection, received_at: Timestamp) -> Result<i64, SearchError> {
    let first = first_docid(received_at);
    let mut free = first;
    let mut statement = connection.prepare_cached(
        "SELECT docid FROM search_documents WHERE docid BETWEEN ? AND ? ORDER BY docid",
    )?;
    let mut taken = statement.query([first, first + SLACK - 1])?;
    while let Some(row) = taken.next()? {
        if row.get::<_, i64>(0)? != free {
            break;
        }
        free += 1;
    }
    if free < first + SLACK {
        Ok(free)
    } else {
        Err(SearchError::TimeIsFull)
    }
}

/// Takes messages out of the index; those not in it are ignored. Messages deleted from the database
/// leave it by themselves.
///
/// # Errors
///
/// SQLite's.
pub fn remove(connection: &Connection, messages: &[MessageId]) -> Result<(), SearchError> {
    in_transaction(connection, || {
        for message in messages {
            for sql in [
                "DELETE FROM search_documents WHERE message_id = ?",
                "DELETE FROM search_categories WHERE message_id = ?",
            ] {
                connection.prepare_cached(sql)?.execute([message.raw()])?;
            }
        }
        Ok(())
    })
}

/// Replaces the categories a message is found by.
///
/// # Errors
///
/// SQLite's, among them a message that is not in the database.
pub fn set_categories(
    connection: &Connection,
    message: MessageId,
    categories: &[&str],
) -> Result<(), SearchError> {
    in_transaction(connection, || {
        connection
            .prepare_cached("DELETE FROM search_categories WHERE message_id = ?")?
            .execute([message.raw()])?;
        for category in categories {
            let mut name = fold(category);
            if name.is_empty() {
                continue;
            }
            // The space ends the last word: see `Test::Category`.
            name.push(' ');
            connection
                .prepare_cached(
                    "INSERT OR IGNORE INTO search_categories (message_id, name) VALUES (?, ?)",
                )?
                .execute(params![message.raw(), name])?;
        }
        Ok(())
    })
}

/// How far a message is indexed.
///
/// # Errors
///
/// SQLite's.
pub fn indexed(connection: &Connection, message: MessageId) -> Result<Indexed, SearchError> {
    let has_body = connection
        .prepare_cached("SELECT has_body FROM search_documents WHERE message_id = ?")?
        .query_row([message.raw()], |row| row.get::<_, bool>(0))
        .optional()?;
    Ok(match has_body {
        None => Indexed::No,
        Some(false) => Indexed::WithoutBody,
        Some(true) => Indexed::Fully,
    })
}

/// Up to `limit` messages of the database that are not in the index, the newest first: what is left
/// to do for mail that was there before the index was. It looks at every message, so it is a question
/// for a start or a batch, not for every change.
///
/// # Errors
///
/// SQLite's.
pub fn missing(connection: &Connection, limit: u32) -> Result<Vec<MessageId>, SearchError> {
    let mut statement = connection.prepare_cached(
        "SELECT m.id FROM messages AS m
         WHERE NOT EXISTS (SELECT 1 FROM search_documents AS d WHERE d.message_id = m.id)
         ORDER BY m.received_at DESC, m.id DESC LIMIT ?",
    )?;
    let ids = statement.query_map([limit], |row| row.get::<_, i64>(0))?;
    let mut messages = Vec::new();
    for id in ids {
        messages.extend(MessageId::from_raw(id?));
    }
    Ok(messages)
}

/// Does a part of the work that keeps the index small and fast, about `pages` database pages of it, and
/// says whether there was any. New messages are added in small pieces and deleted ones only marked;
/// this merges the pieces and drops what was deleted. For idle moments, repeated until it says `false`;
/// SQLite does the most necessary part by itself with every change.
///
/// # Errors
///
/// SQLite's.
pub fn tidy(connection: &Connection, pages: u16) -> Result<bool, SearchError> {
    let before = connection.total_changes();
    // Negative: also begin a merge that the thresholds would leave for later.
    connection
        .prepare_cached("INSERT INTO search_index (search_index, rank) VALUES ('merge', ?)")?
        .execute([-i64::from(pages)])?;
    // FTS5's documented sign that nothing was left to do: fewer than two changes.
    Ok(connection.total_changes() - before >= 2)
}

/// A search as SQL, up to its order.
struct Statement {
    sql: String,
    values: Vec<Value>,
    /// Whether the index is part of it.
    in_index: bool,
}

impl LocalQuery {
    /// `SELECT`s message and docid of everything that matches, the newest first.
    fn newest(&self, after: Option<Position>) -> Statement {
        let mut statement = self.select(
            "d.message_id, d.docid",
            &(i64::MIN..after.map_or(i64::MAX, |position| position.0)),
        );
        statement.sql.push_str(if statement.in_index {
            " ORDER BY search_index.rowid DESC"
        } else {
            " ORDER BY d.docid DESC"
        });
        statement
    }

    /// `SELECT columns` from everything that matches and has a docid in `span`.
    fn select(&self, columns: &str, span: &Range<i64>) -> Statement {
        let bounds = [
            Value::Integer(self.docids.start.max(span.start)),
            Value::Integer(self.docids.end.min(span.end)),
        ];
        let mut sql = format!("SELECT {columns} FROM ");
        let mut values = Vec::new();
        // The unary plus and CROSS JOIN keep SQLite from choosing another order of the tables: the
        // index (or the documents) in the order of docids, and one lookup in the others for each.
        let docid = if let Some(wanted) = &self.wanted {
            sql.push_str(
                "search_index CROSS JOIN search_documents AS d ON d.docid = search_index.rowid",
            );
            values.push(Value::Text(match &self.unwanted {
                Some(unwanted) => format!("({wanted}) NOT ({unwanted})"),
                None => wanted.clone(),
            }));
            "search_index.rowid"
        } else {
            sql.push_str("search_documents AS d");
            "d.docid"
        };
        if self
            .conditions
            .iter()
            .any(super::local::Condition::reads_message)
        {
            sql.push_str(" CROSS JOIN messages AS m ON m.id = d.message_id");
        }
        sql.push_str(" WHERE ");
        if self.wanted.is_some() {
            sql.push_str("search_index MATCH ? AND ");
        }
        sql.push_str(docid);
        sql.push_str(" >= ? AND ");
        sql.push_str(docid);
        sql.push_str(" < ?");
        values.extend(bounds);
        if let (None, Some(unwanted)) = (&self.wanted, &self.unwanted) {
            sql.push_str(
                " AND d.docid NOT IN (SELECT rowid FROM search_index WHERE search_index MATCH ?)",
            );
            values.push(Value::Text(unwanted.clone()));
        }
        for condition in &self.conditions {
            sql.push_str(" AND ");
            condition.write(&mut sql, &mut values);
        }
        Statement {
            sql,
            values,
            in_index: self.wanted.is_some(),
        }
    }
}

impl Statement {
    fn hits(mut self, connection: &Connection, limit: u32) -> Result<Vec<Hit>, SearchError> {
        self.sql.push_str(" LIMIT ?");
        self.values.push(Value::Integer(i64::from(limit)));
        let mut statement = connection.prepare_cached(&self.sql)?;
        let mut rows = statement.query(params_from_iter(self.values))?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(message) = MessageId::from_raw(row.get(0)?) {
                hits.push(Hit {
                    message,
                    position: Position(row.get(1)?),
                });
            }
        }
        Ok(hits)
    }
}

/// Finds messages, the newest first: at most `limit` of them, after a place (the last hit of the window
/// before) or from the top.
///
/// # Errors
///
/// SQLite's.
pub fn search(
    connection: &Connection,
    query: &LocalQuery,
    after: Option<Position>,
    limit: u32,
) -> Result<Vec<Hit>, SearchError> {
    query.newest(after).hits(connection, limit)
}

/// Finds the messages that match best, at most `limit`: where the words are in the subject or the
/// sender, are rare, and are much of a short text. Among equals, and when the query has no words, the
/// newest come first. It has to weigh every match, so it takes longer than [`search`] for common
/// words; [`spans`] and [`weigh`] do the same on several connections side by side.
///
/// # Errors
///
/// SQLite's.
pub fn search_best(
    connection: &Connection,
    query: &LocalQuery,
    limit: u32,
) -> Result<Vec<Hit>, SearchError> {
    if query.wanted.is_none() {
        return search(connection, query, None, limit);
    }
    let all = weigh(connection, query, &Span(EVERYWHERE), limit)?;
    Ok(best_of(&[all], limit))
}

/// A part of the index that is weighed by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span(Range<i64>);

/// A match and how well it matches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weighed {
    hit: Hit,
    /// SQLite's: the smaller, the better.
    score: f64,
}

impl Weighed {
    /// The better before the worse, and of equals the newer first.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.score
            .total_cmp(&other.score)
            .then(other.hit.position.0.cmp(&self.hit.position.0))
    }
}

/// Up to `most` spans of the index with about as many documents in each, which together are all of it. A single one when `query` has too few
/// matches to be worth more, or has no words to weigh.
///
/// # Errors
///
/// SQLite's.
pub fn spans(
    connection: &Connection,
    query: &LocalQuery,
    most: u32,
) -> Result<Vec<Span>, SearchError> {
    let whole = vec![Span(EVERYWHERE)];
    if most < 2 || query.wanted.is_none() || count(connection, query, MANY)? < MANY {
        return Ok(whole);
    }
    let bounds = params![query.docids.start, query.docids.end];
    let documents: i64 = connection
        .prepare_cached("SELECT count(*) FROM search_documents WHERE docid >= ? AND docid < ?")?
        .query_row(bounds, |row| row.get(0))?;
    let step = documents / i64::from(most);
    let mut next = connection.prepare_cached(
        "SELECT docid FROM search_documents WHERE docid >= ? ORDER BY docid LIMIT 1 OFFSET ?",
    )?;
    let mut spans = Vec::new();
    let (mut start, mut from) = (i64::MIN, query.docids.start);
    for _ in 1..most {
        let end: Option<i64> = next.query_row([from, step], |row| row.get(0)).optional()?;
        let Some(end) = end else { break };
        spans.push(Span(start..end));
        (start, from) = (end, end);
    }
    spans.push(Span(start..i64::MAX));
    Ok(spans)
}

/// The best matches of a span, at most `limit`, in no order. [`best_of`] makes one result of those of all spans.
///
/// Every connection must see the same state of the database: how much a word counts depends on all documents.
///
/// # Errors
///
/// SQLite's.
pub fn weigh(
    connection: &Connection,
    query: &LocalQuery,
    span: &Span,
    limit: u32,
) -> Result<Vec<Weighed>, SearchError> {
    let Statement { sql, values, .. } =
        query.select(&format!("d.message_id, d.docid, {SCORE}"), &span.0);
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query(params_from_iter(values))?;
    // Not `ORDER BY … LIMIT`: keeping the best ten thousand in order while they come takes SQLite as long as the weighing.
    let mut all = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(message) = MessageId::from_raw(row.get(0)?) {
            all.push(Weighed {
                hit: Hit {
                    message,
                    position: Position(row.get(1)?),
                },
                score: row.get(2)?,
            });
        }
    }
    keep_best(&mut all, limit);
    Ok(all)
}

/// Leaves the best `limit`, in no order.
fn keep_best(all: &mut Vec<Weighed>, limit: u32) {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    if limit < all.len() {
        all.select_nth_unstable_by(limit, Weighed::order);
        all.truncate(limit);
    }
}

/// The best `limit` of the matches of all spans, the best first: what [`search_best`] finds.
#[must_use]
pub fn best_of(parts: &[Vec<Weighed>], limit: u32) -> Vec<Hit> {
    let mut all = parts.concat();
    keep_best(&mut all, limit);
    all.sort_unstable_by(Weighed::order);
    all.into_iter().map(|weighed| weighed.hit).collect()
}

/// How many messages match, counting no further than `most`.
///
/// # Errors
///
/// SQLite's.
pub fn count(connection: &Connection, query: &LocalQuery, most: u32) -> Result<u32, SearchError> {
    let Statement {
        sql, mut values, ..
    } = query.select("1", &EVERYWHERE);
    values.push(Value::Integer(i64::from(most)));
    let sql = format!("SELECT count(*) FROM ({sql} LIMIT ?)");
    let mut statement = connection.prepare_cached(&sql)?;
    Ok(statement.query_row(params_from_iter(values), |row| row.get(0))?)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use jiff::civil::date;
    use my_mail_model::{Folder, FolderId, FolderName, FolderRole};

    use super::*;
    use crate::{Calendar, Places, Query, Weekday};

    /// What SQLite's own `ORDER BY … LIMIT` gives, as it was asked before the weighing was divided.
    fn by_sqlite(connection: &Connection, query: &LocalQuery, limit: u32) -> Vec<Hit> {
        let mut statement = query.select("d.message_id, d.docid", &EVERYWHERE);
        let order = format!(" ORDER BY {SCORE}, search_index.rowid DESC");
        statement.sql.push_str(&order);
        statement.hits(connection, limit).unwrap()
    }

    /// The spans that end before these docids.
    fn cut(mut ends: Vec<i64>) -> Vec<Span> {
        ends.sort_unstable();
        ends.insert(0, i64::MIN);
        ends.push(i64::MAX);
        ends.windows(2).map(|two| Span(two[0]..two[1])).collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

        /// However it is divided, the best matches are the same ones in the same order.
        #[test]
        fn the_best_are_the_same_however_they_are_weighed(
            texts in prop::collection::vec(
                (prop::collection::vec(0_usize..5, 0..4), prop::collection::vec(0_usize..5, 0..12), 0_i64..6),
                1..40,
            ),
            ends in prop::collection::vec(0_i64..7, 0..4),
            limit in 0_u32..45,
        ) {
            const WORDS: [&str; 5] = ["plan", "plane", "pla", "budget", "to"];
            let connection = Connection::open_in_memory().unwrap();
            connection.execute_batch("CREATE TABLE messages (id INTEGER PRIMARY KEY);").unwrap();
            connection.execute_batch(SCHEMA).unwrap();
            connection.execute_batch(THREE_LETTERS).unwrap();
            let line = |words: &[usize]| words.iter().map(|&at| WORDS[at]).collect::<Vec<_>>().join(" ");
            for (id, (subject, body, second)) in (1..).zip(&texts) {
                connection.execute("INSERT INTO messages VALUES (?)", [id]).unwrap();
                index(&connection, &[Document {
                    message: MessageId::from_raw(id).unwrap(),
                    received_at: Timestamp::from_unix_millis(second * 1000),
                    subject: &line(subject),
                    from: &[],
                    to: &[],
                    cc: &[],
                    body: Body::Text(&line(body)),
                    attachments: &[],
                }]).unwrap();
            }
            let now = date(2026, 12, 22).at(9, 0, 0, 0).in_tz("UTC").unwrap();
            let calendar = Calendar::at(&now, Weekday::Monday);
            let places = Places { accounts: &[], folders: &[] };
            let spans = cut(ends.iter().map(|second| second << SECOND_BITS).collect());
            for text in ["plan", "pl", "plan budget", "to -plane", "subject:pla", "\"plan to\""] {
                let query = LocalQuery::new(&Query::parse(text), &places, &calendar);
                let expected = by_sqlite(&connection, &query, limit);
                prop_assert_eq!(&search_best(&connection, &query, limit).unwrap(), &expected, "{}", text);
                let parts = spans.iter().map(|span| weigh(&connection, &query, span, limit).unwrap());
                prop_assert_eq!(&best_of(&parts.collect::<Vec<_>>(), limit), &expected, "{}", text);
            }
        }
    }

    /// Few matches are weighed at once; many in spans that lie side by side, with as many documents each.
    #[test]
    fn many_matches_are_divided() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE messages (id INTEGER PRIMARY KEY);")
            .unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection
            .execute_batch(&format!(
                "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {MANY})
                 INSERT INTO messages SELECT i FROM n;
                 INSERT INTO search_documents SELECT id, id, 0, 0 FROM messages;
                 INSERT INTO search_index (rowid, subject)
                     SELECT id, iif(id = 1, 'plan rare', 'plan') FROM messages;"
            ))
            .unwrap();
        let now = date(2026, 12, 22).at(9, 0, 0, 0).in_tz("UTC").unwrap();
        let calendar = Calendar::at(&now, Weekday::Monday);
        let places = Places {
            accounts: &[],
            folders: &[],
        };
        let of = |text: &str, most| {
            let query = LocalQuery::new(&Query::parse(text), &places, &calendar);
            spans(&connection, &query, most).unwrap()
        };
        let whole = cut(Vec::new());
        assert_eq!(of("plan", 4), cut(vec![5001, 10_001, 15_001]));
        assert_eq!(of("plan", 1), whole);
        assert_eq!(of("rare", 4), whole);
        assert_eq!(of("", 4), whole);
    }

    /// Every search reads in the order of docids: nothing is sorted, and what `messages` says is read
    /// from its indexes, never from its rows, which are scattered over the disk.
    #[test]
    fn the_newest_come_without_sorting() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE messages (id INTEGER PRIMARY KEY, folder_id INTEGER, received_at INTEGER,
                                        is_read INTEGER);
                 CREATE INDEX by_date ON messages (folder_id, received_at);
                 CREATE INDEX unread ON messages (folder_id, received_at) WHERE is_read = 0;",
            )
            .unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        let folder = Folder {
            id: FolderId::from_raw(1).unwrap(),
            account: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            server_id: "a".parse().unwrap(),
            parent: None,
            name: FolderName::new("Inbox"),
            role: FolderRole::Inbox,
            unread: 0,
            total: 0,
            hidden: false,
        };
        let places = Places {
            accounts: &[],
            folders: &[folder],
        };
        let now = date(2026, 12, 22).at(9, 0, 0, 0).in_tz("UTC").unwrap();
        let calendar = Calendar::at(&now, Weekday::Monday);
        for text in [
            "plan",
            "plan is:unread in:inbox",
            "",
            "is:unread in:inbox",
            "-plan category:red on:monday on:friday",
        ] {
            let query = LocalQuery::new(&Query::parse(text), &places, &calendar);
            let statement = query.newest(None);
            let mut explain = connection
                .prepare(&format!("EXPLAIN QUERY PLAN {}", statement.sql))
                .unwrap();
            let steps: Vec<String> = explain
                .query_map(params_from_iter(statement.values), |row| row.get(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let plan = steps.join("\n");
            assert!(!plan.contains("TEMP B-TREE"), "{text}: {plan}");
            assert!(!plan.contains("SEARCH m "), "{text}: {plan}");
            let mut of_messages = steps.iter().filter(|step| step.contains(" messages"));
            assert!(
                of_messages.all(|step| step.contains("USING COVERING INDEX")),
                "{text}: {plan}"
            );
            assert_eq!(
                plan.contains("COVERING INDEX unread"),
                text.contains("is:"),
                "{text}: {plan}"
            );
        }
    }
}
