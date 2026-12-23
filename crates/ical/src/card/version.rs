//! The two versions of a card, and one made the other: a contact is copied to a server that knows only one.

use super::date::{read_date, write_date};
use super::group::{self, APPLE_KIND, APPLE_MEMBER};
use super::{Contact, data_of};
use crate::content::{Component, Property};
use crate::time::CalendarTime;

/// A version of the standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardVersion {
    /// 3.0 (RFC 2426). Every server knows it.
    V3,
    /// 4.0 (RFC 6350).
    V4,
}

impl CardVersion {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::V3 => "3.0",
            Self::V4 => "4.0",
        }
    }

    pub(super) fn of(component: &Component) -> Self {
        if component.value("VERSION") == Some("4.0") {
            Self::V4
        } else {
            Self::V3
        }
    }
}

/// Dates that are written in another way in each version.
const DATES: [&str; 4] = ["BDAY", "ANNIVERSARY", "X-ANNIVERSARY", "X-ABDATE"];
/// Properties with something that is no text in them.
const BINARY: [&str; 3] = ["PHOTO", "LOGO", "SOUND"];

impl Contact {
    /// The same in another version.
    #[must_use]
    pub fn to_version(&self, version: CardVersion) -> Self {
        let mut card = self.clone();
        if self.version() == version {
            return card;
        }
        card.component.set(Property::raw("VERSION", version.name()));
        for property in card.component.properties_mut() {
            convert(property, version);
        }
        if version == CardVersion::V3 && card.component.property("N").is_none() {
            card.component.push(Property::raw("N", ";;;;"));
        }
        card
    }
}

fn convert(property: &mut Property, version: CardVersion) {
    if DATES.iter().any(|name| property.is(name)) {
        let date = read_date(property);
        write_date(property, &date, version);
    } else if BINARY.iter().any(|name| property.is(name)) {
        convert_binary(property, version);
    } else if property.is("REV") {
        if let Some(CalendarTime::Utc(at)) = CalendarTime::parse(property.value(), None) {
            let date = at.date();
            property.set_value(match version {
                CardVersion::V4 => CalendarTime::Utc(at).value(),
                CardVersion::V3 => format!("{date}T{}Z", at.time()),
            });
        }
    } else {
        convert_group(property, version);
    }
    match version {
        CardVersion::V4 => {
            if property.has("TYPE", "PREF") {
                let types: Vec<String> = property
                    .parameter_values("TYPE")
                    .filter(|kind| !kind.eq_ignore_ascii_case("PREF"))
                    .collect();
                let types: Vec<&str> = types.iter().map(String::as_str).collect();
                property.set_parameter_values("TYPE", &types);
                property.set_parameter("PREF", Some("1"));
            }
        }
        CardVersion::V3 => {
            // 3.0 has only "this one"; what comes second there has no word.
            let rank = property.parameter("PREF");
            property.set_parameter("PREF", None);
            if rank.is_some_and(|rank| rank.trim() == "1") {
                let types: Vec<String> = property.parameter_values("TYPE").collect();
                let mut types: Vec<&str> = types.iter().map(String::as_str).collect();
                types.push("pref");
                property.set_parameter_values("TYPE", &types);
            }
        }
    }
}

fn convert_binary(property: &mut Property, version: CardVersion) {
    match version {
        CardVersion::V4 => {
            if !property.has("ENCODING", "B") && !property.has("ENCODING", "BASE64") {
                return;
            }
            let kind = property
                .parameter("TYPE")
                .unwrap_or_default()
                .to_lowercase();
            let family = if property.is("SOUND") {
                "audio"
            } else {
                "image"
            };
            let kind = if kind.contains('/') {
                kind
            } else if kind.is_empty() {
                format!("{family}/jpeg")
            } else {
                format!("{family}/{kind}")
            };
            let data: String = property
                .value()
                .chars()
                .filter(|letter| !letter.is_whitespace())
                .collect();
            property.set_value(format!("data:{kind};base64,{data}"));
            for name in ["ENCODING", "TYPE", "VALUE"] {
                property.set_parameter(name, None);
            }
        }
        CardVersion::V3 => match data_of(property.value().trim()) {
            Some((kind, data)) => {
                let kind = kind.rsplit('/').next().unwrap_or_default().to_uppercase();
                let data = data.to_owned();
                property.set_value(data);
                property.set_parameter("VALUE", None);
                property.set_parameter("ENCODING", Some("b"));
                property.set_parameter(
                    "TYPE",
                    Some(&kind)
                        .filter(|kind| !kind.is_empty())
                        .map(String::as_str),
                );
            }
            None => property.set_parameter("VALUE", Some("uri")),
        },
    }
}

fn convert_group(property: &mut Property, version: CardVersion) {
    let (from, to) = match version {
        CardVersion::V4 => ([APPLE_KIND, APPLE_MEMBER], ["KIND", "MEMBER"]),
        CardVersion::V3 => (["KIND", "MEMBER"], [APPLE_KIND, APPLE_MEMBER]),
    };
    for (from, to) in from.into_iter().zip(to) {
        if property.is(from) {
            let mut other = Property::raw(to, property.value());
            if to == "MEMBER" && !property.value().contains(':') {
                other = group::member("MEMBER", property.value());
            }
            *property = other;
        }
    }
}
