//! Searching what is stored, on the reader's connection.

use std::collections::HashMap;

use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, Folder, FolderId, FolderName, FolderRole, Mailbox,
    MessageId, MessageSummary, RemoteMessage, ServerId, Timestamp,
};
use my_mail_search::{
    Calendar, Field, Filter, Highlighter, Hit, LocalQuery, Places, Query, Snippet, Term,
};
use rusqlite::params;
use tokio::task::JoinSet;

use super::fill::{plain, problem};
use super::weigh::best;
use crate::bodies::begin;
use crate::contents::Hash;
use crate::db::Db;
use crate::list::thrown_away;
use crate::messages::Written;
use crate::sync::Scope;
use crate::{Store, StoreError, accounts, folders, messages, opened_texts, sync};

/// The most messages one search finds. Nobody reads that far, and what is said of the number
/// ("more than 10,000") is as good as the exact one.
pub const MAX_FOUND: u32 = 10_000;

/// How long the part of a message shown with a result is, in characters: two of the list's lines
/// (`Preview` has 255).
pub const SNIPPET_CHARS: usize = 200;

/// How many of the newest matches people are gathered from.
const PEOPLE_FROM: u32 = 300;

/// What to search for, and the day it is where the user is.
#[derive(Debug, Clone)]
pub struct MailQuery {
    /// What was typed.
    pub query: Query,
    /// What "last week" means.
    pub calendar: Calendar,
}

/// The order of the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchOrder {
    /// By time.
    #[default]
    Newest,
    /// By how well they match. It weighs every match, so it is slower for common words.
    Best,
}

/// A message that was found, as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMessage {
    /// The message.
    pub message: MessageSummary,
    /// The name of its folder.
    pub folder: FolderName,
    /// The role of its folder.
    pub role: FolderRole,
    /// How many messages of its conversation are in its folder; 1 for one of its own.
    pub conversation_count: u32,
    /// The part of its text that matches; `None` when the text does not, or is not here.
    pub snippet: Option<Snippet>,
}

/// Somebody the found mail is from or to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundPerson {
    /// The name in the newest of that mail, and the address.
    pub mailbox: Mailbox,
    /// In how many of the messages looked at.
    pub messages: u32,
}

/// A folder some of the found mail is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderOfResults {
    /// The folder.
    pub folder: Folder,
    /// How many of the messages are in it.
    pub messages: u32,
}

/// A found message and its text.
type Located = (FoundMessage, Option<Within>);

/// Where the text of a message is.
enum Within {
    /// In this file, and whether that is HTML.
    Kept(Hash, bool),
    /// What was inside of an encrypted one ([`crate::OpenedTexts`]).
    Opened(String),
}

impl Store {
    /// Finds messages, at most `limit` and never more than [`MAX_FOUND`]. Accounts whose removal is
    /// pending are left out. Dropping the future ends the search.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn find_messages(
        &self,
        search: MailQuery,
        order: SearchOrder,
        limit: u32,
    ) -> Result<Vec<MessageId>, StoreError> {
        self.reader()
            .read_beside(move |connection, path, beside| {
                let db = Db::new(connection, path);
                let query = local(db, &search)?;
                let limit = limit.min(MAX_FOUND);
                match order {
                    SearchOrder::Newest => find(db, &query, limit),
                    SearchOrder::Best => shown(db, limit, |asked| best(db, &query, asked, beside)),
                }
            })
            .await
    }

    /// What is shown of found messages, in the order of `ids`; those that are gone, or were drafts
    /// the user threw away, are left out. `marks`
    /// is what was searched for: the part of a text shown is the one around its first match.
    ///
    /// It needs a Tokio runtime, whose blocking pool reads the texts.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn found_messages(
        &self,
        ids: Vec<MessageId>,
        marks: Highlighter,
    ) -> Result<Vec<FoundMessage>, StoreError> {
        let in_text = marks.looks_in(Field::Body);
        let first = marks.clone();
        let located = self
            .reader()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                // The server finds those too, and one may be thrown away since it was found.
                let hidden = thrown_away(db)?;
                let mut found = Vec::with_capacity(ids.len());
                for id in ids.into_iter().filter(|id| !hidden.contains(id)) {
                    found.extend(locate(db, id, in_text.then_some(&first))?);
                }
                Ok(found)
            })
            .await?;
        // The texts are files: read beside each other, and put back in their places.
        let mut reading = JoinSet::new();
        let mut found = Vec::with_capacity(located.len());
        for (at, (message, text)) in located.into_iter().enumerate() {
            found.push(message);
            if let Some(Within::Opened(text)) = &text {
                let marks = marks.clone();
                let text = text.clone();
                reading.spawn_blocking(move || {
                    Some((at, marks.snippet(Field::Body, &text, SNIPPET_CHARS)?))
                });
            } else if let Some(Within::Kept(hash, is_html)) = text {
                let (contents, marks) = (std::sync::Arc::clone(self.contents()), marks.clone());
                reading.spawn_blocking(move || {
                    let content = match contents.read(hash) {
                        Ok(content) => String::from_utf8(content?).ok()?,
                        Err(error) => {
                            tracing::debug!(%error, "a text that was found cannot be shown");
                            return None;
                        }
                    };
                    let text = if is_html { plain(&content) } else { content };
                    Some((at, marks.snippet(Field::Body, &text, SNIPPET_CHARS)?))
                });
            }
        }
        while let Some(read) = reading.join_next().await {
            if let Some((at, snippet)) = read.map_err(|_| StoreError::Interrupted)?
                && let Some(message) = found.get_mut(at)
            {
                message.snippet = Some(snippet);
            }
        }
        Ok(found)
    }

    /// People whose name or address has every word of the search, from the newest mail from and to
    /// them, those with the most mail first; without the user's own addresses. Nobody when the search has no
    /// words.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn find_people(
        &self,
        search: MailQuery,
        limit: usize,
    ) -> Result<Vec<FoundPerson>, StoreError> {
        self.reader()
            .read(move |connection, path| people(Db::new(connection, path), &search, limit))
            .await
    }

    /// Who the newest found messages are from, those with the most first: the choices of "From".
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn senders_found(
        &self,
        search: MailQuery,
        limit: usize,
    ) -> Result<Vec<FoundPerson>, StoreError> {
        self.reader()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                let ids = find(db, &local(db, &search)?, PEOPLE_FROM)?;
                let mut tally = Tally::default();
                for id in ids {
                    tally.add_senders(db, id, &|_| true)?;
                }
                tally.first(db, limit)
            })
            .await
    }

    /// The folders the found messages are in, those with the most first: the choices of "Folder".
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn folders_found(
        &self,
        search: MailQuery,
        limit: usize,
    ) -> Result<Vec<FolderOfResults>, StoreError> {
        self.reader()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                let ids = find(db, &local(db, &search)?, MAX_FOUND)?;
                let mut counts: HashMap<i64, u32> = HashMap::new();
                for id in ids {
                    let folder = db.first(
                        "SELECT folder_id FROM messages WHERE id = ?1",
                        [id.raw()],
                        |row| row.get(0),
                    )?;
                    if let Some(folder) = folder {
                        *counts.entry(folder).or_default() += 1;
                    }
                }
                let mut counts: Vec<(i64, u32)> = counts.into_iter().collect();
                counts.sort_unstable_by_key(|&(folder, count)| (std::cmp::Reverse(count), folder));
                let mut found = Vec::new();
                for (folder, messages) in counts.into_iter().take(limit) {
                    let id = FolderId::from_raw(folder)
                        .ok_or_else(|| db.invalid("messages", "folder_id"))?;
                    if let Some(folder) = folders::get(connection, path, id)? {
                        found.push(FolderOfResults { folder, messages });
                    }
                }
                Ok(found)
            })
            .await
    }

    /// When the oldest message in the index was received; `None` while there is none. Those without a
    /// date (kept as of 1970) do not count.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn oldest_indexed(&self) -> Result<Option<Timestamp>, StoreError> {
        self.reader()
            .read(|connection, path| {
                Db::new(connection, path).first(
                    "SELECT received_at FROM search_documents WHERE received_at > 0 \
                     ORDER BY docid LIMIT 1",
                    [],
                    |row| row.get(0).map(Timestamp::from_unix_millis),
                )
            })
            .await
    }

    /// Which of the messages `server_ids` of `account` are here, by which ids, in the order given.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn stored_messages(
        &self,
        account: AccountId,
        server_ids: Vec<ServerId>,
    ) -> Result<Vec<Option<MessageId>>, StoreError> {
        self.reader()
            .read(move |connection, path| {
                let db = Db::new(connection, path);
                let account = account.to_string();
                server_ids
                    .iter()
                    .map(|server_id| {
                        let id = db.first(
                            "SELECT id FROM messages WHERE account_id = ?1 AND server_id = ?2",
                            [&account, server_id.as_str()],
                            |row| row.get(0),
                        )?;
                        Ok(id.and_then(MessageId::from_raw))
                    })
                    .collect()
            })
            .await
    }

    /// Stores a message the server found and the sync has not brought yet, in the folder the server has
    /// it in; the sync of that folder finds it there as one of its own. `None` when the folder is
    /// not known here, or the user deleted the message for good.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn keep_found_message(
        &self,
        account: AccountId,
        folder: ServerId,
        message: RemoteMessage,
    ) -> Result<Option<MessageId>, StoreError> {
        self.call(move |connection, path| {
            let transaction = begin(connection, path)?;
            let db = Db::new(&transaction, path);
            let key = account.to_string();
            let folder = db.first(
                "SELECT id FROM folders WHERE account_id = ?1 AND server_id = ?2",
                [&key, folder.as_str()],
                |row| row.get(0),
            )?;
            let Some(folder) = folder.and_then(FolderId::from_raw) else {
                return Ok(None);
            };
            let folder = folders::require(&transaction, path, folder)?;
            // As if the pass that is open, or was last, had seen it: a pass that ends removes what it
            // did not see and the folder does not have.
            let pass = sync::read(&transaction, path, Scope::Messages, &folder.id.raw())?
                .map_or(0, |row| row.pass);
            let id = match messages::upsert(&transaction, path, &key, &folder, &message, pass)? {
                Written::Added(id) => {
                    // The page of its folder will find it here, and not call it new.
                    crate::rules::note_new(db, &folder, id)?;
                    Some(id)
                }
                Written::Changed(id, _) => Some(id),
                Written::Deleted => None,
            };
            transaction
                .commit()
                .map_err(|error| StoreError::from_sqlite(path, error))?;
            Ok(id)
        })
        .await
    }
}

/// The accounts and every folder of them.
fn places(db: Db<'_>) -> Result<(Vec<my_mail_model::Account>, Vec<Folder>), StoreError> {
    let accounts = accounts::list(db.connection, db.path)?;
    let mut all = Vec::new();
    for account in &accounts {
        all.extend(folders::list(db.connection, db.path, account.id)?);
    }
    Ok((accounts, all))
}

fn local(db: Db<'_>, search: &MailQuery) -> Result<LocalQuery, StoreError> {
    let (accounts, folders) = places(db)?;
    let places = Places {
        accounts: &accounts,
        folders: &folders,
    };
    Ok(LocalQuery::new(&search.query, &places, &search.calendar))
}

/// The newest messages that match.
fn find(db: Db<'_>, query: &LocalQuery, limit: u32) -> Result<Vec<MessageId>, StoreError> {
    shown(db, limit, |asked| {
        my_mail_search::search(db.connection, query, None, asked)
            .map_err(|error| problem(db.path, error))
    })
}

/// The first `limit` of what `found` finds that are shown; it is told how many to look for.
fn shown(
    db: Db<'_>,
    limit: u32,
    found: impl FnOnce(u32) -> Result<Vec<Hit>, StoreError>,
) -> Result<Vec<MessageId>, StoreError> {
    // The index still has the drafts the user threw away, for that can be undone. They are few.
    let hidden = thrown_away(db)?;
    let asked = limit.saturating_add(u32::try_from(hidden.len()).unwrap_or(u32::MAX));
    Ok(found(asked)?
        .into_iter()
        .map(|hit| hit.message)
        .filter(|id| !hidden.contains(id))
        .take(limit as usize)
        .collect())
}

/// A found message as it is shown. Where its preview does not match what is looked for, its text might:
/// then the place of that comes with it.
fn locate(
    db: Db<'_>,
    id: MessageId,
    marks: Option<&Highlighter>,
) -> Result<Option<Located>, StoreError> {
    let Some(message) = messages::summary(db.connection, db.path, id)? else {
        return Ok(None);
    };
    let folder: Option<(String, String)> = db.first(
        "SELECT name, role FROM folders WHERE id = ?1",
        [message.folder.raw()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some((name, role)) = folder else {
        return Ok(None);
    };
    let role = folders::role_from_column(&role).ok_or_else(|| db.invalid("folders", "role"))?;
    let conversation_count = match &message.conversation {
        Some(conversation) => db.count(
            "SELECT count(*) FROM messages WHERE folder_id = ?1 AND conversation_id = ?2",
            params![message.folder.raw(), conversation.as_str()],
        )?,
        None => 1,
    };
    let mut text = None;
    if let Some(marks) = marks
        && marks
            .matches(Field::Body, message.preview.as_str())
            .is_empty()
    {
        text = match opened_texts::text_of(db, id.raw())? {
            Some(opened) => Some(Within::Opened(opened)),
            None => db.first(
                "SELECT content, kind FROM message_bodies WHERE message_id = ?1",
                [id.raw()],
                |row| {
                    let is_html = row.get::<_, i64>(1)? != 0;
                    Ok(Within::Kept(Hash(row.get(0)?), is_html))
                },
            )?,
        };
    }
    let found = FoundMessage {
        folder: FolderName::new(&name),
        role,
        conversation_count,
        snippet: marks
            .and_then(|marks| marks.snippet(Field::Body, message.preview.as_str(), SNIPPET_CHARS)),
        message,
    };
    Ok(Some((found, text)))
}

fn people(db: Db<'_>, search: &MailQuery, limit: usize) -> Result<Vec<FoundPerson>, StoreError> {
    // Each word on its own: they can be in any order, and some in the name, some in the address.
    let mut words = Vec::new();
    let mut longest: Option<&my_mail_search::Text> = None;
    for item in search
        .query
        .items()
        .iter()
        .filter(|item| !item.is_excluded())
    {
        let (Term::Word(text) | Term::Phrase(text)) = item.term() else {
            continue;
        };
        let word = Query::parse(&search.query.text()[item.range()]);
        let marks = Highlighter::new(&word);
        if marks.looks_in(Field::From) {
            words.push(marks);
            if longest.is_none_or(|known| known.as_str().len() < text.as_str().len()) {
                longest = Some(text);
            }
        }
    }
    let Some(longest) = longest else {
        return Ok(Vec::new());
    };
    let is_meant = |person: &Mailbox| {
        words.iter().all(|word| {
            [person.name.as_str(), person.address.as_str()]
                .iter()
                .any(|text| !word.matches(Field::From, text).is_empty())
        })
    };
    let nothing = Query::parse("");
    let mut tally = Tally::default();
    for filter in [Filter::From(longest.clone()), Filter::To(longest.clone())] {
        let query = MailQuery {
            query: Query::parse(&nothing.with(&filter)),
            calendar: search.calendar.clone(),
        };
        for id in find(db, &local(db, &query)?, PEOPLE_FROM)? {
            if matches!(filter, Filter::From(_)) {
                tally.add_senders(db, id, &is_meant)?;
            } else {
                tally.add_recipients(db, id, &is_meant)?;
            }
        }
    }
    tally.first(db, limit)
}

/// People counted by their address.
#[derive(Default)]
struct Tally {
    /// In the order they came first, which is the newest mail first.
    people: Vec<FoundPerson>,
    places: HashMap<String, usize>,
}

impl Tally {
    fn add(&mut self, person: Mailbox) {
        let key = person.address.key();
        if key.is_empty() {
            return;
        }
        if let Some(known) = self
            .places
            .get(&key)
            .and_then(|&place| self.people.get_mut(place))
        {
            known.messages += 1;
            if known.mailbox.name.as_str().is_empty() {
                known.mailbox.name = person.name;
            }
        } else {
            self.places.insert(key, self.people.len());
            self.people.push(FoundPerson {
                mailbox: person,
                messages: 1,
            });
        }
    }

    fn add_senders(
        &mut self,
        db: Db<'_>,
        id: MessageId,
        is_meant: &dyn Fn(&Mailbox) -> bool,
    ) -> Result<(), StoreError> {
        let from = db.first(
            "SELECT from_name, from_address FROM messages WHERE id = ?1 AND from_address IS NOT NULL",
            [id.raw()],
            person,
        )?;
        from.into_iter()
            .filter(is_meant)
            .for_each(|from| self.add(from));
        Ok(())
    }

    fn add_recipients(
        &mut self,
        db: Db<'_>,
        id: MessageId,
        is_meant: &dyn Fn(&Mailbox) -> bool,
    ) -> Result<(), StoreError> {
        let to = db.all(
            "SELECT name, address FROM recipients WHERE message_id = ?1 AND kind = 0",
            [id.raw()],
            person,
        )?;
        to.into_iter().filter(is_meant).for_each(|to| self.add(to));
        Ok(())
    }

    /// Those with the most mail, without the user.
    fn first(mut self, db: Db<'_>, limit: usize) -> Result<Vec<FoundPerson>, StoreError> {
        let own: Vec<String> = db.all(
            "SELECT address_key(address_key) FROM account_addresses",
            [],
            |row| row.get(0),
        )?;
        self.people
            .retain(|person| !own.contains(&person.mailbox.address.key()));
        // The sort is stable: among equals, the one of the newest mail.
        self.people
            .sort_by_key(|person| std::cmp::Reverse(person.messages));
        self.people.truncate(limit);
        Ok(self.people)
    }
}

fn person(row: &rusqlite::Row<'_>) -> rusqlite::Result<Mailbox> {
    Ok(Mailbox {
        name: DisplayName::new(&row.get::<_, String>(0)?),
        address: ClaimedAddress::new(&row.get::<_, String>(1)?),
    })
}
