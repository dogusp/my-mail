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

/// What an import needs of its source to go on after a restart, to be stored in any format of `serde`.
///
/// It holds the places of the files, and what tells them from others: their size, and a checksum of their first and
/// last megabyte. A copy of a file is as good as the file ([`Self::moved_to`]). A file in which something was
/// changed in the middle without a change of its size passes; Thunderbird does that when a message is marked as
/// read, and all messages are still where they were. Each message is looked at again when it is read.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// What was chosen.
    pub(crate) roots: Vec<SavedPath>,
    pub(crate) kind: crate::Kind,
    pub(crate) files: Vec<FileRecord>,
    /// What the person said Gmail's labels mean: the messages are what they are by it.
    pub(crate) labels: crate::Labels,
    pub(crate) notes: Vec<Note>,
}

impl Record {
    /// The same files in another place: "was moved or deleted. Choose it again to go on."
    #[must_use]
    pub fn moved_to(mut self, places: &[PathBuf]) -> Self {
        self.roots = places.iter().map(|place| SavedPath::new(place)).collect();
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
    /// Of the first and the last megabyte.
    ends: [u8; 32],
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
        for start in [0, size.saturating_sub(ENDS)] {
            file.seek(SeekFrom::Start(start))?;
            let mut part = file.take(ENDS);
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
            ends: hash.finalize().into(),
        })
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
    fn a_print_covers_the_size_and_both_ends() {
        let mut bytes = vec![b'a'; 3 << 20];
        let whole = print(&bytes);
        assert_eq!(whole.size, 3 << 20);
        bytes.push(b'a');
        assert_ne!(print(&bytes), whole);
        bytes.pop();
        for (at, is_seen) in [
            (0, true),
            ((1 << 20) - 1, true),
            (1 << 20, false),
            ((2 << 20) - 1, false),
            (2 << 20, true),
            ((3 << 20) - 1, true),
        ] {
            bytes[at] = b'b';
            assert_eq!(print(&bytes) != whole, is_seen, "{at}");
            bytes[at] = b'a';
        }
        assert_eq!(print(&bytes), whole);
        assert_ne!(print(b""), print(b"a"));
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
