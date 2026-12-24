//! What a reader is shown of a message: its text, and what goes with it as files.
//!
//! Which parts are the text follows RFC 8621, 4.1.4, which wrote down what mail programs do. What is
//! left over is looked at once more, so that nothing disappears: a picture the text does not
//! show is a file.
//!
//! A signed or encrypted part is not looked into. It stands as a [block](Block::Protected) of its own between
//! the text before and after it, so what somebody wrote around a signed text never becomes a part of it.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::SafeFileName;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

use super::shown::shown_ids;
use super::{Disposition, MessageView, Part, PartPath, Protection, SmimeKind, unflow};
use crate::media_type::MediaType;

/// The longest text shown, in bytes. The sanitiser reads less.
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
/// How much of an encoded text is read for it: every byte can be written in three characters.
const MAX_ENCODED_BYTES: usize = 4 * MAX_BODY_BYTES;
/// The start of an encoded picture that is enough to know it.
const PICTURE_START: usize = 256;

/// What something that goes with a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileRole {
    /// A file.
    Attachment,
    /// A picture the HTML shows.
    Inline,
    /// A message.
    Message,
    /// An invitation or an answer to one (`text/calendar`), whether as a version of the text or as a
    /// file.
    Calendar,
    /// Outlook's `winmail.dat` (TNEF), with the real text and files in it.
    Tnef,
    /// What a server says to programs in a report that a message could not be delivered or was read.
    Report,
    /// Another version of the text, for programs that know it (AMP, watches), or a
    /// plain text that is not all of what the HTML says. The reader already has the text.
    Alternative,
}

/// Something that goes with a message.
#[derive(Clone)]
pub struct ContentFile<'m> {
    /// Its part.
    pub part: Part<'m>,
    /// The number of its part, in the message this content is of and in no other. One from inside a
    /// protected part means another part outside: take [`part`](Self::part) where the message is at hand.
    pub path: PartPath,
    /// Its name.
    pub name: SafeFileName,
    /// The type it says it has.
    pub media_type: MediaType,
    /// Its size, in bytes.
    pub size: u64,
    /// Its `Content-ID`.
    pub content_id: Option<String>,
    /// What it is.
    pub role: FileRole,
}

impl fmt::Debug for ContentFile<'_> {
    /// Without the name and the Content-ID.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ContentFile")
            .field("path", &self.path.to_string())
            .field("media_type", &self.media_type.as_str())
            .field("size", &self.size)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// A piece of a message's text, in both forms.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct BodyText {
    /// The text as HTML, not sanitised. What stands beside the HTML as plain text (the lines a
    /// mailing list adds) is in it. `None` when there is no HTML.
    pub html: Option<String>,
    /// The text as plain text, paragraphs on one line where the message says how (`format=flowed`).
    /// `None` when there is none, or only a part of what the HTML says.
    pub text: Option<String>,
}

impl fmt::Debug for BodyText {
    /// Sizes only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BodyText")
            .field("html_bytes", &self.html.as_ref().map(String::len))
            .field("text_bytes", &self.text.as_ref().map(String::len))
            .finish()
    }
}

/// A piece of what a reader is shown.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Block<'m> {
    /// Text nobody signed.
    Text(BodyText),
    /// Here stands something signed or encrypted, which gets a frame of its own.
    Protected(ProtectedPart<'m>),
}

/// A signed or encrypted part, where it stands in the text. It is the part itself and not a number to
/// look up, so it cannot be taken for one of another message.
#[derive(Clone, Copy)]
pub struct ProtectedPart<'m> {
    part: Part<'m>,
    protection: Protection<'m>,
}

impl fmt::Debug for ProtectedPart<'_> {
    /// Its number only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProtectedPart")
            .field("path", &self.path().map(ToString::to_string))
            .finish_non_exhaustive()
    }
}

impl<'m> ProtectedPart<'m> {
    /// Its number, for IMAP; `None` when it is all of the message.
    #[must_use]
    pub fn path(&self) -> Option<&'m PartPath> {
        self.part.path()
    }

    /// What it is. What is in it is read by [`SignedPart::read`] when it is signed, and by
    /// [`Mime::read_inside`] once it was decrypted; the result has its own [`Content`].
    ///
    /// [`SignedPart::read`]: super::SignedPart::read
    /// [`Mime::read_inside`]: super::Mime::read_inside
    #[must_use]
    pub const fn protection(&self) -> Protection<'m> {
        self.protection
    }
}

/// What a reader is shown of a message.
#[derive(Debug, Clone, Default)]
pub struct Content<'m> {
    /// The text, in order: one block for a message in which nothing is protected. None when it has no text.
    pub blocks: Vec<Block<'m>>,
    /// Whether the end of the text is missing, because it is longer than [`MAX_BODY_BYTES`].
    pub is_cut: bool,
    /// Whether some of the text could not be read in its charset.
    pub is_damaged: bool,
    /// Everything else that is not protected, in order. The files of a protected part are its own.
    pub files: Vec<ContentFile<'m>>,
}

/// The parts that are the text, once for who reads HTML and once for who does not.
#[derive(Default)]
struct Bodies<'m> {
    html: Vec<Part<'m>>,
    text: Vec<Part<'m>>,
    /// The parts that are in both and not looked into.
    protected: Vec<ProtectedPart<'m>>,
}

impl<'m> Bodies<'m> {
    /// RFC 8621's algorithm. It calls itself for a multipart in a multipart, of which there are at most
    /// [`MAX_DEPTH`](super::MAX_DEPTH) in each other.
    fn add(
        &mut self,
        parts: impl Iterator<Item = Part<'m>>,
        multipart: &str,
        in_alternative: bool,
        (mut wants_html, mut wants_text): (bool, bool),
    ) {
        let has_versions = multipart == "multipart/alternative";
        let before = (self.html.len(), self.text.len());
        for (index, part) in parts.enumerate() {
            if let Some(protection) = shown_apart(part) {
                self.html.push(part);
                self.text.push(part);
                self.protected.push(ProtectedPart { part, protection });
                continue;
            }
            let media_type = part.media_type();
            let media_type = media_type.as_str();
            if part.is_multipart() {
                self.add(
                    part.children(),
                    media_type,
                    in_alternative || media_type == "multipart/alternative",
                    (wants_html, wants_text),
                );
                continue;
            }
            let is_media = ["image/", "audio/", "video/"]
                .iter()
                .any(|media| media_type.starts_with(media));
            let is_text = matches!(media_type, "text/plain" | "text/html");
            let is_shown = (is_text || is_media)
                && part.disposition() != Some(Disposition::Attachment)
                && (index == 0
                    || multipart != "multipart/related"
                        && (is_media || part.given_name().is_none()));
            if !is_shown {
                continue;
            }
            if has_versions {
                match media_type {
                    "text/plain" if wants_text => self.text.push(part),
                    "text/html" if wants_html => self.html.push(part),
                    _ => {}
                }
                continue;
            }
            if in_alternative {
                // It belongs to one version of the text only.
                wants_html &= media_type != "text/plain";
                wants_text &= media_type != "text/html";
            }
            if wants_text {
                self.text.push(part);
            }
            if wants_html {
                self.html.push(part);
            }
        }
        if has_versions && wants_html && wants_text {
            // Only one version is there: it is the other one too.
            if self.text.len() == before.1 {
                self.text.extend_from_slice(&self.html[before.0..]);
            } else if self.html.len() == before.0 {
                self.html.extend_from_slice(&self.text[before.1..]);
            }
        }
    }
}

/// A part that says it is an invitation, or an answer to one. `Debug` shows nothing of what is in it.
#[derive(Clone, Copy)]
pub struct MeetingPart<'m> {
    part: Part<'m>,
    method: &'m str,
}

impl fmt::Debug for MeetingPart<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MeetingPart")
            .field("bytes", &self.part.raw_body().len())
            .finish_non_exhaustive()
    }
}

impl<'m> MeetingPart<'m> {
    /// The method its `Content-Type` names. The one in the text has to be the same (RFC 6047 2.4), which is for whoever
    /// reads calendars to compare.
    #[must_use]
    pub const fn method(&self) -> &'m str {
        self.method
    }

    /// Its number in the message.
    #[must_use]
    pub fn path(&self) -> Option<&'m PartPath> {
        self.part.path()
    }

    /// Its text, in UTF-8 whatever it was written in.
    #[must_use]
    pub fn text(&self) -> String {
        self.part.text().map(|read| read.text).unwrap_or_default()
    }
}

impl<'m> Content<'m> {
    /// Every part that is an invitation, a change, a cancellation or an answer by RFC 6047: of the type `text/calendar`, with a
    /// `method`. Its name and whether it is called an attachment say nothing. Any other calendar is a file, and so is one that
    /// did not come whole; those of messages attached to this one are not in it.
    pub fn meetings(&self) -> impl Iterator<Item = MeetingPart<'m>> + '_ {
        let calendars = self
            .files
            .iter()
            .filter(|file| file.media_type.as_str() == "text/calendar" && !file.part.is_cut());
        calendars.filter_map(|file| {
            let method = file.part.parameter("method")?.trim();
            (!method.is_empty()).then_some(MeetingPart {
                part: file.part,
                method,
            })
        })
    }

    /// The first invitation, or answer to one.
    #[must_use]
    pub fn calendar(&self) -> Option<&ContentFile<'m>> {
        self.files
            .iter()
            .find(|file| file.role == FileRole::Calendar)
    }

    pub(super) fn of(message: &MessageView<'m>) -> Self {
        let mut content = Self::default();
        let mut bodies = Bodies::default();
        bodies.add(std::iter::once(message.root()), "", false, (true, true));
        // The same protected parts stand in both, in the same order.
        let places = bodies
            .protected
            .iter()
            .map(|own| own.part.place())
            .collect::<HashSet<_>>();
        let is_protected = |part: &Part<'_>| places.contains(&part.place());
        let mut read = HashSet::new();
        let mut shown = HashSet::new();
        let mut before = 0;
        let texts = bodies
            .html
            .split(is_protected)
            .zip(bodies.text.split(is_protected));
        for (index, (html, text)) in texts.enumerate() {
            let protected = index
                .checked_sub(1)
                .and_then(|index| bodies.protected.get(index));
            if let Some(own) = protected {
                content.blocks.push(Block::Protected(*own));
            }
            let body = content.body_text(html, text, &mut before, &mut read);
            shown.extend(body.html.as_deref().map(shown_ids).unwrap_or_default());
            if body != BodyText::default() {
                content.blocks.push(Block::Text(body));
            }
        }
        content.files = message
            .parts()
            .filter(|part| !part.is_multipart())
            .filter(|part| part.path().is_some_and(|path| !read.contains(path)))
            .filter(|part| {
                let mut around = std::iter::successors(Some(*part), Part::parent);
                !around.any(|part| is_protected(&part))
            })
            .filter_map(|part| file(part, &shown))
            .collect();
        content
    }

    /// The text of the parts between two protected ones; adds those that are in it to `read`. `before` counts
    /// the bytes of all texts, which have one limit together.
    fn body_text(
        &mut self,
        html_parts: &[Part<'m>],
        text_parts: &[Part<'m>],
        before: &mut usize,
        read: &mut HashSet<&'m PartPath>,
    ) -> BodyText {
        let mut body = BodyText::default();
        let start = *before;
        if html_parts.iter().any(Part::is_html) {
            let mut html = String::new();
            for part in html_parts {
                self.add_as_html(&mut html, part, start);
            }
            *before = start + html.len();
            body.html = Some(html);
            read.extend(
                html_parts
                    .iter()
                    .filter(|part| part.is_text())
                    .filter_map(Part::path),
            );
        }
        // The HTML has everything; a plain text without some of it would hide that.
        let is_whole = !text_parts.iter().any(Part::is_html);
        if is_whole && text_parts.iter().any(Part::is_text) {
            let mut text = String::new();
            for part in text_parts.iter().filter(|part| part.is_text()) {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push_str("\r\n");
                }
                let own = self.text_of(part, start + text.len());
                text.push_str(&own);
            }
            *before = (*before).max(start + text.len());
            body.text = Some(text);
            read.extend(
                text_parts
                    .iter()
                    .filter(|part| part.is_text())
                    .filter_map(Part::path),
            );
        }
        body
    }

    /// The text of a part, when `before` bytes are there already.
    fn text_of(&mut self, part: &Part<'_>, before: usize) -> String {
        let raw = part.raw_body();
        let start = &raw[..raw.len().min(MAX_ENCODED_BYTES)];
        let decoded = part.text_of(start);
        self.is_damaged |= decoded.is_damaged;
        let mut text = decoded.text;
        let is = |parameter: &str, value: &str| {
            part.parameter(parameter)
                .is_some_and(|own| own.eq_ignore_ascii_case(value))
        };
        if is("format", "flowed") && !part.is_html() {
            text = unflow(&text, is("delsp", "yes"));
        }
        let room = MAX_BODY_BYTES.saturating_sub(before);
        if text.len() > room || start.len() < raw.len() {
            self.is_cut = true;
            text.truncate(text.floor_char_boundary(room));
        }
        text
    }

    fn add_as_html(&mut self, html: &mut String, part: &Part<'_>, before: usize) {
        if part.is_html() {
            let own = self.text_of(part, before + html.len());
            html.push_str(&own);
        } else if part.is_text() {
            let text = self.text_of(part, before + html.len());
            html.push_str("<div>");
            for (index, line) in text.lines().enumerate() {
                if index > 0 {
                    html.push_str("<br>");
                }
                for character in line.chars() {
                    match character {
                        '&' => html.push_str("&amp;"),
                        '<' => html.push_str("&lt;"),
                        '>' => html.push_str("&gt;"),
                        _ => html.push(character),
                    }
                }
            }
            html.push_str("</div>");
        } else if let Some(id) = part.content_id()
            && part.disposition() == Some(Disposition::Inline)
            && is_picture(part)
        {
            // Apple Mail puts pictures between pieces of the text.
            html.push_str("<img src=\"cid:");
            html.extend(utf8_percent_encode(&id, NON_ALPHANUMERIC));
            html.push_str("\">");
        }
    }
}

/// The protection of a part that is shown in a frame of its own. Certificates alone have nothing to show: they are a file.
fn shown_apart(part: Part<'_>) -> Option<Protection<'_>> {
    let certificates = SmimeKind::Certificates;
    part.protection()
        .filter(|own| !matches!(own, Protection::Smime { kind, .. } if *kind == certificates))
}

/// Whether nothing about its type and its name says that it is anything but a picture: what opens as a
/// program stays in the list, whatever its first bytes are.
fn is_called_picture(media_type: &MediaType, name: &SafeFileName) -> bool {
    let is_type = ["image", "application/octet-stream"]
        .iter()
        .any(|own| [media_type.main_type(), media_type.as_str()].contains(own));
    let extensions = ["png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp"];
    is_type
        && name.extension().is_none_or(|extension| {
            extensions
                .iter()
                .any(|own| extension.eq_ignore_ascii_case(own))
        })
}

/// Whether it begins like a picture the reading pane shows, whatever type it says it has.
fn is_picture(part: &Part<'_>) -> bool {
    let raw = part.raw_body();
    let start = part
        .transfer_encoding()
        .decode(&raw[..raw.len().min(PICTURE_START)]);
    start.starts_with(b"\x89PNG\r\n\x1a\n")
        || start.starts_with(b"\xff\xd8\xff")
        || start.starts_with(b"GIF87a")
        || start.starts_with(b"GIF89a")
        || start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP")
}

fn file<'m>(part: Part<'m>, shown: &HashSet<String>) -> Option<ContentFile<'m>> {
    let media_type = part.media_type();
    let name = part.file_name();
    let content_id = part.content_id();
    let parent = part.parent().map(|parent| parent.media_type());
    let parent = parent.as_ref().map(MediaType::as_str);
    let is_named =
        part.disposition() == Some(Disposition::Attachment) || part.given_name().is_some();
    let is = |types: &[&str]| types.contains(&media_type.as_str());
    let is_winmail = name.as_str().eq_ignore_ascii_case("winmail.dat");
    let role = if is(&["message/rfc822", "message/global"]) {
        FileRole::Message
    } else if is(&["application/ms-tnef", "application/vnd.ms-tnef"]) || is_winmail {
        FileRole::Tnef
    } else if is(&["text/calendar", "application/ics"]) {
        FileRole::Calendar
    } else if parent == Some("multipart/report") && !is_named {
        FileRole::Report
    } else if content_id.as_ref().is_some_and(|id| shown.contains(id))
        && is_called_picture(&media_type, &name)
        && is_picture(&part)
    {
        FileRole::Inline
    } else if !is_named
        && parent == Some("multipart/alternative")
        && media_type.main_type() == "text"
    {
        FileRole::Alternative
    } else {
        FileRole::Attachment
    };
    Some(ContentFile {
        part,
        path: part.path()?.clone(),
        name,
        media_type,
        size: part.decoded_len(),
        content_id,
        role,
    })
}
