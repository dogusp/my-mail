//! The identifiers of folders, messages and conversations: the server's, and my-mail's own.
//!
//! A server names each folder and message with an opaque text id (Microsoft Graph's are about 150
//! characters of base64), and every message of a thread with the same conversation id. Those ids
//! come from the network, so they are checked like any untrusted text: [`ServerId`] and
//! [`ConversationId`] hold 1 to [`MAX_SERVER_ID_LEN`] visible ASCII characters (`!` to `~`), never
//! a space, a control character or anything outside ASCII, so they can be put in a URL path or a
//! log line without surprises. They are not personal: their `Debug` output shows them.
//!
//! my-mail's own ids for folders and messages ([`FolderId`], [`MessageId`]) are numbers the
//! database gives out: stable for as long as the folder or message is kept (a message keeps its id
//! when it moves to another folder), never reused, and meaningful only inside this computer's
//! database. They are never sent to a server or shown to the user.
//!
//! A delta sync is resumed from a [`DeltaLink`], the address the server gave for the next round.
//! It is kept as an opaque string; its `Debug` output does not show it (it carries the server's
//! sync token, which says nothing about the user but has no business in a log).

use std::fmt;
use std::str::FromStr;

/// The longest server id or conversation id, in bytes. Microsoft Graph's ids are under 200; the
/// margin is for other providers and longer id formats.
pub const MAX_SERVER_ID_LEN: usize = 1024;

/// The longest delta link, in bytes. Graph's are a few hundred bytes; the limit only keeps a
/// hostile server from filling the database.
pub const MAX_DELTA_LINK_LEN: usize = 16 * 1024;

/// Why a text is not a server id, a conversation id or a delta link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseIdError {
    /// The text is empty.
    #[error("the ID is empty")]
    Empty,
    /// The text is longer than its limit ([`MAX_SERVER_ID_LEN`] or [`MAX_DELTA_LINK_LEN`]).
    #[error("the ID is too long")]
    TooLong,
    /// The text has a character other than visible ASCII (`!` to `~`): a space, a control
    /// character or a non-ASCII one.
    #[error("the ID has a character that is not visible ASCII")]
    InvalidCharacter,
}

/// Checks `text` as an opaque id of at most `max` bytes of visible ASCII. Nothing is trimmed: an
/// id is used exactly as the server wrote it.
fn check_opaque(text: &str, max: usize) -> Result<(), ParseIdError> {
    if text.is_empty() {
        return Err(ParseIdError::Empty);
    }
    if text.len() > max {
        return Err(ParseIdError::TooLong);
    }
    if text.bytes().all(|byte| byte.is_ascii_graphic()) {
        Ok(())
    } else {
        Err(ParseIdError::InvalidCharacter)
    }
}

/// Defines an opaque text id with parsing, `Display`, `as_str` and a visible `Debug`.
macro_rules! opaque_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The id as the server wrote it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = ParseIdError;

            /// Accepts 1 to [`MAX_SERVER_ID_LEN`] bytes of visible ASCII, exactly as given.
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                check_opaque(text, MAX_SERVER_ID_LEN)?;
                Ok(Self(text.to_owned()))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.debug_tuple(stringify!($name)).field(&self.0).finish()
            }
        }
    };
}

/// How the ids of [`ServerId::of_draft`] begin.
const OF_DRAFT: &str = "my-mail:draft:";

opaque_id! {
    /// The id a server gives a folder or a message, unique in its mailbox.
    ServerId
}

impl ServerId {
    /// An id my-mail made itself, of visible ASCII.
    pub(crate) fn from_checked(id: String) -> Self {
        debug_assert!(check_opaque(&id, MAX_SERVER_ID_LEN).is_ok());
        Self(id)
    }

    /// The id of the message that stands for `draft` in Drafts while only this computer has it. No
    /// server gives out one like it.
    #[must_use]
    pub fn of_draft(draft: DraftId) -> Self {
        Self::from_checked(format!("{OF_DRAFT}{}", draft.raw()))
    }

    /// The draft this id stands for, when it is one of [`Self::of_draft`].
    #[must_use]
    pub fn as_draft(&self) -> Option<DraftId> {
        let raw = self.0.strip_prefix(OF_DRAFT)?.parse().ok()?;
        DraftId::from_raw(raw)
    }
}

opaque_id! {
    /// The id a server gives a conversation: every message of one thread carries the same one.
    ConversationId
}

/// Defines a local id: a positive number the database gives out.
macro_rules! local_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i64);

        impl $name {
            /// The id with this number, or `None` when it is not positive (the database never
            /// gives out zero or a negative id).
            #[must_use]
            pub const fn from_raw(raw: i64) -> Option<Self> {
                if raw > 0 { Some(Self(raw)) } else { None }
            }

            /// The id's number, as the database keeps it.
            #[must_use]
            pub const fn raw(self) -> i64 {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "{}", self.0)
            }
        }
    };
}

local_id! {
    /// my-mail's own id for a folder.
    FolderId
}

local_id! {
    /// my-mail's own id for a label, or for a category of an account's list. It stays when the label gets another name.
    LabelId
}

local_id! {
    /// my-mail's own id for a mail being written, from its first letter until it is sent.
    DraftId
}

local_id! {
    /// my-mail's own id for a calendar.
    CalendarId
}

local_id! {
    /// my-mail's own id for something in a calendar: an event, a series, or an occurrence that differs.
    EventId
}

local_id! {
    /// my-mail's own id for an address book, or a folder of contacts.
    ContactPlaceId
}

local_id! {
    /// my-mail's own id for a contact. One that is in two accounts is two contacts.
    ContactId
}

local_id! {
    /// my-mail's own id for a group of contacts.
    ContactGroupId
}

local_id! {
    /// my-mail's own id for one thing that is to be written to a calendar or an address book. A later one has a higher number.
    ItemChangeId
}

local_id! {
    /// my-mail's own id for a rule for new mail.
    RuleId
}

local_id! {
    /// my-mail's own id for one step the user took: an action, or an undo.
    StepId
}

local_id! {
    /// my-mail's own id for a message. It stays the same when the message moves to another folder
    /// (when the server keeps the message's own id across the move, as Microsoft Graph does with
    /// immutable ids).
    MessageId
}

/// Where a delta sync goes on from: the address the server gave at the end of a page.
///
/// Checked like a [`ServerId`] (visible ASCII only) with its own limit, [`MAX_DELTA_LINK_LEN`];
/// that it is an address of the provider's is for the provider's client to check before it
/// follows one.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DeltaLink(String);

impl DeltaLink {
    /// The link as the server wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for DeltaLink {
    type Err = ParseIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        check_opaque(text, MAX_DELTA_LINK_LEN)?;
        Ok(Self(text.to_owned()))
    }
}

impl fmt::Debug for DeltaLink {
    /// Its length only: the link carries the server's sync token.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "DeltaLink(<{} bytes>)", self.0.len())
    }
}

/// How far a delta sync has come: in the middle of a round (the server said there is more), or at
/// the end of one (the server said what to ask for next time).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeltaCursor {
    /// The round has more pages: the next one is fetched from this link (Graph's
    /// `@odata.nextLink`). Kept so an interrupted round resumes where it stopped.
    Next(DeltaLink),
    /// The round is complete: the next round starts from this link (Graph's
    /// `@odata.deltaLink`).
    Done(DeltaLink),
}

impl DeltaCursor {
    /// The link to fetch next, whichever kind it is.
    #[must_use]
    pub fn link(&self) -> &DeltaLink {
        match self {
            Self::Next(link) | Self::Done(link) => link,
        }
    }

    /// Whether this cursor ends a round.
    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self, Self::Done(_))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_id_of_a_draft_here_leads_back_to_it() {
        let draft = DraftId::from_raw(42).unwrap();
        let id = ServerId::of_draft(draft);
        assert_eq!(id.as_str(), "my-mail:draft:42");
        assert_eq!(id.as_draft(), Some(draft));
        for other in [
            "AAMkAD=",
            "my-mail:draft:",
            "my-mail:draft:0",
            "my-mail:draft:x",
            "my-mail:new:4",
        ] {
            assert_eq!(
                other.parse::<ServerId>().unwrap().as_draft(),
                None,
                "{other}"
            );
        }
    }

    #[test]
    fn graph_ids_are_accepted_as_written() {
        let id = "AAMkAGI2THVSAAA=_-+/AAA";
        let parsed: ServerId = id.parse().unwrap();
        assert_eq!(parsed.as_str(), id);
        assert_eq!(parsed.to_string(), id);
        assert_eq!(format!("{parsed:?}"), format!("ServerId({id:?})"));
        let conversation: ConversationId = "AAQkAGI2=".parse().unwrap();
        assert_eq!(conversation.as_str(), "AAQkAGI2=");
        assert_eq!(format!("{conversation:?}"), "ConversationId(\"AAQkAGI2=\")");
    }

    #[test]
    fn ids_outside_the_rules_are_refused() {
        let cases = [
            ("", ParseIdError::Empty),
            (" AAA", ParseIdError::InvalidCharacter),
            ("AAA ", ParseIdError::InvalidCharacter),
            ("A\nA", ParseIdError::InvalidCharacter),
            ("A\u{7F}", ParseIdError::InvalidCharacter),
            ("Aé", ParseIdError::InvalidCharacter),
            ("A\u{202E}", ParseIdError::InvalidCharacter),
        ];
        for (text, error) in cases {
            assert_eq!(text.parse::<ServerId>(), Err(error), "{text:?}");
            assert_eq!(text.parse::<ConversationId>(), Err(error), "{text:?}");
            assert_eq!(text.parse::<DeltaLink>(), Err(error), "{text:?}");
        }
    }

    #[test]
    fn ids_have_a_length_limit() {
        let longest = "A".repeat(MAX_SERVER_ID_LEN);
        assert!(longest.parse::<ServerId>().is_ok());
        assert_eq!(
            format!("{longest}A").parse::<ServerId>(),
            Err(ParseIdError::TooLong)
        );
        assert_eq!(
            format!("{longest}A").parse::<ConversationId>(),
            Err(ParseIdError::TooLong)
        );
        let link = "A".repeat(MAX_DELTA_LINK_LEN);
        assert!(link.parse::<DeltaLink>().is_ok());
        assert_eq!(
            format!("{link}A").parse::<DeltaLink>(),
            Err(ParseIdError::TooLong)
        );
    }

    #[test]
    fn delta_links_do_not_show_in_debug() {
        let link: DeltaLink =
            "https://graph.microsoft.com/v1.0/me/mailFolders/delta?$deltatoken=secretish"
                .parse()
                .unwrap();
        let shown = format!("{link:?}");
        assert!(!shown.contains("deltatoken"), "{shown}");
        assert_eq!(shown, format!("DeltaLink(<{} bytes>)", link.as_str().len()));
        let next = DeltaCursor::Next(link.clone());
        assert!(!format!("{next:?}").contains("deltatoken"));
        assert_eq!(next.link(), &link);
        assert!(!next.is_done());
        let done = DeltaCursor::Done(link.clone());
        assert!(done.is_done());
        assert_eq!(done.link(), &link);
    }

    #[test]
    fn local_ids_are_positive() {
        assert_eq!(FolderId::from_raw(0), None);
        assert_eq!(FolderId::from_raw(-3), None);
        assert_eq!(FolderId::from_raw(7).map(FolderId::raw), Some(7));
        assert_eq!(MessageId::from_raw(i64::MIN), None);
        let id = MessageId::from_raw(i64::MAX).unwrap();
        assert_eq!(id.raw(), i64::MAX);
        assert_eq!(id.to_string(), i64::MAX.to_string());
        assert_eq!(FolderId::from_raw(12).unwrap().to_string(), "12");
    }

    proptest! {
        #[test]
        fn any_text_parses_only_as_visible_ascii(text in any::<String>()) {
            match text.parse::<ServerId>() {
                Ok(id) => {
                    prop_assert_eq!(id.as_str(), text.as_str());
                    prop_assert!(!text.is_empty() && text.len() <= MAX_SERVER_ID_LEN);
                    prop_assert!(text.bytes().all(|byte| (b'!'..=b'~').contains(&byte)));
                }
                Err(_) => prop_assert!(
                    text.is_empty()
                        || text.len() > MAX_SERVER_ID_LEN
                        || text.bytes().any(|byte| !(b'!'..=b'~').contains(&byte))
                ),
            }
        }

        #[test]
        fn visible_ascii_always_parses(text in "[!-~]{1,200}") {
            let id: ServerId = text.parse().unwrap();
            prop_assert_eq!(id.to_string().parse::<ServerId>().unwrap(), id);
            let link: DeltaLink = text.parse().unwrap();
            prop_assert_eq!(link.as_str(), text.as_str());
        }
    }
}
