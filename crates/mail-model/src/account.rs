//! Accounts: a mailbox the user added, who it belongs to at the provider, and how my-mail signs in
//! to it.
//!
//! An account carries no secret. Its refresh token lives in the system keyring, filed under the
//! account's identity at Microsoft ([`IdentityKey`], written `<oid>.<tid>`), not under my-mail's
//! own [`AccountId`]; access tokens live only in memory.
//!
//! Account types name people, so their `Debug` output leaves out the address and the display name:
//! nothing that formats an account for a log can leak who it is.

use std::fmt;

use crate::text::is_default_ignorable;
use crate::{AccountId, ClientId, EmailAddress, ObjectId, TenantId, Timestamp};

/// Which kind of Microsoft account this is. Microsoft treats the two differently in sign-in
/// (an organisation may need to approve the app; a personal account never does) and in what
/// the mailbox supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountKind {
    /// An account an organisation gives out: Microsoft 365 for work or school (Entra ID).
    WorkOrSchool,
    /// A personal Microsoft account: Outlook.com, Hotmail, Live.
    Personal,
}

impl AccountKind {
    /// The kind of the accounts of `tenant`: personal for Microsoft's directory of personal
    /// accounts ([`TenantId::PERSONAL_ACCOUNTS`]), work or school for every other directory.
    #[must_use]
    pub fn of_tenant(tenant: TenantId) -> Self {
        if tenant == TenantId::PERSONAL_ACCOUNTS {
            Self::Personal
        } else {
            Self::WorkOrSchool
        }
    }
}

/// Who an account is at Microsoft: the directory and the user in it, the `tid` and `oid` claims
/// of its tokens.
///
/// It is the account's identity across sign-ins: the address of a mailbox can change, this pair
/// cannot. my-mail holds each identity at most once, so signing in again to an account that is
/// already there is recognised ("This account is already in my-mail") by this key, and the
/// account's refresh token is filed in the keyring under it ([`IdentityKey::keyring_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdentityKey {
    /// The directory the user signed in to.
    pub tenant_id: TenantId,
    /// The user inside that directory.
    pub object_id: ObjectId,
}

impl IdentityKey {
    /// The kind of account this identity is: personal for Microsoft's directory of personal
    /// accounts, work or school for every other directory.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        AccountKind::of_tenant(self.tenant_id)
    }

    /// The key the account's refresh token is filed under in the keyring: `<oid>.<tid>`, the
    /// form Microsoft's own libraries use for an account.
    #[must_use]
    pub fn keyring_key(&self) -> String {
        format!("{}.{}", self.object_id, self.tenant_id)
    }
}

/// The Entra app registration an account signs in through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppRegistration {
    /// my-mail's own multi-tenant registration, the one in the source.
    MyMail,
    /// A registration the account's organisation made in its own directory, for organisations
    /// that do not approve ours. Sign-in and token refresh use this client id and the
    /// organisation's directory instead of ours and `common`.
    Organisation {
        /// The registration's application (client) id.
        client_id: ClientId,
        /// The directory the registration lives in. The user may type a domain at sign-in; what
        /// is kept is the directory's id, which sign-in learns from the token and which never
        /// changes when a domain does.
        tenant_id: TenantId,
    },
}

/// The longest display name, in characters; a longer one is cut.
pub const MAX_DISPLAY_NAME_CHARS: usize = 256;

/// The name an account is shown with, on one line.
///
/// It starts as the name the provider gives the user and the user can rename it. Whatever it
/// comes from, it is made safe to show on one line: control and line-separator characters become
/// spaces, invisible characters are removed (Unicode's `Default_Ignorable_Code_Point`,
/// [`is_default_ignorable`](crate::is_default_ignorable): the controls that reorder text, which
/// can make a name read as something it is not, and the zero-width ones that make two names that
/// look the same differ; the same set auth removes from what Microsoft says), runs of whitespace
/// become one space, whitespace at either end is dropped, and it is cut to
/// [`MAX_DISPLAY_NAME_CHARS`]. It may be empty; [`Account::label`] then shows the address.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct DisplayName(String);

impl DisplayName {
    /// Makes `name` safe to show on one line, as described on the type.
    #[must_use]
    pub fn new(name: &str) -> Self {
        let mut cleaned = String::with_capacity(name.len().min(MAX_DISPLAY_NAME_CHARS * 4));
        let mut count = 0;
        let mut pending_space = false;
        for character in name.chars() {
            if is_default_ignorable(character) {
                continue;
            }
            if character.is_whitespace() || character.is_control() {
                pending_space = !cleaned.is_empty();
                continue;
            }
            let needed = 1 + usize::from(pending_space);
            if count + needed > MAX_DISPLAY_NAME_CHARS {
                break;
            }
            if pending_space {
                cleaned.push(' ');
                pending_space = false;
            }
            cleaned.push(character);
            count += needed;
        }
        Self(cleaned)
    }

    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the name is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Display for DisplayName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for DisplayName {
    /// Redacted: a name says who someone is and must not reach a log. Use `Display` to show it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DisplayName(<redacted>)")
    }
}

impl From<&str> for DisplayName {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

/// An account as sign-in hands it over, before my-mail has filed it: everything but the id, the
/// time it was added and its place in the list, which the store assigns. Its kind is not given:
/// it follows from the identity ([`NewAccount::kind`]), so no account can claim the wrong one.
#[derive(Clone, PartialEq, Eq)]
pub struct NewAccount {
    /// Who the account is at Microsoft.
    pub identity: IdentityKey,
    /// The mailbox's address.
    pub address: EmailAddress,
    /// The name to show for it.
    pub display_name: DisplayName,
    /// The app registration it signs in through.
    pub registration: AppRegistration,
}

impl NewAccount {
    /// Work or school, or personal: what the identity's directory says.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        self.identity.kind()
    }
}

impl fmt::Debug for NewAccount {
    /// Without the address and the display name (see the [module documentation](self)).
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NewAccount")
            .field("identity", &self.identity)
            .field("registration", &self.registration)
            .finish_non_exhaustive()
    }
}

/// An account my-mail holds.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// my-mail's own id for it.
    pub id: AccountId,
    /// Who the account is at Microsoft.
    pub identity: IdentityKey,
    /// The mailbox's address.
    pub address: EmailAddress,
    /// The name to show for it.
    pub display_name: DisplayName,
    /// The app registration it signs in through.
    pub registration: AppRegistration,
    /// When it was added.
    pub added_at: Timestamp,
    /// Its place in the user's list of accounts: 0 is first, and the positions of `n` accounts
    /// are `0..n` (counting the ones whose removal is pending).
    pub position: u32,
    /// The user removed it and the removal is not final yet: the interface hides it, and Undo
    /// can still bring it back. It is deleted for good (its row and its keyring entry) when the
    /// undo window ends, when my-mail quits, or at the next start if my-mail ended before.
    pub removal_pending: bool,
}

impl fmt::Debug for Account {
    /// Without the address and the display name (see the [module documentation](self)).
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Account")
            .field("id", &self.id)
            .field("identity", &self.identity)
            .field("registration", &self.registration)
            .field("added_at", &self.added_at)
            .field("position", &self.position)
            .field("removal_pending", &self.removal_pending)
            .finish_non_exhaustive()
    }
}

impl Account {
    /// Work or school, or personal: what the identity's directory says.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        self.identity.kind()
    }

    /// What to call the account in one line: its display name, or its address when the name is
    /// empty.
    #[must_use]
    pub fn label(&self) -> &str {
        if self.display_name.is_empty() {
            self.address.as_str()
        } else {
            self.display_name.as_str()
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn account(display_name: &str) -> Account {
        Account {
            id: AccountId::random(),
            identity: IdentityKey {
                tenant_id: TenantId::PERSONAL_ACCOUNTS,
                object_id: "00000000-0000-0000-0123-456789abcdef".parse().unwrap(),
            },
            address: "someone@example.com".parse().unwrap(),
            display_name: DisplayName::new(display_name),
            registration: AppRegistration::MyMail,
            added_at: Timestamp::from_unix_millis(0),
            position: 0,
            removal_pending: false,
        }
    }

    #[test]
    fn the_kind_follows_the_tenant() {
        assert_eq!(
            AccountKind::of_tenant(TenantId::PERSONAL_ACCOUNTS),
            AccountKind::Personal
        );
        let organisation: TenantId = "11111111-2222-4333-8444-555555555555".parse().unwrap();
        assert_eq!(
            AccountKind::of_tenant(organisation),
            AccountKind::WorkOrSchool
        );
    }

    #[test]
    fn the_kind_and_the_keyring_key_follow_the_identity() {
        let personal = account("Someone");
        assert_eq!(personal.kind(), AccountKind::Personal);
        assert_eq!(personal.identity.kind(), AccountKind::Personal);
        assert_eq!(
            personal.identity.keyring_key(),
            "00000000-0000-0000-0123-456789abcdef.9188040d-6c67-4c5b-b112-36a304b66dad"
        );
        let work = IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: "66666666-7777-4888-8999-aaaaaaaaaaaa".parse().unwrap(),
        };
        let new = NewAccount {
            identity: work,
            address: "someone@example.com".parse().unwrap(),
            display_name: DisplayName::new("Someone"),
            registration: AppRegistration::MyMail,
        };
        assert_eq!(new.kind(), AccountKind::WorkOrSchool);
    }

    #[test]
    fn debug_output_never_shows_the_address_or_the_name() {
        let account = account("Private Person");
        let new = NewAccount {
            identity: account.identity,
            address: account.address.clone(),
            display_name: account.display_name.clone(),
            registration: account.registration,
        };
        for shown in [
            format!("{account:?}"),
            format!("{account:#?}"),
            format!("{new:?}"),
            format!("{:?}", account.display_name),
        ] {
            assert!(!shown.contains("someone"), "{shown}");
            assert!(!shown.contains("example"), "{shown}");
            assert!(!shown.contains("Private"), "{shown}");
        }
        assert!(format!("{account:?}").contains(&account.id.to_string()));
        assert!(format!("{account:?}").contains("removal_pending: false"));
    }

    #[test]
    fn the_label_is_the_name_or_else_the_address() {
        assert_eq!(account("Someone Else").label(), "Someone Else");
        assert_eq!(account("").label(), "someone@example.com");
        assert_eq!(account(" \n\t ").label(), "someone@example.com");
    }

    #[test]
    fn display_names_are_one_clean_line() {
        let cases = [
            ("Someone", "Someone"),
            ("  Someone   Else  ", "Someone Else"),
            ("Some\none\r\nElse", "Some one Else"),
            ("Tab\tand\u{0}null", "Tab and null"),
            ("Line\u{2028}separator\u{2029}too", "Line separator too"),
            ("Bidi \u{202E}gnp.exe\u{202C} name", "Bidi gnp.exe name"),
            ("\u{2066}Isolated\u{2069}\u{200F}", "Isolated"),
            ("Zero\u{200B}width\u{200D}\u{2060}\u{FEFF}", "Zerowidth"),
            ("Soft\u{AD}hyphen\u{34F}", "Softhyphen"),
            ("Tag\u{E0041}s and \u{FE0F}selectors", "Tags and selectors"),
            ("Hangul\u{3164} filler", "Hangul filler"),
            ("Ünïcödé 名前", "Ünïcödé 名前"),
            ("", ""),
            ("\u{202E}", ""),
        ];
        for (input, expected) in cases {
            assert_eq!(DisplayName::new(input).as_str(), expected, "{input:?}");
        }
    }

    #[test]
    fn long_display_names_are_cut_at_a_character_boundary() {
        let name = DisplayName::new(&"é".repeat(MAX_DISPLAY_NAME_CHARS + 10));
        assert_eq!(name.as_str().chars().count(), MAX_DISPLAY_NAME_CHARS);
        let exact = DisplayName::new(&"x".repeat(MAX_DISPLAY_NAME_CHARS));
        assert_eq!(exact.as_str().len(), MAX_DISPLAY_NAME_CHARS);
        // A space that would be the last character is dropped with what follows it.
        let spaced = format!("{} tail", "x".repeat(MAX_DISPLAY_NAME_CHARS - 1));
        assert_eq!(
            DisplayName::new(&spaced).as_str(),
            "x".repeat(MAX_DISPLAY_NAME_CHARS - 1)
        );
    }

    #[test]
    fn display_names_convert_and_print() {
        let name = DisplayName::from(" A  B ");
        assert_eq!(name.to_string(), "A B");
        assert_eq!(format!("{name:?}"), "DisplayName(<redacted>)");
        assert!(!name.is_empty());
        assert!(DisplayName::default().is_empty());
    }

    proptest! {
        #[test]
        fn any_display_name_is_one_trimmed_line(name in any::<String>()) {
            let cleaned = DisplayName::new(&name);
            let text = cleaned.as_str();
            prop_assert!(text.chars().count() <= MAX_DISPLAY_NAME_CHARS);
            prop_assert!(!text.chars().any(|c| c.is_control() || is_default_ignorable(c)));
            prop_assert!(!text.chars().any(|c| c.is_whitespace() && c != ' '));
            prop_assert!(!text.contains("  "));
            prop_assert_eq!(text.trim(), text);
            // Cleaning is idempotent: a stored name reads back unchanged.
            prop_assert_eq!(DisplayName::new(text), cleaned.clone());
        }
    }
}
