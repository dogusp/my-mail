//! Who is invited, who invites, and what they answered (`ATTENDEE`, `ORGANIZER`).

use std::fmt;

use crate::content::Property;

/// What an address is written as: `mailto:mara@example.com`, or something no mail can be sent to.
///
/// It is compared by [`Address::is_same`], where capitals do not matter.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Address(String);

impl fmt::Debug for Address {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Address({})",
            if self.email().is_some() {
                "email"
            } else {
                "other"
            }
        )
    }
}

impl Address {
    /// The address of a mailbox.
    #[must_use]
    pub fn mailbox(email: &str) -> Self {
        Self(format!("mailto:{}", email.trim()))
    }

    /// Reads one as a server names it: `mailto:ann@example.com`, `urn:uuid:…`, or a path of its own. `None` when it is
    /// empty.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            None
        } else if is_mailbox(text) && !text.contains(':') {
            Some(Self::mailbox(text))
        } else {
            Some(Self(text.to_owned()))
        }
    }

    /// Reads a value. Some servers write a path of theirs or a `urn:uuid:` and the mailbox beside it (`EMAIL`).
    pub(crate) fn read(property: &Property) -> Self {
        let value = property.value().trim();
        let own = Self(value.to_owned());
        if own.email().is_some() {
            return own;
        }
        // Apple's and others' own, and Exchange's `invalid:nomail`.
        match property.parameter("EMAIL") {
            Some(email) if is_mailbox(&email) => Self::mailbox(&email),
            // Written without `mailto:`.
            _ if is_mailbox(value) => Self::mailbox(value),
            _ => own,
        }
    }

    /// The mailbox, without `mailto:`.
    #[must_use]
    pub fn email(&self) -> Option<String> {
        let scheme = self.0.get(..7)?;
        if !scheme.eq_ignore_ascii_case("mailto:") {
            return None;
        }
        let address = self.0[7..].split('?').next()?.trim();
        let address = percent_decoded(address);
        is_mailbox(&address).then_some(address)
    }

    /// As it is written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What it is compared by.
    pub(crate) fn key(&self) -> String {
        let whole = self.email().unwrap_or_else(|| self.0.clone());
        if whole.is_ascii() {
            return whole.to_ascii_lowercase();
        }
        // The Kelvin sign has a plain k as its small letter: whoever has an address with one is not whoever has it with a k.
        let is_lookalike = |letter: char| {
            !letter.is_ascii() && letter.to_lowercase().any(|small| small.is_ascii())
        };
        let mut key = String::new();
        for letter in whole.chars() {
            if is_lookalike(letter) {
                key.push(letter);
            } else {
                key.extend(letter.to_lowercase());
            }
        }
        key
    }

    /// Whether both are the same.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// Whether it could be one: whether mail can be sent to it is for others to say.
fn is_mailbox(text: &str) -> bool {
    text.split_once('@')
        .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty())
        && !text.contains(|letter: char| {
            letter.is_whitespace() || letter.is_control() || matches!(letter, '<' | '>' | ',' | ';')
        })
}

fn percent_decoded(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let pair = text.get(at + 1..at + 3).filter(|_| *byte == b'%');
        let pair = pair.filter(|pair| pair.bytes().all(|byte| byte.is_ascii_hexdigit()));
        if let Some(read) = pair.and_then(|pair| u8::from_str_radix(pair, 16).ok()) {
            out.push(read);
            at += 3;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// What somebody answered (`PARTSTAT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Answer {
    #[default]
    NeedsAction,
    Accepted,
    Declined,
    Tentative,
    /// Somebody else goes instead.
    Delegated,
}

impl Answer {
    const NAMES: [(Self, &str); 5] = [
        (Self::NeedsAction, "NEEDS-ACTION"),
        (Self::Accepted, "ACCEPTED"),
        (Self::Declined, "DECLINED"),
        (Self::Tentative, "TENTATIVE"),
        (Self::Delegated, "DELEGATED"),
    ];
}

/// What somebody is to a meeting (`ROLE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Role {
    /// Needed.
    #[default]
    Required,
    /// The meeting goes on without them.
    Optional,
    /// Only told.
    Informed,
    /// Leads it.
    Chair,
}

impl Role {
    const NAMES: [(Self, &str); 4] = [
        (Self::Required, "REQ-PARTICIPANT"),
        (Self::Optional, "OPT-PARTICIPANT"),
        (Self::Informed, "NON-PARTICIPANT"),
        (Self::Chair, "CHAIR"),
    ];
}

/// Who or what is invited (`CUTYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum AttendeeKind {
    #[default]
    Person,
    /// Many at one address.
    Group,
    Room,
    /// Equipment.
    Resource,
}

impl AttendeeKind {
    const NAMES: [(Self, &str); 4] = [
        (Self::Person, "INDIVIDUAL"),
        (Self::Group, "GROUP"),
        (Self::Room, "ROOM"),
        (Self::Resource, "RESOURCE"),
    ];
}

fn read_name<T: Copy + Default>(property: &Property, parameter: &str, names: &[(T, &str)]) -> T {
    let value = property.parameter(parameter).unwrap_or_default();
    names
        .iter()
        .find_map(|(known, name)| name.eq_ignore_ascii_case(value.trim()).then_some(*known))
        .unwrap_or_default()
}

fn name_of<'a, T: Copy + PartialEq>(value: T, names: &[(T, &'a str)]) -> &'a str {
    names
        .iter()
        .find_map(|(known, name)| (*known == value).then_some(*name))
        .unwrap_or_default()
}

/// Somebody or something invited. `Debug` shows no name and no address.
#[derive(Clone, PartialEq, Eq)]
pub struct Attendee {
    /// Where the invitation goes.
    pub address: Address,
    /// The name beside it; empty for none.
    pub name: String,
    /// Needed or not.
    pub role: Role,
    /// Somebody, or a room.
    pub kind: AttendeeKind,
    /// What they answered.
    pub answer: Answer,
    /// An answer is asked for.
    pub asks: bool,
    /// Who goes instead of them.
    pub delegated_to: Option<Address>,
    /// Whom they go for.
    pub delegated_from: Option<Address>,
    /// Who answers for them.
    pub sent_by: Option<Address>,
    /// What they wrote with their answer, where the server says it here.
    pub comment: String,
}

impl fmt::Debug for Attendee {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Attendee")
            .field("role", &self.role)
            .field("kind", &self.kind)
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

impl Attendee {
    /// Somebody who is needed and has not answered.
    #[must_use]
    pub fn new(address: Address, name: &str) -> Self {
        Self {
            address,
            name: name.to_owned(),
            role: Role::default(),
            kind: AttendeeKind::default(),
            answer: Answer::default(),
            asks: true,
            delegated_to: None,
            delegated_from: None,
            sent_by: None,
            comment: String::new(),
        }
    }

    pub(crate) fn read(property: &Property) -> Self {
        let address = |name: &str| address_parameter(property, name);
        Self {
            address: Address::read(property),
            name: person_name(property),
            role: read_name(property, "ROLE", &Role::NAMES),
            kind: read_name(property, "CUTYPE", &AttendeeKind::NAMES),
            answer: read_name(property, "PARTSTAT", &Answer::NAMES),
            asks: property.has("RSVP", "TRUE"),
            delegated_to: address("DELEGATED-TO"),
            delegated_from: address("DELEGATED-FROM"),
            sent_by: address("SENT-BY"),
            comment: property.parameter("X-RESPONSE-COMMENT").unwrap_or_default(),
        }
    }

    /// The property for this one. `was` is what stood there: all that is not known here stays.
    pub(crate) fn to_property(&self, was: Option<&Property>) -> Property {
        let mut property = was.map_or_else(|| Property::raw("ATTENDEE", ""), Property::clone);
        let before = was.map(Self::read);
        let before = before.as_ref();
        if before.is_none_or(|before| before.address != self.address) {
            property.set_value(self.address.as_str());
            property.set_parameter("EMAIL", None);
        }
        // Only what is different is written, so that somebody else's way of writing stays.
        let mut set = |is_changed: bool, name: &str, value: Option<&str>| {
            if is_changed {
                property.set_parameter(name, value);
            }
        };
        let text = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        set(
            before.is_none_or(|before| before.name != self.name),
            "CN",
            text(&self.name).as_deref(),
        );
        set(
            before.map_or(self.role != Role::default(), |before| {
                before.role != self.role
            }),
            "ROLE",
            Some(name_of(self.role, &Role::NAMES)),
        );
        set(
            before.map_or(self.kind != AttendeeKind::default(), |before| {
                before.kind != self.kind
            }),
            "CUTYPE",
            Some(name_of(self.kind, &AttendeeKind::NAMES)),
        );
        set(
            before.is_none_or(|before| before.answer != self.answer),
            "PARTSTAT",
            Some(name_of(self.answer, &Answer::NAMES)),
        );
        set(
            before.map_or(self.asks, |before| before.asks != self.asks),
            "RSVP",
            self.asks.then_some("TRUE"),
        );
        set(
            before.map_or(!self.comment.is_empty(), |before| {
                before.comment != self.comment
            }),
            "X-RESPONSE-COMMENT",
            text(&self.comment).as_deref(),
        );
        for (name, value, was) in [
            (
                "DELEGATED-TO",
                &self.delegated_to,
                before.map(|before| &before.delegated_to),
            ),
            (
                "DELEGATED-FROM",
                &self.delegated_from,
                before.map(|before| &before.delegated_from),
            ),
            (
                "SENT-BY",
                &self.sent_by,
                before.map(|before| &before.sent_by),
            ),
        ] {
            set(
                was.map_or(value.is_some(), |was| was != value),
                name,
                value.as_ref().map(Address::as_str),
            );
        }
        property
    }
}

/// Who holds a meeting. `Debug` shows no name and no address.
#[derive(Clone, PartialEq, Eq)]
pub struct Organizer {
    /// Where answers go.
    pub address: Address,
    /// The name beside it; empty for none.
    pub name: String,
    /// Who sends for them.
    pub sent_by: Option<Address>,
}

impl fmt::Debug for Organizer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Organizer")
    }
}

impl Organizer {
    /// Somebody by name.
    #[must_use]
    pub fn new(address: Address, name: &str) -> Self {
        Self {
            address,
            name: name.to_owned(),
            sent_by: None,
        }
    }

    pub(crate) fn read(property: &Property) -> Self {
        Self {
            address: Address::read(property),
            name: person_name(property),
            sent_by: address_parameter(property, "SENT-BY"),
        }
    }

    pub(crate) fn to_property(&self) -> Property {
        let mut property = Property::raw("ORGANIZER", self.address.as_str());
        if !self.name.is_empty() {
            property.set_parameter("CN", Some(&self.name));
        }
        if let Some(sent_by) = &self.sent_by {
            property.set_parameter("SENT-BY", Some(sent_by.as_str()));
        }
        property
    }
}

fn person_name(property: &Property) -> String {
    let name = property.parameter("CN").unwrap_or_default();
    // Some programs escape here as they do in text.
    let name = name.replace("\\,", ",");
    let name = name.trim();
    // Outlook puts names that are addresses between these.
    let inside = name
        .strip_prefix('\'')
        .and_then(|name| name.strip_suffix('\''));
    inside.unwrap_or(name).to_owned()
}

fn address_parameter(property: &Property, name: &str) -> Option<Address> {
    let value = property.parameter(name)?;
    let value = value.trim();
    if value.is_empty() {
        None
    } else if is_mailbox(value) && !value.contains(':') {
        Some(Address::mailbox(value))
    } else {
        Some(Address(value.to_owned()))
    }
}
