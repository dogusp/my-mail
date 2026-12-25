//! The user's desktop as the hub sees it: what a notification has and what comes back. Behind it is, on Linux, a server
//! on D-Bus (`server.rs`), and on Windows and macOS the system's own centre (`center.rs`). Both have the same `Desk`.

#[cfg(any(windows, target_os = "macos"))]
pub(super) use super::center::Desk;
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) use super::server::Desk;

/// The name of a click on the notification itself.
pub(super) const DEFAULT: &str = "default";

/// What a click or a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    /// The notification itself.
    Open,
    Archive,
    MarkAsRead,
    ShowOutbox,
    Join,
    /// Remind again in five minutes.
    Snooze,
    /// The event of a reminder.
    OpenEvent,
    /// The reminders that are only told the number of.
    OpenReminders,
}

impl Button {
    const ALL: [Self; 8] = [
        Self::Open,
        Self::Archive,
        Self::MarkAsRead,
        Self::ShowOutbox,
        Self::Join,
        Self::Snooze,
        Self::OpenEvent,
        Self::OpenReminders,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Open => DEFAULT,
            Self::Archive => "archive",
            Self::MarkAsRead => "mark-as-read",
            Self::ShowOutbox => "show-outbox",
            Self::Join => "join",
            Self::Snooze => "snooze",
            Self::OpenEvent => "open-event",
            Self::OpenReminders => "open-reminders",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Open | Self::OpenEvent | Self::OpenReminders => "Open",
            Self::Archive => "Archive",
            Self::MarkAsRead => "Mark as read",
            Self::ShowOutbox => "Show",
            Self::Join => "Join",
            Self::Snooze => "Snooze 5 min",
        }
    }

    pub(super) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name() == name)
    }
}

/// A notification to show.
#[derive(Clone)]
pub(super) struct Note {
    /// Ours for it, never used twice but for a quiet one.
    pub(super) key: u64,
    pub(super) title: String,
    /// Plain text.
    pub(super) body: String,
    /// The buttons, beside the click on the notification itself.
    pub(super) buttons: &'static [Button],
    /// The freedesktop category.
    #[cfg_attr(
        any(windows, target_os = "macos"),
        expect(dead_code, reason = "only the desktops' notifications have kinds")
    )]
    pub(super) category: &'static str,
    /// It is no news: it takes the place of the one with the same key without a sound and without a banner.
    pub(super) is_quiet: bool,
}

/// What came back from the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reaction {
    /// The user clicked it or one of its buttons.
    Pressed {
        key: u64,
        button: Button,
        /// The permission to bring the window to the front.
        token: Option<String>,
    },
    /// The user dismissed it.
    Dismissed { key: u64 },
    /// The server ended, and what it showed with it.
    #[cfg_attr(
        any(windows, target_os = "macos"),
        expect(
            dead_code,
            reason = "the system's own notifications have no server that ends"
        )
    )]
    Restarted,
}
