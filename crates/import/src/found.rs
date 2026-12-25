//! The words for what is in a source: folders, messages, what is left out, and their sums.

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use my_mail_compose::MessageIdHeader;
use my_mail_model::{FolderName, Timestamp};

use serde::{Deserialize, Serialize};

use crate::items::{Item, ItemKind};
use crate::record::Record;

/// 1970, before which no mail is from; and how far in the future a wrong clock may be.
const EARLIEST: i64 = 0;
const AHEAD: i64 = 366 * 24 * 60 * 60 * 1000;

/// A folder of a source, for as long as one look goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FolderId(pub u32);

impl FolderId {
    /// No folder: messages that lie in the source itself, such as those of a single `.mbox` or `.eml`.
    pub const TOP: Self = Self(0);
}

/// What a folder is used for, as far as the source says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Role {
    /// Deleted mail.
    Deleted,
    /// Junk.
    Junk,
    /// Sent mail.
    Sent,
    /// Mail that was to be sent.
    Outbox,
    /// Mail that was being written.
    Drafts,
    /// No folder of the source: messages of a damaged file whose folder is not known.
    Found,
}

/// A folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// Its number.
    pub id: FolderId,
    /// The folder it is in; `None` directly in the source.
    pub parent: Option<FolderId>,
    /// Its name, fit to be shown. No other folder beside it has one that differs only in case. It is empty for
    /// [`FolderId::TOP`] alone. It can hold any character, `/` as well: it is no path.
    pub name: FolderName,
    /// What it is used for.
    pub role: Option<Role>,
}

/// Where a message is in its source. It stays the same for as long as the files do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    /// Which file, by its place in the [`Record`](crate::Record).
    pub file: u32,
    /// Where in it: a byte, or the number an Outlook file gives.
    pub at: u64,
}

impl fmt::Display for Key {
    /// `file:at`, to be stored.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.file, self.at)
    }
}

/// Not a [`Key`] that was written by my-mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a place in a source")]
pub struct ParseKeyError;

impl FromStr for Key {
    type Err = ParseKeyError;

    fn from_str(text: &str) -> Result<Self, ParseKeyError> {
        let (file, at) = text.split_once(':').ok_or(ParseKeyError)?;
        Ok(Self {
            file: file.parse().map_err(|_| ParseKeyError)?,
            at: at.parse().map_err(|_| ParseKeyError)?,
        })
    }
}

/// A message, as the first look sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Where it is.
    pub key: Key,
    /// The folder it is in.
    pub folder: FolderId,
    /// When it came, or was sent. `None` when it does not say: it then gets the date of its file.
    pub date: Option<Timestamp>,
    /// How large it is, about.
    pub size: u64,
}

/// A calendar, or an address book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfFound {
    /// Its number, by which [`Source::read_item`](crate::Source::read_item) knows it. It stays the same for as long as the files do.
    pub number: u32,
    /// What it is called; empty when nobody says.
    pub name: FolderName,
    /// What is in it.
    pub kind: ItemKind,
}

/// What the first look gives, one after the other. A folder comes after the one it is in, and before its messages. What
/// is not brought in is told at the end ([`Ended`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// A folder.
    Folder(Folder),
    /// Messages.
    Messages(Vec<Entry>),
    /// A calendar or an address book, before what is in it. It can be empty.
    Shelf(ShelfFound),
    /// Events or contacts.
    Items {
        /// The number of their calendar or address book.
        shelf: u32,
        /// Where each is in it.
        at: Vec<u64>,
    },
    /// How far the look is.
    Progress {
        /// So much was gone through,
        done: u64,
        /// of so much, or a little more.
        of: u64,
    },
}

/// The next thing a look gives ([`Look::next`](crate::Look::next)).
#[derive(Debug)]
pub enum Step {
    /// Something was found.
    Found(Found),
    /// That was all.
    End(Ended),
}

/// The end of a look: what is needed to read the messages after a restart, and what is not brought in. One is not to be
/// had without the other.
#[derive(Debug)]
#[must_use = "it says what is not brought in, and the person has to be told"]
pub struct Ended {
    record: Record,
    losses: Losses,
}

impl Ended {
    pub(crate) const fn new(record: Record, losses: Losses) -> Self {
        Self { record, losses }
    }

    /// The record, to be stored with the messages, and the losses, to be told.
    pub fn take(self) -> (Record, Losses) {
        (self.record, self.losses)
    }
}

/// Everything a look saw and does not bring in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "the person has to be told"]
pub struct Losses {
    /// What it is.
    pub left_out: Vec<LeftOut>,
    /// What has to be asked about Gmail's labels.
    pub question: Option<Question>,
    /// How that adds up.
    pub account: Account,
}

/// What was seen in a source and what became of it: `seen` is always `given + left_out`. Counted are messages, items of
/// Outlook, and files that are no mailbox. Where something is damaged so that nobody can say how much it was,
/// [`LeftOut::count`] is `None` and it is not in here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Account {
    /// What is there.
    pub seen: u64,
    /// What was handed over: messages, events and contacts.
    pub given: u64,
    /// What was not, by the counts of [`Losses::left_out`].
    pub left_out: u64,
}

/// What a label of Gmail means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Means {
    /// A folder like any other: the inbox, or one the person made.
    Folder,
    /// How a message is, in a way that changes nothing here: opened, important, archived.
    Nothing,
    /// The message has a star.
    Starred,
    /// The message was not read.
    Unread,
    /// Mail that was being written.
    Drafts,
    /// Sent mail.
    Sent,
    /// Junk.
    Junk,
    /// Deleted mail.
    Deleted,
}

/// What a person said labels of Gmail mean, by the label as a [`Question`] has it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Labels(HashMap<String, Means>);

impl Labels {
    /// Adds an answer; it goes before everything my-mail thinks to know.
    pub fn insert(&mut self, label: String, means: Means) {
        self.0.insert(label, means);
    }

    pub(crate) fn get(&self, label: &str) -> Option<Means> {
        self.0.get(label).copied()
    }
}

impl fmt::Debug for Labels {
    /// Without the labels.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Labels({})", self.0.len())
    }
}

/// Google writes its own labels in the language of the account. These are the ones of a file whose meaning is not
/// certain: which of them is deleted mail, which is junk? The name of a folder on the disk can leave that open too, such
/// as `bin`. Until that is answered
/// ([`Options::labels`](crate::Options::labels)), the guess holds, and a label without one is an ordinary folder: such
/// a folder may be full of deleted mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Question {
    /// The labels, the most frequent one first.
    pub labels: Vec<AskedLabel>,
    /// Whether these are all. A file can have more than can be asked about.
    pub are_all: bool,
}

impl Question {
    /// Takes in what is asked about another file.
    pub(crate) fn add(&mut self, other: Self) {
        self.are_all &= other.are_all;
        let mut places: HashMap<_, _> = self
            .labels
            .iter()
            .enumerate()
            .map(|(index, asked)| (asked.label.clone(), index))
            .collect();
        for asked in other.labels {
            let place = places.remove(&asked.label);
            match place.and_then(|index| self.labels.get_mut(index)) {
                Some(same) => {
                    same.count += asked.count;
                    same.guess = same.guess.max(asked.guess);
                }
                None => self.labels.push(asked),
            }
        }
        self.labels
            .sort_by(|a, b| (b.count, &a.label).cmp(&(a.count, &b.label)));
    }
}

/// A label whose meaning is not certain.
#[derive(Clone, PartialEq, Eq)]
pub struct AskedLabel {
    /// The label, as Gmail writes it, or the name of the folder. It is a stranger's text: to be shown as a
    /// [`FolderName`], and to be given back as it is.
    pub label: String,
    /// How many messages have it, as far as they leave it open.
    pub count: u64,
    /// What it probably is.
    pub guess: Option<Means>,
}

impl fmt::Debug for AskedLabel {
    /// Without the label.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AskedLabel")
            .field("count", &self.count)
            .field("guess", &self.guess)
            .finish_non_exhaustive()
    }
}

/// Why a file is set aside ([`What::Aside`]), by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Aside {
    /// A list a mail program makes of the messages in a mailbox.
    Index,
    /// Settings of a mail program, or what it did.
    Settings,
    /// A copy of a message for the search of Windows. The message itself is in its mailbox.
    SearchCopy,
    /// A hidden file.
    Hidden,
}

/// What is not brought in, or cannot be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum What {
    /// Messages that were deleted, and that the program only had not taken out of its file yet.
    Deleted,
    /// Appointments.
    Calendar,
    /// Contacts.
    Contacts,
    /// Tasks.
    Tasks,
    /// Notes.
    Notes,
    /// Entries of a journal.
    Journal,
    /// Something else that is no mail.
    Other,
    /// Outlook files in a folder: each is brought in alone.
    Outlook,
    /// Links to a file or folder elsewhere.
    Links,
    /// Files that are no mail.
    Files,
    /// A file a mail program or the system keeps beside the mail. It was searched, and no mail is in it.
    Aside(Aside),
    /// A file that could not be read.
    Unreadable,
    /// Something of a folder, or of the whole source if none is named, is damaged. What could be found is there; more may
    /// have been. With a name it is a file in which there is mail, but not where it begins: nothing of it is brought in.
    Damaged,
    /// The last message of a folder seems to be cut off, as in a copy that was not finished. It is brought in as it is;
    /// others may have been after it.
    Cut,
    /// The rest of a folder, or of the whole source if none is named.
    Rest,
    /// Folders beyond the most there can be. What is in them is brought in with the folder they are in.
    Folders,
}

impl What {
    /// Whether it is counted in the [`Account`]. Folders are not.
    pub(crate) fn is_thing(self) -> bool {
        self != Self::Folders
    }
}

/// Something that is not brought in.
#[derive(Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// What.
    pub what: What,
    /// How many, or `None` when nobody can know.
    pub count: Option<u64>,
    /// The folder it is in.
    pub folder: Option<FolderId>,
    /// The name of the file, if it is one. After the first thousand of a kind they are only counted.
    pub name: Option<FolderName>,
    /// How many bytes that is, if it is files.
    pub size: Option<u64>,
}

impl fmt::Debug for LeftOut {
    /// Without the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LeftOut")
            .field("what", &self.what)
            .field("count", &self.count)
            .field("folder", &self.folder)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What the program it is from knew about a message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Four things that have nothing to do with each other.
pub struct State {
    /// It was read.
    pub is_read: bool,
    /// It was flagged.
    pub is_flagged: bool,
    /// It was answered.
    pub is_answered: bool,
    /// It never was sent.
    pub is_draft: bool,
}

/// What is missing in a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Why {
    /// Its date: it got that of its file.
    Date,
    /// Where it begins or ends is not certain: a part of the one beside it may be in it, or the other way round.
    End,
    /// The file has a hole there, as a bad disk leaves it: something of this message or of the next ones is gone.
    Hole,
    /// It is the last one of its file and seems to be cut off.
    Cut,
    /// Something of an Outlook message.
    Outlook(my_mail_pst::LossKind),
}

/// Something that is missing in a message.
#[derive(Clone, PartialEq, Eq)]
pub struct Loss {
    /// What.
    pub what: Why,
    /// The name of the file or the person.
    pub name: Option<String>,
}

impl fmt::Debug for Loss {
    /// Without the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Loss({:?})", self.what)
    }
}

/// What came of reading a message: itself, and what is missing in it. One is not to be had without the other.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "it says what is missing in the message, and the person has to be told"]
pub struct Given {
    message: Message,
    losses: Vec<Loss>,
}

impl Given {
    pub(crate) const fn new(message: Message, losses: Vec<Loss>) -> Self {
        Self { message, losses }
    }

    /// The message, and what is missing in it.
    #[must_use]
    pub fn take(self) -> (Message, Vec<Loss>) {
        (self.message, self.losses)
    }
}

/// What came of reading an event or a contact. What its text lost is with the [`Item`]; this is what the program that wrote the file did not
/// say.
#[derive(Debug, Clone)]
#[must_use = "it says what is missing, and the person has to be told"]
pub struct GivenItem {
    item: Item,
    losses: Vec<Loss>,
}

impl GivenItem {
    pub(crate) const fn new(item: Item, losses: Vec<Loss>) -> Self {
        Self { item, losses }
    }

    /// The event or contact, and what is missing beside its own losses.
    #[must_use]
    pub fn take(self) -> (Item, Vec<Loss>) {
        (self.item, self.losses)
    }
}

/// A message that was written.
#[derive(Clone, PartialEq, Eq)]
pub struct Message {
    /// The date to file it under.
    pub date: Timestamp,
    /// Its number, by which it is found again in an account. Outlook's messages always have one, others nearly always.
    pub number: Option<MessageIdHeader>,
    /// How many bytes it has.
    pub size: u64,
    /// What the program it is from knew about it.
    pub state: State,
    /// The folders it was in at Gmail beside its own, as Gmail writes them: `Work/Travel`.
    pub also_in: Vec<String>,
    /// Whether it has a `Date` line, a good one or not.
    pub has_date_line: bool,
}

impl fmt::Debug for Message {
    /// Without its number and its labels.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Message")
            .field("date", &self.date)
            .field("size", &self.size)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// Messages added up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sum {
    /// How many.
    pub messages: u64,
    /// Their size, about.
    pub bytes: u64,
    /// The date of the oldest. Dates that cannot be (before 1970, or more than a year ahead) do not count.
    pub first: Option<Timestamp>,
    /// The date of the newest.
    pub last: Option<Timestamp>,
}

impl Sum {
    fn add(&mut self, other: &Self) {
        self.messages += other.messages;
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.first = [self.first, other.first].into_iter().flatten().min();
        self.last = [self.last, other.last].into_iter().flatten().max();
    }
}

/// What a first look found, added up: its folders and how much is in each.
#[derive(Debug, Clone, Default)]
pub struct Overview {
    folders: Vec<Folder>,
    sums: HashMap<FolderId, Sum>,
    shelves: Vec<(ShelfFound, u64)>,
}

impl Overview {
    /// Adds what was found.
    pub fn add(&mut self, found: &Found) {
        match found {
            Found::Folder(folder) => self.folders.push(folder.clone()),
            Found::Messages(entries) => {
                let latest = Timestamp::now().unix_millis().saturating_add(AHEAD);
                for entry in entries {
                    let date = entry
                        .date
                        .filter(|date| (EARLIEST..=latest).contains(&date.unix_millis()));
                    self.sums.entry(entry.folder).or_default().add(&Sum {
                        messages: 1,
                        bytes: entry.size,
                        first: date,
                        last: date,
                    });
                }
            }
            Found::Shelf(own) => self.shelves.push((own.clone(), 0)),
            Found::Items { shelf: number, at } => {
                let mut shelves = self.shelves.iter_mut();
                if let Some((_, count)) = shelves.find(|(own, _)| own.number == *number) {
                    *count += at.len() as u64;
                }
            }
            Found::Progress { .. } => {}
        }
    }

    /// The calendars and address books, with the number of events or contacts in each.
    #[must_use]
    pub fn shelves(&self) -> &[(ShelfFound, u64)] {
        &self.shelves
    }

    /// All folders, each after the one it is in.
    #[must_use]
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    /// What is in one folder, without the folders in it.
    #[must_use]
    pub fn sum(&self, folder: FolderId) -> Sum {
        self.sums.get(&folder).copied().unwrap_or_default()
    }

    /// What is in the folders that are wanted.
    #[must_use]
    pub fn sum_of(&self, is_wanted: impl Fn(&Folder) -> bool) -> Sum {
        let mut sum = Sum::default();
        for folder in self.folders.iter().filter(|folder| is_wanted(folder)) {
            sum.add(&self.sum(folder.id));
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_comes_back() {
        let key = Key {
            file: 3,
            at: u64::MAX,
        };
        assert_eq!(key.to_string().parse(), Ok(key));
        for wrong in ["", "3", "3:", ":4", "3:-1", "a:4", "3:4:5"] {
            assert_eq!(wrong.parse::<Key>(), Err(ParseKeyError), "{wrong}");
        }
    }

    #[test]
    fn an_overview_adds_up_the_folders_that_are_wanted() {
        let folder = |id, role| {
            Found::Folder(Folder {
                id: FolderId(id),
                parent: None,
                name: FolderName::new("Inbox"),
                role,
            })
        };
        let entry = |folder, date: Option<i64>| Entry {
            key: Key { file: 0, at: 0 },
            folder: FolderId(folder),
            date: date.map(Timestamp::from_unix_millis),
            size: 100,
        };
        let year = 365 * 24 * 60 * 60 * 1000;
        let future = Timestamp::now().unix_millis() + 2 * year;
        let mut overview = Overview::default();
        for found in [
            folder(1, None),
            folder(2, Some(Role::Junk)),
            Found::Messages(vec![
                entry(1, Some(40 * year)),
                entry(1, Some(44 * year)),
                entry(1, Some(-year)),
                entry(1, Some(future)),
                entry(1, None),
                entry(2, Some(20 * year)),
            ]),
            Found::Progress { done: 1, of: 2 },
        ] {
            overview.add(&found);
        }
        assert_eq!(overview.folders().len(), 2);
        let wanted = overview.sum_of(|folder| folder.role.is_none());
        assert_eq!((wanted.messages, wanted.bytes), (5, 500));
        let dates = |sum: Sum| [sum.first, sum.last].map(|date| date.map(Timestamp::unix_millis));
        assert_eq!(dates(wanted), [Some(40 * year), Some(44 * year)]);
        let all = overview.sum_of(|_| true);
        assert_eq!(all.messages, 6);
        assert_eq!(dates(all), [Some(20 * year), Some(44 * year)]);
        assert_eq!(overview.sum(FolderId(7)), Sum::default());
    }

    #[test]
    fn nothing_private_is_shown() {
        let mut labels = Labels::default();
        labels.insert("secret".to_owned(), Means::Junk);
        assert_eq!(format!("{labels:?}"), "Labels(1)");
        let left_out = LeftOut {
            what: What::Files,
            count: Some(1),
            folder: None,
            name: Some(FolderName::new("secret")),
            size: None,
        };
        let loss = Loss {
            what: Why::End,
            name: Some("secret".to_owned()),
        };
        let shown = format!("{left_out:?} {loss:?}");
        assert!(!shown.contains("secret") && shown.ends_with("Loss(End)"));
    }
}
