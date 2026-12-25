//! How it stands with the calendars, for the status bar while they are shown (DESIGN §3.30). Plain Rust, tested without Qt.

use my_mail_core::calendar::{AccountStatus, CalendarEvent, Stands, View};
use my_mail_core::{AccountId, CalendarId, Known, Timestamp, Trouble};

use super::calendar_text;
use super::mail_status_view::Standing;

/// What an event says of it: only so much goes to the bar, as a view can hold thousands of events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum News {
    Accounts(Vec<AccountStatus>),
    /// The changes the servers didn't take, and the account of each that is tried again later.
    Changes {
        failed: usize,
        again: Vec<AccountId>,
    },
    /// The calendars whose events are shown.
    Calendars(Vec<(CalendarId, AccountId)>),
    Shown {
        view: View,
        /// It is known that nothing is planned.
        is_empty: bool,
        /// The calendars that aren't read yet.
        not_here: Vec<CalendarId>,
    },
}

impl News {
    pub(crate) fn of(event: &CalendarEvent) -> Option<Self> {
        Some(match event {
            CalendarEvent::Status(status) => Self::Accounts(status.accounts.clone()),
            CalendarEvent::Changes(changes) => Self::Changes {
                failed: changes
                    .iter()
                    .filter(|one| matches!(one.stands, Stands::Failed(_)))
                    .count(),
                again: changes
                    .iter()
                    .filter(|one| {
                        matches!(
                            one.stands,
                            Stands::OnItsWay {
                                retry_at: Some(_),
                                ..
                            }
                        )
                    })
                    .map(|one| one.account)
                    .collect(),
            },
            CalendarEvent::Calendars(listed) => Self::Calendars(
                listed
                    .iter()
                    .filter(|one| !one.is_hidden && !one.is_going)
                    .map(|one| (one.id, one.account))
                    .collect(),
            ),
            CalendarEvent::Shown(view) => Self::Shown {
                view: view.view,
                is_empty: view.rows.is_empty()
                    && view.not_here.is_empty()
                    && matches!(view.known, Known::Current | Known::AsOf { .. }),
                not_here: view.not_here.clone(),
            },
            _ => return None,
        })
    }
}

/// What is known of the calendars.
#[derive(Debug, Default)]
pub(crate) struct CalendarStanding {
    is_shown: bool,
    accounts: Vec<AccountStatus>,
    calendars: Vec<(CalendarId, AccountId)>,
    not_here: Vec<CalendarId>,
    nothing: &'static str,
    failed: usize,
    again: Vec<AccountId>,
    is_checking: bool,
}

/// How it stands with the calendars of an account.
fn standing(status: &AccountStatus) -> Standing {
    match status.trouble {
        Some(Trouble::Offline) => Standing::Offline,
        Some(Trouble::SignInAgain) => Standing::NeedsSignIn,
        // The core leaves accounts without a calendar out.
        None | Some(Trouble::NoCalendar) if status.is_first_load => Standing::FirstLoad,
        None | Some(Trouble::NoCalendar) if status.is_reading => Standing::Syncing,
        None | Some(Trouble::NoCalendar) => Standing::Synced,
        Some(_) => Standing::Problem,
    }
}

impl CalendarStanding {
    pub(crate) fn take(&mut self, news: News) {
        match news {
            News::Accounts(accounts) => self.accounts = accounts,
            News::Changes { failed, again } => (self.failed, self.again) = (failed, again),
            News::Calendars(calendars) => self.calendars = calendars,
            News::Shown {
                view,
                is_empty,
                not_here,
            } => {
                self.not_here = not_here;
                self.nothing = if is_empty {
                    calendar_text::nothing_brief(view)
                } else {
                    ""
                };
            }
        }
    }

    /// The calendar stands in the place of mail, or doesn't. Once it comes back the core tells everything anew but the changes.
    pub(crate) fn set_shown(&mut self, is_shown: bool) {
        self.is_shown = is_shown;
        if !is_shown {
            self.accounts.clear();
            self.calendars.clear();
            self.not_here.clear();
            self.nothing = "";
        }
    }

    /// It is read what comes along with an event that is moved, or that is over.
    pub(crate) fn set_checking(&mut self, is_checking: bool) {
        self.is_checking = is_checking;
    }

    /// The same, where the user sees it.
    pub(crate) fn is_checking(&self) -> bool {
        self.is_shown && self.is_checking
    }

    /// The accounts, each with how it stands and whether nobody but its organisation can do something about it; none while the calendar isn't
    /// shown.
    pub(crate) fn accounts(&self) -> impl Iterator<Item = (Standing, bool, AccountId)> {
        self.accounts
            .iter()
            .filter(|_| self.is_shown)
            .map(|status| {
                let is_forbidden = status.trouble == Some(Trouble::Forbidden);
                (standing(status), is_forbidden, status.account)
            })
    }

    /// What is wrong with the calendars of this account.
    pub(crate) fn problem(&self, account: AccountId, name: &str) -> String {
        let status = self.accounts.iter().find(|one| one.account == account);
        match status.and_then(|status| status.trouble) {
            Some(Trouble::Forbidden) => {
                format!(
                    "{name} doesn't let my-mail use its calendar: your organisation decides that"
                )
            }
            Some(Trouble::KeyringLocked) => {
                format!("Unlock your system's keyring to update {name}")
            }
            // The others are no problems of their own (`standing`).
            None
            | Some(
                Trouble::NoAnswer | Trouble::Offline | Trouble::SignInAgain | Trouble::NoCalendar,
            ) => format!("Couldn't update the calendars of {name}"),
        }
    }

    /// "Getting your calendars… · Work, 2 of 4": the second of them is on its way.
    pub(crate) fn first_load(&self, account: AccountId, name: &str) -> String {
        let own = || self.calendars.iter().filter(|(_, of)| *of == account);
        let all = own().count();
        let missing = own().filter(|(id, _)| self.not_here.contains(id)).count();
        let count = if missing == 0 {
            String::new()
        } else {
            format!(", {} of {all}", all - missing + 1)
        };
        format!("Getting your calendars… · {name}{count}")
    }

    /// When the calendars that were checked longest ago were found up to date.
    pub(crate) fn synced_at(&self) -> Option<Timestamp> {
        self.accounts.iter().filter_map(|one| one.synced_at).min()
    }

    /// "Nothing this week"; empty where something is planned, or nobody knows yet.
    pub(crate) fn nothing(&self) -> &'static str {
        if self.is_shown { self.nothing } else { "" }
    }

    /// How many changes can't be sent now.
    pub(crate) fn held(&self) -> u32 {
        if !self.is_shown {
            return 0;
        }
        let stuck = |account: AccountId| {
            let mut accounts = self.accounts.iter();
            accounts.any(|one| one.account == account && one.trouble.is_some())
        };
        let waiting = self.accounts.iter().filter(|one| one.trouble.is_some());
        let waiting: usize = waiting.map(|one| one.waiting).sum();
        // Those of an account in trouble are counted already.
        let again = self.again.iter().filter(|account| !stuck(**account));
        count(waiting.saturating_add(again.count()))
    }

    /// How many changes the servers didn't take.
    pub(crate) fn failed(&self) -> u32 {
        if self.is_shown { count(self.failed) } else { 0 }
    }
}

fn count(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
#[path = "calendar_standing_tests.rs"]
mod tests;
