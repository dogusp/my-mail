//! How to join a meeting that is held online.
//!
//! There are as many ways to write it as there are services: RFC 7986's `CONFERENCE`, fields of Google's and
//! Microsoft's own, the page of the event, the place, or only a link somewhere in the text.
//!
//! **An invitation comes from anybody**, and "Join" is pressed in a hurry, without looking where it leads. So
//! every link says what it is known by: [`MeetingLink::service`] is there only for an address of a service
//! that is known here, `https`, without a user name or a port of its own, and with the service's host exactly or
//! under its domain. Links of others are given only where the file itself calls them the meeting's; whoever offers
//! those shows where they lead.

use std::fmt;

use my_mail_model::{MeetingService, meeting_service};
use url::Url;

use crate::content::Property;
use crate::event::Event;

/// The most links of one event.
const MAX_LINKS: usize = 16;
/// The longest link, in bytes.
const MAX_LINK_BYTES: usize = 8 * 1024;
/// How much of a text is looked through, in bytes.
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// A way to join a meeting.
#[derive(Clone, PartialEq, Eq)]
pub struct MeetingLink {
    /// Where it leads: `https`, or `tel` for a call.
    pub url: Url,
    /// The service, when it is one known here.
    pub service: Option<MeetingService>,
    /// What the file calls it; empty for nothing.
    pub label: String,
}

impl fmt::Debug for MeetingLink {
    /// Without the address: whoever has it can join.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "MeetingLink({:?})", self.service)
    }
}

impl MeetingLink {
    fn read(text: &str, label: String) -> Option<Self> {
        let text = text.trim();
        if text.len() > MAX_LINK_BYTES {
            return None;
        }
        let url = Url::parse(text)
            .ok()
            .filter(|url| matches!(url.scheme(), "https" | "tel"))?;
        Some(Self {
            service: meeting_service(&url),
            url,
            label,
        })
    }
}

/// Fields that hold the link and nothing else, best first.
pub(crate) const FIELDS: [&str; 5] = [
    "X-GOOGLE-CONFERENCE",
    "X-MICROSOFT-SKYPETEAMSMEETINGURL",
    "X-MICROSOFT-ONLINEMEETINGCONFLINK",
    "X-MICROSOFT-ONLINEMEETINGEXTERNALLINK",
    "X-ZOOM-JOIN-URL",
];

impl Event {
    /// How to join it online, best first and each address once.
    ///
    /// Links with a service come before others, whatever they stand in: a mistake in one field must not hide
    /// the right link in another. In the place, the page and the texts only links of known services count.
    #[must_use]
    pub fn meeting_links(&self) -> Vec<MeetingLink> {
        let mut links = Links::default();
        for property in self.component.all("CONFERENCE") {
            links.add(MeetingLink::read(property.value(), label(property)));
        }
        for name in FIELDS {
            for property in self.component.all(name) {
                links.add(MeetingLink::read(&property.as_text(), String::new()));
            }
        }
        for text in [
            self.url().unwrap_or_default().to_owned(),
            self.location(),
            self.description(),
            self.html().unwrap_or_default().replace("&amp;", "&"),
        ] {
            links.add_from(&text);
        }
        let mut found = links.found;
        found.sort_by_key(|link| (link.service.is_none(), link.url.scheme() == "tel"));
        found
    }

    /// Says how to join it: writes `CONFERENCE`, and the link as the place when it has none, since many programs know
    /// only that. `None` takes out what [`Event::meeting_links`] reads from fields; links in the text stay.
    pub fn set_conference(&mut self, url: Option<&Url>, label: &str) {
        self.component.remove("CONFERENCE");
        for name in FIELDS {
            self.component.remove(name);
        }
        let Some(url) = url else {
            return;
        };
        let property = Property::raw("CONFERENCE", url.as_str())
            .with("VALUE", "URI")
            .with_list("FEATURE", &["AUDIO", "VIDEO"])
            .with("LABEL", label);
        self.component.push(property);
        if self.location().trim().is_empty() {
            self.set_location(url.as_str());
        }
    }
}

fn label(property: &Property) -> String {
    property
        .parameter("LABEL")
        .or_else(|| property.parameter("X-LABEL"))
        .unwrap_or_default()
}

#[derive(Default)]
struct Links {
    found: Vec<MeetingLink>,
}

impl Links {
    fn add(&mut self, link: Option<MeetingLink>) {
        if let Some(link) = link
            && self.found.len() < MAX_LINKS
            && !self.found.iter().any(|known| known.url == link.url)
        {
            self.found.push(link);
        }
    }

    /// Adds the links of known services in `text`.
    fn add_from(&mut self, text: &str) {
        let text = &text[..text.floor_char_boundary(MAX_TEXT_BYTES)];
        // Each piece is read once: a link ends before the next one begins.
        let mut rest = text;
        while let Some(at) = find_https(rest) {
            let from_here = &rest[at..];
            let end = from_here
                .find(|letter: char| {
                    letter.is_whitespace()
                        || letter.is_control()
                        || matches!(letter, '<' | '>' | '"' | '\'' | '|' | '\\')
                })
                .unwrap_or(from_here.len());
            let link = from_here[..end].trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '!']);
            self.add(MeetingLink::read(link, String::new()).filter(|link| link.service.is_some()));
            rest = &from_here[end.max(1)..];
        }
    }
}

/// Where the next `https://` is.
fn find_https(text: &str) -> Option<usize> {
    const WORD: &[u8] = b"https://";
    text.as_bytes()
        .windows(WORD.len())
        .position(|part| part.eq_ignore_ascii_case(WORD))
}
