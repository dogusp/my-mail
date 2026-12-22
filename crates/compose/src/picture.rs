//! Pictures in the text of a message.

use std::collections::HashMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use percent_encoding::{
    AsciiSet, CONTROLS, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode,
};
use uuid::Uuid;

use crate::markup::Tree;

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

/// A picture that stood in the HTML itself (a `data:` URL), which Gmail and Outlook do not show: it
/// has to go with the message as a part with this Content-ID.
#[derive(Clone, PartialEq, Eq)]
pub struct EmbeddedPicture {
    /// The Content-ID the HTML shows it by now.
    pub content_id: String,
    /// What it is, such as `image/png`: the type its bytes begin as.
    pub media_type: String,
    /// The picture.
    pub bytes: Vec<u8>,
}

impl fmt::Debug for EmbeddedPicture {
    /// Without the picture and its Content-ID.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EmbeddedPicture")
            .field("media_type", &self.media_type)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

/// Takes the pictures out of the HTML the sanitiser wrote and gives each a Content-ID instead; the
/// same picture is taken once.
pub(crate) fn take_embedded(tree: &mut Tree) -> Vec<EmbeddedPicture> {
    let mut urls = HashMap::new();
    let mut found = Vec::new();
    let mut part = |url: &str| -> Option<String> {
        if let Some(part) = urls.get(url) {
            return Some(PictureSource::url(part));
        }
        let (media_type, encoded) = url.strip_prefix("data:")?.split_once(";base64,")?;
        let bytes = STANDARD.decode(encoded).ok()?;
        let content_id = new_content_id();
        let source = PictureSource::Inline(content_id.clone());
        let address = source.url();
        urls.insert(url.to_owned(), source);
        found.push(EmbeddedPicture {
            content_id,
            media_type: media_type.to_owned(),
            bytes,
        });
        Some(address)
    };
    for element in tree.elements_mut() {
        for (name, value) in &mut element.attrs {
            match name.as_str() {
                "src" | "background" => {
                    if let Some(address) = part(value) {
                        *value = address;
                    }
                }
                "style" if value.contains("url(\"data:") => {
                    let mut pieces = value.split("url(\"");
                    let mut out = pieces.next().unwrap_or_default().to_owned();
                    for piece in pieces {
                        let (url, after) = piece.split_once('"').unwrap_or((piece, ""));
                        out.push_str("url(\"");
                        out.push_str(part(url).as_deref().unwrap_or(url));
                        out.push('"');
                        out.push_str(after);
                    }
                    *value = out;
                }
                _ => {}
            }
        }
    }
    found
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
