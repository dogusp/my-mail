//! The core's status, as the interface shows it.

use std::sync::{Arc, Mutex, PoisonError};

use crate::Event;
use crate::event::EventSink;

/// Where the core is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Phase {
    /// Not running yet. This is what the interface shows before the core's first event arrives.
    #[default]
    Starting,
    /// Running and accepting commands.
    Ready,
    /// Shutting down: commands sent before the shutdown are being finished, no new work starts.
    Stopping,
}

impl Phase {
    /// A short, user-facing description, as shown in the status bar.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting\u{2026}",
            Self::Ready => "Ready",
            Self::Stopping => "Closing\u{2026}",
        }
    }
}

/// A snapshot of the core's state that the interface displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    /// Where the core is in its life.
    pub phase: Phase,
    /// How many accounts the core knows. Accounts are added by signing in; a fresh installation
    /// has none.
    pub accounts: usize,
}

impl Status {
    /// Whether at least one account exists. Without one, the interface shows its first-run
    /// screen instead of mail.
    #[must_use]
    pub const fn has_accounts(&self) -> bool {
        self.accounts > 0
    }
}

/// The status, shared by the command loop (its phase) and the account manager (how many
/// accounts there are). Every change is announced as [`Event::Status`].
#[derive(Debug, Clone, Default)]
pub(crate) struct StatusCell(Arc<Mutex<Status>>);

impl StatusCell {
    /// The status now.
    pub(crate) fn get(&self) -> Status {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the phase and announces the status. The event is sent while the cell is held, so
    /// two changes from different threads are announced in the order they were made (sending is
    /// a non-blocking push onto an unbounded channel).
    pub(crate) fn set_phase(&self, phase: Phase, events: &EventSink) {
        let mut status = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        status.phase = phase;
        events.emit(Event::Status(*status));
    }

    /// Sets the number of accounts and announces the status if it changed (under the cell, as
    /// [`Self::set_phase`]).
    pub(crate) fn set_accounts(&self, accounts: usize, events: &EventSink) {
        let mut status = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if status.accounts != accounts {
            status.accounts = accounts;
            events.emit(Event::Status(*status));
        }
    }

    /// Sets the number of accounts without announcing it (before the first event).
    pub(crate) fn init_accounts(&self, accounts: usize) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .accounts = accounts;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cell_announces_phases_always_and_counts_only_when_they_change() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let sink = EventSink::new(tx);
        let mut events = crate::Events::new(rx);
        let cell = StatusCell::default();
        cell.init_accounts(2);
        assert_eq!(cell.get().accounts, 2);
        assert_eq!(events.try_recv(), None, "init is silent");
        cell.set_phase(Phase::Ready, &sink);
        let ready = Status {
            phase: Phase::Ready,
            accounts: 2,
        };
        assert_eq!(events.try_recv(), Some(Event::Status(ready)));
        cell.set_accounts(2, &sink);
        assert_eq!(events.try_recv(), None, "no change, no event");
        cell.set_accounts(3, &sink);
        assert_eq!(
            events.try_recv(),
            Some(Event::Status(Status {
                phase: Phase::Ready,
                accounts: 3
            }))
        );
        let clone = cell.clone();
        clone.set_phase(Phase::Stopping, &sink);
        assert_eq!(cell.get().phase, Phase::Stopping);
    }

    #[test]
    fn changes_from_many_threads_are_announced_in_the_order_they_were_made() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let sink = EventSink::new(tx);
        let mut events = crate::Events::new(rx);
        let cell = StatusCell::default();
        std::thread::scope(|scope| {
            for thread in 0..8 {
                let (cell, sink) = (cell.clone(), sink.clone());
                scope.spawn(move || {
                    for n in 0..200 {
                        cell.set_accounts(thread * 1000 + n + 1, &sink);
                    }
                });
            }
        });
        // Whatever the interleaving, the last event announced is the cell's final value.
        let mut last = None;
        while let Some(event) = events.try_recv() {
            last = Some(event);
        }
        assert_eq!(last, Some(Event::Status(cell.get())));
    }

    #[test]
    fn default_status_is_starting_without_accounts() {
        let status = Status::default();
        assert_eq!(status.phase, Phase::Starting);
        assert_eq!(status.accounts, 0);
        assert!(!status.has_accounts());
    }

    #[test]
    fn has_accounts_counts_from_one() {
        let one = Status {
            phase: Phase::Ready,
            accounts: 1,
        };
        assert!(one.has_accounts());
        let many = Status {
            phase: Phase::Ready,
            accounts: usize::MAX,
        };
        assert!(many.has_accounts());
    }

    #[test]
    fn every_phase_has_a_distinct_non_empty_label() {
        let labels = [
            Phase::Starting.label(),
            Phase::Ready.label(),
            Phase::Stopping.label(),
        ];
        for label in labels {
            assert_ne!(label.trim(), "");
        }
        assert_ne!(labels[0], labels[1]);
        assert_ne!(labels[1], labels[2]);
        assert_ne!(labels[0], labels[2]);
    }

    #[test]
    fn the_labels_are_the_status_bar_words() {
        // Sentence case, and a real ellipsis for the phases that are on their way somewhere.
        assert_eq!(Phase::Starting.label(), "Starting\u{2026}");
        assert_eq!(Phase::Ready.label(), "Ready");
        assert_eq!(Phase::Stopping.label(), "Closing\u{2026}");
        for phase in [Phase::Starting, Phase::Ready, Phase::Stopping] {
            assert!(!phase.label().contains("..."), "{phase:?} uses three dots");
        }
    }

    #[test]
    fn the_default_phase_is_starting() {
        assert_eq!(Phase::default(), Phase::Starting);
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;

        fn phase() -> impl Strategy<Value = Phase> {
            proptest::sample::select(vec![Phase::Starting, Phase::Ready, Phase::Stopping])
        }

        proptest! {
            #[test]
            fn has_accounts_means_at_least_one(phase in phase(), accounts in any::<usize>()) {
                let status = Status { phase, accounts };
                prop_assert_eq!(status.has_accounts(), accounts > 0);
            }
        }
    }
}
