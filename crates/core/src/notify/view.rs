//! What the interface sends to and hears from the notifications (`docs/ARCHITECTURE.md` §9.9).

use std::fmt;

use my_mail_model::{AccountId, Day, MailAction, MessageId};

use crate::calendar::Key;

/// What the interface tells the notifications.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotifyCommand {
    /// my-mail's window came to the front, or no longer is there. Mail that comes into the list
    /// somebody looks at is not told of.
    WindowActive {
        /// Whether it is the active window.
        active: bool,
    },
    /// How the desktop writes times and days. Until it is said, "10:00" and "18 December".
    Clock {
        /// "2:00 PM" rather than "14:00".
        twelve_hours: bool,
        /// "December 18" rather than "18 December".
        month_first: bool,
    },
    /// How many messages could not be sent and wait in the Outbox. When it grows while the window is
    /// not in front, a notification says so; at 0 it goes away.
    Unsent {
        /// How many.
        count: u32,
    },
}

/// What the user did with a notification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotifyEvent {
    /// Show this message.
    OpenMessage {
        /// Its account.
        account: AccountId,
        /// The message.
        message: MessageId,
        /// For bringing the window to the front.
        activation: Activation,
    },
    /// Show the Inbox: of this account, or all of them.
    OpenInbox {
        /// The account; `None` when the mail came to several.
        account: Option<AccountId>,
        /// For bringing the window to the front.
        activation: Activation,
    },
    /// Do this with a message, without showing the window; as if it was done in the list.
    Act {
        /// What.
        action: MailAction,
        /// The message's account.
        account: AccountId,
        /// The message.
        message: MessageId,
    },
    /// Show this event in the calendar.
    OpenEvent {
        /// Which.
        key: Key,
        /// The day it starts on.
        day: Day,
        /// For bringing the window to the front.
        activation: Activation,
    },
    /// Show the reminders the notification told the number of. They come with
    /// [`CalendarEvent::MoreReminders`](crate::calendar::CalendarEvent::MoreReminders).
    OpenReminders {
        /// For bringing the window to the front.
        activation: Activation,
    },
    /// Show the Outbox.
    ShowOutbox {
        /// For bringing the window to the front.
        activation: Activation,
    },
}

impl NotifyEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::OpenMessage { .. } => "Notify.OpenMessage",
            Self::OpenInbox { .. } => "Notify.OpenInbox",
            Self::Act { .. } => "Notify.Act",
            Self::OpenEvent { .. } => "Notify.OpenEvent",
            Self::OpenReminders { .. } => "Notify.OpenReminders",
            Self::ShowOutbox { .. } => "Notify.ShowOutbox",
        }
    }
}

/// The desktop's permission to bring the window to the front (an XDG activation token, on Wayland the
/// only way), when it gave one. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Activation(pub Option<String>);

impl fmt::Debug for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Activation(given: {})", self.0.is_some())
    }
}
