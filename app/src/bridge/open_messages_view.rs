//! Which messages have a window of their own (ARCHITECTURE §9.13; DESIGN §3.26), and which window is in
//! front. Plain Rust, tested without Qt.

use my_mail_core::{MessageId, PaneId};

/// The panes of the windows are numbered from here; the reading pane counts from 1.
const FIRST_PANE: u64 = 1 << 32;

/// A message with a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) message: MessageId,
    pub(crate) pane: PaneId,
}

/// What came of opening a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opened {
    New(Window),
    /// It has one already, which comes to the front.
    Already(MessageId),
}

#[derive(Debug, Default)]
pub(crate) struct OpenView {
    windows: Vec<Window>,
    opened: u64,
    /// The window in front; none while that is another one.
    front: Option<MessageId>,
}

/// The window of a message as QML calls it.
pub(crate) fn name(message: MessageId) -> String {
    message.to_string()
}

impl OpenView {
    pub(crate) fn open(&mut self, message: MessageId) -> Opened {
        if self.is_open(message) {
            return Opened::Already(message);
        }
        let window = Window {
            message,
            pane: PaneId(FIRST_PANE + self.opened),
        };
        self.opened += 1;
        self.windows.push(window);
        Opened::New(window)
    }

    pub(crate) fn is_open(&self, message: MessageId) -> bool {
        self.at(message).is_some()
    }

    fn at(&self, message: MessageId) -> Option<usize> {
        self.windows
            .iter()
            .position(|window| window.message == message)
    }

    /// The message QML calls by `name`.
    pub(crate) fn message(&self, name: &str) -> Option<MessageId> {
        self.windows
            .iter()
            .map(|window| window.message)
            .find(|message| self::name(*message) == name)
    }

    /// The place of the row that goes, and its window.
    pub(crate) fn close(&mut self, message: MessageId) -> Option<(usize, Window)> {
        let at = self.at(message)?;
        if self.front == Some(message) {
            self.front = None;
        }
        Some((at, self.windows.remove(at)))
    }

    /// A window came to the front, or left it; true when another message is acted on then.
    pub(crate) fn activated(&mut self, message: MessageId, active: bool) -> bool {
        let front = match (active, self.front) {
            (true, _) => Some(message),
            // The next window came to the front before this one heard that it did.
            (false, Some(front)) if front != message => return false,
            (false, _) => None,
        };
        std::mem::replace(&mut self.front, front) != front
    }

    pub(crate) fn front(&self) -> Option<MessageId> {
        self.front
    }

    pub(crate) fn messages(&self) -> Vec<MessageId> {
        self.windows.iter().map(|window| window.message).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::acting::tests::message;
    use super::*;

    #[test]
    fn a_message_has_one_window() {
        let mut view = OpenView::default();
        let Opened::New(first) = view.open(message(3)) else {
            panic!("a window");
        };
        let Opened::New(second) = view.open(message(5)) else {
            panic!("a window");
        };
        assert_ne!(first.pane, second.pane);
        assert_eq!(view.open(message(3)), Opened::Already(message(3)));
        assert_eq!(view.messages(), [message(3), message(5)]);
        assert_eq!(view.message(&name(message(5))), Some(message(5)));
        assert_eq!(view.message("7"), None);
        assert_eq!(view.message(""), None);
        assert_eq!(view.close(message(7)), None);
        assert_eq!(view.close(message(3)), Some((0, first)));
        assert_eq!(view.close(message(3)), None);
        // Opened again it is another showing.
        let Opened::New(again) = view.open(message(3)) else {
            panic!("a window");
        };
        assert!(again.pane != first.pane && again.pane != second.pane);
    }

    #[test]
    fn the_window_in_front_is_the_one_acted_on() {
        let mut view = OpenView::default();
        view.open(message(3));
        view.open(message(5));
        assert!(view.activated(message(3), true));
        assert!(!view.activated(message(3), true));
        // Whichever is told first.
        assert!(view.activated(message(5), true));
        assert!(!view.activated(message(3), false));
        assert_eq!(view.front(), Some(message(5)));
        assert!(view.activated(message(5), false));
        assert_eq!(view.front(), None);
        view.activated(message(3), true);
        view.close(message(3));
        assert_eq!(view.front(), None);
    }
}
