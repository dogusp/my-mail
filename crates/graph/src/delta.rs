//! Delta query: pages of changes, and the links that continue a round or start the next one.
//!
//! Microsoft (<https://learn.microsoft.com/graph/delta-query-overview>): a delta answer carries
//! either an `@odata.nextLink` ("there are more pages of data to retrieve in the session, even if
//! the current response contains an empty result") or an `@odata.deltaLink` (the round is over;
//! keep it for the next round), never both. The links are opaque: they encode the query of the
//! first request and are followed as they are, without adding to them.

use std::fmt;
use std::marker::PhantomData;

use url::Url;

/// The link to the next page of a round (`@odata.nextLink`): follow it to read the rest.
///
/// `T` is what the round reads ([`FolderChange`](crate::FolderChange) or
/// [`MessageChange`](crate::MessageChange)), so a link of one kind cannot be followed as the
/// other. `Debug` does not show it (it holds ids and tokens no log needs).
pub struct NextLink<T> {
    url: Url,
    kind: PhantomData<fn() -> T>,
}

/// The link that starts the next round (`@odata.deltaLink`): keep it with the collection, and the
/// next round reads only what changed since.
///
/// It can be stored as text ([`DeltaLink::as_str`]) and read back ([`DeltaLink::from_stored`]).
/// A link that no longer works makes the round fail with
/// [`ErrorKind::DeltaExpired`](crate::ErrorKind::DeltaExpired): synchronise from the start.
pub struct DeltaLink<T> {
    url: Url,
    kind: PhantomData<fn() -> T>,
}

macro_rules! link_impls {
    ($name:ident) => {
        impl<T> $name<T> {
            pub(crate) fn new(url: Url) -> Self {
                Self {
                    url,
                    kind: PhantomData,
                }
            }

            pub(crate) fn url(&self) -> &Url {
                &self.url
            }

            /// The link as text, to store it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                self.url.as_str()
            }

            /// A link stored earlier with [`Self::as_str`]. Whether it may be followed (it must be
            /// under Microsoft Graph's address) is checked when it is.
            ///
            /// # Errors
            ///
            /// [`GraphError::InvalidLink`](crate::GraphError::InvalidLink) when the text is not
            /// an absolute address.
            pub fn from_stored(text: &str) -> Result<Self, crate::GraphError> {
                Url::parse(text)
                    .map(Self::new)
                    .map_err(|_| crate::GraphError::InvalidLink)
            }
        }

        impl<T> Clone for $name<T> {
            fn clone(&self) -> Self {
                Self::new(self.url.clone())
            }
        }

        impl<T> PartialEq for $name<T> {
            fn eq(&self, other: &Self) -> bool {
                self.url == other.url
            }
        }

        impl<T> Eq for $name<T> {}

        impl<T> fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "([opaque])"))
            }
        }
    };
}

link_impls!(NextLink);
link_impls!(DeltaLink);

/// What follows a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageNext<T> {
    /// The round goes on: read the next page.
    More(NextLink<T>),
    /// The round is over: keep the link for the next round.
    Done(DeltaLink<T>),
}

/// One page of a delta round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    /// The changes on this page, in Microsoft's order. A page may be empty and still be followed
    /// by more; the same item may appear more than once in a round ("replays"): the last one
    /// read wins.
    pub changes: Vec<T>,
    /// What follows it.
    pub next: PageNext<T>,
}

/// A whole round, read to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round<T> {
    /// Every change of the round, in the order read.
    pub changes: Vec<T>,
    /// The link for the next round.
    pub delta_link: DeltaLink<T>,
}

/// Why an item was removed from a collection (`@removed.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemovalReason {
    /// `deleted`: removed for good, or moved out of the folder.
    Deleted,
    /// `changed`: deleted, and may still be restored.
    Changed,
    /// No reason, or one this version does not know.
    Unknown,
}

impl RemovalReason {
    pub(crate) fn from_annotation(value: &serde_json::Value) -> Self {
        match value.get("reason").and_then(serde_json::Value::as_str) {
            Some(reason) if reason.eq_ignore_ascii_case("deleted") => Self::Deleted,
            Some(reason) if reason.eq_ignore_ascii_case("changed") => Self::Changed,
            _ => Self::Unknown,
        }
    }
}

/// An answer's page, before its items are read: its links and its raw items.
pub(crate) struct RawPage {
    pub(crate) items: Vec<serde_json::Value>,
    pub(crate) next: RawNext,
}

pub(crate) enum RawNext {
    More(Url),
    Done(Url),
}

/// Reads the frame of a delta answer: `value` (an array) and exactly one of the two links.
pub(crate) fn parse_frame(body: &[u8]) -> Result<RawPage, &'static str> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "the answer is not JSON")?;
    let serde_json::Value::Object(mut object) = value else {
        return Err("the answer is not a JSON object");
    };
    let link = |name: &str| -> Result<Option<Url>, &'static str> {
        match object.get(name) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(text)) => Url::parse(text)
                .map(Some)
                .map_err(|_| "a link in the answer is not an address"),
            Some(_) => Err("a link in the answer is not text"),
        }
    };
    let next = match (link("@odata.nextLink")?, link("@odata.deltaLink")?) {
        (Some(next), None) => RawNext::More(next),
        (None, Some(delta)) => RawNext::Done(delta),
        (Some(_), Some(_)) => return Err("the answer has both a next link and a delta link"),
        (None, None) => return Err("the answer has neither a next link nor a delta link"),
    };
    let items = match object.remove("value") {
        Some(serde_json::Value::Array(items)) => items,
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(_) => return Err("the answer's value is not a list"),
    };
    Ok(RawPage { items, next })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Kind;

    #[test]
    fn links_are_opaque_and_storable() {
        let link = DeltaLink::<Kind>::from_stored(
            "https://graph.microsoft.com/v1.0/me/mailFolders/delta?$deltatoken=abc",
        )
        .unwrap();
        assert_eq!(
            link.as_str(),
            "https://graph.microsoft.com/v1.0/me/mailFolders/delta?$deltatoken=abc"
        );
        assert_eq!(format!("{link:?}"), "DeltaLink([opaque])");
        assert_eq!(link.clone(), link);
        let next = NextLink::<Kind>::from_stored("https://graph.microsoft.com/x").unwrap();
        assert_eq!(format!("{next:?}"), "NextLink([opaque])");
        for bad in ["", "not a link", "/relative/path"] {
            assert!(matches!(
                DeltaLink::<Kind>::from_stored(bad),
                Err(crate::GraphError::InvalidLink)
            ));
        }
    }

    #[test]
    fn removal_reasons_are_read() {
        let reason = |json: &str| {
            RemovalReason::from_annotation(
                &serde_json::from_str::<serde_json::Value>(json).unwrap(),
            )
        };
        assert_eq!(reason(r#"{"reason":"deleted"}"#), RemovalReason::Deleted);
        assert_eq!(reason(r#"{"reason":"Changed"}"#), RemovalReason::Changed);
        assert_eq!(reason(r#"{"reason":"archived"}"#), RemovalReason::Unknown);
        assert_eq!(reason(r#"{"reason":5}"#), RemovalReason::Unknown);
        assert_eq!(reason("{}"), RemovalReason::Unknown);
        assert_eq!(reason("null"), RemovalReason::Unknown);
    }

    #[test]
    fn a_frame_has_exactly_one_link() {
        let more = parse_frame(
            br#"{"@odata.nextLink":"https://g.example/v1.0/x?$skiptoken=1","value":[{"id":"a"}]}"#,
        )
        .unwrap();
        assert!(
            matches!(more.next, RawNext::More(ref url) if url.as_str() == "https://g.example/v1.0/x?$skiptoken=1")
        );
        assert_eq!(more.items.len(), 1);
        let done = parse_frame(
            br#"{"@odata.deltaLink":"https://g.example/v1.0/x?$deltatoken=1","value":[]}"#,
        )
        .unwrap();
        assert!(matches!(done.next, RawNext::Done(_)));
        assert_eq!(done.items, Vec::<serde_json::Value>::new());
        // Without `value`, or with a null one: an empty page.
        let empty =
            parse_frame(br#"{"@odata.deltaLink":"https://g.example/d","@odata.nextLink":null}"#)
                .unwrap();
        assert_eq!(empty.items, Vec::<serde_json::Value>::new());

        let cases: [(&[u8], &str); 8] = [
            (b"", "the answer is not JSON"),
            (b"[]", "the answer is not a JSON object"),
            (
                br#"{"value":[]}"#,
                "the answer has neither a next link nor a delta link",
            ),
            (
                br#"{"@odata.nextLink":"https://a/","@odata.deltaLink":"https://b/","value":[]}"#,
                "the answer has both a next link and a delta link",
            ),
            (
                br#"{"@odata.nextLink":"relative","value":[]}"#,
                "a link in the answer is not an address",
            ),
            (
                br#"{"@odata.deltaLink":7,"value":[]}"#,
                "a link in the answer is not text",
            ),
            (
                br#"{"@odata.deltaLink":"https://a/","value":{}}"#,
                "the answer's value is not a list",
            ),
            (
                br#"{"@odata.deltaLink":"https://a/","value":"x"}"#,
                "the answer's value is not a list",
            ),
        ];
        for (body, problem) in cases {
            assert_eq!(
                parse_frame(body).err(),
                Some(problem),
                "{}",
                String::from_utf8_lossy(body)
            );
        }
    }
}
