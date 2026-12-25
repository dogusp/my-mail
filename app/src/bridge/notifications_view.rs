//! What the desktop's notifications need of the interface, and what a click on one asks of it
//! (ARCHITECTURE §9.9). Plain Rust, tested without Qt.

use my_mail_core::writing::OutboxMessage;
use my_mail_core::{
    AccountId, ActionCommand, Activation, MailCommand, MessageId, NotificationContent,
    NotifyCommand, NotifyEvent, Selection,
};

/// The levels of Settings → Notifications, by the names QML has for them.
const LEVELS: [(&str, NotificationContent); 3] = [
    ("full", NotificationContent::Everything),
    ("sender", NotificationContent::SenderOnly),
    ("hidden", NotificationContent::NewMailOnly),
];

/// The name of a level.
pub(crate) fn level_name(content: NotificationContent) -> &'static str {
    LEVELS
        .iter()
        .find(|(_, level)| *level == content)
        .map_or("full", |(name, _)| name)
}

/// The level `name` stands for.
pub(crate) fn level(name: &str) -> Option<NotificationContent> {
    LEVELS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, level)| *level)
}

/// What the object does after an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Notify(NotifyCommand),
    Mail(MailCommand),
    /// Bring the window to the front.
    Raise(Activation),
    /// Show an Inbox: of this account, or all of them.
    Inbox(Option<AccountId>),
    /// Show this message, in the Inbox of its account.
    Message(AccountId, MessageId),
    /// Show the outbox.
    Outbox,
}

/// What the core was told.
#[derive(Debug, Default)]
pub(crate) struct NotificationsView {
    active: bool,
    unsent: u32,
}

impl NotificationsView {
    /// The window is in front, or no longer; `None` when that is known.
    pub(crate) fn window_active(&mut self, active: bool) -> Option<Effect> {
        let before = std::mem::replace(&mut self.active, active);
        (before != active).then_some(Effect::Notify(NotifyCommand::WindowActive { active }))
    }

    /// What waits in the Outbox now; `None` when as many as before could not be sent.
    pub(crate) fn outbox(&mut self, messages: &[OutboxMessage]) -> Option<Effect> {
        let unsent = messages
            .iter()
            .filter(|message| message.is_unsent())
            .count();
        let count = u32::try_from(unsent).unwrap_or(u32::MAX);
        let before = std::mem::replace(&mut self.unsent, count);
        (before != count).then_some(Effect::Notify(NotifyCommand::Unsent { count }))
    }
}

/// What the user asked for with a notification.
pub(crate) fn asked(event: NotifyEvent) -> Vec<Effect> {
    match event {
        NotifyEvent::OpenMessage {
            account,
            message,
            activation,
        } => vec![Effect::Raise(activation), Effect::Message(account, message)],
        NotifyEvent::OpenInbox {
            account,
            activation,
        } => vec![Effect::Raise(activation), Effect::Inbox(account)],
        NotifyEvent::Act {
            action, message, ..
        } => vec![Effect::Mail(MailCommand::Do(ActionCommand::Act {
            selection: Selection::Messages(vec![message]),
            action,
        }))],
        NotifyEvent::ShowOutbox { activation } => vec![Effect::Raise(activation), Effect::Outbox],
        other => {
            tracing::debug!(kind = other.kind(), "a click that is not known here");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::writing::{DraftId, OutboxState};
    use my_mail_core::{MailAction, Timestamp};

    use super::*;

    #[test]
    fn every_level_has_a_name() {
        for (name, content) in LEVELS {
            assert_eq!(level_name(content), name);
            assert_eq!(level(name), Some(content));
        }
        for unknown in ["", "Full", "everything"] {
            assert_eq!(level(unknown), None);
        }
    }

    #[test]
    fn the_core_hears_of_the_window_once() {
        let mut view = NotificationsView::default();
        let told = |active| Some(Effect::Notify(NotifyCommand::WindowActive { active }));
        assert_eq!(view.window_active(false), None, "as the core has it");
        assert_eq!(view.window_active(true), told(true));
        assert_eq!(view.window_active(true), None);
        assert_eq!(view.window_active(false), told(false));
    }

    #[test]
    fn only_what_could_not_be_sent_counts() {
        let message = |state| OutboxMessage {
            draft: DraftId::from_raw(1).expect("an id"),
            account: AccountId::random(),
            people: Vec::new(),
            subject: String::new(),
            queued_at: Timestamp::from_unix_millis(0),
            state,
        };
        let mut view = NotificationsView::default();
        let told = |count| Some(Effect::Notify(NotifyCommand::Unsent { count }));
        assert_eq!(view.outbox(&[]), None);
        assert_eq!(view.outbox(&[message(OutboxState::Sending)]), None);
        let waiting = [
            message(OutboxState::Sending),
            message(OutboxState::Unsure),
            message(OutboxState::SignIn),
            // It was sent.
            message(OutboxState::CopyMissing),
        ];
        assert_eq!(view.outbox(&waiting), told(2));
        assert_eq!(view.outbox(&waiting), None);
        assert_eq!(view.outbox(&[]), told(0));
    }

    #[test]
    fn what_a_click_does() {
        let account = AccountId::random();
        let message = MessageId::from_raw(7).expect("an id");
        let activation = Activation(Some("token".to_owned()));
        let raise = Effect::Raise(activation.clone());
        assert_eq!(
            asked(NotifyEvent::OpenMessage {
                account,
                message,
                activation: activation.clone(),
            }),
            [raise.clone(), Effect::Message(account, message)]
        );
        for account in [Some(account), None] {
            assert_eq!(
                asked(NotifyEvent::OpenInbox {
                    account,
                    activation: activation.clone(),
                }),
                [raise.clone(), Effect::Inbox(account)]
            );
        }
        assert_eq!(
            asked(NotifyEvent::ShowOutbox { activation }),
            [raise, Effect::Outbox]
        );
        // Without the window.
        for action in [MailAction::Archive, MailAction::Read(true)] {
            let act = ActionCommand::Act {
                selection: Selection::Messages(vec![message]),
                action: action.clone(),
            };
            assert_eq!(
                asked(NotifyEvent::Act {
                    action,
                    account,
                    message,
                }),
                [Effect::Mail(MailCommand::Do(act))]
            );
        }
    }
}
