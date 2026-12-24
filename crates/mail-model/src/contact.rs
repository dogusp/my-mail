//! The words contacts are spoken of in, whoever keeps them: what Microsoft, Google and `CardDAV` servers agree on.

use serde::{Deserialize, Serialize};

use crate::Day;

/// What an address or a number of a contact is for.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactLabel {
    /// At home.
    Home,
    /// At work.
    Work,
    /// A mobile phone.
    Mobile,
    /// The main number.
    Main,
    /// A fax at home.
    HomeFax,
    /// A fax at work.
    WorkFax,
    /// Another fax.
    OtherFax,
    /// A pager.
    Pager,
    /// Nobody said.
    Other,
    /// In somebody's own words.
    Custom(String),
}

impl std::fmt::Debug for ContactLabel {
    /// Without words somebody typed.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Home => "Home",
            Self::Work => "Work",
            Self::Mobile => "Mobile",
            Self::Main => "Main",
            Self::HomeFax => "HomeFax",
            Self::WorkFax => "WorkFax",
            Self::OtherFax => "OtherFax",
            Self::Pager => "Pager",
            Self::Other => "Other",
            Self::Custom(_) => "Custom(<redacted>)",
        })
    }
}

/// A birthday, whose year is often not known. `Debug` shows nothing of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Birthday {
    year: Option<u16>,
    month: u8,
    day: u8,
}

impl Birthday {
    /// The day, in `year` if it is known. `None` for a day that is not in the calendar; the 29th of February is one
    /// without a year.
    #[must_use]
    pub fn new(year: Option<u16>, month: u8, day: u8) -> Option<Self> {
        // 2000 had a 29th of February.
        Day::new(year.unwrap_or(2000), month, day)?;
        Some(Self { year, month, day })
    }

    /// The year, if it is known.
    #[must_use]
    pub const fn year(self) -> Option<u16> {
        self.year
    }

    /// The month, 1 to 12.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// The day of the month.
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }
}

impl std::fmt::Debug for Birthday {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Birthday(<redacted>)")
    }
}

/// What a group of contacts is at a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContactGroups {
    /// There are none.
    None,
    /// A name on each contact: it is there as long as somebody is in it, and renaming it changes every contact.
    Names,
    /// Something of its own, which can be empty and be renamed.
    Items,
    /// Either, by which program made it: servers of one's own hold both, and most programs show only one of them. A new one is
    /// best made like those that are there.
    Either,
}

/// How much of a kind a contact holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContactLimits {
    /// Email addresses.
    pub emails: usize,
    /// Addresses for chat.
    pub chats: usize,
    /// Phone numbers at work.
    pub work_phones: usize,
    /// Phone numbers at home.
    pub home_phones: usize,
    /// Mobile phones. Numbers for anything else are not kept.
    pub mobile_phones: usize,
    /// Postal addresses for each of [`ContactLabel::Work`], [`ContactLabel::Home`] and [`ContactLabel::Other`].
    pub addresses: usize,
    /// Web pages.
    pub pages: usize,
}

/// What the contacts of an account can do. What a server cannot keep is said before saving, never dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own, answered yes or no"
)]
pub struct ContactAbilities {
    /// What groups are.
    pub groups: ContactGroups,
    /// Favourites are kept at the server. Without it they stay on this computer.
    pub favourites: bool,
    /// The organisation's directory can be searched.
    pub directory: bool,
    /// An email address says what it is for.
    pub kinds_of_email: bool,
    /// A birthday can lack its year.
    pub birthday_without_year: bool,
    /// How much of a kind a contact holds; `None` when it is any number.
    pub limits: Option<ContactLimits>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_birthday_is_a_day_that_is_there() {
        let leap = Birthday::new(None, 2, 29).unwrap();
        assert_eq!((leap.year(), leap.month(), leap.day()), (None, 2, 29));
        assert_eq!(Birthday::new(Some(1996), 2, 29).unwrap().year(), Some(1996));
        assert_eq!(Birthday::new(Some(1997), 2, 29), None);
        assert_eq!(Birthday::new(None, 4, 31), None);
        assert_eq!(Birthday::new(None, 0, 1), None);
        assert_eq!(format!("{leap:?}"), "Birthday(<redacted>)");
    }

    #[test]
    fn debug_shows_no_words_of_a_person() {
        let label = ContactLabel::Custom("Ann's boat".to_owned());
        assert_eq!(format!("{label:?}"), "Custom(<redacted>)");
        for (label, name) in [
            (ContactLabel::Home, "Home"),
            (ContactLabel::Work, "Work"),
            (ContactLabel::Mobile, "Mobile"),
            (ContactLabel::Main, "Main"),
            (ContactLabel::HomeFax, "HomeFax"),
            (ContactLabel::WorkFax, "WorkFax"),
            (ContactLabel::OtherFax, "OtherFax"),
            (ContactLabel::Pager, "Pager"),
            (ContactLabel::Other, "Other"),
        ] {
            assert_eq!(format!("{label:?}"), name);
        }
    }
}
