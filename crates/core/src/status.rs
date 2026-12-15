//! The core's status, as the interface shows it.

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

#[cfg(test)]
mod tests {
    use super::*;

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
