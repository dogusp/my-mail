//! Notifications on the user's screen, and what the user does with them.

#[cfg(target_os = "macos")]
#[path = "notifications/macos.rs"]
mod here;
#[cfg(windows)]
#[path = "notifications/windows.rs"]
mod here;

use tokio::sync::mpsc;

/// A button on a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    /// What comes back when it is pressed.
    pub name: &'static str,
    /// What is on it.
    pub label: &'static str,
}

/// A notification.
#[derive(Debug, Clone, Copy)]
pub struct Notification<'a> {
    /// The caller's for it, never used twice in a run but for a quiet one.
    pub key: u64,
    /// The first line.
    pub title: &'a str,
    /// The rest, plain text.
    pub body: &'a str,
    /// Its buttons, beside the click on the notification itself.
    pub buttons: &'a [Button],
    /// It takes the place of the one with the same key, without a sound and without a banner.
    pub is_quiet: bool,
}

/// What the user did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reaction {
    /// A click, on the notification itself (`None`) or on a button.
    Pressed {
        /// The notification's.
        key: u64,
        /// The button's name.
        button: Option<String>,
    },
    /// The user put it away.
    Dismissed {
        /// The notification's.
        key: u64,
    },
}

/// Why nothing was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotShown {
    /// The user, or whoever looks after the computer, allows my-mail none.
    #[error("notifications are turned off for my-mail")]
    NotAllowed,
    /// The system has none for a program that is not installed.
    #[error("the system shows no notifications of this program")]
    NotInstalled,
    /// The system did not do it.
    #[error("the system did not show it")]
    Failed,
}

/// The system's notifications.
pub struct Center {
    here: here::Center,
    reactions: mpsc::UnboundedReceiver<Reaction>,
}

impl Center {
    /// Begins, and takes away what an earlier run left: nobody would hear a click on it.
    ///
    /// # Errors
    ///
    /// When there are none for my-mail.
    pub fn open() -> Result<Self, NotShown> {
        let (told, reactions) = mpsc::unbounded_channel();
        let here = here::Center::open(told)?;
        Ok(Self { here, reactions })
    }

    /// Shows a notification.
    ///
    /// # Errors
    ///
    /// When it is not shown.
    pub fn show(&mut self, notification: &Notification<'_>) -> Result<(), NotShown> {
        self.here.show(notification)
    }

    /// Takes a notification away, if it is still there.
    pub fn withdraw(&mut self, key: u64) {
        self.here.withdraw(key);
    }

    /// The next thing the user did with one of them. Giving this up loses nothing.
    pub async fn reaction(&mut self) -> Reaction {
        match self.reactions.recv().await {
            Some(reaction) => reaction,
            // Not while the center is there, which has the other end.
            None => std::future::pending().await,
        }
    }
}
