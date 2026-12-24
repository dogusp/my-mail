//! What calendars and contacts have in common wherever they are kept: the id and the version of an item, what a round of
//! changes says about it, and how a change to it ended.

use std::fmt;
use std::str::FromStr;

use crate::ParseIdError;

/// The longest id of a calendar, an event, an address book or a contact, in bytes. `CalDAV` and `CardDAV` have whole
/// addresses for it.
pub const MAX_REMOTE_ID_LEN: usize = 4096;
/// The longest version of an item, in bytes.
pub const MAX_ITEM_VERSION_LEN: usize = 1024;

/// The id a server gives a calendar, an event, an address book or a contact: 1 to [`MAX_REMOTE_ID_LEN`] bytes of visible
/// ASCII, exactly as written.
///
/// It is not a [`ServerId`](crate::ServerId), because it can name a person: a calendar at Google has its owner's address
/// for an id, and one at a `CalDAV` server has it in its path. So `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteId(String);

impl RemoteId {
    /// The id as the server wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for RemoteId {
    type Err = ParseIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check(text, MAX_REMOTE_ID_LEN, |letter| letter.is_ascii_graphic())?;
        Ok(Self(text.to_owned()))
    }
}

impl fmt::Debug for RemoteId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RemoteId(<redacted>)")
    }
}

/// Which version of an item was read: an `ETag` at Google and DAV servers, the change key at Microsoft. It says only
/// whether something is the same as before, never what is newer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemVersion(String);

impl ItemVersion {
    /// The version as the server wrote it, with the quotes of an `ETag`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ItemVersion {
    type Err = ParseIdError;

    /// Takes 1 to [`MAX_ITEM_VERSION_LEN`] bytes of ASCII without control characters. A space is no letter of an `ETag`
    /// and is there all the same at some servers.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check(text, MAX_ITEM_VERSION_LEN, |letter| {
            letter == ' ' || letter.is_ascii_graphic()
        })?;
        Ok(Self(text.to_owned()))
    }
}

fn check(text: &str, max: usize, is_allowed: fn(char) -> bool) -> Result<(), ParseIdError> {
    if text.is_empty() {
        Err(ParseIdError::Empty)
    } else if text.len() > max {
        Err(ParseIdError::TooLong)
    } else if text.chars().all(is_allowed) {
        Ok(())
    } else {
        Err(ParseIdError::InvalidCharacter)
    }
}

/// What a round of changes says about one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemChange<T> {
    /// It is new or different, and this is the whole of it.
    Upsert(Box<T>),
    /// It is gone, and the server said so about this very item. One that was only missing somewhere is not.
    Removed(RemoteId),
    /// It is there and could not be read. What is stored of it is old and is kept.
    Unreadable(Option<RemoteId>),
}

/// How a change to an item ended that was made from a version read before. When nobody knows how it ended, that is an
/// error and not one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeOutcome<T> {
    /// It is changed, and this is what it is now.
    Changed(Box<T>),
    /// Nothing was written: somebody changed it since it was read, and this is what it is now.
    ChangedElsewhere(Box<T>),
    /// Nothing was written: it is gone.
    Gone,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_visible_ascii_of_a_limited_length() {
        let id: RemoteId = "https://dav.example.com/ann%40example.com/a.ics"
            .parse()
            .unwrap();
        assert_eq!(
            id.as_str(),
            "https://dav.example.com/ann%40example.com/a.ics"
        );
        assert_eq!(format!("{id:?}"), "RemoteId(<redacted>)");
        assert!("a".repeat(MAX_REMOTE_ID_LEN).parse::<RemoteId>().is_ok());
        for (text, error) in [
            (String::new(), ParseIdError::Empty),
            ("a".repeat(MAX_REMOTE_ID_LEN + 1), ParseIdError::TooLong),
            ("a b".to_owned(), ParseIdError::InvalidCharacter),
            ("ä".to_owned(), ParseIdError::InvalidCharacter),
        ] {
            assert_eq!(text.parse::<RemoteId>(), Err(error));
        }
    }

    #[test]
    fn a_version_keeps_its_quotes_and_holds_no_line_end() {
        let version: ItemVersion = "W/\"a b\"".parse().unwrap();
        assert_eq!(version.as_str(), "W/\"a b\"");
        for (text, error) in [
            (String::new(), ParseIdError::Empty),
            ("a".repeat(MAX_ITEM_VERSION_LEN + 1), ParseIdError::TooLong),
            ("a\r\nb".to_owned(), ParseIdError::InvalidCharacter),
        ] {
            assert_eq!(text.parse::<ItemVersion>(), Err(error));
        }
    }
}
