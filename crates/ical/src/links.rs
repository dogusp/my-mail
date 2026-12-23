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

use url::{Host, Url};

use crate::content::Property;
use crate::event::Event;

/// The most links of one event.
const MAX_LINKS: usize = 16;
/// The longest link, in bytes.
const MAX_LINK_BYTES: usize = 8 * 1024;
/// How much of a text is looked through, in bytes.
const MAX_TEXT_BYTES: usize = 256 * 1024;

/// A service meetings are held with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MeetingService {
    /// Microsoft Teams, for work and personal.
    Teams,
    /// Zoom.
    Zoom,
    /// Google Meet.
    GoogleMeet,
    /// Cisco Webex.
    Webex,
    /// `GoTo` Meeting.
    GoTo,
}

/// The services by host: the host itself, or what is under it where `true`.
const HOSTS: [(&str, bool, MeetingService); 13] = [
    ("teams.microsoft.com", false, MeetingService::Teams),
    ("teams.cloud.microsoft", false, MeetingService::Teams),
    ("teams.live.com", false, MeetingService::Teams),
    ("gov.teams.microsoft.us", false, MeetingService::Teams),
    ("dod.teams.microsoft.us", false, MeetingService::Teams),
    ("zoom.us", true, MeetingService::Zoom),
    ("zoom.com", true, MeetingService::Zoom),
    ("zoomgov.com", true, MeetingService::Zoom),
    ("meet.google.com", false, MeetingService::GoogleMeet),
    ("webex.com", true, MeetingService::Webex),
    ("meet.goto.com", false, MeetingService::GoTo),
    ("global.gotomeeting.com", false, MeetingService::GoTo),
    ("gotomeet.me", false, MeetingService::GoTo),
];

/// The service `url` joins a meeting of, if it is a link of one that is known here.
#[must_use]
pub fn meeting_service(url: &Url) -> Option<MeetingService> {
    let is_plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.as_str().len() <= MAX_LINK_BYTES;
    let Some(Host::Domain(host)) = url.host().filter(|_| is_plain) else {
        return None;
    };
    HOSTS
        .iter()
        .find(|(known, under, _)| {
            host == *known
                || (*under
                    && host
                        .strip_suffix(known)
                        .is_some_and(|rest| rest.ends_with('.')))
        })
        .map(|(_, _, service)| *service)
        .filter(|service| is_meeting(*service, url))
}

/// Whether the path is one that meetings of the service have. The services have other pages too: some send on to
/// any address (`meet.google.com/linkredirect`), others ask for a password. Read on 2026-12-23:
///
/// - Teams `/l/meetup-join/{thread}/{message}`: `joinWebUrl` in
///   <https://learn.microsoft.com/graph/api/onlinemeeting-get>.
/// - Zoom `/j/{number}` (`join_url`) and `/s/{number}` (`start_url`):
///   <https://developers.zoom.us/docs/api/meetings/>; `/wc/{number}/join`, and companies under a name of their
///   own: <https://support.zoom.com> (KB0064261, KB0061540).
/// - Meet `/abc-mnop-xyz`: `meetingUri` in
///   <https://developers.google.com/workspace/meet/api/reference/rest/v2/spaces>.
/// - Webex `/{site}/j.php?MTID=…` (`webLink`) and `/meet/{name}` (`personalMeetingRoomLink`):
///   <https://developer.webex.com/meeting/docs/api/v1/meetings>. `j.php?RGID=…` is for signing up.
///
/// In use without a page of the service that shows them: Teams `/meet/{number}`, Zoom `/w/`, `/my/` and `/wc/join/`,
/// Meet `/lookup/`, Webex `/join/`, `/m/` and `/webappng/`, and those of `GoTo` (its help could not be read).
fn is_meeting(service: MeetingService, url: &Url) -> bool {
    let mut parts: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    // One slash at the end changes nothing; an empty part anywhere else is no page of theirs.
    if parts.last() == Some(&"") {
        parts.pop();
    }
    // What a part would be to a server that decodes it: a slash or a percent sign hidden in it could make
    // another page of it.
    let is_id = |text: &str| {
        let mut bytes = text.bytes();
        !text.is_empty()
            && std::iter::from_fn(|| {
                let byte = bytes.next()?;
                if byte != b'%' {
                    return Some(byte);
                }
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                let both = digit().zip(digit());
                Some(
                    both.and_then(|(high, low)| u8::try_from(high * 16 + low).ok())
                        .unwrap_or(b'%'),
                )
            })
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~:@=+".contains(&byte))
    };
    let is_number = |text: &str| {
        (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    // `abc-defg-hij`.
    let is_code = |text: &str| {
        text.split('-').map(str::len).eq([3, 4, 3])
            && text
                .bytes()
                .all(|byte| byte == b'-' || byte.is_ascii_alphabetic())
    };
    if !parts.iter().all(|part| is_id(part)) {
        return false;
    }
    match (service, parts.as_slice()) {
        (MeetingService::Teams, ["l", "meetup-join", _] | ["l", "meetup-join", _, _])
        | (MeetingService::Zoom, ["my", _])
        | (MeetingService::GoogleMeet, ["lookup", _])
        | (
            MeetingService::Webex,
            ["meet" | "join" | "m", _]
            | ["webappng", "sites", _, "meeting", "info" | "download", _],
        ) => true,
        (MeetingService::Teams, ["meet", id])
        | (MeetingService::Zoom, ["j" | "w" | "s", id] | ["wc", "join", id] | ["wc", id, "join"])
        | (MeetingService::GoTo, ["join", id]) => is_number(id),
        (MeetingService::GoogleMeet, [code]) => is_code(code),
        (MeetingService::Webex, [_, "j.php"]) => url
            .query_pairs()
            .any(|(name, value)| name.eq_ignore_ascii_case("MTID") && !value.is_empty()),
        // Under this one people have rooms by a name of their own, and there is nothing else.
        (MeetingService::GoTo, [id]) => is_number(id) || url.host_str() == Some("gotomeet.me"),
        _ => false,
    }
}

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
const FIELDS: [&str; 5] = [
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
