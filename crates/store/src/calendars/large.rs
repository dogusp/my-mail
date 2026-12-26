//! Large kept texts. A calendar server keeps the files of an event within it, and an address book the picture of a contact, so the text my-mail keeps of one can have many
//! megabytes. In the database, every change of such an event would write them once more, while everything else waits. So a text over
//! [`LARGE`] is a file named by its hash, as bodies of mail are (`contents.rs`): it is written before the transaction, on another
//! thread, and what refers to it again writes nothing.
//!
//! Within a transaction such a text is a [`Kept`] that only names the file. A text of a server that looks like one goes into a file
//! itself, whatever its size, so nobody can make my-mail take one for the other.

use std::sync::Arc;

use my_mail_model::{ContactNews, ContactOutcome, EventNews, EventOutcome, Kept, MoveOutcome};

use super::changes::{AskedItem, ItemState, NewItemChange, forget_words, lose, shown_with_words};
use super::news::CalendarPage;
use super::outcomes::ItemOutcome;
use super::rows::ChangeRow;
use super::seen::Words;
use crate::bodies::{add_content, blocking, loosen};
use crate::contents::{Hash, Incoming};
use crate::db::Db;
use crate::{Store, StoreError};

/// Texts of more bytes than this are files.
pub(crate) const LARGE: usize = 1 << 20;

/// What a text begins with that names a file.
const NAMES_A_FILE: char = '\0';

/// The name of the file, when `kept` is one.
fn file_of(kept: &Kept) -> Option<Hash> {
    kept.as_str()
        .strip_prefix(NAMES_A_FILE)
        .and_then(Hash::from_hex)
}

/// What stands in the two columns, for the text and for its file.
pub(crate) fn columns(kept: Option<&Kept>) -> (Option<&str>, Option<[u8; 32]>) {
    match kept.map(|kept| (kept, file_of(kept))) {
        Some((_, Some(hash))) => (None, Some(hash.0)),
        Some((kept, None)) => (Some(kept.as_str()), None),
        None => (None, None),
    }
}

/// The two columns as one text again.
pub(crate) fn from_columns(text: Option<String>, file: Option<[u8; 32]>) -> Option<Kept> {
    let named = || file.map(|hash| format!("{NAMES_A_FILE}{}", Hash(hash).hex()));
    text.or_else(named).map(Kept::new)
}

/// What brings kept texts into the store.
pub(crate) trait BringsTexts {
    /// All of them.
    fn texts(&mut self) -> Vec<&mut Kept>;
}

fn of_news(news: &mut [EventNews]) -> impl Iterator<Item = &mut Kept> {
    news.iter_mut().filter_map(|news| match news {
        EventNews::Event(stored) => stored.kept.as_mut(),
        _ => None,
    })
}

fn of_contacts(news: &mut [ContactNews]) -> impl Iterator<Item = &mut Kept> {
    news.iter_mut().filter_map(|news| match news {
        ContactNews::Contact(stored) => Some(&mut stored.kept),
        _ => None,
    })
}

impl BringsTexts for Vec<ContactNews> {
    fn texts(&mut self) -> Vec<&mut Kept> {
        of_contacts(self).collect()
    }
}

impl BringsTexts for Kept {
    fn texts(&mut self) -> Vec<&mut Kept> {
        vec![self]
    }
}

impl BringsTexts for Option<Kept> {
    fn texts(&mut self) -> Vec<&mut Kept> {
        self.iter_mut().collect()
    }
}

impl BringsTexts for Vec<NewItemChange> {
    fn texts(&mut self) -> Vec<&mut Kept> {
        self.iter_mut()
            .filter_map(|change| change.kept.as_mut())
            .collect()
    }
}

impl BringsTexts for Vec<EventNews> {
    fn texts(&mut self) -> Vec<&mut Kept> {
        of_news(self).collect()
    }
}

impl BringsTexts for CalendarPage {
    fn texts(&mut self) -> Vec<&mut Kept> {
        of_news(&mut self.news).collect()
    }
}

impl BringsTexts for EventOutcome {
    fn texts(&mut self) -> Vec<&mut Kept> {
        match self {
            Self::Done(saved) | Self::Cut { saved, .. } => of_news(&mut saved.news).collect(),
            Self::ChangedElsewhere(news) | Self::WouldLose(news) => of_news(news).collect(),
            Self::TakenBack(outcome) => outcome.texts(),
            Self::Gone | Self::WouldComeBack(_) => Vec::new(),
        }
    }
}

impl BringsTexts for ItemOutcome {
    fn texts(&mut self) -> Vec<&mut Kept> {
        match self {
            Self::Event(outcome) => outcome.texts(),
            Self::Move(MoveOutcome::ChangedElsewhere(news) | MoveOutcome::BothStay(news)) => {
                of_news(news).collect()
            }
            Self::Move(MoveOutcome::GoesOn(kept)) => vec![kept],
            Self::Move(MoveOutcome::Done(moved)) => {
                let moved = &mut **moved;
                of_news(&mut moved.here)
                    .chain(of_news(&mut moved.there))
                    .collect()
            }
            Self::Move(MoveOutcome::Gone | MoveOutcome::WouldComeBack(_))
            | Self::Calendar(_)
            | Self::Contact(ContactOutcome::Gone) => Vec::new(),
            Self::Contact(ContactOutcome::Done(saved)) => of_contacts(&mut saved.news).collect(),
            Self::Contact(ContactOutcome::ChangedElsewhere { news, .. }) => {
                of_contacts(news).collect()
            }
        }
    }
}

/// Takes the large texts out of `value` and leaves their names there.
fn take_out(value: &mut impl BringsTexts) -> Vec<(Hash, String)> {
    let mut large = Vec::new();
    for kept in value.texts() {
        if kept.as_str().len() <= LARGE && !kept.as_str().starts_with(NAMES_A_FILE) {
            continue;
        }
        let hash = Hash::of(kept.as_str().as_bytes());
        let name = Kept::new(format!("{NAMES_A_FILE}{}", hash.hex()));
        let text = std::mem::replace(kept, name);
        if large.iter().all(|(other, _)| *other != hash) {
            large.push((hash, text.as_str().to_owned()));
        }
    }
    large
}

fn is_there(db: Db<'_>, hash: Hash) -> Result<bool, StoreError> {
    db.exists("SELECT 1 FROM contents WHERE hash = ?1", [hash.0])
}

/// How sure what a step wrote has to be when it is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Safe {
    /// [`Store::step`]: the server can say it again.
    Later,
    /// [`Store::durable_step`].
    AtOnce,
}

impl Store {
    /// Runs `work` as one step with `value`, whose large texts are files by then.
    pub(crate) async fn step_with<V, T, F>(
        &self,
        safe: Safe,
        value: V,
        work: F,
    ) -> Result<T, StoreError>
    where
        V: BringsTexts + Send + Sync + 'static,
        T: Send + 'static,
        F: Fn(Db<'_>, &V) -> Result<T, StoreError> + Send + Sync + 'static,
    {
        let (value, large) = blocking(move || {
            let mut value = value;
            let large = take_out(&mut value);
            Ok((value, large))
        })
        .await?;
        let shared = Arc::new((value, work));
        if large.is_empty() {
            let step = move |db: Db<'_>| (shared.1)(db, &shared.0);
            return match safe {
                Safe::Later => self.step(step).await,
                Safe::AtOnce => self.durable_step(step).await,
            };
        }
        let large = Arc::new(large);
        let mut done = None;
        // A file that is there is not written again. Should its last user go in between, it is written after all.
        for write_all in [false, true] {
            let there = if write_all {
                Vec::new()
            } else {
                self.files_there(Arc::clone(&large)).await?
            };
            let files = self.write_files(Arc::clone(&large), there).await?;
            let (shared, contents) = (Arc::clone(&shared), Arc::clone(self.contents()));
            let step = move |db: Db<'_>| {
                for (hash, incoming) in files {
                    if let Some(incoming) = incoming {
                        add_content(db, hash, incoming.size)?;
                        contents.place(incoming, hash)?;
                    } else if !is_there(db, hash)? {
                        return Ok(None);
                    }
                    // Whether it is used after all is looked at when the step is over.
                    loosen(db, hash)?;
                }
                (shared.1)(db, &shared.0).map(Some)
            };
            done = match safe {
                Safe::Later => self.step(step).await?,
                Safe::AtOnce => self.durable_step(step).await?,
            };
            if done.is_some() {
                break;
            }
        }
        if let Err(error) = self.drop_loose_contents().await {
            tracing::warn!(%error, "files nobody uses are left for the clean-up");
        }
        // The second time everything was written.
        done.ok_or(StoreError::Interrupted)
    }

    async fn files_there(&self, large: Arc<Vec<(Hash, String)>>) -> Result<Vec<Hash>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let mut there = Vec::new();
            for (hash, _) in large.iter() {
                if is_there(db, *hash)? {
                    there.push(*hash);
                }
            }
            Ok(there)
        })
        .await
    }

    async fn write_files(
        &self,
        large: Arc<Vec<(Hash, String)>>,
        there: Vec<Hash>,
    ) -> Result<Vec<(Hash, Option<Incoming>)>, StoreError> {
        let contents = Arc::clone(self.contents());
        blocking(move || {
            large
                .iter()
                .map(|(hash, text)| {
                    let incoming = (!there.contains(hash))
                        .then(|| contents.write_durably(text.as_bytes()))
                        .transpose()?;
                    Ok((*hash, incoming))
                })
                .collect()
        })
        .await
    }

    /// The text itself for one that names a file. `Err` with the name when its file is broken or gone.
    pub(crate) async fn whole(
        &self,
        kept: Option<Kept>,
    ) -> Result<Result<Option<Kept>, Hash>, StoreError> {
        let Some(hash) = kept.as_ref().and_then(file_of) else {
            return Ok(Ok(kept));
        };
        let contents = Arc::clone(self.contents());
        let text = blocking(move || Ok(contents.read(hash)?.map(String::from_utf8))).await?;
        Ok(match text {
            Some(Ok(text)) => Ok(Some(Kept::new(text))),
            Some(Err(_)) | None => Err(hash),
        })
    }

    /// A file is broken or gone: the events and contacts with it are read whole again. Changes that were never asked go on when the same is
    /// shown again, and are a question otherwise; one that was can't be asked in the same words again, and ends as failed.
    pub(crate) async fn forget_file(&self, hash: Hash) -> Result<(), StoreError> {
        tracing::warn!("the file of an event or a contact is broken or gone; it is read again");
        self.durable_step(move |db| forget_file(db, hash)).await?;
        self.drop_loose_contents().await
    }

    /// Hands out what `ask` answers for a change, with its text; see [`Store::ask_item_change`].
    pub(crate) async fn with_text(
        &self,
        asked: AskedItem,
        words: Words,
    ) -> Result<Option<AskedItem>, StoreError> {
        Ok(match self.whole_words(words).await? {
            Ok(kept) => Some(AskedItem { kept, ..asked }),
            Err(hash) => {
                self.forget_file(hash).await?;
                None
            }
        })
    }
}

/// The rows whose text says what an event is: its own and that of its series.
const SAYS_IT: &str = "e.id IN (SELECT t.event_id FROM event_texts AS t JOIN events AS s ON s.id = t.event_id JOIN events AS a ON a.id = ?1 \
     WHERE s.id = a.id OR (s.calendar_id = a.calendar_id AND s.remote_id = a.series AND s.key = ''))";

/// Has the event, or the contact, of a change read whole.
pub(crate) fn read_again(db: Db<'_>, change: &ChangeRow) -> Result<(), StoreError> {
    db.run(
        &format!("UPDATE events AS e SET to_read = 1 WHERE {SAYS_IT}"),
        [change.event],
    )?;
    db.run(
        "UPDATE contacts SET to_read = 1 WHERE id = ?1",
        [change.contact],
    )?;
    Ok(())
}

/// Whether the event, or the contact, of a change is still to be read whole.
pub(crate) fn is_to_read(db: Db<'_>, change: &ChangeRow) -> Result<bool, StoreError> {
    if change.contact.is_some() {
        return db.exists(
            "SELECT 1 FROM contacts WHERE id = ?1 AND to_read = 1",
            [change.contact],
        );
    }
    db.exists(
        &format!("SELECT 1 FROM events AS e WHERE e.to_read = 1 AND {SAYS_IT}"),
        [change.event],
    )
}

fn forget_file(db: Db<'_>, hash: Hash) -> Result<(), StoreError> {
    let changes: Vec<i64> = db.all(
        "SELECT change_id FROM change_kept WHERE file = ?1 UNION SELECT change_id FROM change_own WHERE file = ?1",
        [hash.0],
        |row| row.get(0),
    )?;
    let mut lost = Vec::new();
    for id in changes {
        let Some(change) = ChangeRow::of(db, id)? else {
            continue;
        };
        let shown = shown_with_words(db, &change)?;
        lost.push((change, shown));
    }
    db.run(
        "UPDATE events SET to_read = 1 WHERE id IN (SELECT event_id FROM event_texts WHERE kept_file = ?1)",
        [hash.0],
    )?;
    db.run(
        "UPDATE event_texts SET kept_file = NULL, print = zeroblob(32) WHERE kept_file = ?1",
        [hash.0],
    )?;
    db.run(
        "UPDATE contacts SET to_read = 1 WHERE id IN (SELECT contact_id FROM contact_texts WHERE kept_file = ?1)",
        [hash.0],
    )?;
    db.run(
        "UPDATE contact_texts SET kept_file = NULL, print = zeroblob(32) WHERE kept_file = ?1",
        [hash.0],
    )?;
    // Taking it out again goes by what is known of it then.
    db.run(
        "UPDATE import_made SET kept_file = NULL WHERE kept_file = ?1",
        [hash.0],
    )?;
    for (change, shown) in lost {
        forget_words(db, change.id, shown)?;
        // What an import brought is not taken out by what is there now: somebody can have changed it since.
        if crate::imports::things::is_removal(db, change.id)?
            || change.has_begun && matches!(change.state, ItemState::Ready | ItemState::Asked)
        {
            lose(db, &change)?;
        } else {
            // One that stopped has had its answer. What is tried or decided after it goes by what is read now.
            read_again(db, &change)?;
        }
    }
    Ok(())
}
