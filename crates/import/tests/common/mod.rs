//! What the tests share.
#![allow(dead_code, unreachable_pub)]
#![allow(clippy::unwrap_used, clippy::panic, clippy::missing_panics_doc)]

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use my_mail_import::ItemNow;
use my_mail_import::items::{Item, ItemKind};
use my_mail_import::{
    Entry, FolderId, Found, Loss, Losses, Message, Options, Overview, Record, Source, Step, What,
};

pub const READER: &str = env!("CARGO_BIN_EXE_import-test-pst");

/// 3 March 2014, 10:12 UTC.
pub const DAY: i64 = 1_393_841_520_000;

pub fn options() -> Options {
    Options {
        program: Some(READER.into()),
        ..Options::default()
    }
}

pub fn put(folder: &Path, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

pub async fn open(places: &[&Path]) -> Source {
    let places = places.iter().map(|place| place.to_path_buf()).collect();
    Source::open(places, options()).await.unwrap()
}

/// Everything a look finds.
#[derive(Debug)]
pub struct Seen {
    pub overview: Overview,
    pub entries: Vec<Entry>,
    /// Every event and contact: the number of its shelf, and its place there.
    pub items: Vec<(u32, u64)>,
    /// The last progress.
    pub done: u64,
    pub of: u64,
    pub losses: Losses,
    pub record: Record,
}

impl Seen {
    /// What is left out: how much of what, and its name.
    pub fn left_out(&self) -> Vec<(What, Option<u64>, String)> {
        let left_out = self.losses.left_out.iter().map(|own| {
            let name = own.name.as_ref().map(ToString::to_string);
            (own.what, own.count, name.unwrap_or_default())
        });
        left_out.collect()
    }

    /// The names down to a folder.
    pub fn path(&self, id: FolderId) -> String {
        let folders = self.overview.folders();
        let folder = folders.iter().find(|folder| folder.id == id).unwrap();
        match folder.parent {
            Some(parent) => format!("{}|{}", self.path(parent), folder.name),
            None => folder.name.to_string(),
        }
    }

    /// Every folder and how many messages are in it.
    pub fn folders(&self) -> Vec<(String, u64)> {
        let folders = self.overview.folders().iter();
        let folders = folders.map(|folder| {
            let count = self.overview.sum(folder.id).messages;
            (self.path(folder.id), count)
        });
        folders.collect()
    }
}

pub async fn look(source: &mut Source) -> Seen {
    let mut overview = Overview::default();
    let mut all = Vec::new();
    let mut items = Vec::new();
    let (mut last_done, mut last_of) = (0, 0);
    let mut look = source.look();
    let ended = loop {
        let found = match look.next().await.unwrap() {
            Step::Found(found) => found,
            Step::End(ended) => break ended,
        };
        overview.add(&found);
        match found {
            Found::Messages(entries) => {
                for entry in &entries {
                    let mut folders = overview.folders().iter();
                    assert!(folders.any(|folder| folder.id == entry.folder), "not told");
                }
                all.extend(entries);
            }
            Found::Folder(folder) => {
                assert_eq!(folder.name.as_str().is_empty(), folder.id == FolderId::TOP);
            }
            Found::Shelf(_) => {}
            Found::Items { shelf, at } => {
                let mut shelves = overview.shelves().iter();
                assert!(shelves.any(|(own, _)| own.number == shelf), "not told");
                items.extend(at.into_iter().map(|at| (shelf, at)));
            }
            Found::Progress { done, of } => {
                assert!(done >= last_done, "it goes back");
                (last_done, last_of) = (done, of);
            }
        }
    };
    let (record, losses) = ended.take();
    // In every test, whatever the source is: nothing vanishes.
    let account = losses.account;
    assert_eq!(account.given, (all.len() + items.len()) as u64);
    assert_eq!(account.seen, account.given + account.left_out);
    let things = losses
        .left_out
        .iter()
        .filter(|own| own.what != What::Folders);
    let things = things.filter_map(|own| own.count).sum::<u64>();
    assert_eq!(account.left_out, things);
    Seen {
        overview,
        entries: all,
        items,
        done: last_done,
        of: last_of,
        losses,
        record,
    }
}

impl Seen {
    /// The calendars and address books: the name, what they hold, and how many.
    pub fn shelves(&self) -> Vec<(String, ItemKind, u64)> {
        let shelves = self.overview.shelves().iter();
        shelves
            .map(|(own, count)| (own.name.to_string(), own.kind, *count))
            .collect()
    }
}

/// Who brings events in: somebody without an address, at a day long after.
pub fn now() -> ItemNow {
    ItemNow {
        addresses: Vec::new(),
        at: jiff::Timestamp::from_second(1_800_000_000).unwrap(),
        zone: jiff::tz::TimeZone::UTC,
    }
}

/// The title of an event, or the name of a contact.
pub async fn title(source: &mut Source, (shelf, at): (u32, u64)) -> String {
    let given = source.read_item(shelf, at, &now()).await.unwrap();
    match given.take().0 {
        Item::Event { calendar, .. } => calendar.series[0].any().unwrap().summary(),
        Item::Contact { contact, .. } => contact.full_name(),
    }
}

/// Reads a message into a file that is not empty.
pub async fn read(source: &mut Source, entry: &Entry) -> (Message, Vec<Loss>, Vec<u8>) {
    let out = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(out.path(), vec![b'z'; 100_000]).unwrap();
    let mut out = File::options()
        .read(true)
        .write(true)
        .open(out.path())
        .unwrap();
    let (message, losses) = source.read(entry.key, &out).await.unwrap().take();
    let mut bytes = Vec::new();
    out.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes.len() as u64, message.size);
    (message, losses, bytes)
}

/// Every file in a folder: its name, what is in it, and when it was changed.
pub fn everything(folder: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let metadata = std::fs::symlink_metadata(&path).unwrap();
        let bytes = if metadata.is_dir() {
            all.extend(everything(&path));
            Vec::new()
        } else {
            std::fs::read(&path).unwrap()
        };
        all.push((path, bytes, metadata.modified().unwrap()));
    }
    all.sort();
    all
}
