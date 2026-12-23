//! The ids of the Gmail API, each a type of its own.

use std::fmt;

use crate::text;

/// The longest id kept. A message's is 16 characters, a label's a few more.
const MAX_ID_BYTES: usize = 256;
/// The longest id of an attachment or token of a page kept: a few hundred characters today.
const MAX_LONG_ID_BYTES: usize = 4096;

macro_rules! id {
    ($(#[$meta:meta])* $name:ident, $most:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// An id Google gave, or one kept from before; `None` unless it is visible ASCII of a
            /// sensible length. Dots alone are none: in an address they mean another place.
            #[must_use]
            pub fn new(text: &str) -> Option<Self> {
                if matches!(text, "." | "..") {
                    return None;
                }
                text::identifier(text, $most).map(Self)
            }

            /// The id as Google writes it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

id!(
    /// A message: "The immutable ID of the message". It stays when labels change. A draft's message
    /// is another one after every save, and once more when it is sent.
    MessageId,
    MAX_ID_BYTES
);
id!(
    /// A conversation.
    ThreadId,
    MAX_ID_BYTES
);
id!(
    /// A label: a system one by its fixed name ([`SystemLabel`]), a user's as Gmail numbered it.
    LabelId,
    MAX_ID_BYTES
);
id!(
    /// A draft: "The immutable ID of the draft", which stays while its message is replaced.
    DraftId,
    MAX_ID_BYTES
);
id!(
    /// A filter.
    FilterId,
    MAX_ID_BYTES
);
id!(
    /// The content of an attachment. It is for fetching it now, not for keeping: Google promises
    /// immutability for the id of a message and of a part ([`Part::id`](crate::Part::id)), not for
    /// this one, and developers report a new one with every answer.
    AttachmentId,
    MAX_LONG_ID_BYTES
);
id!(
    /// Where the next page of a list begins.
    PageToken,
    MAX_LONG_ID_BYTES
);

/// A point in the mailbox's history: "History IDs increase chronologically but are not contiguous".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HistoryId(u64);

impl HistoryId {
    /// The id with this number.
    #[must_use]
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    /// The number, to be kept.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for HistoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

macro_rules! system_labels {
    ($($(#[$meta:meta])* $name:ident = $id:literal,)*) => {
        /// The labels Gmail has in every mailbox, by their fixed ids
        /// (<https://developers.google.com/workspace/gmail/api/guides/labels>, which says that
        /// there are more).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[non_exhaustive]
        pub enum SystemLabel {
            $($(#[$meta])* $name,)*
        }

        impl SystemLabel {
            /// All of them.
            pub const ALL: &[Self] = &[$(Self::$name),*];

            /// Its id, which is its name in capitals.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => $id,)*
                }
            }
        }
    };
}

system_labels! {
    /// In the inbox.
    Inbox = "INBOX",
    /// Spam.
    Spam = "SPAM",
    /// In the bin.
    Trash = "TRASH",
    /// Not read yet.
    Unread = "UNREAD",
    /// With a star.
    Starred = "STARRED",
    /// Important, as Gmail judges.
    Important = "IMPORTANT",
    /// Sent by the user. Gmail sets it, nobody else can.
    Sent = "SENT",
    /// A draft. Gmail sets it, nobody else can.
    Draft = "DRAFT",
    /// The Primary tab.
    Personal = "CATEGORY_PERSONAL",
    /// The Social tab.
    Social = "CATEGORY_SOCIAL",
    /// The Promotions tab.
    Promotions = "CATEGORY_PROMOTIONS",
    /// The Updates tab.
    Updates = "CATEGORY_UPDATES",
    /// The Forums tab.
    Forums = "CATEGORY_FORUMS",
}

impl SystemLabel {
    /// Its id.
    #[must_use]
    pub fn id(self) -> LabelId {
        LabelId(self.as_str().to_owned())
    }

    /// Whether anybody but Gmail may put it on a message or take it off.
    #[must_use]
    pub const fn can_be_changed(self) -> bool {
        !matches!(self, Self::Sent | Self::Draft)
    }
}

impl From<SystemLabel> for LabelId {
    fn from(label: SystemLabel) -> Self {
        label.id()
    }
}

impl LabelId {
    /// The ids as Google writes them, for a request.
    pub(crate) fn texts(ids: &[Self]) -> Vec<&str> {
        ids.iter().map(Self::as_str).collect()
    }

    /// Which system label it is, if one my-mail knows.
    #[must_use]
    pub fn system(&self) -> Option<SystemLabel> {
        SystemLabel::ALL
            .iter()
            .copied()
            .find(|label| label.as_str() == self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked() {
        assert_eq!(MessageId::new("18c0ffee").unwrap().as_str(), "18c0ffee");
        assert!(MessageId::new("18c0\nffee").is_none());
        assert!(MessageId::new("").is_none());
        // They would vanish from the address: `messages/../trash` is `trash`.
        assert!(MessageId::new(".").is_none() && LabelId::new("..").is_none());
        assert!(LabelId::new(&"x".repeat(257)).is_none());
        assert!(AttachmentId::new(&"x".repeat(4096)).is_some());
        assert!(AttachmentId::new(&"x".repeat(4097)).is_none());
        assert_eq!(HistoryId::new(7).to_string(), "7");
        assert_eq!(DraftId::new("r-1").unwrap().to_string(), "r-1");
    }

    #[test]
    fn system_labels_are_known_by_their_ids() {
        for label in SystemLabel::ALL {
            assert_eq!(label.id().system(), Some(*label));
        }
        assert_eq!(LabelId::new("Label_1").unwrap().system(), None);
        assert!(SystemLabel::Trash.can_be_changed());
        assert!(!SystemLabel::Sent.can_be_changed());
        assert!(!SystemLabel::Draft.can_be_changed());
    }
}
