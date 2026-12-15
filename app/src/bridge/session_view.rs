//! What the `Session` object shows, computed from the core's [`Status`] (its phase) and its
//! [`Event::Accounts`](my_mail_core::Event::Accounts) list (how many accounts). Plain Rust, so it
//! is tested without Qt; the `QObject` only copies it into properties.
//!
//! The number of accounts comes from the list, not from `Status.accounts`: the screen is decided
//! from the same event that the Accounts model and `Toasts` act on, so what `Toasts` changes
//! after that event (an Undo's wait ending) is worked out against the same count (ARCHITECTURE
//! §9.1). The status's own count follows the list in a later event and would be one event late.

use my_mail_core::{Phase, Status};

/// The `Session` properties that follow the core.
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
    /// Whether the core's list has come yet: before it, the window cannot know which screen to
    /// show and shows none.
    pub(crate) accounts_known: bool,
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
    /// The view after the core's status: its phase. The count stays the list's.
    #[must_use]
    pub(crate) fn with_status(&self, status: &Status) -> Self {
        Self {
            status_text: status.phase.label(),
            ready: status.phase == Phase::Ready,
            ..self.clone()
        }
    }

    /// The view after the core's list of `accounts` accounts.
    #[must_use]
    pub(crate) fn with_accounts(&self, accounts: usize) -> Self {
        Self {
            account_count: i32::try_from(accounts).unwrap_or(i32::MAX),
            has_accounts: accounts > 0,
            accounts_known: true,
            ..self.clone()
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

/// What the window shows (ARCHITECTURE §9.2): nothing until the core is ready and has sent its
/// list, first start without accounts, and the accounts otherwise. `holds_accounts` (a removed
/// account whose Undo toast still shows, a sign-in started over the accounts) keeps the accounts
/// on screen (DESIGN §3.10: first start comes once the toast has gone).
pub(crate) fn screen(view: &SessionView, holds_accounts: bool) -> &'static str {
    if !view.ready || !view.accounts_known {
        ""
    } else if view.has_accounts || holds_accounts {
        "accounts"
    } else {
        "first-start"
    }
}

impl Default for SessionView {
    /// What the window shows before the core's first event arrives.
    fn default() -> Self {
        Self {
            status_text: Phase::Starting.label(),
            ready: false,
            account_count: 0,
            has_accounts: false,
            accounts_known: false,
        }
        .with_status(&Status::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(phase: Phase, accounts: usize) -> SessionView {
        SessionView::default()
            .with_status(&Status { phase, accounts: 0 })
            .with_accounts(accounts)
    }

    #[test]
    fn before_the_first_event_the_session_is_starting_without_accounts() {
        let initial = SessionView::default();
        assert_eq!(initial.status_text, Phase::Starting.label());
        assert!(!initial.ready);
        assert_eq!(initial.account_count, 0);
        assert!(!initial.has_accounts);
        assert!(!initial.accounts_known);
        assert_eq!(screen(&initial, false), "");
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
    fn the_count_is_the_lists_never_the_statuss() {
        let listed = view(Phase::Ready, 1);
        // A status that still says 0 (sent before the list that brought an account back) does
        // not take the account away.
        let after = listed.with_status(&Status {
            phase: Phase::Ready,
            accounts: 0,
        });
        assert_eq!(after.account_count, 1);
        assert!(after.has_accounts);
        assert_eq!(screen(&after, false), "accounts");
        let after = listed.with_status(&Status {
            phase: Phase::Ready,
            accounts: 7,
        });
        assert_eq!(after.account_count, 1);
    }

    #[test]
    fn no_screen_until_both_the_status_and_the_list_came() {
        let ready = SessionView::default().with_status(&Status {
            phase: Phase::Ready,
            accounts: 2,
        });
        assert_eq!(
            screen(&ready, false),
            "",
            "ready, but the list has not come"
        );
        assert_eq!(screen(&ready, true), "");
        let listed = SessionView::default().with_accounts(2);
        assert_eq!(screen(&listed, false), "", "listed, but not ready");
        assert_eq!(screen(&ready.with_accounts(2), false), "accounts");
        assert_eq!(screen(&listed.with_status(&Status::default()), false), "");
    }

    /// The Undo of the last account, in the order the events reach `Session` on Qt's thread: the
    /// list with the account back, then (queued by `Toasts` while handling that same list) the
    /// end of the wait, then the core's status. First start never shows in between.
    #[test]
    fn an_undo_never_shows_first_start_on_the_way() {
        let mut shown = Vec::new();
        // The removal: the list without the account, the toast holds the accounts.
        let empty = view(Phase::Ready, 0);
        shown.push(screen(&empty, true));
        // Undo pressed: still held until the core answers.
        shown.push(screen(&empty, true));
        // The list with it back reaches Session first (it was queued with the event)…
        let back = empty.with_accounts(1);
        shown.push(screen(&back, true));
        // …then the refresh `Toasts` queued when the wait ended…
        shown.push(screen(&back, false));
        // …then the status.
        let status = back.with_status(&Status {
            phase: Phase::Ready,
            accounts: 1,
        });
        shown.push(screen(&status, false));
        assert!(
            shown.iter().all(|screen| *screen == "accounts"),
            "{shown:?}"
        );
    }

    #[test]
    fn changes_name_exactly_the_properties_that_differ() {
        let starting = SessionView::default();
        assert!(!starting.changes_to(&starting.clone()).any());

        let ready = starting.with_status(&Status {
            phase: Phase::Ready,
            accounts: 0,
        });
        assert_eq!(
            starting.changes_to(&ready),
            Changes {
                status_text: true,
                ready: true,
                account_count: false,
                has_accounts: false,
            }
        );

        let with_account = ready.with_accounts(1);
        assert_eq!(
            ready.changes_to(&with_account),
            Changes {
                status_text: false,
                ready: false,
                account_count: true,
                has_accounts: true,
            }
        );

        let two = with_account.with_accounts(2);
        assert_eq!(
            with_account.changes_to(&two),
            Changes {
                account_count: true,
                ..Changes::default()
            }
        );
    }

    #[test]
    fn the_screen_follows_readiness_accounts_and_what_holds_them() {
        for held in [false, true] {
            assert_eq!(screen(&view(Phase::Starting, 0), held), "");
            assert_eq!(screen(&view(Phase::Starting, 2), held), "");
            assert_eq!(screen(&view(Phase::Stopping, 1), held), "");
            assert_eq!(screen(&view(Phase::Ready, 1), held), "accounts");
        }
        assert_eq!(screen(&view(Phase::Ready, 0), false), "first-start");
        assert_eq!(screen(&view(Phase::Ready, 0), true), "accounts");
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

        fn phase() -> impl Strategy<Value = Phase> {
            proptest::sample::select(vec![Phase::Starting, Phase::Ready, Phase::Stopping])
        }

        fn count() -> impl Strategy<Value = usize> {
            prop_oneof![0_usize..4, any::<usize>()]
        }

        proptest! {
            #[test]
            fn the_view_follows_the_status_and_the_list(
                phase in phase(),
                status_count in count(),
                accounts in count(),
            ) {
                let view = SessionView::default()
                    .with_status(&Status { phase, accounts: status_count })
                    .with_accounts(accounts);
                prop_assert_eq!(view.status_text, phase.label());
                prop_assert_eq!(view.ready, phase == Phase::Ready);
                prop_assert_eq!(view.has_accounts, accounts > 0);
                prop_assert!(view.account_count >= 0);
                prop_assert_eq!(
                    usize::try_from(view.account_count).unwrap(),
                    accounts.min(usize::try_from(i32::MAX).unwrap())
                );
                // The count and the flag never contradict each other.
                prop_assert_eq!(view.has_accounts, view.account_count > 0);
            }

            #[test]
            fn changes_flag_exactly_the_differing_properties(
                a in (phase(), count()),
                b in (phase(), count()),
            ) {
                let make = |(phase, accounts): (Phase, usize)| {
                    SessionView::default()
                        .with_status(&Status { phase, accounts: 0 })
                        .with_accounts(accounts)
                };
                let (a, b) = (make(a), make(b));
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
