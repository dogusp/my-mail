//! Which permission is needed for what.
//!
//! <https://developers.google.com/workspace/calendar/api/auth>,
//! <https://developers.google.com/people/v1/how-tos/authorizing>, and the `scopes` of every method in the
//! discovery documents (Calendar revision 20261207, People 20251117; read 2026-12-23).
//!
//! A desktop app has no way to add one permission to a sign-in: a new sign-in asks for everything the account
//! uses ([`Feature::to_ask`]), and the user can untick single ones, so what was granted counts
//! ([`Feature::is_granted`]).

use my_mail_gmail::sign_in::scope::{GMAIL, GMAIL_SETTINGS, GrantedScopes, Scope};

const EVENTS: Scope = Scope::new("https://www.googleapis.com/auth/calendar.events");
const LIST: Scope = Scope::new("https://www.googleapis.com/auth/calendar.calendarlist");
const LIST_READ: Scope =
    Scope::new("https://www.googleapis.com/auth/calendar.calendarlist.readonly");
const FREE_BUSY: Scope = Scope::new("https://www.googleapis.com/auth/calendar.freebusy");
const CALENDARS: Scope = Scope::new("https://www.googleapis.com/auth/calendar.calendars");
const CALENDARS_READ: Scope =
    Scope::new("https://www.googleapis.com/auth/calendar.calendars.readonly");
const SETTINGS_READ: Scope =
    Scope::new("https://www.googleapis.com/auth/calendar.settings.readonly");
/// Everything of the calendar. Never asked for; it counts when it was granted.
const WHOLE_CALENDAR: Scope = Scope::new("https://www.googleapis.com/auth/calendar");
const CONTACTS: Scope = Scope::new("https://www.googleapis.com/auth/contacts");
const DIRECTORY: Scope = Scope::new("https://www.googleapis.com/auth/directory.readonly");

/// Something my-mail does that needs a permission of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Feature {
    /// Calendars and their events: seeing, making, changing, answering. Without it the account has no
    /// calendar.
    Calendar,
    /// When others are free. Without it only the user's own day is known. Asked for with
    /// [`Feature::Calendar`].
    FreeTimes,
    /// Changing the list: colours, showing and hiding, a colleague's calendar added or taken off. Asked for when
    /// first used; without it these stay on this computer.
    CalendarList,
    /// Making, renaming and deleting calendars. Asked for when first used.
    OwnCalendars,
    /// The time zone, first day of the week and working hours set at Google. Asked for when the user wants
    /// them taken over; without it the desktop's count.
    CalendarSettings,
    /// People, groups and favourites. Without it the account has no contacts.
    Contacts,
    /// The organisation's directory. Asked for when it is first searched.
    Directory,
}

impl Feature {
    /// Every one.
    pub const ALL: [Self; 7] = [
        Self::Calendar,
        Self::FreeTimes,
        Self::CalendarList,
        Self::OwnCalendars,
        Self::CalendarSettings,
        Self::Contacts,
        Self::Directory,
    ];

    /// The permissions it needs, the narrowest there are.
    #[must_use]
    pub const fn scopes(self) -> &'static [Scope] {
        match self {
            Self::Calendar => &[EVENTS, LIST_READ],
            Self::FreeTimes => &[FREE_BUSY],
            Self::CalendarList => &[LIST],
            Self::OwnCalendars => &[CALENDARS],
            Self::CalendarSettings => &[SETTINGS_READ, CALENDARS_READ],
            Self::Contacts => &[CONTACTS],
            Self::Directory => &[DIRECTORY],
        }
    }

    /// Whether the user granted all it needs, by whatever name.
    #[must_use]
    pub fn is_granted(self, granted: &GrantedScopes) -> bool {
        self.scopes().iter().all(|scope| {
            let wider: &[Scope] = match *scope {
                LIST_READ => &[LIST, WHOLE_CALENDAR],
                CALENDARS_READ => &[CALENDARS, WHOLE_CALENDAR],
                CONTACTS | DIRECTORY => &[],
                _ => &[WHOLE_CALENDAR],
            };
            granted.has(*scope) || wider.iter().any(|scope| granted.has(*scope))
        })
    }

    /// What a new sign-in asks for so that `wanted` works and nothing that was granted is lost: mail and its
    /// settings too, and single permissions of a feature that was granted only in part. What a wider one covers
    /// is not asked for twice.
    #[must_use]
    pub fn to_ask(wanted: &[Self], granted: &GrantedScopes) -> Vec<Scope> {
        let mut scopes: Vec<Scope> = Self::ALL
            .iter()
            .filter(|feature| wanted.contains(feature) || feature.is_granted(granted))
            .flat_map(|feature| feature.scopes().iter().copied())
            .collect();
        let single = [GMAIL, GMAIL_SETTINGS].into_iter().chain(
            Self::ALL
                .iter()
                .flat_map(|feature| feature.scopes().iter().copied()),
        );
        scopes.extend(single.filter(|scope| granted.has(*scope)));
        for (narrow, wide) in [(LIST_READ, LIST), (CALENDARS_READ, CALENDARS)] {
            if scopes.contains(&wide) {
                scopes.retain(|scope| *scope != narrow);
            }
        }
        scopes.sort_unstable();
        scopes.dedup();
        scopes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn granted(scopes: &[Scope]) -> GrantedScopes {
        let words: Vec<&str> = scopes.iter().map(Scope::as_str).collect();
        GrantedScopes::new(&words.join(" "))
    }

    #[test]
    fn a_part_of_the_permissions_gives_a_part_of_the_features() {
        // The user unticked the list of calendars.
        let some = granted(&[EVENTS, FREE_BUSY, CONTACTS]);
        let there: Vec<Feature> = Feature::ALL
            .into_iter()
            .filter(|feature| feature.is_granted(&some))
            .collect();
        assert_eq!(there, [Feature::FreeTimes, Feature::Contacts]);
        assert!(Feature::Calendar.is_granted(&granted(&[EVENTS, LIST])));
        let whole = granted(&[WHOLE_CALENDAR]);
        for feature in Feature::ALL {
            let is_calendar = !matches!(feature, Feature::Contacts | Feature::Directory);
            assert_eq!(feature.is_granted(&whole), is_calendar, "{feature:?}");
        }
    }

    #[test]
    fn a_new_sign_in_keeps_what_there_was_and_asks_for_nothing_wider() {
        let nothing = granted(&[]);
        assert_eq!(
            Feature::to_ask(&[Feature::Calendar, Feature::FreeTimes], &nothing),
            [LIST_READ, EVENTS, FREE_BUSY]
        );
        let before = granted(&[EVENTS, LIST_READ, CONTACTS]);
        assert_eq!(
            Feature::to_ask(&[Feature::CalendarList, Feature::Directory], &before),
            [LIST, EVENTS, CONTACTS, DIRECTORY]
        );
        // Mail, and a calendar of which one part was unticked.
        let part = granted(&[GMAIL, GMAIL_SETTINGS, EVENTS, SETTINGS_READ]);
        let asked = Feature::to_ask(&[Feature::Contacts], &part);
        assert_eq!(asked.len(), 5, "{asked:?}");
        for scope in [GMAIL, GMAIL_SETTINGS, EVENTS, SETTINGS_READ, CONTACTS] {
            assert!(asked.contains(&scope), "{scope}");
        }
        for feature in Feature::ALL {
            assert!(!Feature::to_ask(&[feature], &nothing).contains(&WHOLE_CALENDAR));
        }
    }
}
