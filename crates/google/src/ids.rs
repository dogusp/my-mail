//! The ids of the two services, each a type of its own, and the names my-mail gives beforehand.

use std::fmt;

use crate::error::GoogleError;
use crate::text;

const MAX_ID_BYTES: usize = 1_024;
const MAX_CURSOR_BYTES: usize = 16 * 1_024;
const NO_RANDOM: GoogleError = GoogleError::InvalidInput("the system has no random numbers");

macro_rules! id {
    ($(#[$meta:meta])* $name:ident, $most:expr) => {
        $(#[$meta])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// One Google gave, or one stored before; `None` unless it is visible ASCII of a sensible
            /// length. Dots alone are none: in an address they mean another place.
            #[must_use]
            pub fn new(text: &str) -> Option<Self> {
                if matches!(text, "." | "..") {
                    return None;
                }
                text::identifier(text, $most).map(Self)
            }

            /// As Google writes it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

id!(
    /// A calendar. That of a person is their address, so `Debug` does not show it.
    CalendarId,
    MAX_ID_BYTES
);
id!(
    /// An event, a series, or one meeting of a series, within a calendar. The copies in the calendars of the
    /// invited have the same id.
    EventId,
    MAX_ID_BYTES
);
id!(
    /// Where a round of changes ended. Opaque; for the same calendar or account only.
    Cursor,
    MAX_CURSOR_BYTES
);

impl fmt::Debug for CalendarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CalendarId(…)")
    }
}

impl fmt::Debug for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EventId({})", self.0)
    }
}

impl fmt::Debug for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cursor(…)")
    }
}

impl CalendarId {
    /// The user's own calendar, by the word Google has for it.
    #[must_use]
    pub fn primary() -> Self {
        Self("primary".to_owned())
    }
}

impl EventId {
    /// The id of a new event: "characters allowed in the ID are those used in base32hex encoding, i.e.
    /// lowercase letters a-v and digits 0-9", between 5 and 1024 of them
    /// (<https://developers.google.com/workspace/calendar/api/v3/reference/events/insert>).
    ///
    /// Make one when the user presses Save or Send, **store it before the event is sent**, and use the same
    /// one until the event is known to be there.
    ///
    /// # Errors
    ///
    /// [`GoogleError::InvalidInput`] when the system has no random numbers.
    pub fn random() -> Result<Self, GoogleError> {
        const DIGITS: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";
        let mut bits = text::random().ok_or(NO_RANDOM)?;
        let mut id = String::with_capacity(26);
        for _ in 0..26 {
            let digit = usize::try_from(bits & 31).unwrap_or(0);
            id.push(char::from(DIGITS[digit]));
            bits >>= 5;
        }
        Ok(Self(id))
    }

    /// Whether a new event can have it.
    pub(crate) fn is_ours(&self) -> bool {
        (5..=MAX_ID_BYTES).contains(&self.0.len())
            && self
                .0
                .bytes()
                .all(|letter| matches!(letter, b'0'..=b'9' | b'a'..=b'v'))
    }
}

/// `people/…` and `contactGroups/…`: two segments of an address.
macro_rules! resource {
    ($(#[$meta:meta])* $name:ident, $collection:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// One Google gave, or one stored before; `None` for anything that is not one.
            #[must_use]
            pub fn new(text: &str) -> Option<Self> {
                let id = text.strip_prefix(concat!($collection, "/"))?;
                let is_plain = |letter: u8| {
                    letter.is_ascii_alphanumeric() || matches!(letter, b'-' | b'_' | b'.' | b'~')
                };
                (!matches!(id, "" | "." | "..")
                    && id.len() <= MAX_ID_BYTES
                    && id.bytes().all(is_plain))
                .then(|| Self(text.to_owned()))
            }

            /// As Google writes it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// What stands behind the slash.
            pub(crate) fn last(&self) -> &str {
                &self.0[concat!($collection, "/").len()..]
            }
        }
    };
}

resource!(
    /// A contact (`people/c…`). It can change: [`ContactRecord::earlier_ids`](crate::ContactRecord::earlier_ids).
    ContactId,
    "people"
);
resource!(
    /// A group of contacts, what Google's own pages call a label.
    GroupId,
    "contactGroups"
);

impl GroupId {
    /// Everybody in the user's contacts. A contact in no group at all would not be one.
    #[must_use]
    pub fn my_contacts() -> Self {
        Self("contactGroups/myContacts".to_owned())
    }

    /// The favourites.
    #[must_use]
    pub fn starred() -> Self {
        Self("contactGroups/starred".to_owned())
    }
}

/// The name a new contact is given before it is sent: Google has no ids of ours for contacts, but keeps a
/// word of ours beside them (`clientData`). To be made, stored and used as [`EventId::random`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContactName(String);

impl ContactName {
    /// A new one.
    ///
    /// # Errors
    ///
    /// [`GoogleError::InvalidInput`] when the system has no random numbers.
    pub fn random() -> Result<Self, GoogleError> {
        Ok(Self(format!("{:032x}", text::random().ok_or(NO_RANDOM)?)))
    }

    /// One stored earlier.
    #[must_use]
    pub fn from_stored(text: &str) -> Option<Self> {
        text::identifier(text, 64).map(Self)
    }

    /// As text, to store it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_are_what_google_takes_and_never_the_same() {
        let ids: std::collections::BTreeSet<EventId> =
            (0..500).map(|_| EventId::random().unwrap()).collect();
        assert_eq!(ids.len(), 500);
        assert!(ids.iter().all(|id| id.is_ours() && id.as_str().len() == 26));
        assert!(!EventId::new("abcd").unwrap().is_ours());
        assert!(!EventId::new("abcxyz_1").unwrap().is_ours());
        assert_ne!(
            ContactName::random().unwrap(),
            ContactName::random().unwrap()
        );
        let name = ContactName::random().unwrap();
        assert_eq!(ContactName::from_stored(name.as_str()), Some(name));
    }

    #[test]
    fn ids_never_lead_elsewhere() {
        for bad in ["", ".", "..", "a b", "é", "a\n"] {
            assert_eq!(EventId::new(bad), None, "{bad:?}");
            assert_eq!(CalendarId::new(bad), None, "{bad:?}");
        }
        for bad in [
            "people/",
            "people/..",
            "people/a/b",
            "people/a:deleteContact",
            "people/a?x",
            "contactGroups/a",
            "c1",
        ] {
            assert_eq!(ContactId::new(bad), None, "{bad}");
        }
        assert_eq!(ContactId::new("people/c12").unwrap().last(), "c12");
        assert_eq!(
            GroupId::new("contactGroups/starred"),
            Some(GroupId::starred())
        );
        let shown = format!("{:?}", CalendarId::new("ada@example.com").unwrap());
        assert!(!shown.contains("ada"));
    }
}
