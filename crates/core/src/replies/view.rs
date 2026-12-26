//! What the interface sends to and hears from the hub of automatic replies (`docs/ARCHITECTURE.md`
//! §9.11). The texts are the user's own; `Debug` shows none of them.

use std::fmt;

use my_mail_model::{AccountId, Day, Timestamp};
use serde::{Deserialize, Serialize};

use super::zones;
use crate::ParentWindow;
use crate::reading::Problem;

/// When automatic replies are to go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RepliesMode {
    /// Not at all.
    #[default]
    Off,
    /// Until they are turned off.
    On,
    /// Between two times.
    Between,
}

/// Who outside the organisation gets one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Outside {
    /// Everybody.
    #[default]
    Anyone,
    /// The people in the user's contacts.
    Contacts,
    /// Nobody.
    Nobody,
}

/// A minute on the clock of [`RepliesForm::zone`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LocalMinute {
    /// The year.
    pub year: u16,
    /// The month, 1 to 12.
    pub month: u8,
    /// The day of the month, from 1.
    pub day: u8,
    /// The hour, 0 to 23.
    pub hour: u8,
    /// The minute, 0 to 59.
    pub minute: u8,
}

impl LocalMinute {
    /// Its day; `None` when there is no such day.
    #[must_use]
    pub fn date(self) -> Option<Day> {
        Day::new(self.year, self.month, self.day)
    }
}

/// The page's form.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepliesForm {
    /// Off, on, or between two times.
    pub mode: RepliesMode,
    /// The start, for [`RepliesMode::Between`]; kept with the others.
    pub from: LocalMinute,
    /// The end.
    pub until: LocalMinute,
    /// The zone of both, by its IANA name.
    pub zone: String,
    /// Who outside the organisation gets an answer.
    pub outside: Outside,
    /// The answer to colleagues, and the only one of a personal account: the editor's HTML.
    pub organisation: String,
    /// The answer to everyone else.
    pub everyone_else: String,
}

impl RepliesForm {
    /// The city of its zone, and how far that is ahead of UTC at the start, in minutes. `None` when
    /// this computer does not know the zone, or the start is no time.
    #[must_use]
    pub fn clock(&self) -> Option<(String, i32)> {
        zones::clock(&self.zone, self.from)
    }
}

impl fmt::Debug for RepliesForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RepliesForm")
            .field("mode", &self.mode)
            .field("from", &self.from)
            .field("until", &self.until)
            .field("outside", &self.outside)
            .finish_non_exhaustive()
    }
}

/// What the page can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepliesState {
    /// They are being read.
    Loading,
    /// As Microsoft has them now.
    Current,
    /// There is no connection: as they were then, not to be changed.
    AsOf {
        /// When they were read.
        read_at: Timestamp,
    },
    /// They could not be read. There is no form: an empty one would look as if they were off.
    Unavailable(Problem),
    /// The organisation does not let my-mail read or change them.
    NotAllowed,
}

/// What is true at Microsoft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepliesOn {
    /// They are off, or their time is over.
    #[default]
    Off,
    /// They are on without an end.
    On {
        /// Since when, where my-mail knows.
        since: Option<Timestamp>,
    },
    /// They will be on.
    Scheduled {
        /// From when.
        from: Timestamp,
        /// Until when; `None` without an end, which only Gmail has beside a beginning.
        until: Option<Timestamp>,
    },
    /// They are on.
    OnUntil {
        /// Until when.
        until: Timestamp,
    },
}

/// Whom the replies are narrowed to at Google. It is set there, and my-mail doesn't change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Narrowed {
    /// Those in the contacts.
    Contacts,
    /// Those in the organisation.
    Organisation,
    /// Those who are in both.
    ContactsInOrganisation,
}

/// Why the form cannot be sent as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepliesMistake {
    /// The end is not after the start.
    EndBeforeStart,
    /// The end is over.
    Over,
}

/// The page of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct RepliesPage {
    /// The account.
    pub account: AccountId,
    /// What can be shown.
    pub state: RepliesState,
    /// The form, with [`RepliesState::Current`] and [`RepliesState::AsOf`].
    pub form: Option<RepliesForm>,
    /// Another number when the form has other texts than what was edited: load them into the editor.
    pub revision: u64,
    /// What is true at the provider.
    pub on: RepliesOn,
    /// The form has something that is not saved.
    pub changed: bool,
    /// It is being saved.
    pub saving: bool,
    /// Why the last save failed.
    pub problem: Option<Problem>,
    /// Nobody knows yet whether the last change reached the provider: no answer came, and they were not
    /// read since. `on` is what was true before it.
    pub in_doubt: bool,
    /// Why nothing was sent.
    pub mistake: Option<RepliesMistake>,
    /// One text for all: a personal account, or one at Gmail.
    pub one_text: bool,
    /// Fewer than all get it, by a setting at Google. With [`RepliesState::Current`] and [`RepliesState::AsOf`].
    pub narrowed: Option<Narrowed>,
    /// The organisation let the replies to people outside it not go out.
    pub outside_refused: bool,
    /// Of which texts a part is missing in the form, because the editor cannot have all of it: the one for the organisation,
    /// and the one for everyone else. Such a text is not sent as long as the user did not change it, and what they make of it
    /// only after [`RepliesCommand::MissingShown`].
    pub missing: [bool; 2],
}

/// An account whose automatic replies go out now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReminderOf {
    /// The account.
    pub account: AccountId,
    /// Until when; `None` without an end.
    pub until: Option<Timestamp>,
}

/// A time zone to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// Its IANA name.
    pub id: String,
    /// Its city: `Buenos Aires`.
    pub city: String,
    /// How far it is ahead of UTC at the start of the form, in minutes.
    pub offset_minutes: i32,
    /// This computer has it.
    pub is_computers: bool,
    /// The mailbox has it.
    pub is_mailboxes: bool,
}

/// What the interface asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum RepliesCommand {
    /// Tell [`RepliesEvent::On`] again.
    Query,
    /// The page shows this account: read its replies now. Answered with [`RepliesEvent::Page`],
    /// again whenever something of it changes.
    Open {
        /// The account.
        account: AccountId,
    },
    /// The page closed.
    Close,
    /// The user changed the form. It is kept, also over a restart, until it is saved or discarded.
    Edit {
        /// The account.
        account: AccountId,
        /// The form as it was on the page before this change: only what differs from it is a change of the user's.
        before: RepliesForm,
        /// The form.
        form: RepliesForm,
    },
    /// The user sees that a part of a text is missing ([`RepliesPage::missing`]).
    MissingShown {
        /// The account.
        account: AccountId,
        /// It is the text for everyone else.
        everyone_else: bool,
    },
    /// Back to what Microsoft has.
    Discard {
        /// The account.
        account: AccountId,
    },
    /// Send the form: "Turn on", "Save changes" and "Turn off".
    Save {
        /// The account.
        account: AccountId,
    },
    /// Read again, or save again when that failed.
    TryAgain {
        /// The account.
        account: AccountId,
    },
    /// Turn them off, from the reminder. Answered with [`RepliesEvent::TurnedOff`] or
    /// [`RepliesEvent::TurnOffFailed`].
    TurnOff {
        /// The account.
        account: AccountId,
    },
    /// Turn them on again as they were.
    UndoTurnOff {
        /// The account.
        account: AccountId,
    },
    /// The zones that match; without a text this computer's and the mailbox's.
    FindZone {
        /// What was typed.
        text: String,
    },
    /// The provider's own page for them, in the browser: Outlook or Gmail on the web.
    OpenOnTheWeb {
        /// The account.
        account: AccountId,
        /// The window it is opened for.
        window: ParentWindow,
    },
}

impl fmt::Debug for RepliesCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Query => "Query",
            Self::Open { .. } => "Open",
            Self::Close => "Close",
            Self::Edit { .. } => "Edit",
            Self::MissingShown { .. } => "MissingShown",
            Self::Discard { .. } => "Discard",
            Self::Save { .. } => "Save",
            Self::TryAgain { .. } => "TryAgain",
            Self::TurnOff { .. } => "TurnOff",
            Self::UndoTurnOff { .. } => "UndoTurnOff",
            Self::FindZone { .. } => "FindZone",
            Self::OpenOnTheWeb { .. } => "OpenOnTheWeb",
        })
    }
}

/// What the interface is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepliesEvent {
    /// The open page.
    Page(Box<RepliesPage>),
    /// The accounts whose replies go out now, in their order. Empty: there is no reminder.
    On(Vec<ReminderOf>),
    /// They were turned off from the reminder; that can be undone.
    TurnedOff {
        /// The account.
        account: AccountId,
    },
    /// They could not be turned off; they are still on.
    TurnOffFailed {
        /// The account.
        account: AccountId,
        /// Why.
        problem: Problem,
    },
    /// Undo did not reach the provider; they are still off.
    UndoFailed {
        /// The account.
        account: AccountId,
        /// Why.
        problem: Problem,
    },
    /// Nobody knows whether they were turned off, or on again by Undo: no answer came, and they cannot be
    /// read now either. What became of it follows as one of the three above, or with [`Self::On`].
    Unsure {
        /// The account.
        account: AccountId,
        /// They were to be turned off; else on again.
        off: bool,
    },
    /// The zones for what was typed, at most 20.
    Zones(Vec<Zone>),
    /// The provider's page could not be opened.
    LinkFailed {
        /// The link, so that it can be copied.
        url: String,
    },
}

impl RepliesEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Page(_) => "Replies.Page",
            Self::On(_) => "Replies.On",
            Self::TurnedOff { .. } => "Replies.TurnedOff",
            Self::TurnOffFailed { .. } => "Replies.TurnOffFailed",
            Self::UndoFailed { .. } => "Replies.UndoFailed",
            Self::Unsure { .. } => "Replies.Unsure",
            Self::Zones(_) => "Replies.Zones",
            Self::LinkFailed { .. } => "Replies.LinkFailed",
        }
    }
}
