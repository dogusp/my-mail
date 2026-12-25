//! What the `SignIn` object shows, computed from the core's [`SignInState`]. Plain Rust, so it is
//! tested without Qt; the `QObject` only copies it into properties (ARCHITECTURE §9.2).

use my_mail_core::{
    AccountId, AccountKind, AccountSummary, AddingCommand, Command, LocalProblem, OUR_CLIENT_ID,
    ParentWindow, Permission, PermissionCommand, SignInAttempt, SignInFailure, SignInState,
    SignInTarget, check_registration,
};

/// The line under a field of "Your IT team registered its own app?" that is not an id
/// (DESIGN §3.3).
pub(crate) const ID_PROBLEM: &str =
    "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx";

/// The state names the views draw (ARCHITECTURE §9.2).
pub(crate) mod state {
    pub(crate) const FIRST_START: &str = "first-start";
    pub(crate) const WAITING: &str = "waiting";
    pub(crate) const BROWSER_FAILED: &str = "browser-failed";
    pub(crate) const SIGNED_IN: &str = "signed-in";
    pub(crate) const CANCELLED: &str = "cancelled";
    pub(crate) const ALREADY_HERE: &str = "already-here";
    pub(crate) const OFFLINE: &str = "offline";
    pub(crate) const BLOCKED: &str = "blocked";
    pub(crate) const FAILED: &str = "failed";
    pub(crate) const KEYRING_LOCKED: &str = "keyring-locked";
    pub(crate) const NO_KEYRING: &str = "no-keyring";
    pub(crate) const NEEDS_CONSENT: &str = "needs-consent";
    pub(crate) const WRONG_ACCOUNT: &str = "wrong-account";
    pub(crate) const ACCOUNT_GONE: &str = "account-gone";
    pub(crate) const KEYRING_REFUSED: &str = "keyring-refused";
    pub(crate) const STORAGE_FAILED: &str = "storage-failed";
}

/// How a sign-in was started, so that "Try again" starts the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Start {
    /// my-mail's own registration.
    Ours,
    /// The organisation's own registration, as typed (already checked).
    Organisation {
        /// The application (client) id.
        client_id: String,
        /// The directory (tenant) id or domain.
        tenant: String,
    },
    /// An address: whose it is, the core finds out.
    Address(String),
    /// "Sign in again" for an account, as listed when it started: the cards about it (11, 12)
    /// name it, also when "Try again" starts it once more.
    Again(AccountSummary),
    /// An import, or a colleague's calendar, needs one more permission of the account.
    Further(AccountSummary, Permission),
}

impl Start {
    /// The account "Sign in again" is for; `None` when adding one.
    pub(crate) fn account(&self) -> Option<&AccountSummary> {
        match self {
            Self::Again(account) | Self::Further(account, _) => Some(account),
            Self::Ours | Self::Organisation { .. } | Self::Address(_) => None,
        }
    }

    /// The command that starts this sign-in as `attempt` for `window`.
    pub(crate) fn command(&self, attempt: SignInAttempt, window: ParentWindow) -> Command {
        match self {
            Self::Ours => Command::StartSignIn {
                attempt,
                target: SignInTarget::Ours,
                window,
            },
            Self::Organisation { client_id, tenant } => Command::StartSignIn {
                attempt,
                target: SignInTarget::Organisation {
                    client_id: client_id.clone(),
                    tenant: tenant.clone(),
                },
                window,
            },
            Self::Address(address) => Command::Adding(AddingCommand::Start {
                attempt,
                address: address.clone(),
                window,
            }),
            Self::Again(account) => Command::SignInAgain {
                attempt,
                account: account.id,
                window,
            },
            Self::Further(account, permission) => Command::Permission(PermissionCommand::Allow {
                attempt,
                account: account.id,
                permission: *permission,
                window,
            }),
        }
    }
}

/// "" when `text` (whitespace around it ignored) is an application (client) id, else
/// [`ID_PROBLEM`]. The core's own check decides.
pub(crate) fn client_id_problem(text: &str) -> &'static str {
    if check_registration(text.trim(), "common").client_id {
        ID_PROBLEM
    } else {
        ""
    }
}

/// "" when `text` is a directory (tenant) id or a domain, else [`ID_PROBLEM`].
pub(crate) fn tenant_problem(text: &str) -> &'static str {
    if check_registration(&OUR_CLIENT_ID.to_string(), text.trim()).tenant {
        ID_PROBLEM
    } else {
        ""
    }
}

/// The organisation's registration as typed, when both fields are ids.
pub(crate) fn organisation(client_id: &str, tenant: &str) -> Option<Start> {
    let (client_id, tenant) = (client_id.trim(), tenant.trim());
    check_registration(client_id, tenant)
        .is_empty()
        .then(|| Start::Organisation {
            client_id: client_id.to_owned(),
            tenant: tenant.to_owned(),
        })
}

/// "Work" or "Personal" (DESIGN §6), or "Mail server" where neither is known.
pub(crate) fn kind_word(kind: AccountKind) -> &'static str {
    kind.word().unwrap_or("Mail server")
}

/// The message for the IT team (DESIGN §3.3): what is before the page to approve on.
pub(crate) const CONSENT_LEAD: &str = "Hello, I would like to use my-mail, a free and open-source \
     mail program, with my work account. It needs an administrator's approval in Microsoft Entra ID, \
     once for our organisation. You can read what it asks for and approve it here:";
/// What it asks for, after that page.
pub(crate) const CONSENT_ASKS: &str = "It signs me in and keeps me signed in, and reads my \
     profile. It reads and writes my mail, calendar and contacts, sends mail as me, changes my \
     mailbox settings, and finds names and addresses in our directory. It acts only for the person \
     who signs in. The mail goes from Microsoft to that person's computer and nowhere else.";
/// The words just before the client id.
pub(crate) const CONSENT_ID_LABEL: &str = "Application (client) ID: ";
/// The message's last lines.
pub(crate) const CONSENT_CLOSE: &str = "Source code: github.com/dogusp/my-mail\nThank you.";

/// The page where an administrator approves this registration for the whole organisation.
pub(crate) fn consent_link(client_id: &str) -> String {
    format!("https://login.microsoftonline.com/organizations/adminconsent?client_id={client_id}")
}

/// The message for the IT team (DESIGN §3.3), with the client id they approve: what Copy
/// message copies. The card draws the same parts, with the page and the id in `mono`.
pub(crate) fn consent_message(client_id: &str) -> String {
    let link = consent_link(client_id);
    format!(
        "{CONSENT_LEAD}\n{link}\n{CONSENT_ASKS}\n{CONSENT_ID_LABEL}{client_id}\n{CONSENT_CLOSE}"
    )
}

/// The `SignIn` properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignInView {
    pub(crate) state: &'static str,
    pub(crate) authorize_url: String,
    pub(crate) error_summary: String,
    pub(crate) details: String,
    pub(crate) account_name: String,
    pub(crate) account_address: String,
    pub(crate) account_initials: String,
    pub(crate) account_kind: String,
    pub(crate) client_id: String,
    /// The message for the IT team with `client_id` (DESIGN §3.3): the card draws it and
    /// `copyConsentMessage` copies it, so what is copied is what is shown.
    pub(crate) consent_message: String,
    pub(crate) consent_link: String,
    /// The sign-in page's link exists and can be opened again or copied: false while a sign-in
    /// is starting (no link yet) and while it finishes (the link would start nothing now).
    pub(crate) link_ready: bool,
    /// State 6: the core tries again by itself when the connection is back (6), or the user
    /// does (6b).
    pub(crate) auto_retry: bool,
    /// The account "Go to it" shows (state 5).
    pub(crate) account: Option<AccountId>,
}

impl Default for SignInView {
    /// Before the core's first word: first start, with my-mail's own client id.
    fn default() -> Self {
        Self {
            state: state::FIRST_START,
            authorize_url: String::new(),
            error_summary: String::new(),
            details: String::new(),
            account_name: String::new(),
            account_address: String::new(),
            account_initials: String::new(),
            account_kind: String::new(),
            client_id: OUR_CLIENT_ID.to_string(),
            consent_message: consent_message(&OUR_CLIENT_ID.to_string()),
            consent_link: consent_link(&OUR_CLIENT_ID.to_string()),
            link_ready: false,
            auto_retry: false,
            account: None,
        }
    }
}

/// What the window does when a sign-in is over (`SignIn.finished`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finished {
    /// It ended with this account (added, signed in again, or "Go to it"): show it.
    Account(AccountId),
    /// It ended without one (Back, Cancel, or closed).
    Nothing,
}

impl SignInView {
    /// The view while a sign-in starts, before the core answers: state 1 without its links.
    /// "Sign in again" names its `account`, so the cards about it (11, 12) can show it; adding
    /// one names no one (no account of an earlier sign-in is left over).
    #[must_use]
    pub(crate) fn starting(&self, account: Option<&AccountSummary>) -> Self {
        let mut view = Self {
            state: state::WAITING,
            link_ready: false,
            auto_retry: false,
            ..self.clone()
        };
        match account {
            Some(account) => view.show_account(account),
            None => view.forget_account(),
        }
        view
    }

    /// The view after the core reported `next`, and whether that ends the sign-in on screen.
    /// What the new state does not carry keeps its last value, so a card that fades out does
    /// not change under the user's eyes.
    #[must_use]
    pub(crate) fn after(&self, next: &SignInState) -> (Self, Option<Finished>) {
        let mut view = self.clone();
        let mut finished = None;
        view.link_ready = false;
        view.state = match next {
            SignInState::Idle => {
                if self.state != state::FIRST_START {
                    finished = Some(Finished::Nothing);
                }
                state::FIRST_START
            }
            SignInState::WaitingForBrowser { url } => {
                view.authorize_url.clone_from(url);
                view.link_ready = true;
                state::WAITING
            }
            SignInState::BrowserNotOpened { url } => {
                view.authorize_url.clone_from(url);
                view.link_ready = true;
                state::BROWSER_FAILED
            }
            // The answer is in; state 1 stays on screen, without its links, while it is saved.
            SignInState::Finishing => state::WAITING,
            SignInState::SignedIn { account } => {
                view.show_account(account);
                finished = Some(Finished::Account(account.id));
                state::SIGNED_IN
            }
            SignInState::KeyringLocked => state::KEYRING_LOCKED,
            SignInState::NoKeyring => state::NO_KEYRING,
            SignInState::Failed(failure) => view.failed(failure),
        };
        (view, finished)
    }

    fn failed(&mut self, failure: &SignInFailure) -> &'static str {
        match failure {
            // Only reachable when a check was skipped: the fields are on the consent card.
            SignInFailure::InvalidRegistration(_) => state::NEEDS_CONSENT,
            SignInFailure::Cancelled => state::CANCELLED,
            SignInFailure::AlreadyAdded { existing } => {
                self.show_account(existing);
                state::ALREADY_HERE
            }
            // 6 when the core tries again by itself once the connection is back, 6b when not.
            SignInFailure::Offline {
                retries_when_online,
            } => {
                self.auto_retry = *retries_when_online;
                state::OFFLINE
            }
            SignInFailure::Blocked {
                summary, details, ..
            } => {
                self.error_summary.clone_from(summary);
                self.details.clone_from(details);
                state::BLOCKED
            }
            SignInFailure::AdminApprovalNeeded { client_id, details } => {
                // The registration the administrator approves: ours, or the organisation's own.
                self.client_id.clone_from(client_id);
                self.consent_message = consent_message(client_id);
                self.consent_link = consent_link(client_id);
                self.details.clone_from(details);
                state::NEEDS_CONSENT
            }
            SignInFailure::WrongAccount { expected } => {
                self.show_account(expected);
                state::WRONG_ACCOUNT
            }
            // The account is the one "Sign in again" was started for (`starting`).
            SignInFailure::AccountGone => state::ACCOUNT_GONE,
            SignInFailure::Local { problem, details } => {
                self.details.clone_from(details);
                match problem {
                    LocalProblem::Keyring => state::KEYRING_REFUSED,
                    // Microsoft's sign-in reads nothing first.
                    LocalProblem::KeyringUnread => state::FAILED,
                    LocalProblem::Storage => state::STORAGE_FAILED,
                }
            }
            SignInFailure::Other { details } => {
                self.details.clone_from(details);
                state::FAILED
            }
        }
    }

    fn forget_account(&mut self) {
        self.account_name.clear();
        self.account_address.clear();
        self.account_initials.clear();
        self.account_kind.clear();
        self.account = None;
    }

    fn show_account(&mut self, account: &AccountSummary) {
        self.account_name.clone_from(&account.display_name);
        self.account_address.clone_from(&account.address);
        self.account_initials.clone_from(&account.initials);
        kind_word(account.kind).clone_into(&mut self.account_kind);
        self.account = Some(account.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER_CLIENT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    fn summary(name: &str, address: &str, kind: AccountKind) -> AccountSummary {
        AccountSummary {
            id: AccountId::random(),
            display_name: name.to_owned(),
            address: address.to_owned(),
            initials: "AM".to_owned(),
            kind,
            server: None,
            own_registration: false,
            needs_sign_in: false,
        }
    }

    fn after(state: &SignInState) -> SignInView {
        SignInView::default().after(state).0
    }

    #[test]
    fn the_first_view_is_first_start_with_our_client_id() {
        let view = SignInView::default();
        assert_eq!(view.state, "first-start");
        assert_eq!(view.client_id, OUR_CLIENT_ID.to_string());
        assert_eq!(view.account, None);
        assert!(!view.link_ready);
        assert!(!view.auto_retry);
    }

    #[test]
    fn offline_says_who_tries_again() {
        let retrying = after(&SignInState::Failed(SignInFailure::Offline {
            retries_when_online: true,
        }));
        assert_eq!(retrying.state, "offline");
        assert!(retrying.auto_retry);
        // The portal went away: the same state again, without the retry.
        let (manual, _) = retrying.after(&SignInState::Failed(SignInFailure::Offline {
            retries_when_online: false,
        }));
        assert_eq!(manual.state, "offline");
        assert!(!manual.auto_retry);
    }

    #[test]
    fn a_local_failure_carries_its_details() {
        for (problem, name) in [
            (LocalProblem::Keyring, "keyring-refused"),
            (LocalProblem::Storage, "storage-failed"),
        ] {
            let view = after(&SignInState::Failed(SignInFailure::Local {
                problem,
                details: "disk full · 2026-12-15 13:42:07 UTC".into(),
            }));
            assert_eq!(view.state, name);
            assert_eq!(view.details, "disk full · 2026-12-15 13:42:07 UTC");
        }
    }

    #[test]
    fn every_core_state_has_its_name() {
        let account = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::Personal,
        );
        let cases = [
            (SignInState::Idle, "first-start"),
            (
                SignInState::WaitingForBrowser { url: "u".into() },
                "waiting",
            ),
            (
                SignInState::BrowserNotOpened { url: "u".into() },
                "browser-failed",
            ),
            (SignInState::Finishing, "waiting"),
            (
                SignInState::SignedIn {
                    account: account.clone(),
                },
                "signed-in",
            ),
            (SignInState::KeyringLocked, "keyring-locked"),
            (SignInState::NoKeyring, "no-keyring"),
            (SignInState::Failed(SignInFailure::Cancelled), "cancelled"),
            (
                SignInState::Failed(SignInFailure::AlreadyAdded {
                    existing: account.clone(),
                }),
                "already-here",
            ),
            (
                SignInState::Failed(SignInFailure::Offline {
                    retries_when_online: true,
                }),
                "offline",
            ),
            (
                SignInState::Failed(SignInFailure::Local {
                    problem: LocalProblem::Keyring,
                    details: "d".into(),
                }),
                "keyring-refused",
            ),
            (
                SignInState::Failed(SignInFailure::Local {
                    problem: LocalProblem::Storage,
                    details: "d".into(),
                }),
                "storage-failed",
            ),
            (
                SignInState::Failed(SignInFailure::Blocked {
                    code: 53003,
                    summary: "s".into(),
                    details: "d".into(),
                }),
                "blocked",
            ),
            (
                SignInState::Failed(SignInFailure::AdminApprovalNeeded {
                    client_id: OTHER_CLIENT.into(),
                    details: "d".into(),
                }),
                "needs-consent",
            ),
            (
                SignInState::Failed(SignInFailure::WrongAccount {
                    expected: account.clone(),
                }),
                "wrong-account",
            ),
            (
                SignInState::Failed(SignInFailure::AccountGone),
                "account-gone",
            ),
            (
                SignInState::Failed(SignInFailure::InvalidRegistration(
                    my_mail_core::RegistrationProblems {
                        client_id: true,
                        tenant: false,
                    },
                )),
                "needs-consent",
            ),
            (
                SignInState::Failed(SignInFailure::Other {
                    details: "d".into(),
                }),
                "failed",
            ),
        ];
        for (core, name) in cases {
            assert_eq!(after(&core.clone()).state, name, "{core:?}");
        }
    }

    #[test]
    fn the_links_are_offered_only_while_the_page_waits() {
        let waiting = after(&SignInState::WaitingForBrowser {
            url: "https://login.example.com/a".into(),
        });
        assert_eq!(waiting.authorize_url, "https://login.example.com/a");
        assert!(waiting.link_ready);
        let (failed, _) = waiting.after(&SignInState::BrowserNotOpened {
            url: "https://login.example.com/b".into(),
        });
        assert_eq!(failed.authorize_url, "https://login.example.com/b");
        assert!(failed.link_ready);
        // Finishing keeps state 1 on screen, without its links.
        let (finishing, finished) = failed.after(&SignInState::Finishing);
        assert_eq!(finishing.state, "waiting");
        assert!(!finishing.link_ready);
        assert_eq!(finished, None);
        // Starting: state 1 before the core has a link.
        let starting = SignInView::default().starting(None);
        assert_eq!(starting.state, "waiting");
        assert!(!starting.link_ready);
        let (keyring, _) = waiting.after(&SignInState::KeyringLocked);
        assert!(!keyring.link_ready);
    }

    #[test]
    fn a_sign_in_is_over_when_it_signed_in_or_went_back_to_idle() {
        let account = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::Personal,
        );
        let waiting = SignInView::default().starting(None);
        let (_, finished) = waiting.after(&SignInState::SignedIn {
            account: account.clone(),
        });
        assert_eq!(finished, Some(Finished::Account(account.id)));
        let (idle, finished) = waiting.after(&SignInState::Idle);
        assert_eq!(finished, Some(Finished::Nothing));
        // Idle again is not a second ending.
        assert_eq!(idle.after(&SignInState::Idle).1, None);
        for state in [
            SignInState::Finishing,
            SignInState::KeyringLocked,
            SignInState::Failed(SignInFailure::Cancelled),
            SignInState::Failed(SignInFailure::Offline {
                retries_when_online: false,
            }),
            SignInState::Failed(SignInFailure::AlreadyAdded { existing: account }),
        ] {
            assert_eq!(waiting.after(&state).1, None, "{state:?}");
        }
    }

    #[test]
    fn blocked_and_failed_carry_their_texts() {
        let blocked = after(&SignInState::Failed(SignInFailure::Blocked {
            code: 53003,
            summary: "AADSTS53003 · Access blocked by Conditional Access".into(),
            details: "all of it".into(),
        }));
        assert_eq!(
            blocked.error_summary,
            "AADSTS53003 · Access blocked by Conditional Access"
        );
        assert_eq!(blocked.details, "all of it");
        let failed = after(&SignInState::Failed(SignInFailure::Other {
            details: "token endpoint: HTTP 500".into(),
        }));
        assert_eq!(failed.details, "token endpoint: HTTP 500");
    }

    #[test]
    fn a_wrong_or_gone_account_is_named() {
        let expected = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::Personal,
        );
        let wrong = after(&SignInState::Failed(SignInFailure::WrongAccount {
            expected: expected.clone(),
        }));
        assert_eq!(wrong.account_name, "Alex Morgan");
        assert_eq!(wrong.account, Some(expected.id));
        // "Sign in again" named its account when it started; the core's answer does not.
        let again = SignInView::default().starting(Some(&expected));
        assert_eq!(again.account_address, "alex.morgan@example.com");
        let (gone, _) = again.after(&SignInState::Failed(SignInFailure::AccountGone));
        assert_eq!(gone.state, "account-gone");
        assert_eq!(gone.account_name, "Alex Morgan");
        assert_eq!(gone.account_kind, "Personal");
    }

    #[test]
    fn the_consent_card_names_the_registration_to_approve() {
        // Ours.
        let ours = after(&SignInState::Failed(SignInFailure::AdminApprovalNeeded {
            client_id: OUR_CLIENT_ID.to_string(),
            details: String::new(),
        }));
        assert_eq!(ours.client_id, OUR_CLIENT_ID.to_string());
        assert!(
            ours.consent_message
                .contains(&format!("Application (client) ID: {OUR_CLIENT_ID}\n"))
        );
        assert_eq!(SignInView::default().consent_message, ours.consent_message);
        // The organisation's own: the message names it, not ours.
        let (theirs, _) = ours.after(&SignInState::Failed(SignInFailure::AdminApprovalNeeded {
            client_id: OTHER_CLIENT.into(),
            details: String::new(),
        }));
        assert_eq!(theirs.client_id, OTHER_CLIENT);
        let message = theirs.consent_message.clone();
        assert_eq!(message, consent_message(OTHER_CLIENT));
        assert!(message.contains(OTHER_CLIENT), "{message}");
        assert!(!message.contains(&OUR_CLIENT_ID.to_string()), "{message}");
    }

    #[test]
    fn the_consent_message_is_worded_as_drawn() {
        assert_eq!(
            consent_message("X"),
            "Hello, I would like to use my-mail, a free and open-source mail program, with my work \
             account. It needs an administrator's approval in Microsoft Entra ID, once for our \
             organisation. You can read what it asks for and approve it here:\n\
             https://login.microsoftonline.com/organizations/adminconsent?client_id=X\n\
             It signs me in and keeps me signed in, and reads my profile. It reads and writes my \
             mail, calendar and contacts, sends mail as me, changes my mailbox settings, and finds \
             names and addresses in our directory. It acts only for the person who signs in. The \
             mail goes from Microsoft to that person's computer and nowhere else.\n\
             Application (client) ID: X\n\
             Source code: github.com/dogusp/my-mail\n\
             Thank you."
        );
    }

    /// An administrator approves what is asked for, so the message has to name all of it.
    #[test]
    fn the_consent_message_names_every_scope() {
        for scope in my_mail_auth::SCOPES {
            let words: &[&str] = match *scope {
                "openid" => &["signs me in"],
                "offline_access" => &["keeps me signed in"],
                "profile" | "User.Read" => &["reads my profile"],
                "Mail.ReadWrite" => &["reads and writes my mail"],
                "Calendars.ReadWrite" => &["reads and writes", "calendar"],
                "Mail.Send" => &["sends mail as me"],
                "MailboxSettings.ReadWrite" => &["changes my mailbox settings"],
                other => panic!("the message for the IT team has no words for {other}"),
            };
            for words in words {
                assert!(CONSENT_ASKS.contains(words), "{scope}: {words}");
            }
        }
    }

    #[test]
    fn an_account_in_a_state_is_shown_with_its_kind_and_id() {
        let account = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::WorkOrSchool,
        );
        for state in [
            SignInState::Failed(SignInFailure::AlreadyAdded {
                existing: account.clone(),
            }),
            SignInState::SignedIn {
                account: account.clone(),
            },
        ] {
            let view = after(&state);
            assert_eq!(view.account_name, "Alex Morgan");
            assert_eq!(view.account_address, "alex.morgan@example.com");
            assert_eq!(view.account_initials, "AM");
            assert_eq!(view.account_kind, "Work");
            assert_eq!(view.account, Some(account.id));
        }
        assert_eq!(kind_word(AccountKind::Personal), "Personal");
    }

    #[test]
    fn names_and_addresses_pass_through_unchanged_for_plain_text() {
        let hostile = summary(
            "<img src=x> & 'Bob'",
            "\"<b>x</b>\"@example.com",
            AccountKind::Personal,
        );
        let view = after(&SignInState::SignedIn { account: hostile });
        assert_eq!(view.account_name, "<img src=x> & 'Bob'");
        assert_eq!(view.account_address, "\"<b>x</b>\"@example.com");
    }

    #[test]
    fn ids_are_checked_by_the_core() {
        assert_eq!(client_id_problem(OTHER_CLIENT), "");
        assert_eq!(client_id_problem(&format!("  {OTHER_CLIENT}\n")), "");
        assert_eq!(client_id_problem("contoso.onmicrosoft.com"), ID_PROBLEM);
        assert_eq!(client_id_problem(""), ID_PROBLEM);
        assert_eq!(client_id_problem("not an id"), ID_PROBLEM);
        assert_eq!(tenant_problem(OTHER_CLIENT), "");
        assert_eq!(tenant_problem("contoso.onmicrosoft.com"), "");
        assert_eq!(tenant_problem(" example.org "), "");
        assert_eq!(tenant_problem(""), ID_PROBLEM);
        assert_eq!(tenant_problem("not a domain"), ID_PROBLEM);
        assert_eq!(
            tenant_problem("xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"),
            ID_PROBLEM
        );
    }

    #[test]
    fn only_a_checked_registration_starts() {
        assert_eq!(
            organisation(&format!(" {OTHER_CLIENT} "), " contoso.onmicrosoft.com "),
            Some(Start::Organisation {
                client_id: OTHER_CLIENT.into(),
                tenant: "contoso.onmicrosoft.com".into(),
            })
        );
        assert_eq!(organisation("nope", "contoso.onmicrosoft.com"), None);
        assert_eq!(organisation(OTHER_CLIENT, "not a domain"), None);
    }

    #[test]
    fn each_start_becomes_its_command() {
        let window = ParentWindow::x11(0x2a);
        let attempt = SignInAttempt::next();
        assert_eq!(
            Start::Ours.command(attempt, window.clone()),
            Command::StartSignIn {
                attempt,
                target: SignInTarget::Ours,
                window: window.clone()
            }
        );
        assert_eq!(
            Start::Organisation {
                client_id: "c".into(),
                tenant: "t".into()
            }
            .command(attempt, ParentWindow::none()),
            Command::StartSignIn {
                attempt,
                target: SignInTarget::Organisation {
                    client_id: "c".into(),
                    tenant: "t".into()
                },
                window: ParentWindow::none()
            }
        );
        let again = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::Personal,
        );
        assert_eq!(
            Start::Again(again.clone()).command(attempt, window.clone()),
            Command::SignInAgain {
                attempt,
                account: again.id,
                window: window.clone()
            }
        );
        assert_eq!(
            Start::Further(again.clone(), Permission::Contacts).command(attempt, window.clone()),
            Command::Permission(PermissionCommand::Allow {
                attempt,
                account: again.id,
                permission: Permission::Contacts,
                window
            })
        );
        assert_eq!(
            Start::Further(again.clone(), Permission::Contacts).account(),
            Some(&again)
        );
        assert_eq!(Start::Again(again.clone()).account(), Some(&again));
        assert_eq!(Start::Ours.account(), None);
    }

    #[test]
    fn an_add_that_meets_account_gone_names_no_one() {
        let earlier = summary(
            "Alex Morgan",
            "alex.morgan@example.com",
            AccountKind::Personal,
        );
        // "Sign in again" for Alex ended on a card that named Alex…
        let (wrong, _) =
            SignInView::default()
                .starting(Some(&earlier))
                .after(&SignInState::Failed(SignInFailure::WrongAccount {
                    expected: earlier.clone(),
                }));
        assert_eq!(wrong.account_name, "Alex Morgan");
        // …then an add starts: it names no one, and neither does its "account gone" card.
        let adding = wrong.starting(None);
        assert_eq!(adding.account_name, "");
        assert_eq!(adding.account_address, "");
        assert_eq!(adding.account_initials, "");
        assert_eq!(adding.account_kind, "");
        assert_eq!(adding.account, None);
        let (gone, _) = adding.after(&SignInState::Failed(SignInFailure::AccountGone));
        assert_eq!(gone.state, "account-gone");
        assert_eq!(gone.account_name, "");
        assert_eq!(gone.account_address, "");
        assert_eq!(gone.account, None);
    }

    #[test]
    fn starting_clears_what_belonged_to_the_last_state() {
        let offline = after(&SignInState::Failed(SignInFailure::Offline {
            retries_when_online: true,
        }));
        let starting = offline.starting(None);
        assert_eq!(starting.state, "waiting");
        assert!(!starting.link_ready);
        assert!(!starting.auto_retry);
    }

    #[test]
    fn values_a_state_does_not_carry_stay_as_they_were() {
        let blocked = after(&SignInState::Failed(SignInFailure::Blocked {
            code: 1,
            summary: "kept".into(),
            details: "kept too".into(),
        }));
        let (idle, _) = blocked.after(&SignInState::Idle);
        assert_eq!(idle.state, "first-start");
        assert_eq!(idle.error_summary, "kept");
        assert_eq!(idle.details, "kept too");
    }
}
