//! What a card can have more than one of: email addresses, phone numbers, postal addresses, pages.

use std::collections::{HashMap, HashSet};
use std::fmt;

use super::label::{Label, is_label, label_of, label_property};
use super::{CardVersion, Contact};
use crate::content::{Component, Property};
use crate::text;

/// The most of each that are read and set. More stay in the card.
const MOST: usize = 200;

macro_rules! private {
    ($($kind:ident),*) => {$(
        impl fmt::Debug for $kind {
            /// The label only.
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, concat!(stringify!($kind), "({:?})"), self.label)
            }
        }
    )*};
}
private!(Email, Phone, PostalAddress, Page, Chat);

/// An email address.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Email {
    /// The address, as it is written.
    pub address: String,
    /// What it is for.
    pub label: Label,
    /// It is the one to write to.
    pub is_preferred: bool,
}

/// A phone number.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Phone {
    /// The number, as it is written.
    pub number: String,
    /// What it is for.
    pub label: Label,
    /// It is the one to call.
    pub is_preferred: bool,
}

/// A postal address. Parts can have several lines.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub struct PostalAddress {
    pub po_box: String,
    /// Flat, floor.
    pub extended: String,
    pub street: String,
    pub city: String,
    pub region: String,
    pub code: String,
    pub country: String,
    /// What it is for.
    pub label: Label,
}

/// A page on the web.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Page {
    /// Its address, as it is written: not checked, and never opened by itself.
    pub address: String,
    /// What it is.
    pub label: Label,
}

/// Where somebody is reached by chat (`IMPP`, RFC 4770).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Chat {
    /// The name or address there, as it is written, with the scheme it has: `xmpp:sam@example.com`.
    pub address: String,
    /// The service, as Apple and others name it (`X-SERVICE-TYPE`); empty where it is not said.
    pub service: String,
    /// What it is for.
    pub label: Label,
}

/// Something a card has a list of.
trait Entry: PartialEq + Sized {
    const NAME: &'static str;
    /// `None` for an empty one.
    fn read(component: &Component, property: &Property) -> Option<Self>;
    /// Writes all but the label.
    fn write(&self, property: &mut Property, version: CardVersion);
    fn label(&self) -> &Label;
}

fn is_preferred(property: &Property) -> bool {
    property.has("TYPE", "pref")
        || property
            .parameter("PREF")
            .is_some_and(|value| value.trim() == "1")
}

fn set_preferred(property: &mut Property, is_wanted: bool, version: CardVersion) {
    if is_preferred(property) == is_wanted {
        return;
    }
    let types: Vec<String> = property
        .parameter_values("TYPE")
        .filter(|kind| !kind.eq_ignore_ascii_case("pref"))
        .collect();
    let mut types: Vec<&str> = types.iter().map(String::as_str).collect();
    property.set_parameter("PREF", None);
    if is_wanted {
        match version {
            CardVersion::V3 => types.push("pref"),
            CardVersion::V4 => property.set_parameter("PREF", Some("1")),
        }
    }
    property.set_parameter_values("TYPE", &types);
}

/// The text of a value, or what an address of this scheme names.
fn without_scheme(property: &Property, scheme: &str) -> String {
    let text = property.as_text();
    let text = text.trim();
    match text.get(..scheme.len()) {
        Some(start) if start.eq_ignore_ascii_case(scheme) => text[scheme.len()..].to_owned(),
        _ => text.to_owned(),
    }
}

impl Entry for Email {
    const NAME: &'static str = "EMAIL";

    fn read(component: &Component, property: &Property) -> Option<Self> {
        let address = without_scheme(property, "mailto:");
        (!address.is_empty()).then(|| Self {
            address,
            label: label_of(component, property),
            is_preferred: is_preferred(property),
        })
    }

    fn write(&self, property: &mut Property, version: CardVersion) {
        if without_scheme(property, "mailto:") != self.address {
            property.set_value(text::escape(&self.address));
            property.set_parameter("VALUE", None);
        }
        set_preferred(property, self.is_preferred, version);
    }

    fn label(&self) -> &Label {
        &self.label
    }
}

impl Entry for Phone {
    const NAME: &'static str = "TEL";

    fn read(component: &Component, property: &Property) -> Option<Self> {
        let number = without_scheme(property, "tel:");
        (!number.is_empty()).then(|| Self {
            number,
            label: label_of(component, property),
            is_preferred: is_preferred(property),
        })
    }

    fn write(&self, property: &mut Property, version: CardVersion) {
        if without_scheme(property, "tel:") != self.number {
            // As text: a number somebody typed is not always one a `tel:` can hold.
            property.set_value(text::escape(&self.number));
            property.set_parameter("VALUE", None);
        }
        set_preferred(property, self.is_preferred, version);
    }

    fn label(&self) -> &Label {
        &self.label
    }
}

impl PostalAddress {
    fn parts(&self) -> [&String; 7] {
        [
            &self.po_box,
            &self.extended,
            &self.street,
            &self.city,
            &self.region,
            &self.code,
            &self.country,
        ]
    }
}

impl Entry for PostalAddress {
    const NAME: &'static str = "ADR";

    fn read(component: &Component, property: &Property) -> Option<Self> {
        let mut parts = text::split(property.value(), ';').map(|part| {
            let lines: Vec<String> = text::list(part).collect();
            lines.join(", ")
        });
        let mut next = || parts.next().unwrap_or_default();
        let address = Self {
            po_box: next(),
            extended: next(),
            street: next(),
            city: next(),
            region: next(),
            code: next(),
            country: next(),
            label: label_of(component, property),
        };
        let is_empty = address.parts().iter().all(|part| part.is_empty());
        (!is_empty).then_some(address)
    }

    fn write(&self, property: &mut Property, _: CardVersion) {
        let was = Self::read(&Component::new(""), property).unwrap_or_default();
        if was.parts() != self.parts() {
            let parts = self.parts().map(|part| text::escape(part));
            property.set_value(parts.join(";"));
            // The address as it is printed, and where it is: those of the old one.
            for name in ["LABEL", "GEO", "TZ"] {
                property.set_parameter(name, None);
            }
        }
    }

    fn label(&self) -> &Label {
        &self.label
    }
}

impl Entry for Page {
    const NAME: &'static str = "URL";

    fn read(component: &Component, property: &Property) -> Option<Self> {
        // An address, not text: but some escape its commas and colons.
        let address = property.as_text().trim().to_owned();
        (!address.is_empty()).then(|| Self {
            address,
            label: label_of(component, property),
        })
    }

    fn write(&self, property: &mut Property, _: CardVersion) {
        if property.as_text().trim() != self.address {
            property.set_value(&self.address);
        }
    }

    fn label(&self) -> &Label {
        &self.label
    }
}

impl Entry for Chat {
    const NAME: &'static str = "IMPP";

    fn read(component: &Component, property: &Property) -> Option<Self> {
        let address = property.as_text().trim().to_owned();
        (!address.is_empty()).then(|| Self {
            address,
            service: property.parameter("X-SERVICE-TYPE").unwrap_or_default(),
            label: label_of(component, property),
        })
    }

    fn write(&self, property: &mut Property, _: CardVersion) {
        if property.as_text().trim() != self.address {
            property.set_value(&self.address);
        }
        let service = Some(self.service.as_str()).filter(|service| !service.is_empty());
        property.set_parameter("X-SERVICE-TYPE", service);
    }

    fn label(&self) -> &Label {
        &self.label
    }
}

impl Contact {
    fn entries<T: Entry>(&self) -> Vec<T> {
        self.component
            .all(T::NAME)
            .filter_map(|property| T::read(&self.component, property))
            .take(MOST)
            .collect()
    }

    /// Makes the list what is wanted. What is the same stays as it is written; what is left of both is matched in
    /// order, so that a corrected address keeps what stands beside it.
    fn set_entries<T: Entry>(&mut self, wanted: &[T]) {
        let version = self.version();
        // The ones that are read, by where they stand.
        let mut old: Vec<Option<(usize, T)>> = self
            .component
            .properties()
            .iter()
            .enumerate()
            .filter(|(_, property)| property.is(T::NAME))
            .filter_map(|(at, property)| Some(Some((at, T::read(&self.component, property)?))))
            .take(MOST)
            .collect();
        let first = old.iter().flatten().map(|(at, _)| *at).next();
        let read: Vec<usize> = old.iter().flatten().map(|(at, _)| *at).collect();
        let mut from: Vec<Option<(usize, bool)>> = wanted
            .iter()
            .map(|entry| {
                let known = old
                    .iter_mut()
                    .find(|known| known.as_ref().is_some_and(|(_, known)| known == entry))?;
                known.take().map(|(at, _)| (at, true))
            })
            .collect();
        let mut left = old.into_iter().flatten().map(|(at, _)| (at, false));
        for place in from.iter_mut().filter(|place| place.is_none()) {
            *place = left.next();
        }

        let mut groups = Groups::of(self);
        let mut in_group: HashMap<String, usize> = HashMap::new();
        for property in self.component.properties() {
            if let Some(group) = property.group().filter(|_| !describes(property)) {
                *in_group.entry(group.to_lowercase()).or_default() += 1;
            }
        }
        let shared: HashSet<String> = in_group
            .into_iter()
            .filter_map(|(group, count)| (count > 1).then_some(group))
            .collect();
        let mut labels = Vec::new();
        let mut made = Vec::with_capacity(wanted.len());
        for (entry, from) in wanted.iter().zip(from) {
            let known = from.and_then(|(at, is_same)| {
                Some((self.component.properties().get(at)?.clone(), is_same))
            });
            let mut property = match known {
                Some((property, true)) => {
                    made.push(property);
                    continue;
                }
                Some((property, false)) => property,
                None => Property::raw(T::NAME, ""),
            };
            entry.write(&mut property, version);
            if label_of(&self.component, &property) != *entry.label() {
                // The label of a group is that of all in it.
                if property
                    .group()
                    .is_some_and(|group| shared.contains(&group.to_lowercase()))
                {
                    property = property.in_group(None);
                }
                if let Some(group) = property.group() {
                    labels.push((group.to_owned(), None));
                }
                entry.label().write(&mut property);
                if let Label::Custom(words) = entry.label() {
                    if property.group().is_none() {
                        let group = groups.free();
                        property = property.in_group(Some(&group));
                    }
                    if let Some(group) = property.group() {
                        labels.push((group.to_owned(), Some(words.clone())));
                    }
                }
            }
            made.push(property);
        }
        self.place(&read, first, made, labels);
    }

    /// Puts the properties where the first of the old ones stood, and the labels beside them.
    fn place(
        &mut self,
        old: &[usize],
        first: Option<usize>,
        made: Vec<Property>,
        labels: Vec<(String, Option<String>)>,
    ) {
        let is_old: HashSet<usize> = old.iter().copied().collect();
        let kept: HashSet<String> = made
            .iter()
            .filter_map(|property| property.group().map(str::to_lowercase))
            .collect();
        let mut gone: HashSet<String> = old
            .iter()
            .filter_map(|at| self.component.properties()[*at].group())
            .map(str::to_lowercase)
            .filter(|group| !kept.contains(group))
            .collect();
        // Where something else is in the group, a phone number beside the address, all of it stays.
        for (at, property) in self.component.properties().iter().enumerate() {
            if let Some(group) = property.group()
                && !is_old.contains(&at)
                && !describes(property)
            {
                gone.remove(&group.to_lowercase());
            }
        }
        let relabelled: HashSet<String> = labels
            .iter()
            .map(|(group, _)| group.to_lowercase())
            .collect();
        let first = first.unwrap_or(self.component.properties().len());
        let mut before = 0;
        let mut at = 0;
        self.component.properties_mut().retain(|property| {
            let here = at;
            at += 1;
            let group = property.group().map(str::to_lowercase);
            let is_in = |groups: &HashSet<String>| {
                group.as_ref().is_some_and(|group| groups.contains(group))
            };
            // What described something that is gone goes with it.
            let is_gone = is_old.contains(&here)
                || is_in(&gone)
                || (is_label(property) && is_in(&relabelled));
            before += usize::from(!is_gone && here < first);
            !is_gone
        });
        let labels = labels
            .into_iter()
            .filter_map(|(group, words)| Some(label_property(&group, &words?)));
        let mut added = made;
        added.extend(labels);
        self.component
            .properties_mut()
            .splice(before..before, added);
    }

    /// Their email addresses.
    #[must_use]
    pub fn emails(&self) -> Vec<Email> {
        self.entries()
    }

    /// Sets their email addresses.
    pub fn set_emails(&mut self, emails: &[Email]) {
        self.set_entries(emails);
    }

    /// Their phone numbers.
    #[must_use]
    pub fn phones(&self) -> Vec<Phone> {
        self.entries()
    }

    /// Sets their phone numbers.
    pub fn set_phones(&mut self, phones: &[Phone]) {
        self.set_entries(phones);
    }

    /// Their postal addresses.
    #[must_use]
    pub fn addresses(&self) -> Vec<PostalAddress> {
        self.entries()
    }

    /// Sets their postal addresses.
    pub fn set_addresses(&mut self, addresses: &[PostalAddress]) {
        self.set_entries(addresses);
    }

    /// Where they are reached by chat.
    #[must_use]
    pub fn chats(&self) -> Vec<Chat> {
        self.entries()
    }

    /// Sets where they are reached by chat.
    pub fn set_chats(&mut self, chats: &[Chat]) {
        self.set_entries(chats);
    }

    /// Their pages on the web.
    #[must_use]
    pub fn pages(&self) -> Vec<Page> {
        self.entries()
    }

    /// Sets their pages on the web.
    pub fn set_pages(&mut self, pages: &[Page]) {
        self.set_entries(pages);
    }
}

impl Contact {
    /// Says what `from` says in the properties of these names, and nothing else of it. What only describes one of them (its label) goes
    /// with it.
    pub fn take_over(&mut self, names: &[&str], from: &Self) {
        let is_named = |property: &Property| names.iter().any(|name| property.is(name));
        let goes = |card: &Self| -> Vec<Property> {
            let all = card.component.properties();
            let groups: HashSet<String> = all
                .iter()
                .filter(|property| is_named(property))
                .filter_map(|property| property.group().map(str::to_lowercase))
                .collect();
            let is_label = |property: &Property| {
                let group = property.group().map(str::to_lowercase);
                describes(property) && group.is_some_and(|group| groups.contains(&group))
            };
            let all = all.iter().filter(|one| is_named(one) || is_label(one));
            all.cloned().collect()
        };
        let old = goes(self);
        let new = goes(from);
        let all = self.component.properties_mut();
        let place = all.iter().position(|one| old.contains(one));
        all.retain(|one| !old.contains(one));
        let place = place.unwrap_or(all.len());
        all.splice(place..place, new);
    }
}

/// Whether a property in a group only says something about another one in it (`X-ABLabel`, `X-ABADR`).
fn describes(property: &Property) -> bool {
    property
        .name()
        .get(..2)
        .is_some_and(|start| start.eq_ignore_ascii_case("X-"))
}

/// The groups of a card, to find ones nothing is in yet.
pub(super) struct Groups {
    taken: HashSet<String>,
    next: usize,
}

impl Groups {
    pub(super) fn of(card: &Contact) -> Self {
        Self {
            taken: card
                .component
                .properties()
                .iter()
                .filter_map(|property| property.group().map(str::to_lowercase))
                .collect(),
            next: 1,
        }
    }

    pub(super) fn free(&mut self) -> String {
        loop {
            let name = format!("item{}", self.next);
            self.next += 1;
            if self.taken.insert(name.clone()) {
                return name;
            }
        }
    }
}
