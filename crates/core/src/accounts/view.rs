//! What the interface is told about accounts and sign-in, and what it says back: the values of
//! the account commands and events. Everything here is plain data the bridge copies into Qt
//! properties; the words the interface shows for each state are its own (`docs/DESIGN.md` §3.3,
//! §3.10).
//!
//! These values carry addresses, names and Microsoft's error descriptions, which can name the
//! user, so their `Debug` output leaves them out: the core logs an event by its kind only, and a
//! value printed by accident shows no one.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_auth::Tenant;
use my_mail_discover::Provider;
use my_mail_model::{Account, AccountId, AccountKind, AppRegistration, ClientId, Identity};
use my_mail_net::Host;

/// What removing an account would lose for good: what only this computer has of it. The rest is on the
/// server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalFacts {
    /// The account.
    pub account: AccountSummary,
    /// How many changes the server does not have yet: those [`WaitingChanges`](crate::WaitingChanges)
    /// counts, "Mark all as read" where mail is still to come in, answers to invitations on their way,
    /// automatic replies that were not saved, and one for each mail being written that is not saved there as it is here. A mail in an
    /// open window does not count when there is another account: it goes on in that one.
    pub changes: u32,
    /// How many mails are in the Outbox, those that need the user included.
    pub unsent: u32,
    /// How many events were written and neither saved nor sent. Only this computer has them.
    pub event_drafts: u32,
    /// How many messages are snoozed. They are not lost, but nobody would bring them back: they would
    /// stay in the Snoozed folder.
    pub snoozed: u32,
}

impl RemovalFacts {
    /// Whether nothing would be lost: then the account is removed without a question.
    #[must_use]
    pub const fn loses_nothing(&self) -> bool {
        self.changes == 0 && self.unsent == 0 && self.event_drafts == 0 && self.snoozed == 0
    }
}

/// One account as the interface lists it (Settings → Accounts, the folder pane).
#[derive(Clone, PartialEq, Eq)]
pub struct AccountSummary {
    /// my-mail's id for the account; commands name the account by it.
    pub id: AccountId,
    /// The name to show; empty when the provider gave none (show the address alone then).
    pub display_name: String,
    /// The account's address.
    pub address: String,
    /// One or two letters for the avatar: the first letters of the first and last word of the
    /// name, or the first letter of the address when there is no name. Upper case.
    pub initials: String,
    /// Work or school, or personal: "Work · Microsoft 365" or "Personal · Outlook.com".
    pub kind: AccountKind,
    /// The mail server it is read at, for an account that has one: two of them are told apart by it.
    pub server: Option<String>,
    /// The account signs in through its organisation's own app registration ("· your
    /// organisation's own app registration").
    pub own_registration: bool,
    /// The account's sign-in no longer works ("Needs you to sign in again"): its refresh token
    /// was refused, or the keyring has none for it.
    pub needs_sign_in: bool,
}

impl AccountSummary {
    /// The provider whose mail server it is, if my-mail knows it.
    #[must_use]
    pub fn provider(&self) -> Option<Provider> {
        Provider::of_incoming(self.server.as_deref()?)
    }

    /// Whether its mail server is a program on this computer.
    #[must_use]
    pub fn is_on_this_computer(&self) -> bool {
        let host = self.server.as_deref().map(Host::new);
        matches!(host, Some(Ok(host)) if host.is_this_computer())
    }

    /// The summary of a stored account.
    pub(crate) fn of(account: &Account, needs_sign_in: bool) -> Self {
        Self {
            id: account.id,
            display_name: account.display_name.as_str().to_owned(),
            address: account.address.as_str().to_owned(),
            initials: initials(account.display_name.as_str(), account.address.as_str()),
            kind: account.kind(),
            server: match &account.identity {
                Identity::Mailbox(mailbox) => Some(mailbox.server().to_owned()),
                Identity::Microsoft(_) | Identity::Google(_) => None,
            },
            own_registration: matches!(account.registration, AppRegistration::Organisation { .. }),
            needs_sign_in,
        }
    }
}

impl fmt::Debug for AccountSummary {
    /// Without the name, the address and the initials.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountSummary")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("own_registration", &self.own_registration)
            .field("needs_sign_in", &self.needs_sign_in)
            .finish_non_exhaustive()
    }
}

/// The avatar's letters: the first letter of the first and of the last word of `name`, or the
/// first letter of `address` when the name has no letter. Words start at whitespace; a word that
/// starts with something else than a letter or digit (a bracket, a quote) uses its first one.
///
/// Always one or two characters, upper case where the letter has one: a letter that upper-cases
/// to several (`ß` to `SS`, `ŉ` to `ʼN`) gives the first upper-case one of them.
#[must_use]
pub fn initials(name: &str, address: &str) -> String {
    let first_letter = |word: &str| word.chars().find(|c| c.is_alphanumeric());
    let words: Vec<char> = name.split_whitespace().filter_map(first_letter).collect();
    let letters: Vec<char> = match words.as_slice() {
        [] => first_letter(address).into_iter().collect(),
        [only] => vec![*only],
        [first, .., last] => vec![*first, *last],
    };
    letters.into_iter().map(upper).collect()
}

/// `letter` in upper case, as one character.
fn upper(letter: char) -> char {
    let mut mapped = letter.to_uppercase();
    let first = mapped.next().unwrap_or(letter);
    if first.is_uppercase() {
        first
    } else {
        mapped.find(|c| c.is_uppercase()).unwrap_or(first)
    }
}

/// The number of a sign-in. Whoever starts one gives it a new one; what is said of it and what stops it carries the same,
/// so that what is late for a sign-in that is over does nothing to the one that came after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SignInAttempt(u64);

impl SignInAttempt {
    /// A number that no other sign-in of this run has.
    #[must_use]
    pub fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

/// Which app registration a new sign-in uses.
#[derive(Clone, PartialEq, Eq)]
pub enum SignInTarget {
    /// my-mail's own registration ("Add a Microsoft account").
    Ours,
    /// The organisation's own registration, as the user typed it ("Your IT team registered its
    /// own app?"): an application (client) id and a directory (tenant) id or domain.
    Organisation {
        /// "Application (client) ID", as typed.
        client_id: String,
        /// "Directory (tenant) ID", as typed: a GUID or a domain such as
        /// `contoso.onmicrosoft.com`.
        tenant: String,
    },
}

impl fmt::Debug for SignInTarget {
    /// The fields are what the user typed; they are left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ours => f.write_str("Ours"),
            Self::Organisation { .. } => f.write_str("Organisation { .. }"),
        }
    }
}

/// Which of the two fields of the organisation's registration is not an id, so the interface can
/// put the line under it and focus the first one (`docs/DESIGN.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegistrationProblems {
    /// The application (client) id is not a GUID.
    pub client_id: bool,
    /// The directory (tenant) id is neither a GUID nor a domain.
    pub tenant: bool,
}

impl RegistrationProblems {
    /// Whether both fields are fine.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !self.client_id && !self.tenant
    }
}

/// Checks what the user typed in "Your IT team registered its own app?", for the line under each
/// field as the user types. Whitespace around a pasted id is ignored. The same check runs when
/// [`Command::StartSignIn`](crate::Command::StartSignIn) arrives, so the interface never has to
/// decide anything itself.
#[must_use]
pub fn check_registration(client_id: &str, tenant: &str) -> RegistrationProblems {
    RegistrationProblems {
        client_id: client_id.parse::<ClientId>().is_err(),
        tenant: tenant.parse::<Tenant>().is_err(),
    }
}

/// The window the system browser is opened for, as the freedesktop portals name it: `x11:<XID in
/// hex>`, `wayland:<xdg-foreign handle>`, or nothing. With it, the desktop can put the browser in
/// front of the right window; without it, the browser still opens.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParentWindow(String);

impl ParentWindow {
    /// No parent window.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// An X11 window, by its id.
    #[must_use]
    pub fn x11(window: u64) -> Self {
        Self(format!("x11:{window:x}"))
    }

    /// A Wayland surface, by the handle `xdg-foreign` exported for it.
    #[must_use]
    pub fn wayland(handle: &str) -> Self {
        Self(format!("wayland:{handle}"))
    }

    /// The identifier as the portal takes it; empty for none.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where a sign-in is: the card of `docs/DESIGN.md` §3.3 to show. Sent as
/// [`Event::SignIn`](crate::Event::SignIn) whenever it changes.
#[derive(Clone, PartialEq, Eq)]
pub enum SignInState {
    /// No sign-in is in progress (after Cancel or Back): first start, or the dialog closes.
    Idle,
    /// State 1, "Finish signing in in your browser": the page is open in the browser, and the
    /// core waits as long as it takes. "Open it again" is
    /// [`Command::OpenSignInPage`](crate::Command::OpenSignInPage); "Copy the link" copies `url`.
    WaitingForBrowser {
        /// The full sign-in address, for copying into another browser. It carries no secret, but
        /// for "sign in again" it names the account (its address is the login hint).
        url: String,
    },
    /// State 2, "Couldn't open your browser": the copy box with `url`, the spinner (the core
    /// still waits), and "Try the browser again"
    /// ([`Command::OpenSignInPage`](crate::Command::OpenSignInPage)).
    BrowserNotOpened {
        /// The full sign-in address.
        url: String,
    },
    /// The browser came back and the core is finishing (redeeming the code, saving the sign-in).
    /// Shown as state 1 **without** its two links ("Open it again", "Copy the link"): the page has
    /// been answered, and [`Command::OpenSignInPage`](crate::Command::OpenSignInPage) is ignored
    /// now. The interface must not show it as `WaitingForBrowser`.
    Finishing,
    /// State 3, "Getting your mail…": the account was added, or signed in again.
    SignedIn {
        /// The account.
        account: AccountSummary,
    },
    /// State 9, "Unlock your keyring to finish": the sign-in is held in memory only until
    /// [`Command::ContinueSignIn`](crate::Command::ContinueSignIn) (stores it; asks to unlock
    /// again if still locked) or [`Command::CancelSignIn`](crate::Command::CancelSignIn) (drops
    /// it).
    KeyringLocked,
    /// State 10, "my-mail needs a keyring": nothing was kept; the user signs in again after
    /// starting one.
    NoKeyring,
    /// The sign-in ended without an account.
    Failed(SignInFailure),
}

impl fmt::Debug for SignInState {
    /// Without the address (it can carry a login hint) and the account.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Idle => f.write_str("Idle"),
            Self::WaitingForBrowser { .. } => f.write_str("WaitingForBrowser { .. }"),
            Self::BrowserNotOpened { .. } => f.write_str("BrowserNotOpened { .. }"),
            Self::Finishing => f.write_str("Finishing"),
            Self::SignedIn { account } => f
                .debug_struct("SignedIn")
                .field("account", account)
                .finish(),
            Self::KeyringLocked => f.write_str("KeyringLocked"),
            Self::NoKeyring => f.write_str("NoKeyring"),
            Self::Failed(failure) => f.debug_tuple("Failed").field(failure).finish(),
        }
    }
}

/// Why a sign-in ended without an account, sorted by what the user can do.
#[derive(Clone, PartialEq, Eq)]
pub enum SignInFailure {
    /// The organisation's registration as typed is not usable; nothing was started. The
    /// interface shows the line under each named field.
    InvalidRegistration(RegistrationProblems),
    /// State 4, "Sign-in was cancelled": the user cancelled on Microsoft's page.
    Cancelled,
    /// State 5, "This account is already in my-mail".
    AlreadyAdded {
        /// The account that is already here ("Go to it").
        existing: AccountSummary,
    },
    /// State 6, "You're offline": Microsoft could not be reached.
    Offline {
        /// The sign-in starts again by itself, once, when the desktop's network monitor says the
        /// connection is back: the card says "my-mail tries again by itself when the connection
        /// is back". `false` when nothing will (no network monitor portal, or this was the
        /// repetition already): the card offers "Try again" only. While it is `true`, the retry
        /// stays armed until [`Command::CancelSignIn`](crate::Command::CancelSignIn) or another
        /// sign-in command, so the interface sends `CancelSignIn` when the card closes; if the
        /// portal goes away meanwhile, the state is sent again with `false`.
        retries_when_online: bool,
    },
    /// State 7, "Your organisation's rules don't allow signing in from here".
    Blocked {
        /// The `AADSTS` code.
        code: u32,
        /// The copy box: `AADSTS53003 · ` and the first sentence of Microsoft's description.
        summary: String,
        /// Everything Microsoft said, for the IT team.
        details: String,
    },
    /// "Your organisation needs to approve my-mail first", with the message for the IT team.
    AdminApprovalNeeded {
        /// The application (client) id the administrator approves, for the message.
        client_id: String,
        /// Microsoft's answer, for "Details".
        details: String,
    },
    /// "Sign in again" was answered with a different account than the one it was for; nothing
    /// was changed.
    WrongAccount {
        /// The account the sign-in was for.
        expected: AccountSummary,
    },
    /// "Sign in again" (or an add) for an account that was removed meanwhile; nothing was
    /// changed.
    AccountGone,
    /// Something on this computer failed while the sign-in was saved: the mail database or the
    /// keyring (not Microsoft, and not the network). Nothing of the sign-in was kept.
    Local {
        /// Which part failed.
        problem: LocalProblem,
        /// The failure and its causes, and the time in UTC, for "Details" and "Copy details";
        /// never a token or a path.
        details: String,
    },
    /// State 8, "Couldn't sign in", with the technical lines for "Details" and "Copy details".
    Other {
        /// Endpoint and HTTP status, OAuth error, `AADSTS` code and message, trace and
        /// correlation ids, and the time in UTC; never a token.
        details: String,
    },
}

impl fmt::Debug for SignInFailure {
    /// Microsoft's texts can name the account; they are left out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRegistration(problems) => f
                .debug_tuple("InvalidRegistration")
                .field(problems)
                .finish(),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::AlreadyAdded { existing } => f
                .debug_struct("AlreadyAdded")
                .field("existing", existing)
                .finish(),
            Self::Offline {
                retries_when_online,
            } => f
                .debug_struct("Offline")
                .field("retries_when_online", retries_when_online)
                .finish(),
            Self::Blocked { code, .. } => f
                .debug_struct("Blocked")
                .field("code", code)
                .finish_non_exhaustive(),
            Self::AdminApprovalNeeded { client_id, .. } => f
                .debug_struct("AdminApprovalNeeded")
                .field("client_id", client_id)
                .finish_non_exhaustive(),
            Self::WrongAccount { expected } => f
                .debug_struct("WrongAccount")
                .field("expected", expected)
                .finish(),
            Self::AccountGone => f.write_str("AccountGone"),
            Self::Local { problem, .. } => f
                .debug_struct("Local")
                .field("problem", problem)
                .finish_non_exhaustive(),
            Self::Other { .. } => f.write_str("Other { .. }"),
        }
    }
}

/// The part of this computer that failed (see [`SignInFailure::Local`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalProblem {
    /// The keyring (the Secret Service) failed; not locked and not missing, which have states of
    /// their own (9 and 10).
    Keyring,
    /// The same before anybody signed in: what it holds could not be read.
    KeyringUnread,
    /// The mail database failed (the disk, its permissions, a damaged file).
    Storage,
}

/// What the user did to an account when it failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountAction {
    /// Moving it in the list: the list is back as it was.
    Move,
    /// Removing it: the account is still there (marking it failed), or its removal could not be
    /// finished and is tried again at the next start (it stays hidden meanwhile).
    Remove,
    /// Undoing its removal: it stays removed (the database refused, or the removal was already
    /// finished or being finished: Undo came too late).
    Undo,
}

/// Whether the sign-ins of the accounts can be read from the system's keyring: the bar over the list
/// (`docs/DESIGN.md` §3.48). Sent as [`Event::Keyring`](crate::Event::Keyring). What is on this computer can be read and
/// changed in every state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyringState {
    /// They can: no bar.
    #[default]
    Open,
    /// my-mail was updated, and the system asks the user whether the new version may read them: macOS only. The card "macOS will ask for your
    /// password" (`docs/DESIGN.md` §3.46) comes first. "Continue" is [`Command::UnlockKeyring`](crate::Command::UnlockKeyring), which brings
    /// the system's question up, and "Not now" [`Command::LeaveKeyring`](crate::Command::LeaveKeyring).
    NewVersion,
    /// The keyring is locked: "Unlock…" is [`Command::UnlockKeyring`](crate::Command::UnlockKeyring).
    Locked,
    /// The user pressed "Unlock…" and it is locked still. my-mail doesn't ask again by itself.
    StillLocked,
    /// No keyring runs, which happens on Linux only: "Try again" is
    /// [`Command::UnlockKeyring`](crate::Command::UnlockKeyring) too.
    Missing,
}

/// An account action that failed, for an error toast.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountsProblem {
    /// What failed.
    pub action: AccountAction,
    /// The account it was about.
    pub account: AccountSummary,
    /// Why, in plain words (the database's or the keyring's error, never a path or a token).
    pub details: String,
}

impl fmt::Debug for AccountsProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountsProblem")
            .field("action", &self.action)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{DisplayName, IdentityKey, TenantId, Timestamp};
    use proptest::prelude::*;

    use super::*;

    fn account(name: &str, address: &str, tenant: TenantId) -> Account {
        Account {
            id: AccountId::random(),
            identity: IdentityKey {
                tenant_id: tenant,
                object_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            }
            .into(),
            address: address.parse().unwrap(),
            display_name: DisplayName::new(name),
            registration: AppRegistration::MyMail,
            access: my_mail_model::MailAccess::Graph,
            added_at: Timestamp::from_unix_millis(0),
            position: 0,
            removal_pending: false,
        }
    }

    #[test]
    fn initials_come_from_the_name_or_else_the_address() {
        for (name, address, expected) in [
            ("Alex Morgan", "alex@example.com", "AM"),
            ("alex", "alex@example.com", "A"),
            ("Mary Ann van der Berg", "m@example.com", "MB"),
            ("", "sam.lee@example.org", "S"),
            ("   ", "sam.lee@example.org", "S"),
            ("(IT) Desk", "it@example.com", "ID"),
            ("Ölçer Ürün", "o@example.com", "ÖÜ"),
            ("名前 太郎", "n@example.com", "名太"),
            ("ß straße", "s@example.com", "SS"),
            ("ŉ", "n@example.com", "N"),
            ("ǆ x", "d@example.com", "ǄX"),
            ("ﬃ", "f@example.com", "F"),
            ("— —", "9lives@example.com", "9"),
            ("", "\"--\"@example.com", "E"),
        ] {
            assert_eq!(initials(name, address), expected, "{name:?} {address:?}");
        }
    }

    #[test]
    fn a_summary_carries_what_the_row_shows() {
        let work: TenantId = "99999999-8888-4777-8666-555555555555".parse().unwrap();
        let mut stored = account("Sam Lee", "sam.lee@example.org", work);
        stored.registration = AppRegistration::Organisation {
            client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".parse().unwrap(),
            tenant_id: work,
        };
        let summary = AccountSummary::of(&stored, true);
        assert_eq!(summary.id, stored.id);
        assert_eq!(summary.display_name, "Sam Lee");
        assert_eq!(summary.address, "sam.lee@example.org");
        assert_eq!(summary.initials, "SL");
        assert_eq!(summary.kind, AccountKind::WorkOrSchool);
        assert!(summary.own_registration);
        assert!(summary.needs_sign_in);

        let personal = AccountSummary::of(
            &account("", "someone@example.com", TenantId::PERSONAL_ACCOUNTS),
            false,
        );
        assert_eq!(personal.kind, AccountKind::Personal);
        assert!(!personal.own_registration);
        assert!(!personal.needs_sign_in);
        assert_eq!(personal.initials, "S");
    }

    #[test]
    fn debug_output_names_no_one() {
        let summary = AccountSummary::of(
            &account(
                "Private Person",
                "private.person@example.com",
                TenantId::PERSONAL_ACCOUNTS,
            ),
            false,
        );
        let url = "https://login.example/authorize?login_hint=private.person%40example.com";
        let shown = [
            format!("{summary:?}"),
            format!(
                "{:?}",
                SignInState::WaitingForBrowser {
                    url: url.to_owned()
                }
            ),
            format!(
                "{:?}",
                SignInState::BrowserNotOpened {
                    url: url.to_owned()
                }
            ),
            format!(
                "{:?}",
                SignInState::SignedIn {
                    account: summary.clone()
                }
            ),
            format!(
                "{:?}",
                SignInFailure::Blocked {
                    code: 53003,
                    summary: "AADSTS53003 · private.person".to_owned(),
                    details: "private.person".to_owned(),
                }
            ),
            format!(
                "{:?}",
                SignInFailure::Other {
                    details: "private.person".to_owned()
                }
            ),
            format!(
                "{:?}",
                SignInFailure::Local {
                    problem: LocalProblem::Storage,
                    details: "private.person".to_owned()
                }
            ),
            format!(
                "{:?}",
                SignInFailure::AlreadyAdded {
                    existing: summary.clone()
                }
            ),
            format!(
                "{:?}",
                SignInFailure::WrongAccount {
                    expected: summary.clone()
                }
            ),
            format!(
                "{:?}",
                SignInFailure::AdminApprovalNeeded {
                    client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".to_owned(),
                    details: "private.person".to_owned(),
                }
            ),
            format!(
                "{:?}",
                AccountsProblem {
                    action: AccountAction::Move,
                    account: summary.clone(),
                    details: "private.person".to_owned(),
                }
            ),
            format!(
                "{:?}",
                SignInTarget::Organisation {
                    client_id: "private".to_owned(),
                    tenant: "private.example".to_owned()
                }
            ),
        ];
        for text in shown {
            assert!(!text.contains("rivate"), "{text}");
            assert!(!text.contains("PP"), "{text}");
        }
        assert!(format!("{summary:?}").contains(&summary.id.to_string()));
    }

    #[test]
    fn values_without_anyone_in_them_print_in_full() {
        for (state, name) in [
            (SignInState::Idle, "Idle"),
            (SignInState::Finishing, "Finishing"),
            (SignInState::KeyringLocked, "KeyringLocked"),
            (SignInState::NoKeyring, "NoKeyring"),
            (
                SignInState::Failed(SignInFailure::Cancelled),
                "Failed(Cancelled)",
            ),
            (
                SignInState::Failed(SignInFailure::Offline {
                    retries_when_online: true,
                }),
                "Failed(Offline { retries_when_online: true })",
            ),
            (
                SignInState::Failed(SignInFailure::Local {
                    problem: LocalProblem::Keyring,
                    details: String::new(),
                }),
                "Failed(Local { problem: Keyring, .. })",
            ),
            (
                SignInState::Failed(SignInFailure::AccountGone),
                "Failed(AccountGone)",
            ),
        ] {
            assert_eq!(format!("{state:?}"), name);
        }
        assert_eq!(format!("{:?}", SignInTarget::Ours), "Ours");
        assert!(
            format!(
                "{:?}",
                SignInFailure::InvalidRegistration(RegistrationProblems {
                    client_id: true,
                    tenant: false
                })
            )
            .contains("client_id: true")
        );
    }

    #[test]
    fn the_registration_fields_are_checked_one_by_one() {
        let guid = "00001111-aaaa-2222-bbbb-3333cccc4444";
        assert!(check_registration(guid, guid).is_empty());
        assert!(check_registration(&format!(" {guid}\n"), "contoso.onmicrosoft.com").is_empty());
        assert_eq!(
            check_registration("not-an-id", guid),
            RegistrationProblems {
                client_id: true,
                tenant: false
            }
        );
        assert_eq!(
            check_registration(guid, "not a tenant"),
            RegistrationProblems {
                client_id: false,
                tenant: true
            }
        );
        // A client id is never a domain, and the audiences are not an organisation's tenant.
        let both = check_registration("contoso.onmicrosoft.com", "common");
        assert!(both.client_id && both.tenant);
        assert!(!both.is_empty());
        assert!(check_registration("", "").client_id);
        assert!(check_registration("", "").tenant);
    }

    #[test]
    fn parent_windows_are_named_as_the_portals_want() {
        assert_eq!(ParentWindow::none().as_str(), "");
        assert_eq!(ParentWindow::x11(0x3a0_0007).as_str(), "x11:3a00007");
        assert_eq!(ParentWindow::wayland("abc").as_str(), "wayland:abc");
        assert_eq!(ParentWindow::default(), ParentWindow::none());
    }

    proptest! {
        #[test]
        fn initials_are_one_or_two_characters(name in ".{0,40}") {
            let made = initials(&name, "someone@example.com");
            // Even where upper-casing turns one letter into several (ß → SS); never a space or a
            // control.
            prop_assert!((1..=2).contains(&made.chars().count()), "{made:?}");
            prop_assert!(!made.is_empty());
            prop_assert!(!made.chars().any(|c| c.is_whitespace() || c.is_control()));
        }
    }
}
