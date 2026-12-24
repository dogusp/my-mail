//! What a message is marked with in a mailbox that has labels and no folders. There one message can be in several places at once,
//! and that it is unread is a mark like the others.

use crate::action::CategoryName;
use crate::folder::{Folder, FolderRole};
use crate::ids::ServerId;

/// One of the mailbox's own places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// New mail.
    Inbox,
    /// Sent mail.
    Sent,
    /// Messages being written.
    Drafts,
    /// What the server took for junk.
    Spam,
    /// Deleted messages, until they are gone for good.
    Bin,
}

impl Place {
    /// Every one, in the order that decides which of them the lists show a message in.
    pub const ALL: [Self; 5] = [Self::Bin, Self::Spam, Self::Drafts, Self::Inbox, Self::Sent];

    const fn bit(self) -> u8 {
        match self {
            Self::Inbox => 1,
            Self::Sent => 2,
            Self::Drafts => 4,
            Self::Spam => 8,
            Self::Bin => 16,
        }
    }

    const fn role(self) -> FolderRole {
        match self {
            Self::Inbox => FolderRole::Inbox,
            Self::Sent => FolderRole::SentItems,
            Self::Drafts => FolderRole::Drafts,
            Self::Spam => FolderRole::JunkEmail,
            Self::Bin => FolderRole::DeletedItems,
        }
    }
}

/// The places a message is in; none of them is the archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Places(u8);

impl Places {
    /// The set as it is stored.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// A stored set; `None` when it has a place this version does not know.
    #[must_use]
    pub fn from_bits(bits: u8) -> Option<Self> {
        let all: Self = Place::ALL.into_iter().collect();
        (bits & !all.0 == 0).then_some(Self(bits))
    }

    /// Whether the message is in `place`.
    #[must_use]
    pub const fn contains(self, place: Place) -> bool {
        self.0 & place.bit() != 0
    }

    /// These and `others`.
    #[must_use]
    pub const fn with(self, others: Self) -> Self {
        Self(self.0 | others.0)
    }

    /// These without `others`.
    #[must_use]
    pub const fn without(self, others: Self) -> Self {
        Self(self.0 & !others.0)
    }

    /// The one folder the lists show the message in: no message is in two of them.
    #[must_use]
    pub fn folder(self) -> FolderRole {
        Place::ALL
            .into_iter()
            .find(|place| self.contains(*place))
            .map_or(FolderRole::Archive, Place::role)
    }
}

impl FromIterator<Place> for Places {
    fn from_iter<I: IntoIterator<Item = Place>>(places: I) -> Self {
        Self(places.into_iter().fold(0, |all, place| all | place.bit()))
    }
}

/// Where a message is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Whereabouts {
    /// In this folder.
    Folder(ServerId),
    /// In these places of a mailbox that has labels.
    Places(Places),
}

impl Whereabouts {
    /// Whether the lists show the message in `folder`, one of its account's.
    #[must_use]
    pub fn is_in(&self, folder: &Folder) -> bool {
        match self {
            Self::Folder(id) => folder.server_id == *id,
            Self::Places(places) => folder.role == places.folder(),
        }
    }
}

/// A set of marks: all of a message's, or those put on or taken off it. `Debug` names no category, which can be private.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Marks {
    /// Its places.
    pub places: Places,
    /// It was not read.
    pub unread: bool,
    /// It is flagged.
    pub flagged: bool,
    /// The user's own labels, which my-mail shows as categories; each once.
    pub categories: Vec<CategoryName>,
}

impl std::fmt::Debug for Marks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Marks")
            .field("places", &self.places)
            .field("unread", &self.unread)
            .field("flagged", &self.flagged)
            .field("categories", &self.categories.len())
            .finish()
    }
}

impl Marks {
    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places == Places::default()
            && !self.unread
            && !self.flagged
            && self.categories.is_empty()
    }

    fn names(&self, name: &CategoryName) -> bool {
        self.categories.iter().any(|one| one.key() == name.key())
    }

    /// Whether every one of `others` is among these.
    #[must_use]
    pub fn has_all(&self, others: &Self) -> bool {
        others.places.without(self.places) == Places::default()
            && (self.unread || !others.unread)
            && (self.flagged || !others.flagged)
            && others.categories.iter().all(|name| self.names(name))
    }

    /// Adds `others`.
    pub fn put(&mut self, others: &Self) {
        self.places = self.places.with(others.places);
        self.unread |= others.unread;
        self.flagged |= others.flagged;
        for name in &others.categories {
            if !self.names(name) {
                self.categories.push(name.clone());
            }
        }
    }

    /// Takes `others` away.
    pub fn take(&mut self, others: &Self) {
        self.places = self.places.without(others.places);
        self.unread &= !others.unread;
        self.flagged &= !others.flagged;
        self.categories.retain(|name| !others.names(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(all: &[Place]) -> Places {
        all.iter().copied().collect()
    }

    fn category(name: &str) -> CategoryName {
        CategoryName::new(name).unwrap()
    }

    #[test]
    fn a_message_is_shown_in_one_folder() {
        for (all, folder) in [
            (&[][..], FolderRole::Archive),
            (&[Place::Sent], FolderRole::SentItems),
            (&[Place::Sent, Place::Inbox], FolderRole::Inbox),
            (&[Place::Inbox, Place::Drafts], FolderRole::Drafts),
            (&[Place::Drafts, Place::Spam], FolderRole::JunkEmail),
            (&Place::ALL, FolderRole::DeletedItems),
        ] {
            assert_eq!(places(all).folder(), folder, "{all:?}");
        }
        // Mail to oneself, archived, belongs in Sent afterwards.
        let own = places(&[Place::Sent, Place::Inbox]);
        let archived = own.without(places(&[Place::Inbox]));
        assert_eq!(archived.folder(), FolderRole::SentItems);
    }

    #[test]
    fn a_folder_knows_whether_it_shows_a_message() {
        let folder = Folder {
            id: crate::FolderId::from_raw(1).unwrap(),
            account: crate::AccountId::random(),
            server_id: "in".parse().unwrap(),
            parent: None,
            name: crate::FolderName::new("Inbox"),
            role: FolderRole::Inbox,
            unread: 0,
            total: 0,
            hidden: false,
        };
        assert!(Whereabouts::Folder("in".parse().unwrap()).is_in(&folder));
        assert!(!Whereabouts::Folder("out".parse().unwrap()).is_in(&folder));
        let own = [Place::Sent, Place::Inbox];
        assert!(Whereabouts::Places(places(&own)).is_in(&folder));
        assert!(!Whereabouts::Places(places(&own[..1])).is_in(&folder));
    }

    #[test]
    fn stored_places_come_back() {
        for bits in 0..32 {
            assert_eq!(Places::from_bits(bits).map(Places::bits), Some(bits));
        }
        assert_eq!(Places::from_bits(32), None);
        assert_eq!(Places::from_bits(255), None);
    }

    #[test]
    fn marks_are_put_on_and_taken_off() {
        let inbox = Marks {
            places: places(&[Place::Inbox]),
            unread: true,
            ..Marks::default()
        };
        let trip = Marks {
            flagged: true,
            categories: vec![category("Trip")],
            ..Marks::default()
        };
        let mut all = inbox.clone();
        assert!(!all.has_all(&trip));
        all.put(&trip);
        all.put(&Marks {
            categories: vec![category("trip")],
            ..Marks::default()
        });
        assert_eq!(all.categories.len(), 1, "one label, however it is written");
        assert!(all.has_all(&trip) && all.has_all(&inbox));
        assert!(!format!("{all:?}").contains("Trip"));
        all.take(&trip);
        assert_eq!(all, inbox);
        assert!(!inbox.has_all(&trip));
        all.take(&inbox);
        assert!(all.is_empty() && !inbox.is_empty() && !trip.is_empty());
        assert!(inbox.has_all(&all));
    }
}
