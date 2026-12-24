//! Who an account is at its provider, for every kind of provider.
//!
//! Microsoft and Google name a user by an id that never changes. A mail server has nothing but its own name and
//! the name one signs in with, so those two are the identity there.
//!
//! An [`Identity`] is stored as two texts, the provider's name ([`IdentityProvider::as_str`]) and a key
//! ([`Identity::key`]), and read back with [`Identity::from_parts`].

use std::fmt;
use std::str::FromStr;

use crate::{IdentityKey, MailServer, ObjectId, TenantId};

/// The longest `sub` of Google, in bytes ("a maximum length of 255 case-sensitive ASCII characters").
pub const MAX_GOOGLE_SUBJECT_LEN: usize = 255;
/// The longest name of a server, in bytes: a DNS name's limit.
pub const MAX_SERVER_NAME_LEN: usize = 253;
/// The longest name one signs in to a mail server with, in bytes: more than any address has.
pub const MAX_LOGIN_LEN: usize = 320;

/// A text that is no identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseIdentityError {
    /// It names a provider this version does not know.
    #[error("the provider of the account is not known")]
    Provider,
    /// The two ids of a Microsoft account.
    #[error("not the ids of a Microsoft account")]
    Microsoft,
    /// Google's id of a user.
    #[error("not the id of a Google account")]
    Google,
    /// The name of a mail server: empty, too long, or with letters no server name has.
    #[error("not the name of a mail server")]
    Server,
    /// The name one signs in with: empty, too long, or with control characters.
    #[error("not a name to sign in with")]
    Login,
}

/// Google's id of a user, the `sub` of its tokens: never reused, and the same when the address changes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GoogleSubject(String);

impl GoogleSubject {
    /// The id as Google wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for GoogleSubject {
    type Err = ParseIdentityError;

    /// Takes 1 to [`MAX_GOOGLE_SUBJECT_LEN`] bytes of visible ASCII, exactly as given.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let fits = (1..=MAX_GOOGLE_SUBJECT_LEN).contains(&text.len());
        if fits && text.bytes().all(|byte| byte.is_ascii_graphic()) {
            Ok(Self(text.to_owned()))
        } else {
            Err(ParseIdentityError::Google)
        }
    }
}

impl fmt::Debug for GoogleSubject {
    /// Not shown: it leads to a person's public profile.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GoogleSubject(<redacted>)")
    }
}

/// A mailbox on a mail server: the incoming server's name and the name one signs in with.
///
/// The server's name is compared without regard to case. The login is not: whether `Ann` and `ann` are one is for the
/// server to say.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MailboxLogin {
    server: String,
    login: String,
}

impl MailboxLogin {
    /// The mailbox `login` on `server`, which is a host name in its ASCII form or an address.
    ///
    /// # Errors
    ///
    /// [`ParseIdentityError::Server`] or [`ParseIdentityError::Login`] when one of them is unusable.
    pub fn new(server: &str, login: &str) -> Result<Self, ParseIdentityError> {
        if !is_server_name(server) {
            return Err(ParseIdentityError::Server);
        }
        if !is_login(login) {
            return Err(ParseIdentityError::Login);
        }
        Ok(Self {
            server: server.to_ascii_lowercase(),
            login: login.to_owned(),
        })
    }

    /// The mailbox `server` is signed in to for.
    pub(crate) fn of_server(server: &MailServer) -> Self {
        Self {
            server: server.host().to_owned(),
            login: server.login().to_owned(),
        }
    }

    /// The incoming server, in lower case.
    #[must_use]
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The name one signs in with, exactly as given.
    #[must_use]
    pub fn login(&self) -> &str {
        &self.login
    }
}

impl fmt::Debug for MailboxLogin {
    /// Not shown: the login is mostly an address, and a server can name a company.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MailboxLogin(<redacted>)")
    }
}

/// Whether `text` can be a host name in ASCII or an address: its letters only. Whether there is such a host is another
/// question, and the crates that connect check the form more closely.
pub(crate) fn is_server_name(text: &str) -> bool {
    (1..=MAX_SERVER_NAME_LEN).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
}

/// Whether `text` can be sent as the name of a sign-in.
pub(crate) fn is_login(text: &str) -> bool {
    (1..=MAX_LOGIN_LEN).contains(&text.len()) && !text.chars().any(char::is_control)
}

/// Who says who an account is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdentityProvider {
    /// Microsoft's directories (Entra ID) and its personal accounts.
    Microsoft,
    /// Google accounts.
    Google,
    /// A mail server that takes a name and a password.
    MailServer,
}

impl IdentityProvider {
    /// Every one.
    pub const ALL: [Self; 3] = [Self::Microsoft, Self::Google, Self::MailServer];

    /// The name it is stored under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Microsoft => "microsoft",
            Self::Google => "google",
            Self::MailServer => "mail_server",
        }
    }

    /// The one stored as `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.as_str() == name)
    }
}

/// Who an account is. my-mail holds each identity at most once, and files the account's secret in the keyring under it.
///
/// The same Google mailbox can be added with an app password ([`Self::Mailbox`]) and with Google's sign-in
/// ([`Self::Google`]). Those are two identities for one address, so whoever adds an account compares the addresses too.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Identity {
    /// A user of a Microsoft directory.
    Microsoft(IdentityKey),
    /// A Google account, signed in in the browser.
    Google(GoogleSubject),
    /// A mailbox on a mail server, with a password.
    Mailbox(MailboxLogin),
}

impl Identity {
    /// Who says so.
    #[must_use]
    pub const fn provider(&self) -> IdentityProvider {
        match self {
            Self::Microsoft(_) => IdentityProvider::Microsoft,
            Self::Google(_) => IdentityProvider::Google,
            Self::Mailbox(_) => IdentityProvider::MailServer,
        }
    }

    /// The key it is stored and filed under, unique among those of its provider: Microsoft's as
    /// [`IdentityKey::keyring_key`], Google's `sub`, and `<server>/<login>` for a mailbox. It can hold an address, so it
    /// is not for a log.
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Self::Microsoft(key) => key.keyring_key(),
            Self::Google(subject) => subject.0.clone(),
            Self::Mailbox(mailbox) => format!("{}/{}", mailbox.server, mailbox.login),
        }
    }

    /// The identity stored as `provider` and `key`.
    ///
    /// # Errors
    ///
    /// [`ParseIdentityError`] when [`Self::key`] cannot have written it.
    pub fn from_parts(provider: &str, key: &str) -> Result<Self, ParseIdentityError> {
        match IdentityProvider::from_name(provider).ok_or(ParseIdentityError::Provider)? {
            IdentityProvider::Microsoft => {
                let ids = key.split_once('.').and_then(|(object, tenant)| {
                    Some(IdentityKey {
                        object_id: object.parse::<ObjectId>().ok()?,
                        tenant_id: tenant.parse::<TenantId>().ok()?,
                    })
                });
                ids.map(Self::Microsoft)
                    .ok_or(ParseIdentityError::Microsoft)
            }
            IdentityProvider::Google => key.parse().map(Self::Google),
            IdentityProvider::MailServer => {
                // No server name has a slash, and a login may.
                let (server, login) = key.split_once('/').ok_or(ParseIdentityError::Server)?;
                MailboxLogin::new(server, login).map(Self::Mailbox)
            }
        }
    }

    /// The ids at Microsoft, when it is an account there.
    #[must_use]
    pub const fn microsoft(&self) -> Option<&IdentityKey> {
        match self {
            Self::Microsoft(key) => Some(key),
            Self::Google(_) | Self::Mailbox(_) => None,
        }
    }
}

impl PartialEq<IdentityKey> for Identity {
    fn eq(&self, other: &IdentityKey) -> bool {
        self.microsoft() == Some(other)
    }
}

impl From<IdentityKey> for Identity {
    fn from(key: IdentityKey) -> Self {
        Self::Microsoft(key)
    }
}

impl From<GoogleSubject> for Identity {
    fn from(subject: GoogleSubject) -> Self {
        Self::Google(subject)
    }
}

impl From<MailboxLogin> for Identity {
    fn from(mailbox: MailboxLogin) -> Self {
        Self::Mailbox(mailbox)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn microsoft() -> IdentityKey {
        IdentityKey {
            tenant_id: "11111111-2222-3333-4444-555555555555".parse().unwrap(),
            object_id: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".parse().unwrap(),
        }
    }

    fn round_trip(identity: &Identity) {
        let stored = Identity::from_parts(identity.provider().as_str(), &identity.key());
        assert_eq!(stored.as_ref(), Ok(identity));
    }

    #[test]
    fn a_microsoft_account_keeps_the_key_it_has_in_the_keyring() {
        let identity = Identity::from(microsoft());
        assert_eq!(identity.key(), microsoft().keyring_key());
        assert_eq!(identity.microsoft(), Some(&microsoft()));
        round_trip(&identity);
    }

    #[test]
    fn a_mailbox_is_its_server_and_its_login() {
        let mailbox = MailboxLogin::new("IMAP.Example.com", "Ann/work@example.com").unwrap();
        assert_eq!(mailbox.server(), "imap.example.com");
        assert_eq!(mailbox.login(), "Ann/work@example.com");
        assert_eq!(
            Ok(&mailbox),
            MailboxLogin::new("imap.example.com", "Ann/work@example.com").as_ref()
        );
        assert_ne!(
            Ok(&mailbox),
            MailboxLogin::new("imap.example.com", "ann/work@example.com").as_ref()
        );
        let identity = Identity::from(mailbox);
        assert_eq!(identity.key(), "imap.example.com/Ann/work@example.com");
        assert_eq!(identity.microsoft(), None);
        round_trip(&identity);
        round_trip(&MailboxLogin::new("::1", "ann").unwrap().into());
        round_trip(&"1101694844".parse::<GoogleSubject>().unwrap().into());
    }

    #[test]
    fn what_is_no_identity_is_refused() {
        use ParseIdentityError as E;
        let long = "a".repeat(400);
        for (provider, key, error) in [
            ("yahoo", "x", E::Provider),
            ("Microsoft", "x", E::Provider),
            ("microsoft", "x", E::Microsoft),
            (
                "microsoft",
                "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
                E::Microsoft,
            ),
            (
                "microsoft",
                "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee.x",
                E::Microsoft,
            ),
            ("google", "", E::Google),
            ("google", "1 2", E::Google),
            ("google", long.as_str(), E::Google),
            ("mail_server", "imap.example.com", E::Server),
            ("mail_server", "/ann", E::Server),
            ("mail_server", "imap example/ann", E::Server),
            ("mail_server", "imap.example.com/", E::Login),
            ("mail_server", "imap.example.com/an\r\nn", E::Login),
        ] {
            assert_eq!(
                Identity::from_parts(provider, key),
                Err(error),
                "{provider} {key}"
            );
        }
        assert_eq!(MailboxLogin::new(&long, "ann"), Err(E::Server));
        assert_eq!(MailboxLogin::new("a", &long), Err(E::Login));
    }

    #[test]
    fn debug_names_nobody() {
        let mailbox = Identity::from(MailboxLogin::new("imap.example.com", "ann").unwrap());
        let google = Identity::from("1101694844".parse::<GoogleSubject>().unwrap());
        assert_eq!(format!("{mailbox:?}"), "Mailbox(MailboxLogin(<redacted>))");
        assert_eq!(format!("{google:?}"), "Google(GoogleSubject(<redacted>))");
    }

    proptest! {
        #[test]
        fn every_mailbox_comes_back(server in "[a-z0-9.:-]{1,60}", login in "\\PC{1,60}") {
            if let Ok(mailbox) = MailboxLogin::new(&server, &login) {
                round_trip(&mailbox.into());
            }
        }

        #[test]
        fn nothing_read_is_written_differently(provider in 0_usize..3, key in "\\PC{0,80}") {
            let provider = IdentityProvider::ALL[provider].as_str();
            if let Ok(identity) = Identity::from_parts(provider, &key) {
                prop_assert_eq!(identity.key().to_lowercase(), key.to_lowercase());
            }
        }
    }
}
