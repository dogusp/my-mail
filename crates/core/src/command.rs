//! Commands: what the interface asks the core to do.

use tokio::sync::mpsc;

use crate::CoreError;

/// A request from the interface to the core.
///
/// Commands are fire-and-forget: sending one never blocks and never waits for the work. The core
/// answers, when there is something to say, with [`Event`](crate::Event)s.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// Report the current [`Status`](crate::Status); answered with
    /// [`Event::Status`](crate::Event::Status).
    QueryStatus,
}

/// What travels on the command channel: the interface's commands, and the core's own request to
/// stop, which is queued behind them so that every command sent before it is still handled.
#[derive(Debug)]
pub(crate) enum Message {
    Command(Command),
    Shutdown,
}

/// Sends [`Command`]s to a running [`Core`](crate::Core).
///
/// Cheap to clone; every clone talks to the same core. Sending never blocks, so it is safe on the
/// interface's thread.
#[derive(Debug, Clone)]
pub struct CommandSender {
    tx: mpsc::UnboundedSender<Message>,
}

impl CommandSender {
    pub(crate) fn new(tx: mpsc::UnboundedSender<Message>) -> Self {
        Self { tx }
    }

    /// Queues `command` for the core.
    ///
    /// A command that was accepted (this returned `Ok`) is always handled, even when the core is
    /// asked to shut down right after.
    ///
    /// # Errors
    ///
    /// [`CoreError::Stopped`] when the core has shut down and accepts no more commands.
    pub fn send(&self, command: Command) -> Result<(), CoreError> {
        self.tx
            .send(Message::Command(command))
            .map_err(|_| CoreError::Stopped)
    }

    /// Whether the core still accepts commands.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.tx.is_closed()
    }

    pub(crate) fn request_shutdown(&self) -> bool {
        self.tx.send(Message::Shutdown).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_queues_the_command() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        sender.send(Command::QueryStatus).unwrap();
        assert!(matches!(
            rx.try_recv(),
            Ok(Message::Command(Command::QueryStatus))
        ));
    }

    #[test]
    fn a_shutdown_request_is_queued_behind_earlier_commands() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        sender.send(Command::QueryStatus).unwrap();
        assert!(sender.request_shutdown());
        assert!(matches!(rx.try_recv(), Ok(Message::Command(_))));
        assert!(matches!(rx.try_recv(), Ok(Message::Shutdown)));
    }

    #[test]
    fn a_closed_channel_refuses_commands_and_shutdown_requests() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        assert!(sender.is_open());
        rx.close();
        assert!(!sender.is_open());
        assert!(matches!(
            sender.send(Command::QueryStatus),
            Err(CoreError::Stopped)
        ));
        assert!(!sender.request_shutdown());
    }

    #[test]
    fn a_dropped_receiver_closes_every_clone() {
        let (tx, rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        let clone = sender.clone();
        drop(rx);
        for sender in [sender, clone] {
            assert!(!sender.is_open());
            assert!(matches!(
                sender.send(Command::QueryStatus),
                Err(CoreError::Stopped)
            ));
        }
    }

    #[test]
    fn commands_compare_and_clone() {
        let command = Command::QueryStatus;
        assert_eq!(command.clone(), Command::QueryStatus);
        assert_eq!(format!("{command:?}"), "QueryStatus");
    }
}
