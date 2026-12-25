//! What Google's calendar can do, so that the interface offers nothing that would be refused. The fields are
//! those of the same list for Microsoft (`crates/graph`).

use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_ical::ShowAs;

use crate::scope::Feature;

/// What an account's calendars can do at Google.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question the interface asks by itself"
)]
pub struct CalendarAbilities {
    /// When others are free. Without it only the user's own day is known.
    pub free_busy: bool,
    /// The provider's own suggested times. my-mail finds them itself from the free times.
    pub suggested_times: bool,
    /// Colleagues' calendars can be read by their address, and put into the list with one more permission.
    pub colleagues_calendars: bool,
    /// A few words with a cancellation.
    pub cancel_message: bool,
    /// Proposing another time with an answer. The API has no call for it, so it goes by mail or not at all.
    pub propose_time: bool,
    /// Categories with colours. Google has labels of a calendar instead, which come with `colorId`; they are kept
    /// and not shown.
    pub categories: bool,
    /// Private events.
    pub private: bool,
    /// Snoozing and dismissing on every device.
    pub shared_reminders: bool,
    /// How many reminders an event has.
    pub reminders: u8,
    /// A list of the organisation's rooms: only administrators may read it at Google.
    pub room_list: bool,
    /// Files on this computer can be attached. Google has only files on Google Drive.
    pub files: bool,
    /// An event can be moved to another calendar.
    pub moving: bool,
    /// Whether people get a mail is a choice.
    pub telling_is_a_choice: bool,
    /// The working hours that are set at Google can be read.
    pub working_hours: bool,
    /// How an event can show its owner to others.
    pub show_as: &'static [ShowAs],
}

impl CalendarAbilities {
    /// What the permissions the user granted allow; `None` when the account has no calendar here.
    #[must_use]
    pub fn of(granted: &GrantedScopes) -> Option<Self> {
        Feature::Calendar.is_granted(granted).then_some(Self {
            free_busy: Feature::FreeTimes.is_granted(granted),
            suggested_times: false,
            colleagues_calendars: true,
            cancel_message: false,
            propose_time: false,
            categories: false,
            private: true,
            shared_reminders: false,
            reminders: 5,
            room_list: false,
            files: false,
            moving: true,
            telling_is_a_choice: true,
            working_hours: Feature::CalendarSettings.is_granted(granted),
            show_as: &[ShowAs::Busy, ShowAs::Free],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_permission_there_is_no_calendar_or_no_free_times() {
        let of = |scopes: &str| CalendarAbilities::of(&GrantedScopes::new(scopes));
        assert_eq!(of("openid"), None);
        let some = of(
            "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.calendarlist.readonly",
        );
        let some = some.unwrap();
        assert!(!some.free_busy && !some.working_hours);
        let all = of("https://www.googleapis.com/auth/calendar").unwrap();
        assert!(all.free_busy && all.working_hours);
    }
}
