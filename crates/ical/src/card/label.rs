//! What an address or a number is for: "Work", "Mobile", or whatever somebody typed.
//!
//! The standard has a few words for it (`TYPE=work`). Everything else is Apple's way, which Google and others took over:
//! the property is put in a group of its own, and a second property in that group has the words
//! (`item1.TEL:…`, `item1.X-ABLabel:Boat`). Apple's own words stand in marks (`_$!<Home>!$_`), so that they can be
//! shown in any language.

use super::Contact;
use crate::content::{Component, Property};

const APPLE_LABEL: &str = "X-ABLABEL";

/// What an address or a number is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Label {
    Home,
    Work,
    Mobile,
    Main,
    HomeFax,
    WorkFax,
    OtherFax,
    Pager,
    /// It does not say.
    #[default]
    Other,
    /// What somebody typed. Not cleaned for showing.
    Custom(String),
}

/// The words of the standard that are labels. Others stay as they are: `voice`, `internet`, `pref`.
const TYPES: [&str; 7] = ["home", "work", "cell", "main", "fax", "pager", "other"];

impl Label {
    const APPLE: [(Self, &str); 9] = [
        (Self::Home, "Home"),
        (Self::Work, "Work"),
        (Self::Mobile, "Mobile"),
        (Self::Main, "Main"),
        (Self::HomeFax, "HomeFAX"),
        (Self::WorkFax, "WorkFAX"),
        (Self::OtherFax, "OtherFAX"),
        (Self::Pager, "Pager"),
        (Self::Other, "Other"),
    ];

    fn from_text(text: &str) -> Self {
        let Some(word) = text
            .strip_prefix("_$!<")
            .and_then(|text| text.strip_suffix(">!$_"))
        else {
            return Self::Custom(text.to_owned());
        };
        Self::APPLE
            .iter()
            .find_map(|(label, name)| name.eq_ignore_ascii_case(word).then(|| label.clone()))
            // "School", "HomePage": Apple's words that are not here.
            .unwrap_or_else(|| Self::Custom(word.to_owned()))
    }

    fn from_types(property: &Property) -> Self {
        let has = |kind: &str| property.has("TYPE", kind);
        match (has("home"), has("work"), has("fax")) {
            (_, true, true) => Self::WorkFax,
            (true, _, true) => Self::HomeFax,
            (_, _, true) => Self::OtherFax,
            _ if has("cell") || has("iphone") => Self::Mobile,
            _ if has("pager") => Self::Pager,
            _ if has("main") => Self::Main,
            (_, true, _) => Self::Work,
            (true, _, _) => Self::Home,
            _ => Self::Other,
        }
    }

    const fn types(&self) -> &'static [&'static str] {
        match self {
            Self::Home => &["home"],
            Self::Work => &["work"],
            Self::Mobile => &["cell"],
            Self::Main => &["main"],
            Self::HomeFax => &["home", "fax"],
            Self::WorkFax => &["work", "fax"],
            Self::OtherFax => &["fax"],
            Self::Pager => &["pager"],
            Self::Other | Self::Custom(_) => &[],
        }
    }

    /// Writes it into a property that was just made or had another one.
    pub(super) fn write(&self, property: &mut Property) {
        let mut types: Vec<String> = property
            .parameter_values("TYPE")
            .filter(|kind| {
                !TYPES.iter().any(|known| known.eq_ignore_ascii_case(kind))
                    && !kind.eq_ignore_ascii_case("iphone")
            })
            .collect();
        types.extend(self.types().iter().map(|kind| (*kind).to_owned()));
        let types: Vec<&str> = types.iter().map(String::as_str).collect();
        property.set_parameter_values("TYPE", &types);
    }
}

/// The words beside a property in its group.
pub(super) fn label_text(component: &Component, property: &Property) -> Option<String> {
    let group = property.group()?;
    component
        .all(APPLE_LABEL)
        .find(|label| {
            label
                .group()
                .is_some_and(|other| other.eq_ignore_ascii_case(group))
        })
        .map(Property::as_text)
        .filter(|text| !text.trim().is_empty())
}

pub(super) fn label_of(component: &Component, property: &Property) -> Label {
    label_text(component, property).map_or_else(
        || Label::from_types(property),
        |text| Label::from_text(text.trim()),
    )
}

/// The property with the words, for a group.
pub(super) fn label_property(group: &str, words: &str) -> Property {
    Property::text("X-ABLabel", words).in_group(Some(group))
}

pub(super) fn is_label(property: &Property) -> bool {
    property.is(APPLE_LABEL)
}

impl Contact {
    pub(super) fn label_text(&self, property: &Property) -> Option<String> {
        label_text(&self.component, property)
    }
}
