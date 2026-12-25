//! Keeps the calendars of an account current, and sends its server what the user changed in them.
//!
//! One [`CalendarEngine`] runs per account, beside the one for its mail. It reads the calendars through the account's client
//! ([`my_mail_provider::calendar::Calendars`]) into the store, which works out what is shown; the views are read from there, and
//! the engine's [`CalendarNotice`]s say when.
//!
//! - `plan`: what is done next, when, and how things stand; every decision, no I/O;
//! - `engine`: the task, its handle and its work;
//! - `ending`: what an answer of the server, or none, means for a change;
//! - `after`: what is still to be said or done once a change is made;
//! - `mails`: the mails to guests the server doesn't tell, stored together with the change they are about;
//! - `counting`: when series take place, worked out beside all that.
//!
//! **Nothing is sent twice.** That a change is asked for is on the disk before the request goes out, and what came of it before
//! anything else is asked. Whether a call may be the first of its kind is the store's word alone. Where nobody knows how one
//! ended, the same call is made again and finds out.
//!
//! Nothing here logs a title, a place, a name, an address or an id.

mod after;
mod counting;
pub(crate) mod ending;
mod engine;
mod files;
mod mails;
pub(crate) mod plan;

pub use after::{Afterwards, HeldBack};
pub use ending::{
    INVITATIONS_UNDECIDED, LOSES_SOMETHING, SERVER_MAY_TELL, WHOLE_SERIES, WOULD_TELL, WhyNot,
};
pub use engine::{CalendarEngine, CalendarNotices, CalendarParts, Clock, OtherAccounts};
pub use mails::{GuestMails, Writing, Written};
pub use plan::CalendarStatus;

use std::time::Duration;

use my_mail_model::{CalendarId, ItemChangeId};
use my_mail_store::ItemEnd;

use crate::config::Backoff;

/// Something the engine did or found, for its owner. What it says is already in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarNotice {
    /// The calendars themselves may be others.
    Calendars,
    /// Something may take place at another time, or say something else: views are read again.
    Events,
    /// A change of the user's came to this. After [`ItemEnd::Over`] there can be more to do ([`Afterwards`]).
    Change {
        /// Which one.
        id: ItemChangeId,
        /// To what.
        end: ItemEnd,
    },
    /// How the account's calendars stand changed.
    Status(CalendarStatus),
    /// These of the calendars that were opened from colleagues can't be read any more, as whose they are no longer shares them or the
    /// account no longer has the permission. All of them, whenever that is others than before; none at the start. What was read of
    /// them stays, and it says nothing about the account.
    Closed(Vec<CalendarId>),
    /// The provider refuses the account's sign-in: nothing is asked any more until the engine is replaced after a new one.
    SignInAgain {
        /// What the next sign-in has to ask for, as Microsoft sent it.
        claims: Option<String>,
    },
}

/// The engine's timing. The reasons are in `docs/ARCHITECTURE.md` §5, "The calendars' engine".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CalendarConfig {
    /// How often the calendars that are shown are read.
    pub shown_every: Duration,
    /// How often what the user looks at is.
    pub seen_every: Duration,
    /// How often hidden ones are, the list of them, and the zones' rules.
    pub others_every: Duration,
    /// Opening the calendar reads it at once unless it was read this recently.
    pub fresh_for: Duration,
    /// So long after a mail about a meeting, and after a change of our own: servers need a moment.
    pub soon: Duration,
    /// At least this often it is looked at whether a change is due, as the clock can be set.
    pub changes_every: Duration,
    /// How long the server has to be slow before the status says so.
    pub slow_after: Duration,
    /// So long a request that writes may still take when the engine is stopped.
    pub stop_within: Duration,
    /// The waits after a failure.
    pub backoff: Backoff,
    /// The waits while the server cannot be reached and nobody says when the network is back.
    pub offline_backoff: Backoff,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            shown_every: Duration::from_mins(5),
            seen_every: Duration::from_mins(5),
            others_every: Duration::from_hours(1),
            fresh_for: Duration::from_mins(1),
            soon: Duration::from_secs(3),
            changes_every: Duration::from_mins(1),
            slow_after: Duration::from_mins(2),
            stop_within: Duration::from_secs(5),
            backoff: Backoff {
                first: Duration::from_mins(1),
                longest: Duration::from_mins(30),
            },
            offline_backoff: Backoff {
                first: Duration::from_secs(5),
                longest: Duration::from_mins(5),
            },
        }
    }
}

impl CalendarConfig {
    /// The timing of the contacts' engine ([`crate::ContactEngine`]): they change seldom, so every hour is enough while nobody looks at
    /// them.
    #[must_use]
    pub fn contacts() -> Self {
        Self {
            shown_every: Duration::from_hours(1),
            ..Self::default()
        }
    }
}
