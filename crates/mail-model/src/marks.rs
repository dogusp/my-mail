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
    /// Messages that come back later. No mailbox has it by itself: it is a label of my-mail's, called [`SNOOZED`], which is put on when
    /// the Inbox is taken off.
    Snoozed,
}

/// What the folder, or the label, for snoozed messages is called in the mailbox.
pub const SNOOZED: &str = "Snoozed";

impl Place {
    /// Every one, in the order that decides which of them the lists show a message in.
    pub const ALL: [Self; 6] = [
        Self::Bin,
        Self::Spam,
        Self::Drafts,
        Self::Inbox,
        Self::Snoozed,
        Self::Sent,
    ];

    const fn bit(self) -> u8 {
        match self {
            Self::Inbox => 1,
            Self::Sent => 2,
            Self::Drafts => 4,
            Self::Spam => 8,
            Self::Bin => 16,
            Self::Snoozed => 32,
        }
    }

    const fn role(self) -> FolderRole {
        match self {
            Self::Inbox => FolderRole::Inbox,
            Self::Sent => FolderRole::SentItems,
            Self::Drafts => FolderRole::Drafts,
            Self::Spam => FolderRole::JunkEmail,
            Self::Bin => FolderRole::DeletedItems,
            Self::Snoozed => FolderRole::Regular,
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

    /// The one place the lists show the message in, `None` for the archive: no message is in two lists.
    #[must_use]
    pub fn shown_in(self) -> Option<Place> {
        Place::ALL.into_iter().find(|place| self.contains(*place))
    }

    /// The role of the folder the lists show the message in. That of snoozed messages has none of its own.
    #[must_use]
    pub fn folder(self) -> FolderRole {
        self.shown_in().map_or(FolderRole::Archive, Place::role)
    }

    /// What moving a message into `place` (`None`: the archive) puts on it and takes off it.
    ///
    /// That a message was sent, or is a draft, is no matter of where it lies: no move changes that, so an archived mail that was sent is
    /// in Sent. In the bin it keeps the places it had, for when it is taken out again.
    #[must_use]
    pub fn of_move(place: Option<Place>) -> (Self, Self) {
        let movable = Self::movable();
        match place {
            Some(Place::Bin) => (Self(Place::Bin.bit()), Self::default()),
            Some(place @ (Place::Inbox | Place::Spam | Place::Snoozed)) => {
                let on = Self(place.bit());
                (on, movable.without(on))
            }
            Some(Place::Sent | Place::Drafts) | None => (Self::default(), movable),
        }
    }

    /// The places a message can be moved into and out of; the others say what it is.
    fn movable() -> Self {
        [Place::Inbox, Place::Spam, Place::Bin, Place::Snoozed]
            .into_iter()
            .collect()
    }

    /// What brings a message back into exactly `places` puts on it and takes off it. A folder doesn't say all of them: a draft in the inbox is
    /// shown in Drafts.
    #[must_use]
    pub fn of_return(places: Self) -> (Self, Self) {
        let on = Self(places.0 & Self::movable().0);
        (on, Self::movable().without(on))
    }

    /// Whether a message in these places that was `moved` lacks one of them once it is moved back into the folder that showed it.
    #[must_use]
    pub fn are_lost_by(self, moved: Self) -> bool {
        self.without(moved.moved_into(self.shown_in())) != Self::default()
    }

    /// These after the message was moved into `place`.
    #[must_use]
    pub fn moved_into(self, place: Option<Place>) -> Self {
        let (on, off) = Self::of_move(place);
        self.without(off).with(on)
    }
}

impl From<Place> for Places {
    fn from(place: Place) -> Self {
        Self(place.bit())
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
    /// Its places, in a mailbox that has labels.
    #[must_use]
    pub fn places(&self) -> Option<Places> {
        match self {
            Self::Folder(_) => None,
            Self::Places(places) => Some(*places),
        }
    }

    /// Whether the lists show the message in `folder`, one of its account's.
    #[must_use]
    pub fn is_in(&self, folder: &Folder) -> bool {
        match self {
            Self::Folder(id) => folder.server_id == *id,
            Self::Places(places) => {
                folder.role == places.folder()
                    && (places.shown_in() != Some(Place::Snoozed)
                        || folder.name.as_str().eq_ignore_ascii_case(SNOOZED))
            }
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
            (&[Place::Sent, Place::Snoozed], FolderRole::Regular),
            (&[Place::Snoozed, Place::Inbox], FolderRole::Inbox),
            (&Place::ALL, FolderRole::DeletedItems),
        ] {
            assert_eq!(places(all).folder(), folder, "{all:?}");
        }
        assert_eq!(
            places(&[Place::Sent, Place::Snoozed]).shown_in(),
            Some(Place::Snoozed)
        );
    }

    #[test]
    fn a_move_changes_where_a_message_lies_and_not_what_it_is() {
        use Place::{Bin, Drafts, Inbox, Sent, Snoozed, Spam};
        for (before, into, after) in [
            // Mail to oneself, archived, belongs in Sent afterwards.
            (&[Sent, Inbox][..], None, &[Sent][..]),
            (&[Inbox], None, &[]),
            (&[Snoozed], None, &[]),
            (&[Spam], Some(Inbox), &[Inbox]),
            (&[Bin, Inbox], Some(Inbox), &[Inbox]),
            (&[Snoozed, Sent], Some(Inbox), &[Inbox, Sent]),
            (&[Inbox, Sent], Some(Snoozed), &[Snoozed, Sent]),
            (&[Inbox], Some(Spam), &[Spam]),
            // What it was is known when it is taken out of the bin.
            (&[Inbox, Sent], Some(Bin), &[Bin, Inbox, Sent]),
            (&[Bin, Inbox, Sent], Some(Sent), &[Sent]),
            (&[Bin, Drafts], Some(Drafts), &[Drafts]),
        ] {
            assert_eq!(
                places(before).moved_into(into),
                places(after),
                "{before:?} into {into:?}"
            );
        }
        for bits in 0..64 {
            let any = Places::from_bits(bits).unwrap();
            for into in Place::ALL.map(Some).into_iter().chain([None]) {
                let moved = any.moved_into(into);
                assert_eq!(moved.moved_into(into), moved, "twice is once");
                assert_eq!(moved.contains(Sent), any.contains(Sent));
                assert_eq!(moved.contains(Drafts), any.contains(Drafts));
            }
        }
    }

    #[test]
    fn a_message_comes_back_into_every_place_it_was_in() {
        use Place::{Bin, Drafts, Inbox, Sent, Snoozed};
        for (before, into, is_lost) in [
            (&[Inbox][..], None, false),
            (&[Inbox, Sent], Some(Bin), false),
            (&[Drafts, Inbox], None, true),
            (&[Drafts, Inbox], Some(Bin), true),
            (&[Bin, Inbox, Sent], None, true),
            (&[Inbox, Snoozed], None, true),
        ] {
            let moved = places(before).moved_into(into);
            assert_eq!(places(before).are_lost_by(moved), is_lost, "{before:?}");
        }
        for (before, into) in (0..64).flat_map(|bits| {
            let all = Place::ALL.map(Some).into_iter().chain([None]);
            all.map(move |into| (Places::from_bits(bits).unwrap(), into))
        }) {
            let moved = before.moved_into(into);
            let (on, off) = Places::of_return(before);
            assert_eq!(moved.without(off).with(on), before);
        }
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
        // The snoozed messages' folder is known by its name alone.
        let snoozed = Whereabouts::Places(places(&[Place::Snoozed]));
        let called = |name| Folder {
            role: FolderRole::Regular,
            name: crate::FolderName::new(name),
            ..folder.clone()
        };
        assert!(snoozed.is_in(&called("Snoozed")));
        assert!(!snoozed.is_in(&called("Work")));
        assert!(!snoozed.is_in(&folder));
    }

    #[test]
    fn stored_places_come_back() {
        for bits in 0..64 {
            assert_eq!(Places::from_bits(bits).map(Places::bits), Some(bits));
        }
        assert_eq!(Places::from_bits(64), None);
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
