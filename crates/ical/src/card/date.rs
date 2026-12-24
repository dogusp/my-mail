//! Birthdays and other days, which often have no year.

use jiff::civil::Date;

use super::label::label_property;
use super::list::Groups;
use super::{CardVersion, Contact};
use crate::content::Property;
use crate::text;

/// The year Apple writes for "no year", with a parameter beside it that says so.
const NO_YEAR: &str = "X-APPLE-OMIT-YEAR";
/// The label of an anniversary among Apple's dates.
const ANNIVERSARY: &str = "_$!<Anniversary>!$_";

/// A day as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartialDate {
    year: Option<i16>,
    month: Option<i8>,
    day: Option<i8>,
}

impl PartialDate {
    /// A day in a year.
    #[must_use]
    pub fn full(date: Date) -> Self {
        Self {
            year: Some(date.year()),
            month: Some(date.month()),
            day: Some(date.day()),
        }
    }

    /// A day in every year. `None` for one that is in none, such as the 31st of April.
    #[must_use]
    pub fn yearly(month: i8, day: i8) -> Option<Self> {
        Self::new(None, Some(month), Some(day))
    }

    fn new(year: Option<i16>, month: Option<i8>, day: Option<i8>) -> Option<Self> {
        // 2000 had a 29th of February.
        Date::new(year.unwrap_or(2000), month.unwrap_or(1), day.unwrap_or(1)).ok()?;
        (year.is_some() || month.is_some() || day.is_some()).then_some(Self { year, month, day })
    }

    /// The year, when it is known.
    #[must_use]
    pub const fn year(self) -> Option<i16> {
        self.year
    }

    /// The month and the day, when both are known.
    #[must_use]
    pub const fn month_day(self) -> Option<(i8, i8)> {
        match (self.month, self.day) {
            (Some(month), Some(day)) => Some((month, day)),
            _ => None,
        }
    }

    /// Reads `19851215`, `1985-12-15`, `--1215`, `--12-15`, `1985-12`, `1985`, `---15` and `--12`, with a time after
    /// it or without one.
    fn parse(value: &str) -> Option<Self> {
        let value = value.trim().split(['T', 't']).next()?;
        let is_digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        let two = |text: &str| {
            let is_two = text.len() == 2 && is_digits(text);
            is_two.then(|| text.parse::<i8>().ok()).flatten()
        };
        if let Some(day) = value.strip_prefix("---") {
            return Self::new(None, None, Some(two(day)?));
        }
        if let Some(rest) = value.strip_prefix("--") {
            let month = two(rest.get(..2)?)?;
            let day = rest[2..].trim_start_matches('-');
            let day = if day.is_empty() {
                None
            } else {
                Some(two(day)?)
            };
            return Self::new(None, Some(month), day);
        }
        let year = value
            .get(..4)
            .filter(|year| is_digits(year))?
            .parse()
            .ok()?;
        let rest = &value[4..];
        let (month, day) = match rest.strip_prefix('-') {
            Some(rest) => match rest.split_once('-') {
                Some((month, day)) => (Some(two(month)?), Some(two(day)?)),
                None => (Some(two(rest)?), None),
            },
            None if rest.is_empty() => (None, None),
            None => (Some(two(rest.get(..2)?)?), Some(two(&rest[2..])?)),
        };
        Self::new(Some(year), month, day)
    }

    fn write(self, version: CardVersion) -> String {
        let two = |part: Option<i8>| part.map(|part| format!("{part:02}")).unwrap_or_default();
        let (month, day) = (two(self.month), two(self.day));
        let year = self.year.map(|year| format!("{year:04}"));
        match (version, year) {
            (CardVersion::V4, Some(year)) if self.day.is_some() => format!("{year}{month}{day}"),
            (_, Some(year)) => {
                let parts = [year, month, day];
                let parts: Vec<String> =
                    parts.into_iter().filter(|part| !part.is_empty()).collect();
                parts.join("-")
            }
            (_, None) if self.month.is_none() => format!("---{day}"),
            (_, None) => format!("--{month}{day}"),
        }
    }
}

/// What a card says about a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardDate {
    /// A day.
    Day(PartialDate),
    /// Words: "around 1800".
    Words(String),
}

/// Reads a property with a day.
pub(super) fn read_date(property: &Property) -> CardDate {
    let words = || CardDate::Words(text::unescape(property.value()));
    if property.has("VALUE", "TEXT") {
        return words();
    }
    let Some(mut day) = PartialDate::parse(property.value()) else {
        return words();
    };
    let omitted = property
        .parameter(NO_YEAR)
        .and_then(|year| year.trim().parse().ok());
    if omitted.is_some() && day.year == omitted {
        day.year = None;
    }
    CardDate::Day(day)
}

/// Writes a day into a property, in the way of a version.
pub(super) fn write_date(property: &mut Property, date: &CardDate, version: CardVersion) {
    property.set_parameter(NO_YEAR, None);
    property.set_parameter("VALUE", None);
    match date {
        CardDate::Words(words) => {
            property.set_value(text::escape(words));
            property.set_parameter("VALUE", Some("text"));
        }
        // 3.0 has no way to leave out the year; this is Apple's, and others follow it.
        CardDate::Day(day)
            if version == CardVersion::V3 && day.year.is_none() && day.month_day().is_some() =>
        {
            let day = PartialDate {
                year: Some(1604),
                ..*day
            };
            property.set_value(day.write(version));
            property.set_parameter(NO_YEAR, Some("1604"));
        }
        CardDate::Day(day) => property.set_value(day.write(version)),
    }
}

impl Contact {
    /// Their birthday.
    #[must_use]
    pub fn birthday(&self) -> Option<CardDate> {
        self.date_of("BDAY")
    }

    /// Sets their birthday.
    pub fn set_birthday(&mut self, date: Option<&CardDate>) {
        self.set_date("BDAY", date);
    }

    /// Their anniversary: `ANNIVERSARY`, or as Apple and others write it in 3.0.
    #[must_use]
    pub fn anniversary(&self) -> Option<CardDate> {
        self.date_of("ANNIVERSARY")
            .or_else(|| self.date_of("X-ANNIVERSARY"))
            .or_else(|| {
                let property = self
                    .component
                    .all("X-ABDATE")
                    .find(|property| self.label_text(property).as_deref() == Some(ANNIVERSARY))?;
                Some(read_date(property))
            })
    }

    /// Sets their anniversary: in 3.0 as Apple writes it, since that version has no word for it.
    pub fn set_anniversary(&mut self, date: Option<&CardDate>) {
        if self.anniversary().as_ref() == date {
            return;
        }
        let of_apple = |card: &Self, property: &Property| {
            property.is("X-ABDATE") && card.label_text(property).as_deref() == Some(ANNIVERSARY)
        };
        let group = self
            .component
            .all("X-ABDATE")
            .find(|property| of_apple(self, property))
            .and_then(Property::group)
            .map(str::to_owned);
        self.component.remove("ANNIVERSARY");
        self.component.remove("X-ANNIVERSARY");
        if let Some(group) = &group {
            self.component
                .properties_mut()
                .retain(|property| property.group() != Some(group));
        }
        let Some(date) = date else {
            return;
        };
        let version = self.version();
        let name = match version {
            CardVersion::V3 => "X-ABDATE",
            CardVersion::V4 => "ANNIVERSARY",
        };
        let mut property = Property::raw(name, "");
        write_date(&mut property, date, version);
        if version == CardVersion::V3 {
            let group = group.unwrap_or_else(|| Groups::of(self).free());
            self.component.push(property.in_group(Some(&group)));
            self.component.push(label_property(&group, ANNIVERSARY));
        } else {
            self.component.push(property);
        }
    }

    fn date_of(&self, name: &str) -> Option<CardDate> {
        let property = self.component.property(name)?;
        (!property.value().trim().is_empty()).then(|| read_date(property))
    }

    fn set_date(&mut self, name: &str, date: Option<&CardDate>) {
        if self.date_of(name).as_ref() == date {
            return;
        }
        match date {
            None => {
                let all = self.component.properties_mut();
                if let Some(at) = all.iter().position(|one| one.is(name)) {
                    all.remove(at);
                }
            }
            Some(date) => {
                let version = self.version();
                let all = self.component.properties_mut();
                // The same day in another calendar or script (`ALTID`) stays.
                if let Some(property) = all.iter_mut().find(|one| one.is(name)) {
                    write_date(property, date, version);
                } else {
                    let mut property = Property::raw(name, "");
                    write_date(&mut property, date, version);
                    all.push(property);
                }
            }
        }
    }
}
