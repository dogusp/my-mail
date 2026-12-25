//! What is new in a folder, a page at a time.
//!
//! **The first time**, or after the store asked to start over, the messages are read from the newest to the oldest: a hundred
//! with their first words, so that the list can be used at once, then five hundred at a time without them. Every page can
//! be the last one stored before a crash.
//!
//! **Afterwards** each round asks the server what changed, by the best way it has ([`Connection::check_folder`]), and one thing
//! more is done if it is due, in this order: new messages beyond the first three hundred; comparing flags; first words that are still
//! missing, for the newest two thousand.
//!
//! **Comparing flags** is for servers that do not say which changed: the newest five hundred at every look, all of them once
//! an hour, and what is the same as last time is not told.
//!
//! **A Gmail account whose labels are followed** is one mailbox: the three folders that hold every message once are read as any folder is, one
//! after the other, and the cursor has a part for each. Of a message that came from one into another, both tell. Where a message is and
//! its labels come with its flags. Google does not say whether a label counts as a change (`CONDSTORE`), so the newest messages are compared once an
//! hour all the same.
//!
//! **A message marked as deleted is not there.** Without `UIDPLUS` it stays in its folder for ever after it was moved, and the user
//! did take it away.

use std::collections::{HashMap, HashSet};
use std::hash::RandomState;
use std::time::Duration;

use my_mail_imap::{
    Connection, FolderCheck, FolderRef, GmailData, ImapError, KnownFolder, MessageFlags,
    MessageRecord, SyncLevel, Uid, UidSet, UidValidity,
};
use my_mail_model::{DeltaCursor, MessagePatch, ServerId};
use tokio::time::Instant;

use super::cursor::{KnownUids, MAX_BYTES, Position, Previews};
use super::ids::message_id;
use super::labelled::Labelled;
use super::{ImapMailbox, NAME, map, preview, validity_of};
use crate::error::ProviderError;
use crate::sync::{MessageNews, NewsPage};

/// How many messages come first, with their first words.
const FIRST: u64 = 100;
/// How many a page has after them.
const PAGE: u64 = 500;
/// How many new messages one page brings, with their first words.
const NEW: u64 = 300;
/// How many messages get their first words with one page later.
const WORDS: u64 = 200;
/// How many of a folder's newest messages get them without being opened.
const MOST_WORDS: u32 = 2_000;
/// How many messages' flags are compared at every look, and with one page of a whole comparison.
const COMPARED_ALWAYS: u64 = 500;
const COMPARED: u64 = 5_000;
/// How often all are.
const COMPARE_EVERY: Duration = Duration::from_hours(1);
/// More than that is not told one by one: the folder is read from the start, which removes them too.
const MOST_REMOVED: u64 = 500_000;
/// What a folder that holds no messages has for a cursor.
const NOTHING: &str = "none";
/// The first word of the cursor of a whole mailbox, to tell another form of a later version.
const MAILBOX: &str = "gl1";
/// How many bytes the position has in each of the folders that hold a mailbox: All Mail, Spam and the bin. Together their text stays below the store's
/// limit for a cursor.
const ROOMS: [usize; 3] = [9_000, 1_400, 1_400];

/// What is remembered of a folder beside its cursor.
pub(super) struct Memory {
    pub(super) validity: UidValidity,
    /// The cursor this belongs to. With any other, nothing here holds but the generation.
    cursor: String,
    known: UidSet,
    /// What the flags were when they were last told, where the server does not say what changed.
    flags: HashMap<Uid, u64>,
    hasher: RandomState,
    /// When all flags were compared.
    compared: Option<Instant>,
}

impl Memory {
    fn new(validity: UidValidity) -> Self {
        Self {
            validity,
            cursor: String::new(),
            known: UidSet::new(),
            flags: HashMap::new(),
            hasher: RandomState::new(),
            compared: None,
        }
    }

    /// Notes the flags; whether they are others than those told before.
    fn is_news(
        &mut self,
        uid: Uid,
        flags: &my_mail_imap::Flags,
        labels: Option<&GmailData>,
    ) -> bool {
        let digest = map::flags_digest(&self.hasher, flags, labels);
        self.flags.insert(uid, digest) != Some(digest)
    }
}

/// A page while it is made.
struct Making<'a> {
    folder: &'a ServerId,
    at: FolderRef<'a>,
    memory: Memory,
    /// The labels, where they are followed.
    labelled: Option<&'a Labelled>,
    /// Whether the flags have to be remembered.
    remembers: bool,
    news: Vec<MessageNews>,
}

impl Making<'_> {
    fn id(&self, uid: Uid) -> ServerId {
        message_id(self.folder, self.at.validity, uid)
    }

    fn removed(&mut self, uids: &UidSet) {
        let ids = map::ids(self.folder, self.at.validity, uids.iter());
        self.news.extend(ids.map(MessageNews::Removed));
        if !self.memory.flags.is_empty() {
            self.memory.flags.retain(|uid, _| !uids.contains(*uid));
        }
    }

    /// The labels of a message, as far as they are followed.
    fn labels<'g>(&self, gmail: Option<&'g GmailData>) -> Option<&'g GmailData> {
        gmail.filter(|_| self.labelled.is_some())
    }

    fn part(&mut self, uid: Uid, patch: MessagePatch) {
        self.news.push(MessageNews::Part {
            id: self.id(uid),
            patch: Box::new(patch),
            place: None,
        });
    }

    fn flags(&mut self, found: &[MessageFlags], always: bool) {
        for one in found {
            let labels = self.labels(one.gmail.as_ref());
            let is_news = !self.remembers || self.memory.is_news(one.uid, &one.flags, labels);
            if !(is_news || always) {
                continue;
            }
            if one.flags.deleted {
                self.news.push(MessageNews::Removed(self.id(one.uid)));
            } else {
                let (patch, place) = map::flags_news(self.labelled, self.folder, one);
                self.news.push(MessageNews::Part {
                    id: self.id(one.uid),
                    patch: Box::new(patch),
                    place,
                });
            }
        }
    }

    /// Reads these messages whole. What the server cannot describe is asked for once more by itself later, for which half a word
    /// is enough.
    async fn read(
        &mut self,
        connection: &mut Connection,
        uids: UidSet,
        with_words: bool,
    ) -> Result<(), ImapError> {
        let (records, unreadable) = read_all(connection, self.at, uids).await?;
        let words = if with_words {
            preview::of(connection, self.at, &records).await?
        } else {
            HashMap::new()
        };
        // The newest first, as they are read.
        for record in records.iter().rev() {
            if self.remembers {
                let labels = self.labels(record.gmail.as_ref());
                self.memory.is_news(record.uid, &record.flags, labels);
            }
            if record.flags.deleted {
                self.news.push(MessageNews::Removed(self.id(record.uid)));
                continue;
            }
            let words = words.get(&record.uid);
            let validity = self.at.validity;
            match map::placed_by(self.labelled, self.folder, validity, record, words) {
                Some(placed) => self.news.push(MessageNews::Whole(Box::new(placed))),
                None => self.part(record.uid, MessagePatch::default()),
            }
        }
        for uid in unreadable.iter() {
            self.part(uid, MessagePatch::default());
        }
        Ok(())
    }
}

/// These messages, which are few hundred, by their numbers; and those the server has and does not describe. What is gone is in
/// neither.
pub(super) async fn read_all(
    connection: &mut Connection,
    at: FolderRef<'_>,
    uids: UidSet,
) -> Result<(Vec<MessageRecord>, UidSet), ImapError> {
    let mut records = Vec::new();
    let mut unreadable = UidSet::new();
    let mut left = uids;
    while !left.is_empty() {
        let before = left.len();
        let batch = connection.messages(at, &left).await?;
        records.extend(batch.found);
        unreadable = unreadable.union(&batch.unreadable);
        left = batch.left;
        if left.len() >= before {
            unreadable = unreadable.union(&left);
            break;
        }
    }
    records.sort_by_key(|record| record.uid);
    Ok((records, unreadable))
}

/// Those of `uids` up to `last`, split: the newest `count`, and the number to go on with.
fn newest(uids: &UidSet, last: Uid, count: u64) -> (UidSet, Option<Uid>) {
    let first = Uid::new(1).unwrap_or(last);
    let (now, later) = uids
        .intersection(&UidSet::range(first, last))
        .split_newest(count);
    (now, later.last())
}

/// How far a mailbox is read whose labels are followed: which of its folders is next, and the cursor of each.
#[derive(Debug, Default, PartialEq, Eq)]
struct MailboxPosition {
    turn: usize,
    parts: [Option<String>; ROOMS.len()],
}

impl MailboxPosition {
    fn write(&self) -> String {
        let parts = self.parts.iter().map(|part| part.as_deref().unwrap_or(""));
        let parts: Vec<&str> = parts.collect();
        // No cursor of a folder has a dot in it.
        format!("{MAILBOX}.{}.{}", self.turn, parts.join("."))
    }

    fn read(text: &str) -> Option<Self> {
        let mut words = text.split('.');
        if words.next()? != MAILBOX {
            return None;
        }
        let turn = words
            .next()?
            .parse()
            .ok()
            .filter(|turn| *turn < ROOMS.len())?;
        let mut parts: [Option<String>; ROOMS.len()] = Default::default();
        for part in &mut parts {
            *part = Some(words.next()?.to_owned()).filter(|part| !part.is_empty());
        }
        words.next().is_none().then_some(Self { turn, parts })
    }
}

/// A page of one folder.
struct FolderNews {
    news: Vec<MessageNews>,
    /// The cursor to go on from.
    text: String,
    more: bool,
}

impl ImapMailbox {
    /// The next page of what is new in a Gmail account whose labels are followed.
    ///
    /// # Errors
    ///
    /// As [`Self::message_page`]; [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired) also for the cursor of another kind.
    pub async fn mailbox_page(
        &self,
        cursor: Option<&DeltaCursor>,
    ) -> Result<NewsPage, ProviderError> {
        let labelled = self.labelled_now().await?;
        let labelled = labelled.as_deref().ok_or(ProviderError::WrongScope(NAME))?;
        let mut position = match cursor {
            Some(cursor) => {
                MailboxPosition::read(cursor.link().as_str()).ok_or(ImapError::StartOver)?
            }
            None => MailboxPosition::default(),
        };
        let turn = position.turn;
        let holder = labelled.holders().get(turn).ok_or(ImapError::StartOver)?;
        let page = self
            .folder_page(
                &holder.token,
                position.parts[turn].as_deref(),
                Some(labelled),
                ROOMS[turn],
            )
            .await?;
        position.parts[turn] = Some(page.text);
        let mut more = page.more;
        if !more {
            position.turn = (turn + 1) % ROOMS.len();
            more = position.turn > 0;
        }
        let link = link(&position.write())?;
        Ok(NewsPage {
            is_live: false,
            news: page.news,
            cursor: if more {
                DeltaCursor::Next(link)
            } else {
                DeltaCursor::Done(link)
            },
        })
    }

    /// The next page of what is new in a folder.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired) when the server numbered the
    /// folder anew, and [`ErrorKind::ServiceUnavailable`](crate::ErrorKind::ServiceUnavailable) while nobody said where the
    /// folder is.
    pub async fn message_page(
        &self,
        folder: &ServerId,
        cursor: Option<&DeltaCursor>,
    ) -> Result<NewsPage, ProviderError> {
        if self.is_labelled() {
            // Told of one folder, it would be another message than the one of the mailbox.
            return Err(ProviderError::WrongScope(NAME));
        }
        let cursor = cursor.map(|cursor| cursor.link().as_str());
        let page = self.folder_page(folder, cursor, None, MAX_BYTES).await?;
        let link = link(&page.text)?;
        Ok(NewsPage {
            is_live: false,
            news: page.news,
            cursor: if page.more {
                DeltaCursor::Next(link)
            } else {
                DeltaCursor::Done(link)
            },
        })
    }

    /// The same of one folder, with its own cursor, which gets at most `room` bytes.
    async fn folder_page(
        &self,
        folder: &ServerId,
        cursor: Option<&str>,
        labelled: Option<&Labelled>,
        room: usize,
    ) -> Result<FolderNews, ProviderError> {
        let place = self.place(folder)?;
        if !place.holds_messages {
            return Ok(FolderNews {
                news: Vec::new(),
                text: NOTHING.to_owned(),
                more: false,
            });
        }
        let position = cursor
            .map(|text| Position::read(text).ok_or(ImapError::StartOver))
            .transpose()?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = match &position {
            Some(position) => position.validity,
            None => validity_of(&mut connection, &place.name).await?,
        };
        let memory = match (self.known().folders.remove(folder), cursor) {
            (Some(memory), Some(cursor)) if memory.cursor == cursor => memory,
            _ => Memory::new(validity),
        };
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let mut making = Making {
            folder,
            at,
            memory,
            labelled,
            remembers: labelled.is_some()
                || connection.sync_level() == SyncLevel::Plain
                || connection
                    .open_folder()
                    .is_some_and(|open| open.name == place.name && open.highest_modseq.is_none()),
            news: Vec::new(),
        };
        let (next, more) = match position {
            None => begin(&mut making, &mut connection).await?,
            Some(position) if position.reading.is_some() => {
                go_on(&mut making, &mut connection, position).await?
            }
            Some(position) => look(&mut making, &mut connection, position).await?,
        };
        self.learn(&connection);
        let text = next.write(room);
        making.memory.cursor.clone_from(&text);
        self.known().folders.insert(folder.clone(), making.memory);
        Ok(FolderNews {
            news: making.news,
            text,
            more,
        })
    }
}

fn link(text: &str) -> Result<my_mail_model::DeltaLink, ProviderError> {
    text.parse()
        .map_err(|_| ProviderError::UnusableCursor(NAME))
}

/// The first page of a folder nothing is known of.
async fn begin(
    making: &mut Making<'_>,
    connection: &mut Connection,
) -> Result<(Position, bool), ImapError> {
    let nothing = UidSet::new();
    let check = connection
        .check_folder(KnownFolder {
            name: making.at.name,
            validity: making.at.validity,
            uid_next: None,
            modseq: None,
            uids: &nothing,
        })
        .await?;
    let found = match check {
        FolderCheck::Changes(found) => found,
        FolderCheck::Renumbered(folder) => {
            return Err(ImapError::Renumbered {
                now: folder.validity,
            });
        }
    };
    making.remembers = found.seen_up_to.is_none() || making.labelled.is_some();
    let position = Position {
        validity: making.at.validity,
        // What came after the folder was opened is in the list already, and is no news the next time.
        uid_next: found.folder.uid_next,
        modseq: found.seen_up_to,
        known: KnownUids::of(&found.arrived),
        reading: found.arrived.last(),
        previews: None,
        comparing: None,
    };
    making.memory.known = found.arrived;
    read_older(making, connection, position, FIRST, true).await
}

/// Another page of a folder that is read for the first time.
async fn go_on(
    making: &mut Making<'_>,
    connection: &mut Connection,
    position: Position,
) -> Result<(Position, bool), ImapError> {
    making.memory.known = known(making, connection, &position).await?;
    making.remembers = position.modseq.is_none() || making.labelled.is_some();
    read_older(making, connection, position, PAGE, false).await
}

async fn read_older(
    making: &mut Making<'_>,
    connection: &mut Connection,
    mut position: Position,
    count: u64,
    with_words: bool,
) -> Result<(Position, bool), ImapError> {
    if let Some(last) = position.reading {
        let (now, next) = newest(&making.memory.known, last, count);
        making.read(connection, now, with_words).await?;
        position.reading = next;
        if with_words {
            position.previews = next.map(|up_to| Previews {
                up_to,
                left: MOST_WORDS,
            });
        }
    }
    let more = position.goes_on();
    if !more && making.remembers {
        making.memory.compared = Some(Instant::now());
    }
    Ok((position, more))
}

/// The messages known of the folder, one by one.
async fn known(
    making: &Making<'_>,
    connection: &mut Connection,
    position: &Position,
) -> Result<UidSet, ImapError> {
    if !making.memory.cursor.is_empty() {
        return Ok(making.memory.known.clone());
    }
    if let Some(known) = position.known.exactly() {
        return Ok(known);
    }
    Ok(match connection.list_uids(making.at).await {
        Ok(there) => position.known.beside(&there),
        // Whatever is concluded from it is proven by another list.
        Err(ImapError::Incomplete) => position.known.all(),
        Err(error) => return Err(error),
    })
}

/// What changed since the last time.
async fn look(
    making: &mut Making<'_>,
    connection: &mut Connection,
    mut position: Position,
) -> Result<(Position, bool), ImapError> {
    let before = known(making, connection, &position).await?;
    let check = connection
        .check_folder(KnownFolder {
            name: making.at.name,
            validity: making.at.validity,
            uid_next: position.uid_next,
            modseq: position.modseq,
            uids: &before,
        })
        .await?;
    let found = match check {
        FolderCheck::Changes(found) => found,
        FolderCheck::Renumbered(folder) => {
            return Err(ImapError::Renumbered {
                now: folder.validity,
            });
        }
    };
    if found.removed.len() > MOST_REMOVED {
        return Err(ImapError::StartOver);
    }
    let is_plain = found.level == SyncLevel::Plain;
    making.remembers = is_plain || making.labelled.is_some();
    if !making.remembers {
        making.memory.flags.clear();
        making.memory.compared = None;
    }
    making.removed(&found.removed);
    making.flags(&found.flags, true);

    // The oldest of the new ones first: what is known then has no hole in it.
    let beyond = found.arrived.len().saturating_sub(NEW);
    let (later, new) = found.arrived.split_newest(beyond);
    let later = later.first();
    let mut now_known = before.difference(&found.removed).union(&new);
    let had = before.difference(&found.removed);
    if !new.is_empty() {
        making.read(connection, new, true).await?;
    }
    position.uid_next = later.or(found.folder.uid_next);
    position.modseq = found.seen_up_to;

    let mut more = later.is_some();
    let was_long_ago = making
        .memory
        .compared
        .is_none_or(|at| at.elapsed() >= COMPARE_EVERY);
    if found.flags_complete {
        // Of a label nobody promises that it counts as a change.
        if making.labelled.is_some() && was_long_ago && position.comparing.is_none() && !more {
            let (some, _) = had.split_newest(COMPARED_ALWAYS);
            let gone = compare(making, connection, some).await?;
            now_known = now_known.difference(&gone);
            making.memory.compared = Some(Instant::now());
        }
    } else if position.comparing.is_none() {
        if !is_plain || was_long_ago {
            position.comparing = had.last();
        } else {
            let (some, _) = had.split_newest(COMPARED_ALWAYS);
            let gone = compare(making, connection, some).await?;
            now_known = now_known.difference(&gone);
        }
    }
    if more {
        // First what is new.
    } else if let Some(last) = position.comparing {
        let (some, next) = newest(&had, last, COMPARED);
        let gone = compare(making, connection, some).await?;
        now_known = now_known.difference(&gone);
        position.comparing = next;
        if next.is_none() && making.remembers {
            making.memory.compared = Some(Instant::now());
        }
        more = next.is_some() || position.previews.is_some();
    } else if let Some(missing) = position.previews {
        position.previews = first_words(making, connection, &had, missing).await?;
        more = position.previews.is_some();
    }
    position.known = KnownUids::of(&now_known);
    making.memory.known = now_known;
    Ok((position, more))
}

/// Compares the flags of these messages with what was told last. Gives those that turned out to be gone, which are told.
async fn compare(
    making: &mut Making<'_>,
    connection: &mut Connection,
    uids: UidSet,
) -> Result<UidSet, ImapError> {
    let mut gone = UidSet::new();
    let mut left = uids;
    while !left.is_empty() {
        let before = left.len();
        let batch = connection.flags(making.at, &left).await?;
        making.flags(&batch.found, false);
        gone = gone.union(&batch.gone);
        left = batch.left;
        if left.len() >= before {
            break;
        }
    }
    making.removed(&gone);
    Ok(gone)
}

/// Reads the first words of the next messages that lack them.
async fn first_words(
    making: &mut Making<'_>,
    connection: &mut Connection,
    known: &UidSet,
    missing: Previews,
) -> Result<Option<Previews>, ImapError> {
    let (some, next) = newest(known, missing.up_to, WORDS.min(u64::from(missing.left)));
    let count = u32::try_from(some.len()).unwrap_or(u32::MAX);
    let (records, _) = read_all(connection, making.at, some).await?;
    let words = preview::of(connection, making.at, &records).await?;
    let mut told = HashSet::new();
    for record in records.iter().rev() {
        if let Some(words) = words.get(&record.uid).filter(|_| told.insert(record.uid)) {
            making.part(record.uid, map::preview_patch(words));
        }
    }
    let left = missing.left.saturating_sub(count);
    Ok(next
        .filter(|_| left > 0)
        .map(|up_to| Previews { up_to, left }))
}
