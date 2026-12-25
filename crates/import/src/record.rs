//! What is stored of a source, so that an import goes on after a restart, and only with the same files.

use std::fmt;
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::system;

/// So much of the beginning and of the end of a file is compared.
const ENDS: u64 = 1024 * 1024;

/// So many pieces between them are too, spread evenly over the file.
const PIECES: u64 = 16;

/// The size of each.
const PIECE: u64 = 64 * 1024;

/// What an import needs of its source to go on after a restart, to be stored in any format of `serde`.
///
/// It holds the places of the files, and what tells them from others: their size, when they were changed last, and a
/// checksum of their first and last megabyte and of some places in between. A copy of a file is as good as the file
/// ([`Self::moved_to`]), whatever its time is.
///
/// While an import runs, a file with another time goes on as long as the rest is the same: Thunderbird writes into it
/// when a message is marked as read, and all messages are still where they were. When the import goes on in another
/// run, nobody knows what was written meanwhile, and the file counts as changed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// What was chosen.
    pub(crate) roots: Vec<SavedPath>,
    pub(crate) kind: crate::Kind,
    pub(crate) files: Vec<FileRecord>,
    /// What the person said Gmail's labels mean: the messages are what they are by it.
    pub(crate) labels: crate::Labels,
    pub(crate) notes: Vec<Note>,
    /// The files of calendars and contacts, in the order of their numbers.
    #[serde(default)]
    pub(crate) shelves: Vec<FileRecord>,
}

impl Record {
    /// The same files in another place: "was moved or deleted. Choose it again to go on."
    #[must_use]
    pub fn moved_to(mut self, places: &[PathBuf]) -> Self {
        self.roots = places.iter().map(|place| SavedPath::new(place)).collect();
        for file in self.files.iter_mut().chain(&mut self.shelves) {
            file.print.changed = None;
        }
        self
    }

    /// Notes when the files were changed last, as they are now, after [`Self::moved_to`]. Whether they are the same is seen when they are
    /// opened. It waits for the disk.
    #[must_use]
    pub fn with_times(mut self) -> Self {
        let roots = self.places();
        for file in self.files.iter_mut().chain(&mut self.shelves) {
            let root = usize::try_from(file.root).ok();
            let root = root.and_then(|root| roots.get(root));
            let opened = root.zip(file.inside.path()).and_then(|(root, inside)| {
                if inside.as_os_str().is_empty() {
                    system::open_chosen(root).ok()
                } else {
                    system::open_inside(root, &inside).ok()
                }
            });
            file.print.changed = opened.and_then(|(_, metadata)| millis(&metadata));
        }
        self
    }

    /// Weak signs that something is missing. Each alone is in many healthy mailboxes too, so they are not told to the
    /// person as damage; they help when somebody misses mail. At most a thousand.
    #[must_use]
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The places of what was chosen.
    #[must_use]
    pub fn places(&self) -> Vec<PathBuf> {
        self.roots.iter().filter_map(SavedPath::path).collect()
    }
}

impl fmt::Debug for Record {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Record")
            .field("kind", &self.kind)
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// A weak sign that something is missing in an mbox file ([`Record::notes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// Which file, as in a [`Key`](crate::Key).
    pub file: u32,
    /// Where the message begins it is about, if it is about one.
    pub at: Option<u64>,
    /// What it is.
    pub sign: Sign,
}

/// What can be a sign of damage, and need not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Sign {
    /// The header of the last message has no end.
    OpenHeader,
    /// The last line of the file has none.
    OpenLine,
    /// The last of the parts of the last message has none.
    OpenParts,
    /// The last message is shorter than it says.
    Short,
    /// All messages have an empty line after them, only the last one has not.
    NoEmptyLine,
    /// A line in the text of a message could be the one before another.
    UnclearEnd,
    /// A line looks a little like the one before a message.
    NearlyBegins,
}

/// One file of a source.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileRecord {
    /// Which of the things that were chosen it is, or is in.
    pub(crate) root: u32,
    /// Its path in that; empty when it is what was chosen.
    pub(crate) inside: SavedPath,
    /// Whether it is one message, and not an mbox file.
    pub(crate) is_message: bool,
    /// Where the last message begins, if it is cut off.
    pub(crate) cut: Option<u64>,
    pub(crate) print: Print,
}

/// A path, which need not be text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SavedPath {
    Text(String),
    Units(Vec<u16>),
}

impl fmt::Debug for FileRecord {
    /// Without the path.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileRecord")
            .field("root", &self.root)
            .field("is_message", &self.is_message)
            .finish_non_exhaustive()
    }
}

impl SavedPath {
    pub(crate) fn new(path: &Path) -> Self {
        match path.to_str() {
            Some(text) => Self::Text(text.to_owned()),
            None => Self::Units(system::units(path.as_os_str())),
        }
    }

    pub(crate) fn path(&self) -> Option<PathBuf> {
        match self {
            Self::Text(text) => Some(text.into()),
            Self::Units(units) => system::from_units(units).map(PathBuf::from),
        }
    }
}

/// What tells a file from others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Print {
    pub(crate) size: u64,
    /// When it was changed last, in milliseconds since 1970; `None` when nobody can say, or for a copy.
    changed: Option<i64>,
    /// Of the first and the last megabyte, and of some places in between.
    sum: [u8; 32],
}

fn millis(metadata: &Metadata) -> Option<i64> {
    let changed = metadata.modified().ok()?;
    match changed.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).ok(),
        Err(before) => i64::try_from(before.duration().as_millis())
            .ok()
            .map(|millis| -millis),
    }
}

/// What the system says about a file: as long as it is the same, nobody wrote into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    size: u64,
    changed: Option<SystemTime>,
}

impl Stamp {
    pub(crate) fn of(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            changed: metadata.modified().ok(),
        }
    }

    pub(crate) const fn size(&self) -> u64 {
        self.size
    }

    /// The time it was changed last, in milliseconds since 1970.
    pub(crate) fn changed(&self) -> SystemTime {
        self.changed.unwrap_or(UNIX_EPOCH)
    }
}

impl Print {
    /// Of a file as it is now.
    pub(crate) fn of(mut file: &File) -> io::Result<Self> {
        let size = file.seek(SeekFrom::End(0))?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 * 1024];
        let changed = millis(&file.metadata()?);
        let last = size.saturating_sub(ENDS);
        let between = last.saturating_sub(ENDS);
        let pieces = (0..PIECES)
            .map(|piece| (ENDS + between / PIECES * piece, PIECE))
            .filter(|_| between > 0);
        let parts = [(0, ENDS)].into_iter().chain(pieces).chain([(last, ENDS)]);
        for (start, length) in parts {
            file.seek(SeekFrom::Start(start))?;
            let mut part = file.take(length);
            loop {
                let count = match part.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => count,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => return Err(error),
                };
                hash.update(&buffer[..count]);
            }
        }
        Ok(Self {
            size,
            changed,
            sum: hash.finalize().into(),
        })
    }

    /// Whether the same stands in both, as far as they are compared.
    pub(crate) fn has_same_content(&self, other: &Self) -> bool {
        self.size == other.size && self.sum == other.sum
    }

    /// Whether nobody wrote into it since, either. A time that is not known says nothing.
    pub(crate) fn is_untouched(&self, now: &Self) -> bool {
        let times = self.changed.zip(now.changed);
        self.has_same_content(now) && times.is_none_or(|(then, now)| then == now)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn print(bytes: &[u8]) -> Print {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        Print::of(&file).unwrap()
    }

    #[test]
    fn a_print_covers_the_size_both_ends_and_places_between() {
        const MIB: usize = 1 << 20;
        // Between the ends there are 16 MiB, so a piece begins at each.
        let mut bytes = vec![b'a'; 18 * MIB];
        let whole = print(&bytes);
        let is_same = |bytes: &[u8]| whole.has_same_content(&print(bytes));
        assert!(is_same(&bytes));
        bytes.push(b'a');
        assert!(!is_same(&bytes));
        bytes.pop();
        for (at, is_seen) in [
            (0, true),
            (MIB - 1, true),
            (MIB, true),
            (MIB + (64 << 10), false),
            (9 * MIB, true),
            (16 * MIB + (64 << 10) - 1, true),
            (17 * MIB - 1, false),
            (17 * MIB, true),
            (18 * MIB - 1, true),
        ] {
            bytes[at] = b'b';
            assert_eq!(!is_same(&bytes), is_seen, "{at}");
            bytes[at] = b'a';
        }
        assert!(!print(b"").has_same_content(&print(b"a")));
        // All of a small one is covered.
        let small = vec![b'a'; 2 * MIB + 5];
        let whole = print(&small);
        for at in (0..small.len()).step_by(16_001) {
            let mut other = small.clone();
            other[at] = b'b';
            assert!(!whole.has_same_content(&print(&other)), "{at}");
        }
    }

    #[test]
    fn a_file_somebody_wrote_into_is_not_untouched() {
        use std::time::Duration;

        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"text").unwrap();
        let at = |time| {
            file.set_modified(time).unwrap();
            Print::of(&file).unwrap()
        };
        let whole = at(UNIX_EPOCH + Duration::from_millis(5000));
        assert_eq!(whole.changed, Some(5000));
        assert!(whole.is_untouched(&at(UNIX_EPOCH + Duration::from_millis(5000))));
        let later = at(UNIX_EPOCH + Duration::from_millis(5001));
        assert!(whole.has_same_content(&later) && !whole.is_untouched(&later));
        assert_eq!(at(UNIX_EPOCH - Duration::from_secs(1)).changed, Some(-1000));
        // Nobody knows the time.
        let copy = Print {
            changed: None,
            ..whole
        };
        assert!(copy.is_untouched(&later) && later.is_untouched(&copy));
        assert!(!copy.is_untouched(&print(b"next")));
    }

    #[test]
    fn a_path_is_stored_even_when_it_is_no_text() {
        let text = SavedPath::new(Path::new("/a/Büro"));
        assert_eq!(text.path(), Some(PathBuf::from("/a/Büro")));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt as _;
            let path = Path::new(std::ffi::OsStr::from_bytes(b"/a/B\xfcro"));
            assert_eq!(SavedPath::new(path).path().as_deref(), Some(path));
            assert_eq!(SavedPath::Units(vec![0x100]).path(), None);
        }
    }
}
