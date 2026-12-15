//! What the `Session` object shows, computed from the core's [`Status`]. Plain Rust, so it is
//! tested without Qt; the `QObject` only copies it into properties.

use my_mail_core::Status;

/// The `Session` properties that follow the core's status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionView {
    /// The status bar's text.
    pub(crate) status_text: &'static str,
    /// Whether the core accepts commands.
    pub(crate) ready: bool,
    /// The number of accounts, as QML's `int`.
    pub(crate) account_count: i32,
    /// Whether any account exists; without one the window shows the first-run screen.
    pub(crate) has_accounts: bool,
}

/// Which properties differ between two views, so that only those emit their change signal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per property is the point
pub(crate) struct Changes {
    pub(crate) status_text: bool,
    pub(crate) ready: bool,
    pub(crate) account_count: bool,
    pub(crate) has_accounts: bool,
}

impl Changes {
    pub(crate) fn any(self) -> bool {
        self.status_text || self.ready || self.account_count || self.has_accounts
    }
}

impl SessionView {
    pub(crate) fn from_status(status: &Status) -> Self {
        Self {
            status_text: status.phase.label(),
            ready: status.phase == my_mail_core::Phase::Ready,
            account_count: i32::try_from(status.accounts).unwrap_or(i32::MAX),
            has_accounts: status.has_accounts(),
        }
    }

    pub(crate) fn changes_to(&self, next: &Self) -> Changes {
        Changes {
            status_text: self.status_text != next.status_text,
            ready: self.ready != next.ready,
            account_count: self.account_count != next.account_count,
            has_accounts: self.has_accounts != next.has_accounts,
        }
    }
}

impl Default for SessionView {
    /// What the window shows before the core's first event arrives.
    fn default() -> Self {
        Self::from_status(&Status::default())
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::Phase;

    use super::*;

    fn view(phase: Phase, accounts: usize) -> SessionView {
        SessionView::from_status(&Status { phase, accounts })
    }

    #[test]
    fn before_the_first_event_the_session_is_starting_without_accounts() {
        let initial = SessionView::default();
        assert_eq!(initial.status_text, Phase::Starting.label());
        assert!(!initial.ready);
        assert_eq!(initial.account_count, 0);
        assert!(!initial.has_accounts);
    }

    #[test]
    fn only_the_ready_phase_is_ready() {
        assert!(!view(Phase::Starting, 0).ready);
        assert!(view(Phase::Ready, 0).ready);
        assert!(!view(Phase::Stopping, 0).ready);
    }

    #[test]
    fn the_status_text_is_the_phase_label() {
        for phase in [Phase::Starting, Phase::Ready, Phase::Stopping] {
            assert_eq!(view(phase, 0).status_text, phase.label());
        }
    }

    #[test]
    fn account_counts_map_to_qml_int_and_saturate() {
        assert_eq!(view(Phase::Ready, 3).account_count, 3);
        assert!(view(Phase::Ready, 3).has_accounts);
        let huge = view(Phase::Ready, usize::MAX);
        assert_eq!(huge.account_count, i32::MAX);
        assert!(huge.has_accounts);
        let edge = usize::try_from(i32::MAX).unwrap();
        assert_eq!(view(Phase::Ready, edge).account_count, i32::MAX);
    }

    #[test]
    fn changes_name_exactly_the_properties_that_differ() {
        let starting = SessionView::default();
        assert!(!starting.changes_to(&starting.clone()).any());

        let ready = view(Phase::Ready, 0);
        assert_eq!(
            starting.changes_to(&ready),
            Changes {
                status_text: true,
                ready: true,
                account_count: false,
                has_accounts: false,
            }
        );

        let with_account = view(Phase::Ready, 1);
        assert_eq!(
            ready.changes_to(&with_account),
            Changes {
                status_text: false,
                ready: false,
                account_count: true,
                has_accounts: true,
            }
        );

        let two = view(Phase::Ready, 2);
        assert_eq!(
            with_account.changes_to(&two),
            Changes {
                account_count: true,
                ..Changes::default()
            }
        );
    }

    #[test]
    fn changes_are_any_only_when_a_flag_is_set() {
        assert!(!Changes::default().any());
        for changes in [
            Changes {
                status_text: true,
                ..Changes::default()
            },
            Changes {
                ready: true,
                ..Changes::default()
            },
            Changes {
                account_count: true,
                ..Changes::default()
            },
            Changes {
                has_accounts: true,
                ..Changes::default()
            },
        ] {
            assert!(changes.any(), "{changes:?}");
        }
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        fn status() -> impl Strategy<Value = Status> {
            (
                proptest::sample::select(vec![Phase::Starting, Phase::Ready, Phase::Stopping]),
                prop_oneof![0_usize..4, any::<usize>()],
            )
                .prop_map(|(phase, accounts)| Status { phase, accounts })
        }

        proptest! {
            #[test]
            fn the_view_follows_the_status(status in status()) {
                let view = SessionView::from_status(&status);
                prop_assert_eq!(view.status_text, status.phase.label());
                prop_assert_eq!(view.ready, status.phase == Phase::Ready);
                prop_assert_eq!(view.has_accounts, status.accounts > 0);
                prop_assert!(view.account_count >= 0);
                prop_assert_eq!(
                    usize::try_from(view.account_count).unwrap(),
                    status.accounts.min(usize::try_from(i32::MAX).unwrap())
                );
                // The count and the flag never contradict each other.
                prop_assert_eq!(view.has_accounts, view.account_count > 0);
            }

            #[test]
            fn changes_flag_exactly_the_differing_properties(a in status(), b in status()) {
                let (a, b) = (SessionView::from_status(&a), SessionView::from_status(&b));
                let changes = a.changes_to(&b);
                prop_assert_eq!(changes.status_text, a.status_text != b.status_text);
                prop_assert_eq!(changes.ready, a.ready != b.ready);
                prop_assert_eq!(changes.account_count, a.account_count != b.account_count);
                prop_assert_eq!(changes.has_accounts, a.has_accounts != b.has_accounts);
                prop_assert_eq!(changes.any(), a != b);
                prop_assert_eq!(changes, b.changes_to(&a), "symmetric");
            }
        }
    }
}
