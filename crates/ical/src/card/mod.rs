//! A contact or a group as a card (vCard: RFC 2426 for 3.0, RFC 6350 for 4.0): everything in it read, and changed
//! without touching the rest.
//!
//! [`Contact`] keeps the card it was read from, as [`Event`](crate::Event) does. A list, such as the email addresses,
//! is set as a whole; what is in both the old and the new list stays exactly as it was written, with everything
//! other programs put beside it.
//!
//! Which version is written is the one that was read: Apple's and Google's servers take only 3.0. Cards in 2.1,
//! which Outlook and older phones export, are read and become 3.0.
//!
//! **Pictures are not looked at.** They stay where they are; [`Contact::picture`] says that there is one.

mod date;
mod group;
mod label;
mod list;
mod old;
mod version;

use jiff::Timestamp;

use crate::content::{Component, Document, Property};
use crate::error::ReadError;
use crate::event::{categories, decode_base64, set_categories};
use crate::text;
use crate::time::CalendarTime;

pub use date::{CardDate, PartialDate};
pub use group::Member;
pub use label::Label;
pub use list::{Chat, Email, Page, Phone, PostalAddress};
pub use version::CardVersion;

/// A name in its parts, as far as they are known. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub struct Name {
    pub given: String,
    /// Further given names.
    pub middle: String,
    pub family: String,
    /// Before the name: "Dr."
    pub prefix: String,
    /// After it: "Jr."
    pub suffix: String,
}

impl std::fmt::Debug for Name {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Name")
    }
}

impl Name {
    /// The parts in the order they are said in.
    #[must_use]
    pub fn full(&self) -> String {
        let parts = [
            &self.prefix,
            &self.given,
            &self.middle,
            &self.family,
            &self.suffix,
        ];
        let parts: Vec<&str> = parts
            .into_iter()
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(" ")
    }
}

/// A picture in a card, unread.
#[derive(Clone, Copy)]
pub struct Picture<'a>(&'a Property);

impl std::fmt::Debug for Picture<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Picture(is_link: {})", self.link().is_some())
    }
}

impl<'a> Picture<'a> {
    /// Where it is, when it is not in the card. Asking for it tells whoever keeps it that it is looked at.
    #[must_use]
    pub fn link(&self) -> Option<&'a str> {
        let value = self.0.value().trim();
        (!self.is_inside() && data_of(value).is_none()).then_some(value)
    }

    fn is_inside(self) -> bool {
        self.0.has("ENCODING", "B") || self.0.has("ENCODING", "BASE64")
    }

    /// Its bytes, when they are in the card. What they are and how large the picture is has to be checked before it
    /// is shown.
    #[must_use]
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let value = self.0.value().trim();
        match data_of(value) {
            Some((_, data)) => decode_base64(data),
            None if self.is_inside() => decode_base64(value),
            None => None,
        }
    }
}

/// The type and the base64 of a `data:` address.
fn data_of(value: &str) -> Option<(&str, &str)> {
    let start = value.get(..5)?;
    if !start.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (head, data) = value[5..].split_once(',')?;
    Some((head.strip_suffix(";base64")?, data))
}

/// A contact, or a group of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contact {
    component: Component,
    is_cut: bool,
}

impl Contact {
    /// An empty card. `uid` has to be unlike any other (a random UUID).
    #[must_use]
    pub fn new(uid: &str, version: CardVersion) -> Self {
        let mut component = Component::new("VCARD");
        component.push(Property::raw("VERSION", version.name()));
        component.push(Property::raw("PRODID", crate::calendar::PRODUCT));
        component.push(match version {
            CardVersion::V3 => Property::raw("UID", uid),
            CardVersion::V4 => Property::raw("UID", format!("urn:uuid:{uid}")),
        });
        // Both have to be there (RFC 2426 3.1.1, 3.1.2).
        component.push(Property::raw("N", ";;;;"));
        component.push(Property::raw("FN", ""));
        Self {
            component,
            is_cut: false,
        }
    }

    /// Reads the cards of a file.
    ///
    /// # Errors
    /// When it is too large, or there is no card in it.
    pub fn read_all(bytes: &[u8]) -> Result<Vec<Self>, ReadError> {
        let document = Document::read(bytes)?;
        // Only what was open to the end is cut, and that is the last.
        let is_cut = document.is_cut
            && document
                .components
                .last()
                .is_some_and(|component| component.is("VCARD"));
        let mut cards: Vec<Self> = document
            .components
            .into_iter()
            .filter(|component| component.is("VCARD"))
            .map(|component| Self {
                component: old::modern(component),
                is_cut: false,
            })
            .collect();
        if cards.is_empty() {
            return Err(ReadError::NoCard);
        }
        if let Some(last) = cards.last_mut() {
            last.is_cut = is_cut;
        }
        Ok(cards)
    }

    /// Whether the file ended in the middle of it: something is missing, and written back it would be missing there too.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.is_cut
    }

    /// Writes it as a file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut card = self.clone();
        if card.component.text("FN").is_none() {
            // It must not be empty; what it is shown as is what others would write.
            let name = card.display_name();
            card.component.set(Property::text("FN", &name));
        }
        card.component.to_text()
    }

    /// The card itself, with all that is not read here.
    #[must_use]
    pub const fn component(&self) -> &Component {
        &self.component
    }

    /// The version it is written in.
    #[must_use]
    pub fn version(&self) -> CardVersion {
        CardVersion::of(&self.component)
    }

    /// The name it has at its server and in groups, without `urn:uuid:`; empty for none.
    #[must_use]
    pub fn uid(&self) -> String {
        let uid = self.component.text("UID").unwrap_or_default();
        group::without_urn(uid.trim()).to_owned()
    }

    /// When it last changed.
    #[must_use]
    pub fn modified(&self) -> Option<Timestamp> {
        let value = self.component.value("REV")?;
        let time = CalendarTime::parse(value, None)?;
        jiff::tz::Offset::UTC.to_timestamp(time.clock()).ok()
    }

    /// Writes down that it was changed.
    pub fn touch(&mut self, now: Timestamp) {
        let value = match self.version() {
            CardVersion::V3 => {
                let at = CalendarTime::from_moment(now).clock();
                format!("{}T{}Z", at.date(), at.time())
            }
            CardVersion::V4 => CalendarTime::from_moment(now).value(),
        };
        self.component.set(Property::raw("REV", value));
    }

    /// The name as it is to be shown (`FN`); empty where the card has none.
    #[must_use]
    pub fn full_name(&self) -> String {
        self.component
            .text("FN")
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    /// The name in its parts.
    #[must_use]
    pub fn name(&self) -> Name {
        let Some(property) = self.component.property("N") else {
            return Name::default();
        };
        let mut parts = text::split(property.value(), ';').map(|part| {
            // Several names in one part.
            let names: Vec<String> = text::list(part).collect();
            names.join(" ")
        });
        let mut next = || parts.next().unwrap_or_default();
        Name {
            family: next(),
            given: next(),
            middle: next(),
            prefix: next(),
            suffix: next(),
        }
    }

    /// What it is shown as: its name, or what there is instead of one.
    #[must_use]
    pub fn display_name(&self) -> String {
        let own = [
            self.full_name(),
            self.name().full(),
            self.nickname(),
            self.company().0,
        ];
        let own = own.into_iter().find(|name| !name.trim().is_empty());
        own.or_else(|| self.emails().into_iter().next().map(|email| email.address))
            .or_else(|| self.phones().into_iter().next().map(|phone| phone.number))
            .unwrap_or_default()
    }

    /// Names it. The name that is shown is written as the parts say it.
    pub fn set_name(&mut self, name: &Name) {
        if self.name() != *name {
            let parts = [
                &name.family,
                &name.given,
                &name.middle,
                &name.prefix,
                &name.suffix,
            ];
            let parts: Vec<String> = parts.iter().map(|part| text::escape(part)).collect();
            // How the old one is sorted does not hold for the new one.
            self.component.set(Property::raw("N", parts.join(";")));
            self.component.remove("SORT-STRING");
            self.component.set(Property::text("FN", &name.full()));
        }
    }

    /// Sets the name that is shown alone: that of a group, or of a company.
    pub fn set_full_name(&mut self, name: &str) {
        if self.full_name() != name {
            self.component.set(Property::text("FN", name));
        }
    }

    /// What friends call them; the first where there are more.
    #[must_use]
    pub fn nickname(&self) -> String {
        self.component
            .property("NICKNAME")
            .and_then(|property| text::list(property.value()).next())
            .unwrap_or_default()
    }

    /// The company, and the department in it.
    #[must_use]
    pub fn company(&self) -> (String, String) {
        let Some(property) = self.component.property("ORG") else {
            return Default::default();
        };
        let mut parts = text::split(property.value(), ';').map(|part| text::unescape(part.trim()));
        let company = parts.next().unwrap_or_default();
        let departments: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
        (company, departments.join(", "))
    }

    /// Says for whom they work.
    pub fn set_company(&mut self, company: &str, department: &str) {
        if self.company() == (company.to_owned(), department.to_owned()) {
            return;
        }
        if company.is_empty() && department.is_empty() {
            self.component.remove("ORG");
            return;
        }
        let mut value = text::escape(company);
        if !department.is_empty() {
            value.push(';');
            value.push_str(&text::escape(department));
        }
        self.component.set(Property::raw("ORG", value));
    }

    /// What they are there.
    #[must_use]
    pub fn title(&self) -> String {
        self.single("TITLE")
    }

    /// Says what they are there.
    pub fn set_title(&mut self, title: &str) {
        self.set_single("TITLE", title);
    }

    /// Sets the nickname.
    pub fn set_nickname(&mut self, name: &str) {
        if self.nickname() != name {
            self.set_single("NICKNAME", name);
        }
    }

    /// What is written about them.
    #[must_use]
    pub fn note(&self) -> String {
        self.single("NOTE")
    }

    /// Writes about them.
    pub fn set_note(&mut self, note: &str) {
        self.set_single("NOTE", note);
    }

    fn single(&self, name: &str) -> String {
        self.component.text(name).unwrap_or_default()
    }

    fn set_single(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            self.component.remove(name);
        } else if self.single(name) != text {
            self.component.set(Property::text(name, text));
        }
    }

    /// The names of the groups it is in, where a server keeps them so.
    #[must_use]
    pub fn categories(&self) -> Vec<String> {
        categories(&self.component)
    }

    /// Puts it into these groups.
    pub fn set_categories(&mut self, names: &[&str]) {
        set_categories(&mut self.component, names);
    }

    /// Its picture, if there is one.
    #[must_use]
    pub fn picture(&self) -> Option<Picture<'_>> {
        self.component
            .property("PHOTO")
            .filter(|property| !property.value().trim().is_empty())
            .map(Picture)
    }
}
