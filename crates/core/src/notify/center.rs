//! Notifications on Windows and macOS, by the system's own centre.

use my_mail_system::notifications::{self, Center, NotShown, Notification};

use super::desk::{Button, Note, Reaction};
use crate::accounts::Bus;

/// The desktop's notifications, begun when the first is shown.
pub(super) struct Desk {
    allowed: bool,
    center: Option<Center>,
}

impl Desk {
    /// With no `bus` nothing is ever shown, and nothing with a bus of another address: that is a test's, which has no
    /// centre. Of an earlier run's nothing is left.
    #[allow(clippy::needless_pass_by_value)] // The same on every system.
    pub(super) fn new(bus: Option<Bus>, _run: i64) -> Self {
        Self {
            allowed: matches!(bus, Some(Bus::Session)),
            center: None,
        }
    }

    /// Shows `note`; whether it is there now.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)] // The same on every system.
    pub(super) async fn show(&mut self, note: &Note) -> bool {
        if !self.allowed {
            return false;
        }
        match self.try_to_show(note) {
            Ok(()) => return true,
            Err(NotShown::Failed) => tracing::warn!("a notification was not shown"),
            Err(error) => tracing::debug!(%error, "new mail is only in the list"),
        }
        false
    }

    fn try_to_show(&mut self, note: &Note) -> Result<(), NotShown> {
        // Asked again each time it was refused: the user can allow them meanwhile.
        let center = match &mut self.center {
            Some(center) => center,
            empty => empty.insert(Center::open()?),
        };
        let buttons: Vec<_> = note
            .buttons
            .iter()
            .map(|button| notifications::Button {
                name: button.name(),
                label: button.label(),
            })
            .collect();
        center.show(&Notification {
            key: note.key,
            title: &note.title,
            body: &note.body,
            buttons: &buttons,
            is_quiet: note.is_quiet,
        })
    }

    /// Takes a notification away, if it is still there.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)] // The same on every system.
    pub(super) async fn withdraw(&mut self, key: u64) {
        if let Some(center) = &mut self.center {
            center.withdraw(key);
        }
    }

    /// `key` is over: what still comes for it has a key the hub does not know any more.
    #[allow(clippy::unused_self)] // The same on every system.
    pub(super) fn forget(&mut self, _key: u64) {}

    /// The next thing the user did with one of ours. Waits for ever while nothing was shown. Cancelling it loses nothing.
    pub(super) async fn reaction(&mut self) -> Reaction {
        let Some(center) = &mut self.center else {
            return std::future::pending().await;
        };
        loop {
            match center.reaction().await {
                notifications::Reaction::Dismissed { key } => return Reaction::Dismissed { key },
                notifications::Reaction::Pressed { key, button } => {
                    let button = button
                        .as_deref()
                        .map_or(Some(Button::Open), Button::from_name);
                    if let Some(button) = button {
                        // The system lets the program that was clicked come to the front without a token.
                        return Reaction::Pressed {
                            key,
                            button,
                            token: None,
                        };
                    }
                }
            }
        }
    }
}
