//! What the user changes in the interface and the core keeps, between the two. Plain Rust, tested without Qt.

use std::collections::VecDeque;

/// A value the user changes here and the core keeps: what was chosen last is shown, whatever the core
/// still says of the time before.
#[derive(Debug, Clone)]
pub(crate) struct Echo<T> {
    pub(crate) shown: T,
    /// What the core said last.
    told: T,
    /// What was sent and not heard back yet, the oldest first.
    sent: VecDeque<T>,
}

impl<T: Clone + PartialEq> Echo<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            shown: value.clone(),
            told: value,
            sent: VecDeque::new(),
        }
    }

    pub(crate) fn change(&mut self, value: T) {
        self.sent.push_back(value.clone());
        self.shown = value;
    }

    /// The core says this is so; true when that is news.
    pub(crate) fn hear(&mut self, value: &T) -> bool {
        if *value == self.told {
            return false;
        }
        self.told = value.clone();
        if let Some(at) = self.sent.iter().position(|sent| sent == value) {
            self.sent.drain(..=at);
            return false;
        }
        // It changed there: that counts for everything before it.
        self.sent.clear();
        self.shown = value.clone();
        true
    }

    /// The core has heard of everything that was changed here.
    pub(crate) fn is_heard(&self) -> bool {
        self.shown == self.told
    }

    /// What was changed here counts no more: what the core said last does. True when that shows something else.
    pub(crate) fn settle(&mut self) -> bool {
        self.sent.clear();
        let is_other = self.shown != self.told;
        self.shown = self.told.clone();
        is_other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_last_is_shown() {
        let mut value = Echo::new(1);
        value.change(2);
        value.change(3);
        assert!(!value.is_heard());
        assert!(!value.hear(&2), "the answer to the first change");
        assert!(!value.is_heard());
        assert_eq!(value.shown, 3);
        assert!(!value.hear(&3));
        assert!(!value.hear(&3), "nothing new");
        assert!(value.is_heard());
        // The same once more: the core has nothing to say to that.
        value.change(3);
        assert!(value.is_heard());
        assert!(value.hear(&4), "it changed there");
        assert_eq!(value.shown, 4);
    }

    #[test]
    fn what_the_core_did_not_take_goes() {
        let mut value = Echo::new(1);
        assert!(!value.settle());
        value.change(2);
        assert!(value.settle());
        assert_eq!(value.shown, 1);
        // An answer that comes all the same is news.
        assert!(value.hear(&2));
        assert_eq!(value.shown, 2);
    }
}
