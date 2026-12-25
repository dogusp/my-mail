//! Groups: a card with members in it (RFC 6350 6.1.4, 6.6.5; Apple's `X-ADDRESSBOOKSERVER-` for 3.0).

use std::collections::HashMap;

use super::{CardVersion, Contact};
use crate::content::Property;

pub(super) const APPLE_KIND: &str = "X-ADDRESSBOOKSERVER-KIND";
pub(super) const APPLE_MEMBER: &str = "X-ADDRESSBOOKSERVER-MEMBER";
const URN: &str = "urn:uuid:";

/// Somebody in a group.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Member {
    /// The card with this name ([`Contact::uid`]).
    Card(String),
    /// Somebody without a card, by their mailbox.
    Mailbox(String),
    /// Something else, as it is written.
    Other(String),
}

impl std::fmt::Debug for Member {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Card(_) => "Card",
            Self::Mailbox(_) => "Mailbox",
            Self::Other(_) => "Other",
        })
    }
}

impl Member {
    fn read(property: &Property) -> Self {
        let value = property.value().trim();
        let is = |scheme: &str| {
            value
                .get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        };
        if is(URN) || !value.contains(':') {
            // The name in a card is text, and some write it here as they do there.
            Self::Card(identity(&property.as_text()))
        } else if is("mailto:") {
            Self::Mailbox(value[7..].to_owned())
        } else {
            Self::Other(value.to_owned())
        }
    }

    fn value(&self) -> String {
        match self {
            Self::Card(uid) => format!("{URN}{uid}"),
            Self::Mailbox(mailbox) => format!("mailto:{mailbox}"),
            Self::Other(value) => value.clone(),
        }
    }
}

/// A name without `urn:uuid:`, which some write before it and some do not.
fn without_urn(uid: &str) -> &str {
    match uid.get(..URN.len()) {
        Some(start) if start.eq_ignore_ascii_case(URN) => &uid[URN.len()..],
        _ => uid,
    }
}

/// A name as names are compared. A UUID is the same in large and small letters (RFC 9562 4), and one program writes it in small
/// ones into a group where another has large ones in the card.
pub(super) fn identity(uid: &str) -> String {
    let uid = without_urn(uid.trim());
    let is_uuid = uid.len() == 36
        && uid.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    if is_uuid {
        uid.to_ascii_lowercase()
    } else {
        uid.to_owned()
    }
}

pub(super) fn member(name: &str, uid: &str) -> Property {
    Property::raw(name, format!("{URN}{}", without_urn(uid.trim())))
}

impl Contact {
    /// Whether it is a group, not a person.
    #[must_use]
    pub fn is_group(&self) -> bool {
        ["KIND", APPLE_KIND].iter().any(|name| {
            self.component
                .value(name)
                .is_some_and(|kind| kind.eq_ignore_ascii_case("group"))
        })
    }

    /// Makes it a group.
    pub fn make_group(&mut self) {
        let name = match self.version() {
            CardVersion::V3 => APPLE_KIND,
            CardVersion::V4 => "KIND",
        };
        self.component.set(Property::raw(name, "group"));
    }

    /// Who is in the group, in the order of the card.
    #[must_use]
    pub fn members(&self) -> Vec<Member> {
        self.component
            .properties()
            .iter()
            .filter(|property| is_member(property))
            .map(Member::read)
            .collect()
    }

    /// Says who is in the group. Who was in it before stays as they are written.
    pub fn set_members(&mut self, members: &[Member]) {
        let name = match self.version() {
            CardVersion::V3 => APPLE_MEMBER,
            CardVersion::V4 => "MEMBER",
        };
        let mut before: HashMap<Member, Property> = self
            .component
            .properties()
            .iter()
            .filter(|property| is_member(property))
            .map(|property| (Member::read(property), property.clone()))
            .collect();
        let after: Vec<Property> = members
            .iter()
            .map(|member| {
                before
                    .remove(member)
                    .unwrap_or_else(|| Property::raw(name, member.value()))
            })
            .collect();
        self.component
            .properties_mut()
            .retain(|property| !is_member(property));
        self.component.properties_mut().extend(after);
    }
}

fn is_member(property: &Property) -> bool {
    property.is("MEMBER") || property.is(APPLE_MEMBER)
}
