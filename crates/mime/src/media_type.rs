//! Media types (`text/plain`), checked so that one can stand in a header.

use std::fmt;
use std::str::FromStr;

/// The longest type and the longest subtype (RFC 6838, 4.2).
const MAX_NAME: usize = 127;

/// The types of files people send, by extension. Whoever gets one with another extension opens it by
/// its name.
const BY_EXTENSION: &[(&str, &str)] = &[
    ("7z", "application/x-7z-compressed"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("doc", "application/msword"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("eml", "message/rfc822"),
    ("epub", "application/epub+zip"),
    ("flac", "audio/flac"),
    ("gif", "image/gif"),
    ("gz", "application/gzip"),
    ("heic", "image/heic"),
    ("htm", "text/html"),
    ("html", "text/html"),
    ("ics", "text/calendar"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("json", "application/json"),
    ("m4a", "audio/mp4"),
    ("md", "text/markdown"),
    ("mov", "video/quicktime"),
    ("mp3", "audio/mpeg"),
    ("mp4", "video/mp4"),
    ("odp", "application/vnd.oasis.opendocument.presentation"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("ogg", "audio/ogg"),
    ("pdf", "application/pdf"),
    ("png", "image/png"),
    ("ppt", "application/vnd.ms-powerpoint"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("rtf", "application/rtf"),
    ("svg", "image/svg+xml"),
    ("tar", "application/x-tar"),
    ("tif", "image/tiff"),
    ("tiff", "image/tiff"),
    ("txt", "text/plain"),
    ("vcf", "text/vcard"),
    ("wav", "audio/wav"),
    ("webm", "video/webm"),
    ("webp", "image/webp"),
    ("xls", "application/vnd.ms-excel"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("xml", "application/xml"),
    ("zip", "application/zip"),
];

/// The text is no media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a media type")]
pub struct ParseMediaTypeError;

/// A media type without parameters, in lower case: two RFC 2045 tokens and a slash, so nothing in it can
/// end the header it is written into.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaType {
    text: String,
    slash: usize,
}

impl MediaType {
    /// `application/octet-stream`: a file of any kind.
    #[must_use]
    pub fn octet_stream() -> Self {
        Self::known("application/octet-stream")
    }

    /// The type of a file with this name, by its extension.
    #[must_use]
    pub fn of_file_name(name: &str) -> Self {
        name.rsplit_once('.')
            .and_then(|(_, extension)| {
                BY_EXTENSION
                    .iter()
                    .find(|(known, _)| extension.eq_ignore_ascii_case(known))
            })
            .map_or_else(Self::octet_stream, |(_, media_type)| {
                Self::known(media_type)
            })
    }

    /// One of the constants of this crate.
    pub(crate) fn known(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            slash: text.find('/').unwrap_or(text.len()),
        }
    }

    /// The usual extension of a file of this type.
    pub(crate) fn extension(&self) -> Option<&'static str> {
        match self.as_str() {
            // The first in the table is not the usual one.
            "text/html" => return Some("html"),
            "image/jpeg" => return Some("jpg"),
            _ => {}
        }
        BY_EXTENSION
            .iter()
            .find(|(_, media_type)| *media_type == self.text)
            .map(|(extension, _)| *extension)
    }

    /// `type/subtype`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The part before the slash.
    #[must_use]
    pub fn main_type(&self) -> &str {
        &self.text[..self.slash]
    }

    /// The part after the slash.
    #[must_use]
    pub fn subtype(&self) -> &str {
        self.text.get(self.slash + 1..).unwrap_or_default()
    }
}

impl FromStr for MediaType {
    type Err = ParseMediaTypeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (main, sub) = text.trim().split_once('/').ok_or(ParseMediaTypeError)?;
        if !is_token(main) || !is_token(sub) || main.len() > MAX_NAME || sub.len() > MAX_NAME {
            return Err(ParseMediaTypeError);
        }
        Ok(Self::known(&format!("{main}/{sub}").to_ascii_lowercase()))
    }
}

impl fmt::Display for MediaType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// Whether `text` is a `token` of RFC 2045.
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?=".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_two_tokens_are_a_type() {
        let parsed: MediaType = " Image/SVG+xml ".parse().unwrap();
        assert_eq!(parsed.to_string(), "image/svg+xml");
        assert_eq!((parsed.main_type(), parsed.subtype()), ("image", "svg+xml"));
        for text in [
            "",
            "text",
            "text/",
            "/plain",
            "text/plain; charset=x",
            "text/pla in",
            "text/x\r\nBcc: a@example.com",
            "text/é",
            "a/b/c",
            &format!("a/{}", "b".repeat(128)),
        ] {
            assert_eq!(
                text.parse::<MediaType>(),
                Err(ParseMediaTypeError),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_file_has_the_type_of_its_name() {
        for (name, media_type) in [
            ("Report.PDF", "application/pdf"),
            ("a.tar.gz", "application/gzip"),
            ("a.unknown", "application/octet-stream"),
            ("pdf", "application/octet-stream"),
        ] {
            assert_eq!(MediaType::of_file_name(name).as_str(), media_type, "{name}");
        }
        for (extension, media_type) in BY_EXTENSION {
            let parsed: MediaType = media_type.parse().unwrap();
            assert_eq!(parsed.as_str(), *media_type, "{extension}");
            assert_eq!(MediaType::of_file_name(&format!("a.{extension}")), parsed);
        }
        assert_eq!(MediaType::of_file_name("a.jpeg").extension(), Some("jpg"));
        assert_eq!(MediaType::of_file_name("a.htm").extension(), Some("html"));
        assert_eq!(MediaType::octet_stream().extension(), None);
    }
}
