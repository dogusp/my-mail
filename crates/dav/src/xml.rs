//! XML, read as a stranger's: no DTD, no entities but XML's own five, limits on depth, number and the length of a tag.
//! The children of the root are handed over one by one, so that an answer about ten thousand events is never held
//! twice. And the little that is written.

use std::borrow::Cow;
use std::fmt::Write as _;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{NamespaceResolver, ResolveResult};
use quick_xml::{Reader, XmlVersion};

use crate::error::BadAnswer;
use crate::href::Href;

/// How many elements may be in one another. The deepest answer of any server has nine.
const MAX_DEPTH: usize = 32;
/// The most elements, texts and entities of one answer: ten for each of 300,000 events.
const MAX_PIECES: usize = 3_000_000;
/// The longest tag. Looking for attributes twice takes time with the square of its length.
const MAX_TAG: usize = 16 * 1024;
/// The most attributes of one element that are looked at.
const MAX_ATTRIBUTES: usize = 16;

/// The vocabularies `CalDAV` and `CardDAV` are made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Dav,
    CalDav,
    CardDav,
    /// calendarserver.org: `getctag`, subscriptions.
    CalendarServer,
    /// Apple's: colour and order.
    Apple,
    Other,
}

const SPACES: [(Space, &str); 5] = [
    (Space::Dav, "DAV:"),
    (Space::CalDav, "urn:ietf:params:xml:ns:caldav"),
    (Space::CardDav, "urn:ietf:params:xml:ns:carddav"),
    (Space::CalendarServer, "http://calendarserver.org/ns/"),
    (Space::Apple, "http://apple.com/ns/ical/"),
];

/// The names used when writing: `D:`, `C:`, `A:`, `S:`, `I:`.
pub(crate) const PREFIXES: &str = r#"xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:A="urn:ietf:params:xml:ns:carddav" xmlns:S="http://calendarserver.org/ns/" xmlns:I="http://apple.com/ns/ical/""#;

/// An element with all that is in it. It has no `Debug` that shows its text.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Element {
    space: Space,
    name: Box<str>,
    /// All its own text.
    pub(crate) text: String,
    pub(crate) children: Vec<Element>,
    attributes: Vec<(Box<str>, String)>,
}

impl std::fmt::Debug for Element {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "<{}>({})", self.name, self.children.len())
    }
}

impl Element {
    pub(crate) fn is(&self, space: Space, name: &str) -> bool {
        self.space == space && &*self.name == name
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) const fn space(&self) -> Space {
        self.space
    }

    pub(crate) fn child(&self, space: Space, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.is(space, name))
    }

    pub(crate) fn all<'a>(
        &'a self,
        space: Space,
        name: &'a str,
    ) -> impl Iterator<Item = &'a Self> + 'a {
        self.children
            .iter()
            .filter(move |child| child.is(space, name))
    }

    pub(crate) fn has(&self, space: Space, name: &str) -> bool {
        self.child(space, name).is_some()
    }

    /// Its text without the white space around it.
    pub(crate) fn words(&self) -> &str {
        self.text.trim()
    }

    /// The text of the first `D:href` in it, unless it is empty.
    pub(crate) fn href(&self) -> Option<&str> {
        self.child(Space::Dav, "href")
            .map(Self::words)
            .filter(|href| !href.is_empty())
    }

    pub(crate) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find_map(|(known, value)| (&**known == name).then_some(&**value))
    }
}

/// Reads a document. Each child of the root goes to `take` when it is complete; the root comes back without them.
pub(crate) fn read(text: &str, mut take: impl FnMut(Element)) -> Result<Element, BadAnswer> {
    const BAD: BadAnswer = BadAnswer::Malformed;
    let mut reader = Reader::from_str(text);
    let mut names = NamespaceResolver::default();
    let mut open: Vec<Element> = Vec::new();
    let mut root = None;
    for _ in 0..MAX_PIECES {
        let text: Cow<'_, str> = match reader.read_event().map_err(|_| BAD)? {
            Event::Start(tag) => {
                if open.len() >= MAX_DEPTH || root.is_some() {
                    return Err(BAD);
                }
                open.push(start(&mut names, &tag)?);
                continue;
            }
            Event::Empty(tag) => {
                if open.len() >= MAX_DEPTH || root.is_some() {
                    return Err(BAD);
                }
                let element = start(&mut names, &tag)?;
                names.pop();
                close(element, &mut open, &mut root, &mut take);
                continue;
            }
            // The reader has checked that it closes what was opened last.
            Event::End(_) => {
                names.pop();
                let element = open.pop().ok_or(BAD)?;
                close(element, &mut open, &mut root, &mut take);
                continue;
            }
            Event::Text(text) => text.into_inner(),
            Event::CData(text) => text.into_inner(),
            Event::GeneralRef(entity) => match entity.resolve_char_ref() {
                Ok(Some(letter)) => Cow::Owned(letter.to_string()),
                Ok(None) => Cow::Borrowed(match &*entity {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    // Any other would need a DTD.
                    _ => return Err(BAD),
                }),
                Err(_) => return Err(BAD),
            },
            Event::DocType(_) => return Err(BAD),
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => continue,
            Event::Eof => {
                return if open.is_empty() {
                    root.ok_or(BAD)
                } else {
                    Err(BAD)
                };
            }
        };
        if let Some(element) = open.last_mut() {
            element.text.push_str(&text);
        }
    }
    Err(BadAnswer::TooLarge)
}

fn start(names: &mut NamespaceResolver, tag: &BytesStart<'_>) -> Result<Element, BadAnswer> {
    if tag.len() > MAX_TAG {
        return Err(BadAnswer::Malformed);
    }
    names.push(tag).map_err(|_| BadAnswer::Malformed)?;
    let (space, name) = names.resolve_element(tag.name());
    let space = match space {
        ResolveResult::Bound(bound) => SPACES
            .iter()
            .find_map(|(space, known)| (*known == bound.0).then_some(*space))
            .unwrap_or(Space::Other),
        ResolveResult::Unbound | ResolveResult::Unknown(_) => Space::Other,
    };
    let attributes = tag
        .attributes()
        .with_checks(false)
        .take(MAX_ATTRIBUTES)
        .filter_map(Result::ok)
        .filter(|attribute| attribute.key.as_namespace_binding().is_none())
        .filter_map(|attribute| {
            let value = attribute.normalized_value(XmlVersion::Implicit1_0).ok()?;
            Some((
                attribute.key.local_name().into_inner().into(),
                value.into_owned(),
            ))
        })
        .collect();
    Ok(Element {
        space,
        name: name.into_inner().into(),
        text: String::new(),
        children: Vec::new(),
        attributes,
    })
}

fn close(
    element: Element,
    open: &mut [Element],
    root: &mut Option<Element>,
    take: &mut impl FnMut(Element),
) {
    match open {
        [] => *root = Some(element),
        [_] => take(element),
        [.., parent] => parent.children.push(element),
    }
}

/// The addresses a report is about.
pub(crate) fn hrefs<'a>(hrefs: impl IntoIterator<Item = &'a Href>) -> String {
    let mut out = String::new();
    for href in hrefs {
        let _ = write!(out, "<D:href>{}</D:href>", escape(href.path()));
    }
    out
}

/// `text` as it may stand between two tags. What XML 1.0 has no way to write is left out.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(letter),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(letter),
        }
    }
    out
}

/// A whole document: `root` with its prefix, and what stands in it.
pub(crate) fn document(root: &str, inside: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<{root} {PREFIXES}>{inside}</{root}>")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn all(text: &str) -> Result<(Element, Vec<Element>), BadAnswer> {
        let mut children = Vec::new();
        read(text, |child| children.push(child)).map(|root| (root, children))
    }

    #[test]
    fn names_are_known_by_their_space_not_their_prefix() {
        for text in [
            r#"<multistatus xmlns="DAV:"><response><href>/a</href></response></multistatus>"#,
            r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/a</d:href></d:response></d:multistatus>"#,
            r#"<x:multistatus xmlns:x="DAV:"><response xmlns="DAV:"><y:href xmlns:y="DAV:">/a</y:href></response></x:multistatus>"#,
        ] {
            let (root, children) = all(text).unwrap();
            assert!(root.is(Space::Dav, "multistatus"));
            assert_eq!(children.len(), 1);
            assert_eq!(children[0].href(), Some("/a"), "{text}");
        }
        // A space ends with its element.
        let (_, children) =
            all(r#"<a xmlns:d="DAV:"><b xmlns:d="urn:x"><d:c/></b><d:c/></a>"#).unwrap();
        assert_eq!(children[0].children[0].space(), Space::Other);
        assert_eq!(children[1].space(), Space::Dav);
        // No space, and a prefix nobody declared, are no name of ours.
        let (root, _) = all("<D:multistatus/>").unwrap();
        assert_eq!(root.space(), Space::Other);
    }

    #[test]
    fn text_is_put_together() {
        let (_, children) =
            all("<a><b> x &amp; y&#x20;<![CDATA[<z>]]>&lt;&#13;\n</b></a>").unwrap();
        assert_eq!(children[0].text, " x & y <z><\r\n");
        assert_eq!(children[0].words(), "x & y <z><");
        let (_, children) = all(r#"<a><comp name="VEVENT" x:v="&quot;"/></a>"#).unwrap();
        assert_eq!(children[0].attribute("name"), Some("VEVENT"));
        assert_eq!(children[0].attribute("v"), Some("\""));
        assert_eq!(children[0].attribute("w"), None);
    }

    #[test]
    fn hostile_documents_are_refused() {
        let deep = "<a>".repeat(40) + &"</a>".repeat(40);
        let long = format!("<a {}/>", "xmlns:b='1' ".repeat(2000));
        for text in [
            "",
            "text",
            "<a>",
            "<a></b>",
            "<a/><b/>",
            "<a><b></a></b>",
            "<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>",
            "<!DOCTYPE a SYSTEM \"file:///etc/passwd\"><a/>",
            "<a>&nbsp;</a>",
            "<a>&#0;</a>",
            "<a>&#xffffffff;</a>",
            "<html><body><p>Sign in<br></body></html>",
            &deep,
            &long,
        ] {
            assert_eq!(all(text), Err(BadAnswer::Malformed), "{text:.60}");
        }
        let many = format!("<a>{}</a>", "<b/>".repeat(MAX_PIECES));
        assert_eq!(all(&many), Err(BadAnswer::TooLarge));
    }

    #[test]
    fn what_xml_cannot_say_is_left_out() {
        assert_eq!(
            escape("a<b>&\"\r\n\u{0}\u{b}\u{ffff}é"),
            "a&lt;b&gt;&amp;&quot;&#13;\né"
        );
    }

    proptest! {
        #[test]
        fn what_is_written_is_read(text in "\\PC*") {
            let written = document("D:a", &format!("<D:b>{}</D:b>", escape(&text)));
            let (_, children) = all(&written).unwrap();
            let expected: String = text.chars().filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}')).collect();
            prop_assert_eq!(&children[0].text, &expected);
        }

        #[test]
        fn nothing_panics(text in "[<>/a&;:= \"'!\\[\\]CDAT\\-?x]{0,60}") {
            let _ = all(&text);
        }
    }
}
