//! Pictures in the text of a message.

use std::fmt;

use percent_encoding::{
    AsciiSet, CONTROLS, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode,
};
use uuid::Uuid;

/// What a `cid:` URL holds unescaped, as the sanitiser writes it.
const CONTENT_ID: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'@')
    .remove(b'+')
    .remove(b'=')
    .remove(b'$');

/// What may not stand in an address that is already one.
const URL: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>');

/// Where a picture in the text comes from.
///
/// Its `Debug` output does not show it: a Content-ID can carry a file's name and an address says
/// whose mail it was.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum PictureSource {
    /// A part of the message, by its Content-ID (without angle brackets).
    Inline(String),
    /// A picture on the web (`https:`), in a draft written with another program. my-mail adds none
    /// itself.
    Remote(String),
}

impl PictureSource {
    /// The picture's address in a message: a `cid:` URL (RFC 2392) or the web address.
    #[must_use]
    pub fn url(&self) -> String {
        match self {
            Self::Inline(id) => format!("cid:{}", utf8_percent_encode(id, CONTENT_ID)),
            Self::Remote(url) => utf8_percent_encode(url, URL).to_string(),
        }
    }

    /// The picture an address made by [`url`](Self::url) stands for.
    pub(crate) fn from_url(url: &str) -> Option<Self> {
        if let Some(id) = url.strip_prefix("cid:") {
            let id = percent_decode_str(id).decode_utf8().ok()?;
            return Some(Self::Inline(id.into_owned()));
        }
        url.starts_with("https://")
            .then(|| Self::Remote(url.to_owned()))
    }
}

impl fmt::Debug for PictureSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Inline(_) => "Inline(<redacted>)",
            Self::Remote(_) => "Remote(<redacted>)",
        })
    }
}

/// A Content-ID for a picture put in a message: random, so it says nothing about the computer or
/// the file, and unlike any other.
#[must_use]
pub fn new_content_id() -> String {
    format!("{}@my-mail", Uuid::new_v4())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_written_as_an_address() {
        let inline = PictureSource::Inline("a b/é@example.com".to_owned());
        assert_eq!(inline.url(), "cid:a%20b%2F%C3%A9@example.com");
        let remote = PictureSource::Remote("https://example.com/\"x\"?a=%20".to_owned());
        assert_eq!(remote.url(), "https://example.com/%22x%22?a=%20");
        assert_eq!(PictureSource::from_url(&inline.url()), Some(inline.clone()));
        let read = PictureSource::from_url(&remote.url()).unwrap();
        assert_eq!(read.url(), remote.url());
        assert_eq!(PictureSource::from_url("file:///x"), None);
        let shown = format!("{inline:?}{remote:?}");
        assert!(!shown.contains("example"));
    }

    #[test]
    fn content_ids_are_new_and_need_no_escaping() {
        let id = new_content_id();
        assert_ne!(id, new_content_id());
        assert_eq!(PictureSource::Inline(id.clone()).url(), format!("cid:{id}"));
    }
}
