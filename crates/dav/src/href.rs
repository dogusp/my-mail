//! Where something is at a server: a calendar, an event, a person.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use url::Url;

/// The address of a calendar, an address book, or something in one.
///
/// Servers write the same address in several ways (`@` and `%40`, with and without `/` at the end), sometimes even in one
/// answer; two are equal when they mean the same path. The host does not count: iCloud moves accounts from one
/// numbered host to another, and what is in them stays the same.
///
/// `Debug` shows nothing of it: addresses hold the names of people.
#[derive(Clone)]
pub struct Href {
    url: Url,
    key: Box<str>,
}

impl Href {
    pub(crate) fn new(url: Url) -> Self {
        let mut key = plain(url.path().trim_end_matches('/'));
        if let Some(query) = url.query() {
            key.push('?');
            key.push_str(query);
        }
        Self {
            key: key.into(),
            url,
        }
    }

    pub(crate) fn url(&self) -> &Url {
        &self.url
    }

    /// As it is stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    /// Its path as the server writes it, as `D:href` has it.
    pub(crate) fn path(&self) -> &str {
        &self.url[url::Position::BeforePath..url::Position::AfterQuery]
    }

    /// The address of something in this collection.
    pub(crate) fn inside(&self, name: &str) -> Self {
        let mut url = self.url.clone();
        url.set_query(None);
        if let Ok(mut parts) = url.path_segments_mut() {
            parts.pop_if_empty().push(name);
        }
        Self::new(url)
    }

    /// The last part of its path, as it is written.
    pub(crate) fn last(&self) -> &str {
        let path = self.url.path().trim_end_matches('/');
        path.rsplit('/').next().unwrap_or_default()
    }

    /// The collection it is directly in.
    pub(crate) fn parent(&self) -> Self {
        let mut url = self.url.clone();
        url.set_query(None);
        if let Ok(mut parts) = url.path_segments_mut() {
            parts.pop_if_empty().pop().push("");
        }
        Self::new(url)
    }

    /// Whether it is in the collection `at`, however deep.
    pub(crate) fn is_below(&self, at: &Self) -> bool {
        self.key
            .strip_prefix(&*at.key)
            .is_some_and(|rest| rest.starts_with('/'))
    }

    /// Whether it is directly in the collection `at`.
    pub(crate) fn is_in(&self, at: &Self) -> bool {
        self.key
            .strip_prefix(&*at.key)
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
    }
}

/// A path without the escapes that mean nothing: `%40` is `@`, but `%2F` is no `/`.
fn plain(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let read = (byte == b'%')
            .then(|| path.get(at + 1..at + 3))
            .flatten()
            .filter(|pair| pair.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match read {
            Some(b'/' | b'%' | b'?') => {
                out.extend(path[at..at + 3].to_ascii_uppercase().bytes());
                at += 3;
            }
            Some(read) => {
                out.push(read);
                at += 3;
            }
            None => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_owned())
}

impl PartialEq for Href {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Href {}

impl Hash for Href {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl fmt::Debug for Href {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Href([hidden])")
    }
}

/// A text that is no address of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not the address of a calendar or contact")]
pub struct InvalidHref;

/// Reads what [`Href::as_str`] gave. Where it leads is checked every time it is used.
impl FromStr for Href {
    type Err = InvalidHref;

    fn from_str(text: &str) -> Result<Self, InvalidHref> {
        let url = Url::parse(text).map_err(|_| InvalidHref)?;
        if url.scheme() != "https" || !url.has_host() {
            return Err(InvalidHref);
        }
        Ok(Self::new(url))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn href(text: &str) -> Href {
        text.parse().unwrap()
    }

    #[test]
    fn the_same_place_is_equal() {
        let one = href("https://dav.example.org/cal/ann@example.org/Work/");
        for other in [
            "https://dav.example.org/cal/ann%40example.org/Work/",
            "https://dav.example.org/cal/ann%40example%2eorg/Work",
            "https://p12-dav.example.org/cal/ann@example.org/Work/",
        ] {
            assert_eq!(one, href(other), "{other}");
        }
        for other in [
            "https://dav.example.org/cal/ann@example.org/work/",
            "https://dav.example.org/cal/ann@example.org%2FWork/",
            "https://dav.example.org/cal/ann@example.org/Work/?a",
        ] {
            assert_ne!(one, href(other), "{other}");
        }
        assert_eq!(href("https://a.org/%c3%a9"), href("https://a.org/é"));
        // A `%` that is meant is not taken for an escape.
        assert_ne!(href("https://a.org/%2541"), href("https://a.org/A"));
        // Bytes that are no text stay as they are.
        assert_eq!(href("https://a.org/%ff"), href("https://a.org/%ff"));
    }

    #[test]
    fn what_is_in_a_collection() {
        let at = href("https://a.org/cal/x");
        let item = at.inside("a b/c.ics");
        assert_eq!(item.as_str(), "https://a.org/cal/x/a%20b%2Fc.ics");
        assert_eq!(item.last(), "a%20b%2Fc.ics");
        assert_eq!(item.path(), "/cal/x/a%20b%2Fc.ics");
        assert!(item.is_in(&at));
        assert!(item.is_in(&href("https://a.org/cal/x/")));
        assert!(!at.is_in(&at));
        assert!(!href("https://a.org/cal/xy/1").is_in(&at));
        assert!(!href("https://a.org/cal/x/y/1").is_in(&at));
        assert!(href("https://a.org/x").is_in(&href("https://a.org/")));
    }

    #[test]
    fn stored_text_is_checked_and_nothing_is_shown() {
        for text in ["", "/a", "http://a.org/", "mailto:a@b.org", "file:///a"] {
            assert!(text.parse::<Href>().is_err(), "{text}");
        }
        assert_eq!(format!("{:?}", href("https://a.org/ann")), "Href([hidden])");
    }
}
