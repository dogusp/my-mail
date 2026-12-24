//! What of a meeting leaves in a message: a list of what others may see. **Everything that is not on it stays here**, whatever it is
//! called: notes for oneself, categories, reminders, what a server keeps beside the people (their answers' comments among it), and
//! whatever a program that is not known here has written.

use url::Url;

use super::Method;
use crate::content::{Component, Property};
use crate::event::Attachment;
use crate::links::FIELDS;

const NONE: &[&str] = &[];
const TIME: &[&str] = &["TZID", "VALUE"];
const TEXT: &[&str] = &["LANGUAGE"];
const LINK: &[&str] = &["VALUE"];

/// What of an event others may see, and which parameters of it.
const SEEN: [(&str, &[&str]); 33] = [
    ("UID", NONE),
    ("DTSTAMP", NONE),
    ("SEQUENCE", NONE),
    ("RECURRENCE-ID", &["TZID", "VALUE", "RANGE"]),
    ("DTSTART", TIME),
    ("DTEND", TIME),
    ("DURATION", NONE),
    ("RRULE", NONE),
    ("RDATE", TIME),
    ("EXDATE", TIME),
    ("EXRULE", NONE),
    ("SUMMARY", TEXT),
    ("LOCATION", TEXT),
    ("GEO", NONE),
    ("DESCRIPTION", TEXT),
    ("X-ALT-DESC", &["FMTTYPE", "LANGUAGE"]),
    ("STYLED-DESCRIPTION", &["FMTTYPE", "VALUE", "LANGUAGE"]),
    ("STATUS", NONE),
    ("CLASS", NONE),
    // Whether it takes the guests' time. How the organiser's own is shown (`X-MICROSOFT-CDO-BUSYSTATUS`) is theirs.
    ("TRANSP", NONE),
    ("ORGANIZER", &["CN", "EMAIL", "SENT-BY"]),
    (
        "ATTENDEE",
        &[
            "CN",
            "EMAIL",
            "CUTYPE",
            "ROLE",
            "PARTSTAT",
            "RSVP",
            "DELEGATED-TO",
            "DELEGATED-FROM",
        ],
    ),
    ("X-MICROSOFT-DISALLOW-COUNTER", NONE),
    ("ATTACH", &["FMTTYPE", "ENCODING", "VALUE", "FILENAME"]),
    ("URL", LINK),
    ("CONFERENCE", &["VALUE", "FEATURE", "LABEL", "LANGUAGE"]),
    ("X-GOOGLE-CONFERENCE", LINK),
    ("X-MICROSOFT-SKYPETEAMSMEETINGURL", LINK),
    ("X-MICROSOFT-ONLINEMEETINGCONFLINK", LINK),
    ("X-MICROSOFT-ONLINEMEETINGEXTERNALLINK", LINK),
    ("X-ZOOM-JOIN-URL", LINK),
    // What the message itself says; see `is_said`.
    ("COMMENT", TEXT),
    ("REQUEST-STATUS", TEXT),
];

/// Leaves what those who get a message of this kind may see.
pub(super) fn keep_what_is_seen(event: &mut Component, method: Method) {
    // Reminders, and whatever else may stand in one.
    event.components_mut().clear();
    event.properties_mut().retain_mut(|property| {
        let known = SEEN.iter().find(|(name, _)| property.is(name));
        let Some((_, parameters)) = known.filter(|_| is_said(property, method)) else {
            return false;
        };
        if property.is("ATTACH") {
            name_without_place(property);
        }
        property
            .parameters_mut()
            .retain(|parameter| parameters.iter().any(|name| parameter.is(name)));
        leads_somewhere(property)
    });
}

/// In an invitation a comment is a note that somebody kept with the event. In every other message it was put there for this one:
/// all others were taken out before.
fn is_said(property: &Property, method: Method) -> bool {
    if property.is("COMMENT") {
        method != Method::Request
    } else if property.is("REQUEST-STATUS") {
        method == Method::Reply
    } else {
        true
    }
}

/// What a file is called, without the folders it lies in on the user's computer.
fn name_without_place(property: &mut Property) {
    let name = Attachment::of(property).name();
    let name = name
        .as_deref()
        .and_then(|name| name.rsplit(['/', '\\']).next());
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    let name = name.map(str::to_owned);
    property.set_parameter("FILENAME", name.as_deref());
}

/// Whether a link can be followed by others: not a place on this computer, a part of another mail or a program of the user's, and not
/// one with their password in it.
fn leads_somewhere(property: &Property) -> bool {
    let is_page = property.is("URL")
        || (property.is("ATTACH") && Attachment::of(property).link().is_some())
        || (property.is("STYLED-DESCRIPTION") && property.has("VALUE", "URI"));
    let is_meeting = property.is("CONFERENCE") || FIELDS.iter().any(|name| property.is(name));
    let schemes: &[&str] = match (is_page, is_meeting) {
        (true, _) => &["https", "http"],
        (_, true) => &["https", "http", "tel", "sip", "sips"],
        _ => return true,
    };
    Url::parse(property.value().trim())
        .is_ok_and(|url| schemes.contains(&url.scheme()) && url.password().is_none())
}

/// Leaves of a zone what says how its clocks go.
pub(super) fn keep_the_clock(zone: &mut Component) {
    const CLOCK: [&str; 8] = [
        "TZID",
        "X-LIC-LOCATION",
        "DTSTART",
        "TZOFFSETFROM",
        "TZOFFSETTO",
        "TZNAME",
        "RRULE",
        "RDATE",
    ];
    let clean = |component: &mut Component| {
        component.properties_mut().retain_mut(|property| {
            property
                .parameters_mut()
                .retain(|parameter| TIME.iter().any(|name| parameter.is(name)));
            CLOCK.iter().any(|name| property.is(name))
        });
    };
    clean(zone);
    let parts = zone.components_mut();
    parts.retain(|part| part.is("STANDARD") || part.is("DAYLIGHT"));
    for part in parts {
        part.components_mut().clear();
        clean(part);
    }
}
