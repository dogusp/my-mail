//! Keeps the contacts of an account current, and sends its server what the user changed in them.
//!
//! One [`ContactEngine`] runs per account, beside the ones for its mail and its calendars. It reads the address books through the
//! account's client ([`my_mail_provider::contacts::Contacts`]) into the store; the views are read from there, and the engine's
//! [`ContactNotice`]s say when.
//!
//! - what is done next, when, and how things stand is the calendars' plan (`crate::calendars::plan`): an address book is a calendar with
//!   one window, and a contact that is to be read whole an event;
//! - `engine`: the task, its handle and its work;
//! - `ending`: what an answer of the server, or none, means for a change.
//!
//! **Nothing is made twice**, by the same rules as in the calendars: that a change is asked for is on the disk before the request goes
//! out, what came of it before anything else is asked, and whether a call is the first of its kind is the store's word alone.
//!
//! Nothing here logs a name, an address, a number or an id.

mod ending;
mod engine;

pub use engine::{ContactEngine, ContactNotices, ContactParts};

use my_mail_model::ItemChangeId;
use my_mail_store::ItemEnd;

use crate::calendars::CalendarStatus;

/// Something the engine did or found, for its owner. What it says is already in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactNotice {
    /// Contacts, groups or address books may be others: views are read again.
    Contacts,
    /// A change of the user's came to this.
    Change {
        /// Which one.
        id: ItemChangeId,
        /// To what.
        end: ItemEnd,
    },
    /// How the account's contacts stand changed.
    Status(CalendarStatus),
    /// The provider refuses the account's sign-in: nothing is asked any more until the engine is replaced after a new one.
    ///
    /// This is about the sign-in of the client the engine was started with, and about no other: whoever hears it after a new sign-in must
    /// not hold it against that one.
    SignInAgain {
        /// What the next sign-in has to ask for, as Microsoft sent it.
        claims: Option<String>,
    },
}
