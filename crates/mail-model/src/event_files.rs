//! The files of an event: those it has, and those the user wants with it or gone from it.
//!
//! A file on its way to a server is a **copy** my-mail made when the user chose it: what they chose can be moved or changed before the
//! event is saved. The copy is known by its name in the store, and by the sum of its bytes, which also tells whether the server has the
//! file already: so nothing is attached twice when a call has to be made again.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{OccurrenceKey, RemoteId, SafeFileName};

/// The largest file that goes with an event, in bytes: Microsoft takes none larger, and no other server takes any.
pub const MAX_EVENT_FILE_BYTES: u64 = 150 * 1024 * 1024;

/// A file of this computer that is to go with an event. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewEventFile {
    /// What the store calls the copy.
    pub copy: String,
    /// The name people see.
    pub name: String,
    /// Its size in bytes, exactly.
    pub size: u64,
    /// The SHA-256 of its bytes.
    pub sha256: [u8; 32],
}

impl fmt::Debug for NewEventFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "NewEventFile({} bytes)", self.size)
    }
}

/// What is to be different about the files of an event. Those it does not name stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesWish {
    /// They come to it.
    pub add: Vec<NewEventFile>,
    /// They go from it: the [ids](EventFile::id) they have there. One that is gone already is no error.
    pub remove: Vec<RemoteId>,
    /// Set where the whole series is changed and the user looked at the files of this one meeting: [`Self::remove`] holds the ids they
    /// have **there**. The series can have the same files under other ids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<OccurrenceKey>,
    /// What is known of those in [`Self::remove`], to find them in the series by.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<SeenFile>,
}

/// A file as it stood in a list: what it is found by where it has another id. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFile {
    /// Its id in that list.
    pub id: RemoteId,
    /// Its name.
    pub name: String,
    /// About how large it is.
    pub size: Option<u64>,
    /// Its place among those of the same name and size, from 0.
    pub place: usize,
    /// How many of those there were.
    pub of: usize,
}

impl fmt::Debug for SeenFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "SeenFile({} of {})", self.place, self.of)
    }
}

impl SeenFile {
    /// The file with this id, as it stands among `all`. `None` when it is not there.
    #[must_use]
    pub fn among(all: &[EventFile], id: &RemoteId) -> Option<Self> {
        let at = all.iter().position(|file| file.id == *id)?;
        let file = &all[at];
        let is_like = |other: &&EventFile| other.name == file.name && other.size == file.size;
        Some(Self {
            id: id.clone(),
            name: file.name.as_str().to_owned(),
            size: file.size,
            place: all[..at].iter().filter(is_like).count(),
            of: all.iter().filter(is_like).count(),
        })
    }

    /// Whether another one had the same name and size.
    #[must_use]
    pub fn is_like(&self, other: &Self) -> bool {
        self.name == other.name && self.size == other.size
    }
}

impl FilesWish {
    /// Whether nothing would change.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

/// A file an event has. **Its name is a stranger's.** `Debug` shows neither that nor where it is.
#[derive(Clone, PartialEq, Eq)]
pub struct EventFile {
    /// What it is asked for by, within its event.
    pub id: RemoteId,
    /// Its name, safe to save it under.
    pub name: SafeFileName,
    /// About how large it is, in bytes; `None` where nobody says.
    pub size: Option<u64>,
    /// Where it is.
    pub at: FileAt,
}

/// Where a file of an event is.
#[derive(Clone, PartialEq, Eq)]
pub enum FileAt {
    /// The calendar's server has it, or the event itself does: it can be opened and saved.
    There,
    /// Somewhere else, as a file on Google Drive: only a browser gets there. The address is `https` and **somebody else's**.
    Link(String),
    /// Nobody can get it from here: another item of a mailbox, or a place on somebody else's computer.
    Elsewhere,
}

impl fmt::Debug for EventFile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventFile")
            .field("size", &self.size)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for FileAt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::There => "There",
            Self::Link(_) => "Link",
            Self::Elsewhere => "Elsewhere",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_is_said_of_a_file_shows_its_name_or_its_address() {
        let new = NewEventFile {
            copy: "file-1".to_owned(),
            name: "Salaries.xlsx".to_owned(),
            size: 7,
            sha256: [1; 32],
        };
        assert_eq!(format!("{new:?}"), "NewEventFile(7 bytes)");
        let there = EventFile {
            id: "FAKE-1".parse().unwrap(),
            name: SafeFileName::new("Salaries.xlsx"),
            size: Some(7),
            at: FileAt::Link("https://example.com/secret".to_owned()),
        };
        let said = format!("{there:?}");
        assert!(
            !said.contains("Salaries") && !said.contains("secret") && !said.contains("FAKE"),
            "{said}"
        );
    }

    #[test]
    fn a_file_is_known_by_its_place_among_those_like_it() {
        let file = |id: &str, name: &str, size| EventFile {
            id: id.parse().unwrap(),
            name: SafeFileName::new(name),
            size,
            at: FileAt::There,
        };
        let all = [
            file("1", "Plan.pdf", Some(7)),
            file("2", "Plan.pdf", Some(8)),
            file("3", "Plan.pdf", Some(7)),
            file("4", "Costs.pdf", Some(7)),
        ];
        let seen = |id: &str| SeenFile::among(&all, &id.parse().unwrap());
        let places = ["1", "2", "3", "4"].map(|id| {
            let seen = seen(id).unwrap();
            (seen.place, seen.of)
        });
        assert_eq!(places, [(0, 2), (0, 1), (1, 2), (0, 1)]);
        assert_eq!(seen("5"), None);
        let [first, second, third] = ["1", "2", "3"].map(|id| seen(id).unwrap());
        assert!(first.is_like(&third) && !first.is_like(&second));
        assert_eq!(format!("{third:?}"), "SeenFile(1 of 2)");
    }

    /// What an older version stored says nothing of where the files were seen.
    #[test]
    fn a_wish_of_an_older_version_is_read_and_a_plain_one_is_stored_as_before() {
        let text = r#"{"add":[],"remove":["FAKE-1"]}"#;
        let wish: FilesWish = serde_json::from_str(text).unwrap();
        assert_eq!((wish.seen_at, wish.known.len()), (None, 0));
        assert_eq!(serde_json::to_string(&wish).unwrap(), text);
    }

    #[test]
    fn a_wish_about_no_file_is_empty() {
        assert!(FilesWish::default().is_empty());
        let removes = FilesWish {
            remove: vec!["FAKE-1".parse().unwrap()],
            ..FilesWish::default()
        };
        assert!(!removes.is_empty());
    }
}
