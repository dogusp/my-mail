//! Accounts: a mailbox the user added, who it belongs to at the provider, and how my-mail signs in
//! to it.
//!
//! An account carries no secret. Its refresh token or password lives in the system keyring, filed under the
//! account's [`Identity`], not under my-mail's own [`AccountId`]; access tokens live only in memory.
//!
//! Account types name people, so their `Debug` output leaves out the address and the display name:
//! nothing that formats an account for a log can leak who it is.

use std::fmt;

use crate::text::clean_line;
use crate::{
    AccountId, Capabilities, ClientId, ConfirmedFolders, DavServers, EmailAddress, Identity,
    MailAccess, MailServers, ObjectId, Permissions, TenantId, Timestamp,
};

/// Which kind of account this is, by whom it is from. Microsoft treats its two kinds differently in
/// sign-in (an organisation may need to approve the app; a personal account never does) and in what
/// the mailbox supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountKind {
    /// An account an organisation gives out: Microsoft 365 for work or school (Entra ID).
    WorkOrSchool,
    /// A personal Microsoft account: Outlook.com, Hotmail, Live.
    Personal,
    /// A person's own mailbox at Google, however it is reached.
    Gmail,
    /// A mailbox at Google that an organisation gives out, under a domain of its own.
    GoogleWorkspace,
    /// A mailbox on any other mail server.
    MailServer,
}

/// The mail servers of Google, which an account with an app password is reached at.
const GOOGLE_SERVERS: [&str; 2] = ["imap.gmail.com", "imap.googlemail.com"];
/// The domains whose addresses Google gives to anybody. Every other one at Google is an organisation's.
pub(crate) const GMAIL_DOMAINS: [&str; 2] = ["gmail.com", "googlemail.com"];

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

    /// The kind of the account that is `identity`, with the mailbox at `address`.
    #[must_use]
    pub fn of(identity: &Identity, address: &EmailAddress) -> Self {
        let is_google = match identity {
            Identity::Microsoft(key) => return key.kind(),
            Identity::Google(_) => true,
            Identity::Mailbox(mailbox) => GOOGLE_SERVERS.contains(&mailbox.server()),
        };
        let domain = address.domain();
        if !is_google {
            Self::MailServer
        } else if GMAIL_DOMAINS
            .iter()
            .any(|one| domain.eq_ignore_ascii_case(one))
        {
            Self::Gmail
        } else {
            Self::GoogleWorkspace
        }
    }

    /// The one word an account is called by while it is clear which one is meant: "Work" or "Personal". A mail server
    /// doesn't say which, so its account goes by its address.
    #[must_use]
    pub const fn word(self) -> Option<&'static str> {
        match self {
            Self::WorkOrSchool | Self::GoogleWorkspace => Some("Work"),
            Self::Personal | Self::Gmail => Some("Personal"),
            Self::MailServer => None,
        }
    }

    /// Whether the account is at Microsoft.
    #[must_use]
    pub const fn is_microsoft(self) -> bool {
        matches!(self, Self::WorkOrSchool | Self::Personal)
    }

    /// Whether my-mail can have the server answer while the user is away: at Microsoft so far.
    #[must_use]
    pub const fn has_automatic_replies(self) -> bool {
        self.is_microsoft()
    }

    /// Whether a colleague's calendar can be opened by their address: at Microsoft's work and school accounts. Google's come into the
    /// account's list by themselves, and at a server of one's own nobody can say whose are there.
    #[must_use]
    pub const fn opens_shared_calendars(self) -> bool {
        matches!(self, Self::WorkOrSchool)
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

/// The Entra app registration an account at Microsoft signs in through. It says nothing for the others, which have
/// [`Self::MyMail`].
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
        Self(clean_line(name, MAX_DISPLAY_NAME_CHARS))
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

    /// Whether the name can be taken for an address: it has an `@`, in any of the forms it has.
    /// Whoever sends a message chooses the name in it, so such a name must never stand where the
    /// address belongs.
    #[must_use]
    pub fn looks_like_address(&self) -> bool {
        self.0.contains(['@', '\u{ff20}', '\u{fe6b}'])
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

/// How the mail of a new account is reached, with the servers that takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewAccess {
    /// Microsoft Graph.
    Graph,
    /// The Gmail API.
    Gmail,
    /// IMAP and SMTP.
    Imap {
        /// The servers for mail.
        mail: Box<MailServers>,
        /// Those for calendars and contacts, where there are any.
        dav: Box<DavServers>,
    },
}

impl NewAccess {
    /// The way alone.
    #[must_use]
    pub const fn access(&self) -> MailAccess {
        match self {
            Self::Graph => MailAccess::Graph,
            Self::Gmail => MailAccess::Gmail,
            Self::Imap { .. } => MailAccess::Imap,
        }
    }
}

/// An account as sign-in hands it over, before my-mail has filed it: everything but the id, the
/// time it was added and its place in the list, which the store assigns. It is filed all at once, so no
/// account is ever there without its servers. Its kind is not given:
/// it follows from the identity ([`NewAccount::kind`]), so no account can claim the wrong one.
#[derive(Clone, PartialEq, Eq)]
pub struct NewAccount {
    /// Who the account is at its provider.
    pub identity: Identity,
    /// The mailbox's address.
    pub address: EmailAddress,
    /// The name to show for it.
    pub display_name: DisplayName,
    /// The app registration it signs in through.
    pub registration: AppRegistration,
    /// How its mail is reached.
    pub access: NewAccess,
    /// What its server said it can do; without it, what is usual for the way it is reached.
    pub capabilities: Option<Capabilities>,
    /// What it granted; empty when there is nothing to grant, or nobody knows.
    pub permissions: Permissions,
    /// The folders the user confirmed while adding it.
    pub folders: ConfirmedFolders,
}

impl NewAccount {
    /// An account at Microsoft.
    #[must_use]
    pub fn microsoft(
        identity: IdentityKey,
        address: EmailAddress,
        display_name: DisplayName,
        registration: AppRegistration,
    ) -> Self {
        Self {
            identity: identity.into(),
            address,
            display_name,
            registration,
            access: NewAccess::Graph,
            capabilities: None,
            permissions: Permissions::default(),
            folders: ConfirmedFolders::default(),
        }
    }

    /// Whom it is from.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        AccountKind::of(&self.identity, &self.address)
    }
}

impl fmt::Debug for NewAccount {
    /// Without the address and the display name (see the [module documentation](self)).
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NewAccount")
            .field("identity", &self.identity)
            .field("registration", &self.registration)
            .field("access", &self.access.access())
            .finish_non_exhaustive()
    }
}

/// An account my-mail holds.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// my-mail's own id for it.
    pub id: AccountId,
    /// Who the account is at its provider.
    pub identity: Identity,
    /// The mailbox's address.
    pub address: EmailAddress,
    /// The name to show for it.
    pub display_name: DisplayName,
    /// The app registration it signs in through.
    pub registration: AppRegistration,
    /// How its mail is reached.
    pub access: MailAccess,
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
            .field("access", &self.access)
            .field("added_at", &self.added_at)
            .field("position", &self.position)
            .field("removal_pending", &self.removal_pending)
            .finish_non_exhaustive()
    }
}

impl Account {
    /// Whom it is from.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        AccountKind::of(&self.identity, &self.address)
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
    use crate::is_default_ignorable;

    fn account(display_name: &str) -> Account {
        Account {
            id: AccountId::random(),
            identity: IdentityKey {
                tenant_id: TenantId::PERSONAL_ACCOUNTS,
                object_id: "00000000-0000-0000-0123-456789abcdef".parse().unwrap(),
            }
            .into(),
            address: "someone@example.com".parse().unwrap(),
            display_name: DisplayName::new(display_name),
            registration: AppRegistration::MyMail,
            access: MailAccess::Graph,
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
        let key = personal.identity.microsoft().unwrap();
        assert_eq!(key.kind(), AccountKind::Personal);
        assert_eq!(
            key.keyring_key(),
            "00000000-0000-0000-0123-456789abcdef.9188040d-6c67-4c5b-b112-36a304b66dad"
        );
        let work = IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: "66666666-7777-4888-8999-aaaaaaaaaaaa".parse().unwrap(),
        };
        let new = NewAccount::microsoft(
            work,
            "someone@example.com".parse().unwrap(),
            DisplayName::new("Someone"),
            AppRegistration::MyMail,
        );
        assert_eq!(new.kind(), AccountKind::WorkOrSchool);
    }

    #[test]
    fn whom_an_account_is_from_follows_its_identity_and_its_address() {
        use AccountKind as K;
        let google = Identity::Google("1101694844".parse().unwrap());
        let mailbox = |server| Identity::Mailbox(crate::MailboxLogin::new(server, "ann").unwrap());
        for (identity, address, kind) in [
            (google.clone(), "ann@gmail.com", K::Gmail),
            (google.clone(), "ann@GoogleMail.com", K::Gmail),
            (google.clone(), "ann@example.com", K::GoogleWorkspace),
            (google, "ann@gmail.com.example.com", K::GoogleWorkspace),
            // With an app password it is the same mailbox.
            (mailbox("imap.gmail.com"), "ann@gmail.com", K::Gmail),
            (
                mailbox("IMAP.googlemail.com"),
                "ann@example.com",
                K::GoogleWorkspace,
            ),
            // An address that says Google, at a server that is not.
            (mailbox("imap.example.com"), "ann@gmail.com", K::MailServer),
            (
                mailbox("imap.gmail.com.example.com"),
                "ann@gmail.com",
                K::MailServer,
            ),
        ] {
            let address: EmailAddress = address.parse().unwrap();
            assert_eq!(AccountKind::of(&identity, &address), kind, "{address}");
            assert!(!kind.is_microsoft() && !kind.has_automatic_replies());
            assert!(!kind.opens_shared_calendars(), "{address}");
        }
        for kind in [K::Personal, K::WorkOrSchool] {
            assert!(kind.is_microsoft() && kind.has_automatic_replies());
        }
        assert!(K::WorkOrSchool.opens_shared_calendars());
        assert!(!K::Personal.opens_shared_calendars());
        assert_eq!(K::Gmail.word(), K::Personal.word());
        assert_eq!(K::GoogleWorkspace.word(), K::WorkOrSchool.word());
        assert_eq!(K::MailServer.word(), None);
    }

    #[test]
    fn debug_output_never_shows_the_address_or_the_name() {
        let account = account("Private Person");
        let new = NewAccount::microsoft(
            *account.identity.microsoft().unwrap(),
            account.address.clone(),
            account.display_name.clone(),
            account.registration,
        );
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
