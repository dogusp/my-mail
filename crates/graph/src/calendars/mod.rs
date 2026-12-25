//! The full calendar: every calendar the user has, their events with people, series and online meetings, and
//! everything that is done with them.
//!
//! The read-only agenda and the invitations in mail stand on `calendar`, `agenda` and `meetings`, which this
//! builds on. What each part needs of Microsoft is said in its own module; all of the user's own calendar works
//! with `Calendars.ReadWrite`.
//!
//! **Administrators.** The permissions reference says `AdminConsentRequired: No` for every permission named here.
//! Microsoft's own setting for new organisations keeps their people from agreeing to those of calendars and mail
//! all the same (<https://learn.microsoft.com/entra/identity/enterprise-apps/manage-app-consent-policies>, read
//! 2026-12-23): there an administrator approves the app.

mod abilities;
mod draft;
mod everything;
mod files;
mod finding;
mod free_busy;
mod list;
mod range;
mod record;
mod reminders;
mod rule;
mod series;
mod settings;
mod write;
mod zones;

#[cfg(feature = "fuzzing")]
pub(crate) use range::parse_change;
#[cfg(test)]
pub(crate) use record::parse_record;

pub use abilities::{CalendarAbilities, UsedPlace, places_used};
pub use draft::{EventChanges, EventDraft, Invitee, TransactionId};
pub use everything::{EventIdsPage, EventsPage};
pub use free_busy::{
    BusyTime, FreeBusy, MeetingWish, NoTime, SUGGESTIONS_PERMISSION, SuggestedTime, Suggestions,
};
pub use list::{
    Calendar, CalendarChanges, CalendarColor, CalendarGroup, CalendarGroupId, CalendarId,
    CalendarPlace, CalendarRights, OnlineMeetingProvider, SHARED_CALENDARS_PERMISSION,
};
pub use range::{EventChange, EventDelta, EventsInSpan, SeriesExceptions};
pub use record::{
    Attendee, AttendeeKind, EventRecord, EventTime, Place, PlaceDetails, Sensitivity,
};
pub use reminders::{Reminder, Reminders};
pub use rule::{SeriesDates, SeriesRule, SeriesSplit};
pub use series::SeriesCut;
pub use settings::WorkingHours;
pub use write::{ChangeOutcome, EventDeletion, EventProblem, Settled};
pub use zones::Zone;
