//! Working off `search_queue`: the messages whose words are not in the index yet, or not as they
//! are now.
//!
//! A piece of the work has three steps, so that the store's thread is never held long: what the
//! messages say is read from the database, their texts are read from their files and made plain on
//! the blocking pool, and then they are indexed in one transaction. A message that changed in between
//! is left in the queue.

use std::path::Path;
use std::sync::Arc;

use my_mail_model::{ClaimedAddress, DisplayName, Mailbox, MessageId, Timestamp};
use my_mail_sanitize::Limits;
use my_mail_search::{Body, Document, MAX_BODY_BYTES, SearchError};
use rusqlite::{Connection, params};
use sha2::{Digest as _, Sha256};

use crate::bodies::begin;
use crate::contents::{Contents, Hash};
use crate::db::Db;
use crate::{Store, StoreError, calendars, contacts, opened_texts};

/// The most messages of one piece.
const PIECE: i64 = 200;

/// The most text of one piece, in bytes as it is stored. The lists wait for a piece, so it is small; a
/// larger one is indexed faster (the numbers: ARCHITECTURE §6.1). One message can have more.
const PIECE_BYTES: u64 = 64 * 1024;

/// How many pages of the index one step of tidying works on.
const TIDY_PAGES: u16 = 200;

/// A message of the queue and what it says.
pub(super) struct Waiting {
    id: MessageId,
    news: i64,
    received_at: Timestamp,
    subject: String,
    from: Vec<Mailbox>,
    to: Vec<Mailbox>,
    cc: Vec<Mailbox>,
    categories: Vec<String>,
    attachments: Vec<String>,
    /// The file with its text, whether that is HTML, and its size.
    body: Option<(Hash, bool, u64)>,
    /// What it had in it when it was indexed.
    before: Option<[u8; 32]>,
    print: [u8; 32],
    /// The text of a draft that only this computer has, as HTML.
    draft: Option<String>,
    /// What was inside of it when it was opened, where the user wants to find it by that ([`crate::OpenedTexts`]).
    opened: Option<String>,
    /// Its text, once it was read.
    text: Option<String>,
    /// The beginning of it, which the list shows, for while the text is not here.
    preview: String,
}

impl Waiting {
    fn is_indexed(&self) -> bool {
        self.before == Some(self.print)
    }

    fn has_text(&self) -> bool {
        self.body.is_some() || self.draft.is_some() || self.opened.is_some()
    }

    /// A hash of everything that is indexed of it as text.
    fn print_of(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        let mut add = |part: &[u8]| {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        };
        add(&self.received_at.unix_millis().to_le_bytes());
        add(self.subject.as_bytes());
        for people in [&self.from, &self.to, &self.cc] {
            add(&(people.len() as u64).to_le_bytes());
            for person in people {
                add(person.name.as_str().as_bytes());
                add(person.address.as_str().as_bytes());
            }
        }
        if let Some(opened) = &self.opened {
            add(b"opened");
            add(opened.as_bytes());
        }
        match (&self.body, &self.draft) {
            (_, Some(html)) => add(html.as_bytes()),
            (Some((content, is_html, _)), None) => {
                add(&content.0);
                add(&[u8::from(*is_html)]);
            }
            (None, None) => add(self.preview.as_bytes()),
        }
        for name in &self.attachments {
            add(name.as_bytes());
        }
        hash.finalize().into()
    }

    /// Reads its text. A file that is broken or cannot be read is as good as none: the message is found
    /// by its beginning and the rest, and by its text when that was fetched again.
    fn read_text(&mut self, contents: &Contents) {
        if let Some(html) = self.draft.take() {
            self.text = Some(plain(&html));
            return;
        }
        if let Some(opened) = self.opened.take() {
            // What is around it, "This message is encrypted", says nothing.
            self.text = Some(opened);
            return;
        }
        let Some((hash, is_html, _)) = self.body else {
            return;
        };
        let content = match contents.read(hash) {
            Ok(content) => content.and_then(|content| String::from_utf8(content).ok()),
            Err(error) => {
                tracing::warn!(%error, "a message is indexed without its text");
                None
            }
        };
        self.text = content.map(|content| if is_html { plain(&content) } else { content });
    }
}

/// The text an HTML body shows, as much of it as is indexed.
pub(crate) fn plain(html: &str) -> String {
    let limits = Limits {
        max_output_bytes: MAX_BODY_BYTES,
        ..Limits::default()
    };
    my_mail_sanitize::plain_text(html, &limits)
}

impl Store {
    /// Does a piece of what waits to be indexed, the newest mail first, and says whether more is left.
    /// Lists, and the sync, are served in between; whoever has nothing better to do calls it until it
    /// says `false`.
    ///
    /// Before that it deletes what is left of calendars and address books that went away (deleted, another server), also a piece at a time: it is
    /// called after every change of servers, too.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]. What was to be indexed still waits then.
    pub async fn index_waiting(&self) -> Result<bool, StoreError> {
        if self.drop_left_calendars().await? || self.drop_left_places().await? {
            return Ok(true);
        }
        // Events are few, and mail can take many minutes after an account was added.
        let has_events = self.index_events().await?;
        let piece = self
            .call(|connection, path| {
                let db = Db::new(connection, path);
                if !db.exists("SELECT 1 FROM search_queue", [])? {
                    return Ok(None);
                }
                take(connection, path).map(Some)
            })
            .await?;
        let Some(mut piece) = piece else {
            return Ok(has_events);
        };
        if piece
            .iter()
            .any(|message| message.has_text() && !message.is_indexed())
        {
            let contents = Arc::clone(self.contents());
            piece = tokio::task::spawn_blocking(move || {
                for message in piece.iter_mut().filter(|message| !message.is_indexed()) {
                    message.read_text(&contents);
                }
                piece
            })
            .await
            .map_err(|_| StoreError::Interrupted)?;
        }
        self.call(move |connection, path| {
            write(connection, path, piece)?;
            let has_mail = Db::new(connection, path).exists("SELECT 1 FROM search_queue", [])?;
            Ok(has_events || has_mail)
        })
        .await
    }

    /// How many messages wait to be indexed: until it is none, a search may miss some.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn waiting_to_be_indexed(&self) -> Result<u32, StoreError> {
        self.call(|connection, path| {
            Db::new(connection, path).count("SELECT count(*) FROM search_queue", [])
        })
        .await
    }

    /// Puts messages that are not in the index, and do not wait to be, back in the queue; how many. There
    /// are none unless one could not be indexed; it looks at every message, so it is for the start.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn index_missing(&self) -> Result<usize, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let events = calendars::index_missing(db)?;
            let mail = db.run(
                "INSERT INTO search_queue (message_id, received_at)
                 SELECT m.id, m.received_at FROM messages m
                 WHERE NOT EXISTS (SELECT 1 FROM search_documents d WHERE d.message_id = m.id)
                 ON CONFLICT (message_id) DO NOTHING",
                [],
            )?;
            Ok(events + mail)
        })
        .await
    }

    /// Does a part of the work that keeps the index small and fast, and takes the words of deleted
    /// mail out of its file; says whether more is left. For idle moments.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn tidy_index(&self) -> Result<bool, StoreError> {
        self.call(|connection, path| {
            let has_mail = my_mail_search::tidy(connection, TIDY_PAGES)
                .map_err(|error| problem(path, error))?;
            let db = Db::new(connection, path);
            let has_events = calendars::tidy(db, TIDY_PAGES)?;
            let has_contacts = contacts::tidy(db, TIDY_PAGES)?;
            Ok(has_events || has_contacts || has_mail)
        })
        .await
    }
}

/// An error of the index as one of the store's.
pub(crate) fn problem(path: &Path, error: SearchError) -> StoreError {
    match error {
        SearchError::Sqlite(error) => StoreError::from_sqlite(path, error),
        // Only while indexing, where it is handled.
        _ => StoreError::InvalidRow {
            path: path.to_path_buf(),
            table: "search_documents",
            column: "docid",
        },
    }
}

fn mailbox(name: Option<String>, address: Option<String>) -> Option<Mailbox> {
    Some(Mailbox {
        name: DisplayName::new(&name?),
        address: ClaimedAddress::new(&address?),
    })
}

/// The next piece of the queue: at least one message, and no more text than [`PIECE_BYTES`].
pub(super) fn take(connection: &Connection, path: &Path) -> Result<Vec<Waiting>, StoreError> {
    let db = Db::new(connection, path);
    let rows = db.all(
        "SELECT q.message_id, q.news, coalesce(m.arrived_at, m.received_at), m.subject, m.from_name, \
         m.from_address, m.sender_name, m.sender_address, b.content, b.kind, c.size, p.print, m.preview, \
         d.body, d.id \
         FROM search_queue q JOIN messages m ON m.id = q.message_id \
         LEFT JOIN message_bodies b ON b.message_id = q.message_id \
         LEFT JOIN contents c ON c.hash = b.content \
         LEFT JOIN search_prints p ON p.message_id = q.message_id \
         LEFT JOIN drafts d ON m.server_id LIKE 'my-mail:draft:%' \
           AND d.id = CAST(substr(m.server_id, 15) AS INTEGER) \
         ORDER BY q.received_at DESC, q.message_id DESC LIMIT ?1",
        [PIECE],
        |row| {
            let from = mailbox(row.get(4)?, row.get(5)?);
            let sender = mailbox(row.get(6)?, row.get(7)?).filter(|sender| Some(sender) != from.as_ref());
            let content: Option<[u8; 32]> = row.get(8)?;
            let kind: Option<i64> = row.get(9)?;
            let size: Option<i64> = row.get(10)?;
            let size = size.and_then(|size| u64::try_from(size).ok()).unwrap_or(0);
            let Some(id) = MessageId::from_raw(row.get(0)?) else {
                return Ok(None);
            };
            let draft: Option<i64> = row.get(14)?;
            Ok(Some((draft, Waiting {
                id,
                news: row.get(1)?,
                received_at: Timestamp::from_unix_millis(row.get(2)?),
                subject: row.get(3)?,
                from: from.into_iter().chain(sender).collect(),
                to: Vec::new(),
                cc: Vec::new(),
                categories: Vec::new(),
                attachments: Vec::new(),
                body: content.map(|content| (Hash(content), kind != Some(0), size)),
                before: row.get(11)?,
                print: [0; 32],
                draft: row.get(13)?,
                opened: None,
                text: None,
                preview: row.get(12)?,
            })))
        },
    )?;
    let mut piece = Vec::new();
    let mut bytes = 0_u64;
    for (draft, mut message) in rows.into_iter().flatten() {
        let id = message.id.raw();
        let people = db.all(
            "SELECT kind, name, address FROM recipients WHERE message_id = ?1 ORDER BY kind, position",
            [id],
            |row| Ok((row.get::<_, i64>(0)?, mailbox(row.get(1)?, row.get(2)?))),
        )?;
        for (kind, person) in people {
            let line = if kind == 0 {
                &mut message.to
            } else {
                &mut message.cc
            };
            line.extend(person);
        }
        message.categories = db.all(
            "SELECT name FROM message_categories WHERE message_id = ?1 ORDER BY position",
            [id],
            |row| row.get(0),
        )?;
        // What is part of the text has a name nobody gave it ("image001.png").
        message.attachments = db.all(
            "SELECT name FROM message_attachments WHERE message_id = ?1 AND is_inline = 0 \
             ORDER BY position",
            [id],
            |row| row.get(0),
        )?;
        if let Some(draft) = draft {
            message.attachments = db.all(
                "SELECT name FROM draft_files WHERE draft_id = ?1 AND dropped = 0 \
                 AND content_id IS NULL ORDER BY id",
                [draft],
                |row| row.get(0),
            )?;
        }
        message.opened = opened_texts::text_of(db, id)?;
        message.print = message.print_of();
        if !message.is_indexed() {
            bytes += message.body.as_ref().map_or(0, |(_, _, size)| *size);
            bytes += message.draft.as_ref().map_or(0, |html| html.len() as u64);
            bytes += message.opened.as_ref().map_or(0, |text| text.len() as u64);
        }
        let full = bytes > PIECE_BYTES;
        if full && !piece.is_empty() {
            break;
        }
        piece.push(message);
    }
    Ok(piece)
}

/// Indexes a piece, in one transaction, and takes it out of the queue.
pub(super) fn write(
    connection: &mut Connection,
    path: &Path,
    mut piece: Vec<Waiting>,
) -> Result<(), StoreError> {
    let transaction = begin(connection, path)?;
    let db = Db::new(&transaction, path);
    // In the order the index is written in (see `my_mail_search::index`).
    piece.sort_by_key(|message| (message.received_at, message.id));
    for message in piece {
        let id = message.id.raw();
        // Something new is known of it, or it is gone.
        if db.run(
            "DELETE FROM search_queue WHERE message_id = ?1 AND news = ?2",
            [id, message.news],
        )? == 0
        {
            continue;
        }
        let categories: Vec<&str> = message.categories.iter().map(String::as_str).collect();
        my_mail_search::set_categories(&transaction, message.id, &categories)
            .map_err(|error| problem(path, error))?;
        if message.is_indexed() {
            continue;
        }
        let attachments: Vec<&str> = message.attachments.iter().map(String::as_str).collect();
        let document = Document {
            message: message.id,
            received_at: message.received_at,
            subject: &message.subject,
            from: &message.from,
            to: &message.to,
            cc: &message.cc,
            body: message
                .text
                .as_deref()
                .map_or(Body::Preview(&message.preview), Body::Text),
            attachments: &attachments,
        };
        match my_mail_search::index(&transaction, &[document]) {
            Ok(()) => {
                db.run(
                    "INSERT OR REPLACE INTO search_prints (message_id, print) VALUES (?1, ?2)",
                    params![id, message.print],
                )?;
            }
            Err(SearchError::TimeIsFull) => {
                // Hundreds of thousands of messages of one second. It must not stop the others.
                tracing::warn!("a message has no place left in the index; it is not searched");
                db.run("DELETE FROM search_prints WHERE message_id = ?1", [id])?;
            }
            Err(error) => return Err(problem(path, error)),
        }
    }
    transaction
        .commit()
        .map_err(|error| StoreError::from_sqlite(path, error))
}
