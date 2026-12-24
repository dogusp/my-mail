//! What a card can say several times: names, nicknames, companies, titles, notes (RFC 6350 6.2 to 6.7). The first that says
//! something is shown and changed; the others stay as they are written.

use super::Contact;
use crate::content::Property;
use crate::text;

/// The most of the others that are read. More stay in the card.
const MOST: usize = 50;

/// A company, and the department in it.
fn company(property: &Property) -> (String, String) {
    let mut parts = text::split(property.value(), ';').map(|part| text::unescape(part.trim()));
    let company = parts.next().unwrap_or_default();
    let departments: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
    (company, departments.join(", "))
}

fn is_said(property: &Property) -> bool {
    !property.as_text().trim().is_empty()
}

fn has_company(property: &Property) -> bool {
    let (company, department) = company(property);
    !(company.is_empty() && department.is_empty())
}

/// Gives a property another value. What was said about the old one beside it does not hold any more.
fn write(property: &mut Property, value: impl AsRef<str>) {
    property.set_value(value);
    for name in ["SORT-AS", "LANGUAGE", "VALUE"] {
        property.set_parameter(name, None);
    }
}

impl Contact {
    /// The first text of this name that is not empty.
    pub(super) fn shown(&self, name: &str) -> String {
        let mut all = self.component.all(name);
        all.find(|property| is_said(property))
            .map(Property::as_text)
            .unwrap_or_default()
    }

    /// The first of this name that says something, as it is written.
    fn value_shown(&self, name: &str, is_said: fn(&Property) -> bool) -> String {
        let mut all = self.component.all(name);
        let shown = all.find(|property| is_said(property));
        shown.map(Property::value).unwrap_or_default().to_owned()
    }

    fn others(&self, name: &str) -> Vec<String> {
        let all = self.component.all(name).filter(|one| is_said(one));
        all.skip(1).take(MOST).map(Property::as_text).collect()
    }

    /// Changes the first of this name that says something, by `value`, or takes it out when that is `None`.
    fn write_shown(
        &mut self,
        name: &str,
        is_said: fn(&Property) -> bool,
        value: Option<impl AsRef<str>>,
    ) {
        let all = self.component.properties_mut();
        let shown = all.iter().position(|one| one.is(name) && is_said(one));
        // An empty one is filled.
        let place = shown.or_else(|| all.iter().position(|one| one.is(name)));
        match (place, value) {
            (Some(at), Some(value)) => {
                if let Some(property) = all.get_mut(at) {
                    write(property, value);
                }
            }
            (Some(at), None) => drop(all.remove(at)),
            (None, Some(value)) => all.push(Property::raw(name, value)),
            (None, None) => {}
        }
    }

    pub(super) fn set_shown(&mut self, name: &str, wanted: &str) {
        if self.shown(name) != wanted {
            let value = (!wanted.is_empty()).then(|| text::escape(wanted));
            self.write_shown(name, is_said, value);
        }
    }

    /// A card has at least one, be it empty.
    pub(super) fn write_full_name(&mut self, name: &str) {
        let is_needed = !name.is_empty() || self.others("FN").is_empty();
        self.write_shown("FN", is_said, is_needed.then(|| text::escape(name)));
    }

    /// Writes the parts of the name that are different.
    pub(super) fn write_name(&mut self, name: &super::Name) {
        let before = self.name();
        let was = self.component.property("N").map(Property::value);
        let mut parts: Vec<String> = text::split(was.unwrap_or_default(), ';')
            .map(str::to_owned)
            .collect();
        parts.resize(parts.len().max(5), String::new());
        let now = [
            (&before.family, &name.family),
            (&before.given, &name.given),
            (&before.middle, &name.middle),
            (&before.prefix, &name.prefix),
            (&before.suffix, &name.suffix),
        ];
        for (part, (before, now)) in parts.iter_mut().zip(now) {
            if before != now {
                *part = text::escape(now);
            }
        }
        self.write_shown("N", |_| true, Some(parts.join(";")));
    }

    pub(super) fn nicknames(&self) -> impl Iterator<Item = String> {
        let all = self.component.all("NICKNAME");
        all.flat_map(|property| text::list(property.value()))
    }

    /// Changes the first nickname; the others can stand in the same property.
    pub(super) fn write_nickname(&mut self, name: &str) {
        let is_said = |property: &Property| text::list(property.value()).next().is_some();
        let was = self.value_shown("NICKNAME", is_said);
        let names = text::split(&was, ',').map(str::trim);
        let names = names.filter(|name| !name.is_empty()).skip(1);
        let first = Some(text::escape(name)).filter(|name| !name.is_empty());
        let names: Vec<String> = first.into_iter().chain(names.map(str::to_owned)).collect();
        let value = (!names.is_empty()).then(|| names.join(","));
        self.write_shown("NICKNAME", is_said, value);
    }

    pub(super) fn companies(&self) -> impl Iterator<Item = (String, String)> {
        let all = self.component.all("ORG").filter(|one| has_company(one));
        all.map(company)
    }

    pub(super) fn write_company(&mut self, wanted: &str, department: &str) {
        if wanted.is_empty() && department.is_empty() {
            self.write_shown("ORG", has_company, None::<&str>);
            return;
        }
        let was = self.value_shown("ORG", has_company);
        let mut value = text::escape(wanted);
        if self.company().1 == department {
            // Several units, one in the other, stay so.
            let units = text::split(&was, ';').skip(1);
            for unit in units {
                value.push(';');
                value.push_str(unit);
            }
        } else if !department.is_empty() {
            value.push(';');
            value.push_str(&text::escape(department));
        }
        self.write_shown("ORG", has_company, Some(value));
    }

    /// Names it is shown with beside [`Contact::full_name`].
    #[must_use]
    pub fn other_full_names(&self) -> Vec<String> {
        self.others("FN")
    }

    /// Nicknames beside [`Contact::nickname`].
    #[must_use]
    pub fn other_nicknames(&self) -> Vec<String> {
        self.nicknames().skip(1).take(MOST).collect()
    }

    /// Companies with their departments beside [`Contact::company`].
    #[must_use]
    pub fn other_companies(&self) -> Vec<(String, String)> {
        self.companies().skip(1).take(MOST).collect()
    }

    /// What they are elsewhere, beside [`Contact::title`].
    #[must_use]
    pub fn other_titles(&self) -> Vec<String> {
        self.others("TITLE")
    }

    /// Notes beside [`Contact::note`].
    #[must_use]
    pub fn other_notes(&self) -> Vec<String> {
        self.others("NOTE")
    }
}
