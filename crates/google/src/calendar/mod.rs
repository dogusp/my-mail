//! Google's calendar (<https://developers.google.com/workspace/calendar/api/v3/reference>, read 2026-12-23).

mod abilities;
mod draft;
mod free_busy;
mod list;
mod losses;
mod range;
mod record;
mod repeats;
mod series;
mod settings;
mod time;
mod write;

pub use abilities::CalendarAbilities;
pub use draft::{EventChanges, EventDraft};
pub use free_busy::{Busy, FreeBusy};
pub use list::{Calendar, CalendarColour, CalendarRights, Calendars, Role};
pub use losses::{CutLosses, LostAnswer, LostChange, OnlineLoss, Part, Since, SinceAgreed};
pub use range::{EventChange, EventRound, EventsInSpan, SeriesExceptions};
pub use record::{
    AttachedFile, EventKind, EventRecord, GuestRights, Online, Organizer, Reminder, ReminderMethod,
    Reminders, Special,
};
pub use repeats::Repeats;
pub use series::{CutOutcome, SeriesCut};
pub use settings::{MailboxSettings, WorkingTime};
pub use write::{ChangeOutcome, Settled, Tell};

#[cfg(feature = "fuzzing")]
pub(crate) use record::parse as parse_event;

/// A time as the fake reads and writes it.
#[cfg(feature = "test-endpoints")]
pub(crate) fn read_time(
    value: &serde_json::Value,
    zone: &str,
) -> Option<my_mail_ical::CalendarTime> {
    time::read(value, zone).map(|time| time.clock)
}

#[cfg(feature = "test-endpoints")]
pub(crate) fn write_time(time: &my_mail_ical::CalendarTime) -> serde_json::Value {
    time::write(time, false).unwrap_or_default()
}
