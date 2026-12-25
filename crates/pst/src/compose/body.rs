//! The text of a message ([MS-OXRTFEX], [MS-OXCMSG] 2.2.1.56 and following): HTML, plain text, or rich text that one
//! of those is in.

use std::io::{Read, Seek};

use my_mail_mime::{Attached, FileContent, Html, MediaType, Outgoing, OutgoingFile, PlainText};
use my_mail_model::SafeFileName;
use my_mail_sanitize::{Limits, plain_text};

use super::files::{Part, Source};
use super::people::People;
use super::splice::Mark;
use super::{Body, Composer, Pages};
use crate::LossKind;
use crate::error::{Damage, Fault, whole};
use crate::ltp::{Props, Value};
use crate::rtf;
use crate::text::decode_html;

/// The longest text of a message. A longer one is a file of it.
const MAX_TEXT: usize = 16 * 1024 * 1024;

/// How much HTML is read as a browser does to make plain text of it, in one message and those attached to it. It takes
/// a second for 5 MB; of what is more the text is made in a plainer way.
const MAX_READ_HTML: usize = 4 * 1024 * 1024;

const PLAIN: u16 = 0x1000;
const REPORT: u16 = 0x1001;
const RICH: u16 = 0x1009;
const HTML: u16 = 0x1013;
const NATIVE: u16 = 0x1016;

/// The text of a message.
#[derive(Default)]
pub(super) struct Text {
    pub(super) html: Option<String>,
    pub(super) plain: String,
    pub(super) body: Body,
    /// Rich text that looks like more than plain text.
    pub(super) has_look: bool,
    /// Texts that go as files.
    pub(super) files: Vec<Part>,
}

/// What became of one form of the text.
enum Form<T> {
    There(T),
    Missing,
    /// It was there and cannot be read.
    Lost,
}

impl<T> Form<T> {
    fn there(self) -> Option<T> {
        match self {
            Self::There(value) => Some(value),
            Self::Missing | Self::Lost => None,
        }
    }

    const fn is_lost(&self) -> bool {
        matches!(self, Self::Lost)
    }
}

impl<R: Read + Seek> Composer<'_, R> {
    /// The text of a message, in the best form there is.
    pub(super) fn body(
        &mut self,
        props: &Props,
        class: &str,
        pages: Pages,
        people: &People,
    ) -> Result<Text, Fault> {
        let native = self.number(props, NATIVE)?;
        let mut files = Vec::new();
        let html = self.html(props, pages, &mut files)?;
        let plain = self.plain(props, pages)?;
        // Rich text is what the others are made from, unless one of them is the original.
        let is_needed = !matches!(html, Form::There(_))
            && files.is_empty()
            && !(native == Some(1) && matches!(plain, Form::There(_)));
        let rich = if is_needed {
            self.rich(props)?
        } else {
            Form::Missing
        };
        let (is_html_lost, is_lost) = (
            html.is_lost() || rich.is_lost(),
            html.is_lost() || rich.is_lost() || plain.is_lost(),
        );
        let mut text = Text {
            files,
            ..Text::default()
        };
        let plain = plain.there();
        let mut own = None;
        if let Some(html) = html.there() {
            text.body = Body::Html;
            text.html = Some(html);
        } else if let Some((bytes, read)) = rich.there() {
            match read.kind {
                rtf::Kind::Html => {
                    text.body = Body::HtmlInRichText;
                    text.html = Some(read.content);
                }
                rtf::Kind::Plain => own = Some(read.content),
                rtf::Kind::Rich => {
                    text.body = Body::RichText;
                    text.has_look = read.has_look;
                    own = Some(read.content);
                    text.files.push(Part {
                        name: SafeFileName::new("message.rtf"),
                        media_type: MediaType::of_file_name("message.rtf"),
                        full_type: None,
                        content_id: None,
                        is_in_text: false,
                        source: Source::Bytes(bytes),
                    });
                }
            }
        } else if is_html_lost && plain.is_some() {
            self.lose(LossKind::Look, None);
        }
        text.plain = match (plain.or(own), &text.html) {
            (Some(plain), _) => {
                if text.body == Body::None {
                    text.body = Body::Plain;
                }
                plain
            }
            (None, Some(html)) => {
                self.read_html += html.len();
                if self.read_html <= MAX_READ_HTML {
                    plain_text(html, &Limits::default())
                } else {
                    without_tags(html)
                }
            }
            (None, None) => String::new(),
        };
        if text.body == Body::None && text.files.is_empty() {
            if is_lost {
                self.lose(LossKind::Text, None);
            }
            if crate::kinds::is_in(class, "REPORT") {
                text.plain = self.report(props, pages, people)?;
                text.body = Body::Report;
            }
        }
        Ok(text)
    }

    fn html(
        &mut self,
        props: &Props,
        pages: Pages,
        files: &mut Vec<Part>,
    ) -> Result<Form<String>, Fault> {
        let html = match whole(props.get_up_to(self.ndb, HTML, MAX_TEXT))? {
            Ok(Some(Value::Bytes(bytes) | Value::Text8(bytes))) => decode_html(&bytes, pages.html),
            Ok(Some(value)) => value.text(pages.html).unwrap_or_default(),
            Ok(None) => return Ok(Form::Missing),
            Err(Damage::Limit) => {
                let props = whole(Props::open(self.ndb, props.node))?;
                let Ok(props) = props else {
                    return Ok(Form::Lost);
                };
                files.push(Part {
                    name: SafeFileName::new("message.html"),
                    media_type: MediaType::of_file_name("message.html"),
                    full_type: None,
                    content_id: None,
                    is_in_text: false,
                    source: Source::Property {
                        props: Box::new(props),
                        id: HTML,
                    },
                });
                return Ok(Form::Missing);
            }
            Err(_) => return Ok(Form::Lost),
        };
        let html = html.trim_end_matches('\0');
        Ok(if html.trim().is_empty() {
            Form::Missing
        } else {
            Form::There(html.to_owned())
        })
    }

    /// Plain text. Of one that is broken or too long the beginning is there.
    fn plain(&mut self, props: &Props, pages: Pages) -> Result<Form<String>, Fault> {
        let value = match whole(props.get_up_to(self.ndb, PLAIN, MAX_TEXT))? {
            Ok(None) => return Ok(Form::Missing),
            Ok(Some(value)) => value,
            Err(_) => {
                let mut start = Vec::new();
                let read = props.stream(self.ndb, PLAIN, MAX_TEXT as u64, &mut |bytes| {
                    start.extend_from_slice(bytes);
                    Ok(())
                });
                let _ = whole(read)?;
                if start.is_empty() {
                    return Ok(Form::Lost);
                }
                self.lose(LossKind::Text, None);
                if props.is_wide(PLAIN) {
                    Value::Text16(start)
                } else {
                    Value::Text8(start)
                }
            }
        };
        let text = value.text(pages.text).unwrap_or_default();
        Ok(if text.trim().is_empty() {
            Form::Missing
        } else {
            Form::There(text)
        })
    }

    /// Rich text, unpacked, and what is in it.
    fn rich(&mut self, props: &Props) -> Result<Form<(Vec<u8>, rtf::Text)>, Fault> {
        let packed = match whole(props.get_up_to(self.ndb, RICH, MAX_TEXT))? {
            Ok(Some(Value::Bytes(packed))) if !packed.is_empty() => packed,
            Ok(_) => return Ok(Form::Missing),
            Err(_) => return Ok(Form::Lost),
        };
        let (bytes, damage) = rtf::unpack(&packed, MAX_TEXT);
        // Unpacking is the one place where little becomes much.
        self.ndb.charge(bytes.len())?;
        let Some(text) = rtf::read(&bytes) else {
            return Ok(Form::Lost);
        };
        if damage.is_some() {
            if text.content.trim().is_empty() {
                return Ok(Form::Lost);
            }
            self.lose(LossKind::Text, None);
        }
        Ok(Form::There((bytes, text)))
    }

    /// The text of a report about a message, which Outlook makes each time it shows one.
    fn report(&mut self, props: &Props, pages: Pages, people: &People) -> Result<String, Fault> {
        let mut text = self.text(props, REPORT, pages.text)?.unwrap_or_default();
        for person in people.to.iter().chain(&people.cc).chain(&people.bcc) {
            if !text.is_empty() {
                text.push_str("\r\n\r\n");
            }
            text.push_str(&person.name);
            if let Some(address) = &person.address {
                let is_named = !person.name.is_empty() && person.name != address.as_str();
                if is_named {
                    text.push_str(" <");
                    text.push_str(address.as_str());
                    text.push('>');
                } else if person.name.is_empty() {
                    text.push_str(address.as_str());
                }
            }
            if let Some(note) = &person.note {
                text.push_str("\r\n");
                text.push_str(note.trim());
            }
        }
        Ok(text)
    }

    /// The message for the writer, with a stand-in for each of its files, and what those begin with.
    pub(super) fn entity(
        made: Outgoing,
        text: Text,
        parts: &[Part],
        seed: &[u8; 32],
    ) -> (Outgoing, Mark) {
        let mark = Mark::new(seed);
        let shown = text.html.as_deref().map(shown_ids).unwrap_or_default();
        let files = parts.iter().enumerate().map(|(index, part)| {
            let is_plain = matches!(
                part.source,
                Source::Message {
                    is_encoded: false,
                    ..
                }
            );
            OutgoingFile {
                name: part.name.clone(),
                media_type: part.media_type.clone(),
                // Only a picture that the text shows is a part of it; anything else has to be seen as a file.
                content_id: part.content_id.clone().filter(|id| {
                    text.html.is_some()
                        && (part.is_in_text || shown.contains(&id.to_ascii_lowercase()))
                }),
                content: Attached::File(FileContent::Bytes(if is_plain {
                    // A message is written as it is, so its line has to be one already.
                    mark.line(index).into_bytes()
                } else {
                    mark.stand_in(index)
                })),
            }
        });
        let files = files.collect();
        let entity = Outgoing {
            html: text.html.map(Html),
            text: PlainText(text.plain),
            files,
            ..made
        };
        (entity, mark)
    }
}

/// The text of HTML without looking at how it is built: everything but tags, comments, styles and scripts.
fn without_tags(html: &str) -> String {
    let mut text = String::with_capacity(html.len() / 2);
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        push_text(&mut text, &rest[..at]);
        rest = &rest[at..];
        let name = rest[1..]
            .split(|letter: char| !letter.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default();
        let end = if rest.starts_with("<!--") {
            "-->"
        } else if name.eq_ignore_ascii_case("style") {
            "</style"
        } else if name.eq_ignore_ascii_case("script") {
            "</script"
        } else {
            ">"
        };
        let is_line = ["br", "p", "div", "tr", "li", "table", "h1", "h2", "h3"];
        if is_line.iter().any(|own| name.eq_ignore_ascii_case(own)) && !text.ends_with('\n') {
            text.push('\n');
        }
        let bytes = rest.as_bytes().windows(end.len());
        let at = bytes
            .enumerate()
            .skip(1)
            .find(|(_, own)| own.eq_ignore_ascii_case(end.as_bytes()));
        let Some((at, _)) = at else {
            // A `<` that begins nothing is text.
            if end == ">" {
                push_text(&mut text, rest);
            }
            return text;
        };
        rest = &rest[at + if end.starts_with("</") { 0 } else { end.len() }..];
    }
    push_text(&mut text, rest);
    text
}

/// Adds text with single spaces and the commonest characters that HTML writes as names.
fn push_text(text: &mut String, html: &str) {
    if html.starts_with(char::is_whitespace) && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
    for (index, word) in html.split_whitespace().enumerate() {
        if index > 0 {
            text.push(' ');
        }
        if word.contains('&') {
            let word = word
                .replace("&nbsp;", " ")
                .replace("&lt;", "<")
                .replace("&gt;", ">");
            text.push_str(&word.replace("&quot;", "\"").replace("&amp;", "&"));
        } else {
            text.push_str(word);
        }
    }
    if html.ends_with(char::is_whitespace) && !text.ends_with(char::is_whitespace) {
        text.push(' ');
    }
}

/// The ids of the pictures HTML shows (`cid:…`), in lower case.
fn shown_ids(html: &str) -> std::collections::HashSet<String> {
    let html = html.to_ascii_lowercase();
    html.split("cid:")
        .skip(1)
        .map(|rest| {
            let end = rest.find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | '>' | '<' | ')' | '&')
            });
            unescape(&rest[..end.unwrap_or(rest.len()).min(rest.len())])
        })
        .collect()
}

/// Undoes `%40` and the like.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((byte, after)) = rest.split_first() {
        rest = after;
        let digits = after.get(..2).filter(|_| *byte == b'%');
        let value = digits
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(value) = value {
            bytes.push(value);
            rest = &after[2..];
        } else {
            bytes.push(*byte);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_of_a_text() {
        let ids =
            shown_ids("<img src=\"cid:A%40b\"><td style='background:url(cid:c)'> cid:d%zz cid:");
        let mut ids = ids.into_iter().collect::<Vec<_>>();
        ids.sort();
        assert_eq!(ids, ["", "a@b", "c", "d%zz"]);
        assert!(shown_ids("<p>text").is_empty());
    }

    #[test]
    fn text_without_looking_at_tags() {
        for (html, expected) in [
            ("", ""),
            ("<p>One</p><p>Two<br>Three", "\nOne\nTwo\nThree"),
            ("a  b\r\n<b>c</b> d", "a b c d"),
            (
                "<STYLE>p{}</style>a<script>x<b></script >b<!-- <i> -->c",
                "abc",
            ),
            (
                "1 &lt; 2 &amp;&gt; &quot;x&quot;&nbsp;&amp;lt;",
                "1 < 2 &> \"x\" &lt;",
            ),
            // Nothing that ends.
            ("a < b", "a < b"),
            ("a<style>b", "a"),
            ("a<!-- b", "a"),
        ] {
            assert_eq!(without_tags(html), expected, "{html}");
        }
    }
}
