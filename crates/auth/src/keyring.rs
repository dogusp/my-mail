//! The refresh tokens' only home: the freedesktop Secret Service.
//!
//! On the host, my-mail talks to `org.freedesktop.secrets` on the session bus (GNOME Keyring,
//! `KeePassXC`, `KWallet` and the others that implement the Secret Service API). Inside Flatpak it uses
//! the secret portal, `org.freedesktop.portal.Secret`: the portal hands the app a key that the
//! host's Secret Service keeps, and the app's secrets are stored encrypted with that key in the
//! app's own sandboxed data folder. That is the portal's design (the same one libsecret follows);
//! the key never touches the disk unencrypted and the sandbox never sees the host's keyring.
//! [`oo7`] picks the path by itself.
//!
//! There is no other place: without a Secret Service, or when the user does not unlock it, the
//! operations fail with a typed error, and nothing is ever written to a plain file.

use std::collections::HashMap;
use std::fmt;

use my_mail_model::IdentityKey;
use oo7::dbus::{Error as DbusError, ServiceError};
use secrecy::zeroize::Zeroizing;

use crate::ids::{AccountIdentity, parse_identity_key};
use crate::secret::RefreshToken;

/// The application id, the same as the Flatpak's.
pub const APP_ID: &str = "io.github.dogusp.my-mail";
/// The schema attribute every item carries (`xdg:schema`, as libsecret names it), so password
/// managers can tell what the item is.
const SCHEMA: &str = "io.github.dogusp.my-mail.RefreshToken";
/// The schema of live-test credentials: another schema and another attribute set than real
/// accounts, so the app never finds a test account and the live tests never find a real one.
const LIVE_TEST_SCHEMA: &str = "io.github.dogusp.my-mail.LiveTestCredential";

/// The test account a live-test credential belongs to (the `testing` skill: a Microsoft 365 work
/// mailbox and an Outlook.com personal one, both created for testing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveTestSlot {
    /// The Microsoft 365 work or school test mailbox.
    Work,
    /// The Outlook.com personal test mailbox.
    Personal,
}

impl LiveTestSlot {
    /// `work` or `personal`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Personal => "personal",
        }
    }
}

impl std::str::FromStr for LiveTestSlot {
    type Err = UnknownSlot;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "work" => Ok(Self::Work),
            "personal" => Ok(Self::Personal),
            _ => Err(UnknownSlot),
        }
    }
}

impl fmt::Display for LiveTestSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A live-test slot other than `work` or `personal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a live-test slot is `work` or `personal`")]
pub struct UnknownSlot;

/// The attributes of a live-test credential.
fn live_test_attributes(slot: LiveTestSlot) -> HashMap<&'static str, String> {
    HashMap::from([
        ("xdg:schema", LIVE_TEST_SCHEMA.to_owned()),
        ("application", APP_ID.to_owned()),
        ("purpose", "live-test".to_owned()),
        ("slot", slot.as_str().to_owned()),
    ])
}

/// Why the credential store could not be used. Each says in plain words what to do.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CredentialStoreError {
    /// No Secret Service answers: no keyring is installed or running (or, inside Flatpak, no
    /// secret portal).
    #[error(
        "no keyring is available: install or start one that offers the Secret Service \
         (for example GNOME Keyring or KeePassXC)"
    )]
    Unavailable(#[source] oo7::Error),

    /// The keyring is locked and was not unlocked.
    #[error("the keyring is locked: unlock it and try again")]
    Locked,

    /// The keyring asked the user something (to unlock it, or to create one) and the question
    /// was closed without an answer.
    #[error("the keyring's question was closed without an answer: try again and answer it")]
    Dismissed,

    /// The stored item is not a refresh token my-mail wrote.
    #[error("the keyring holds something unreadable for this account: sign in again")]
    Corrupt,

    /// The keyring failed in another way.
    #[error("the keyring failed")]
    Failed(#[source] oo7::Error),
}

/// Sorts oo7's errors by what the user can do.
fn classify(error: oo7::Error) -> CredentialStoreError {
    let unavailable = match &error {
        oo7::Error::DBus(DbusError::Service(ServiceError::IsLocked(_))) => {
            return CredentialStoreError::Locked;
        }
        oo7::Error::DBus(DbusError::Dismissed) => return CredentialStoreError::Dismissed,
        oo7::Error::DBus(
            DbusError::ZBus(error) | DbusError::Service(ServiceError::ZBus(error)),
        ) => bus_unavailable(error),
        oo7::Error::File(error) => match error.as_ref() {
            oo7::file::Error::Locked => return CredentialStoreError::Locked,
            oo7::file::Error::Portal(_) => true,
            _ => false,
        },
        oo7::Error::DBus(_) => false,
    };
    if unavailable {
        CredentialStoreError::Unavailable(error)
    } else {
        CredentialStoreError::Failed(error)
    }
}

/// Whether a D-Bus error means nobody offers the service (or there is no bus at all).
fn bus_unavailable(error: &zbus::Error) -> bool {
    const ABSENT: &[&str] = &[
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "org.freedesktop.DBus.Error.NameHasNoOwner",
        "org.freedesktop.DBus.Error.UnknownObject",
        "org.freedesktop.DBus.Error.UnknownInterface",
        "org.freedesktop.DBus.Error.UnknownMethod",
        "org.freedesktop.DBus.Error.Spawn.ServiceNotFound",
        "org.freedesktop.DBus.Error.Spawn.ExecFailed",
        "org.freedesktop.DBus.Error.Spawn.ChildExited",
    ];
    match error {
        zbus::Error::MethodError(name, _, _) => ABSENT.contains(&name.as_str()),
        zbus::Error::FDO(error) => matches!(
            **error,
            zbus::fdo::Error::ServiceUnknown(_)
                | zbus::fdo::Error::NameHasNoOwner(_)
                | zbus::fdo::Error::UnknownObject(_)
                | zbus::fdo::Error::UnknownInterface(_)
                | zbus::fdo::Error::UnknownMethod(_)
                | zbus::fdo::Error::SpawnServiceNotFound(_)
                | zbus::fdo::Error::SpawnExecFailed(_)
                | zbus::fdo::Error::SpawnChildExited(_)
        ),
        zbus::Error::Address(_) | zbus::Error::InputOutput(_) | zbus::Error::Handshake(_) => true,
        _ => false,
    }
}

/// The attributes that find one account's refresh token.
fn attributes(account: &IdentityKey) -> HashMap<&'static str, String> {
    HashMap::from([
        ("xdg:schema", SCHEMA.to_owned()),
        ("application", APP_ID.to_owned()),
        ("account", account.keyring_key()),
    ])
}

/// The label a password manager shows: `my-mail: <address>`.
fn label(account: &AccountIdentity) -> String {
    let name = account
        .username
        .as_deref()
        .or(account.display_name.as_deref())
        .map_or_else(|| account.id.keyring_key(), str::to_owned);
    format!("my-mail: {name}")
}

/// The refresh tokens of the accounts, in the Secret Service.
pub struct CredentialStore {
    keyring: oo7::Keyring,
}

impl fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let backend = match self.keyring {
            oo7::Keyring::DBus(_) => "Secret Service",
            oo7::Keyring::File(..) => "secret portal",
        };
        f.debug_struct("CredentialStore")
            .field("backend", &backend)
            .finish()
    }
}

impl CredentialStore {
    /// Opens the user's default keyring: through the secret portal inside Flatpak, through the
    /// Secret Service on the session bus otherwise.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError::Unavailable`] when neither answers; [`CredentialStoreError::Dismissed`]
    /// when there is no default keyring yet and the user closed the question that creates one.
    pub async fn open() -> Result<Self, CredentialStoreError> {
        oo7::Keyring::new()
            .await
            .map(|keyring| Self { keyring })
            .map_err(classify)
    }

    /// Opens the default keyring of the Secret Service on this bus connection (a private bus in
    /// tests).
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::open`].
    pub async fn on_connection(connection: zbus::Connection) -> Result<Self, CredentialStoreError> {
        oo7::Keyring::host_with_connection(connection)
            .await
            .map(|keyring| Self { keyring })
            .map_err(classify)
    }

    /// Unlocks the keyring if it is locked; the keyring asks the user for its password.
    async fn unlocked(&self) -> Result<(), CredentialStoreError> {
        if self.keyring.is_locked().await.map_err(classify)? {
            // Closing the unlock question leaves the keyring locked, and that is what the user
            // has to hear.
            self.keyring
                .unlock()
                .await
                .map_err(|error| match classify(error) {
                    CredentialStoreError::Dismissed => CredentialStoreError::Locked,
                    other => other,
                })?;
            if self.keyring.is_locked().await.map_err(classify)? {
                return Err(CredentialStoreError::Locked);
            }
        }
        Ok(())
    }

    /// Fails with [`CredentialStoreError::Locked`] if the keyring is locked, without asking.
    async fn already_unlocked(&self) -> Result<(), CredentialStoreError> {
        if self.keyring.is_locked().await.map_err(classify)? {
            return Err(CredentialStoreError::Locked);
        }
        Ok(())
    }

    /// Stores (or replaces) the account's refresh token after a sign-in (`docs/DESIGN.md` §3.3,
    /// state 9). A locked keyring asks the user to unlock it: they are at the screen, waiting for
    /// the sign-in to finish.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the keyring is unavailable, stays locked, or fails.
    pub async fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.unlocked().await?;
        self.create_item(&label(account), &attributes(&account.id), token)
            .await
    }

    /// Stores (or replaces) the account's refresh token only if the keyring is already unlocked:
    /// it never asks the user anything. For saves nobody is waiting for, such as a refresh token
    /// Microsoft rotated in the background ([`Session`](crate::Session)).
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError::Locked`] when the keyring is locked; the other
    /// [`CredentialStoreError`]s when it is unavailable or fails.
    pub async fn save_if_unlocked(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.already_unlocked().await?;
        self.create_item(&label(account), &attributes(&account.id), token)
            .await
    }

    /// The account's refresh token, or `None` if the keyring has none for it.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the keyring is unavailable, stays locked, or fails;
    /// [`CredentialStoreError::Corrupt`] when the item is not text.
    pub async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        Ok(self
            .load_item(&attributes(account))
            .await?
            .map(|(token, _)| token))
    }

    /// Removes the account's refresh token; removing one that is not there is not an error.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the keyring is unavailable, stays locked, or fails.
    pub async fn delete(&self, account: &IdentityKey) -> Result<(), CredentialStoreError> {
        self.unlocked().await?;
        self.keyring
            .delete(&attributes(account))
            .await
            .map_err(classify)
    }

    /// Stores the refresh token of a live-test account (`live-sign-in`), apart from every real
    /// account. A slot holds one credential: whatever it held before, for any account, is removed
    /// first.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::save`].
    pub async fn save_live_test(
        &self,
        slot: LiveTestSlot,
        account: &IdentityKey,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.unlocked().await?;
        self.keyring
            .delete(&live_test_attributes(slot))
            .await
            .map_err(classify)?;
        let mut attributes = live_test_attributes(slot);
        attributes.insert("account", account.keyring_key());
        self.create_item(&format!("my-mail live test: {slot}"), &attributes, token)
            .await
    }

    /// The live-test account of `slot` and its refresh token, or `None` if `live-sign-in` has not
    /// stored one.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::load`]; [`CredentialStoreError::Corrupt`] also when the item does not
    /// name its account.
    pub async fn load_live_test(
        &self,
        slot: LiveTestSlot,
    ) -> Result<Option<(IdentityKey, RefreshToken)>, CredentialStoreError> {
        let Some((token, attributes)) = self.load_item(&live_test_attributes(slot)).await? else {
            return Ok(None);
        };
        let account = attributes
            .get("account")
            .and_then(|key| parse_identity_key(key))
            .ok_or(CredentialStoreError::Corrupt)?;
        Ok(Some((account, token)))
    }

    /// Removes the live-test credential of `slot`.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::delete`].
    pub async fn delete_live_test(&self, slot: LiveTestSlot) -> Result<(), CredentialStoreError> {
        self.unlocked().await?;
        self.keyring
            .delete(&live_test_attributes(slot))
            .await
            .map_err(classify)
    }

    /// Writes an item; the keyring must be unlocked.
    async fn create_item(
        &self,
        label: &str,
        attributes: &HashMap<&'static str, String>,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.keyring
            .create_item(
                label,
                attributes,
                oo7::Secret::text(token.expose_secret()),
                true,
            )
            .await
            .map_err(classify)
    }

    /// The token of the first item with these attributes, and all its attributes.
    async fn load_item(
        &self,
        attributes: &HashMap<&'static str, String>,
    ) -> Result<Option<(RefreshToken, HashMap<String, String>)>, CredentialStoreError> {
        self.unlocked().await?;
        let items = self
            .keyring
            .search_items(attributes)
            .await
            .map_err(classify)?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        if items.len() > 1 {
            tracing::warn!(
                count = items.len(),
                "several keyring items for one account; using one"
            );
        }
        let secret = item.secret().await.map_err(classify)?;
        let bytes = Zeroizing::new(secret.as_bytes().to_vec());
        let text = std::str::from_utf8(&bytes).map_err(|_| CredentialStoreError::Corrupt)?;
        if text.is_empty() {
            return Err(CredentialStoreError::Corrupt);
        }
        let found = item.attributes().await.map_err(classify)?;
        Ok(Some((RefreshToken::new(text.to_owned()), found)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(username: Option<&str>, name: Option<&str>) -> AccountIdentity {
        AccountIdentity {
            id: IdentityKey {
                tenant_id: "aaaabbbb-0000-cccc-1111-dddd2222eeee".parse().unwrap(),
                object_id: "00000000-0000-0000-0000-000000000001".parse().unwrap(),
            },
            username: username.map(str::to_owned),
            display_name: name.map(str::to_owned),
        }
    }

    #[test]
    fn the_label_names_the_account() {
        assert_eq!(
            label(&account(Some("a@example.com"), Some("A"))),
            "my-mail: a@example.com"
        );
        assert_eq!(label(&account(None, Some("A Person"))), "my-mail: A Person");
        let anonymous = account(None, None);
        assert_eq!(
            label(&anonymous),
            format!("my-mail: {}", anonymous.id.keyring_key())
        );
    }

    #[test]
    fn the_attributes_find_one_account_of_this_app() {
        let account = account(None, None);
        let attributes = attributes(&account.id);
        assert_eq!(attributes.len(), 3);
        assert_eq!(attributes["xdg:schema"], SCHEMA);
        assert_eq!(attributes["application"], APP_ID);
        assert_eq!(attributes["account"], account.id.keyring_key());
    }

    #[test]
    fn live_test_credentials_never_look_like_an_account() {
        let attributes = live_test_attributes(LiveTestSlot::Work);
        assert_eq!(attributes["xdg:schema"], LIVE_TEST_SCHEMA);
        assert_ne!(LIVE_TEST_SCHEMA, SCHEMA);
        assert_eq!(attributes["purpose"], "live-test");
        assert_eq!(attributes["slot"], "work");
        assert!(!attributes.contains_key("account"));
        assert_eq!(
            live_test_attributes(LiveTestSlot::Personal)["slot"],
            "personal"
        );
        for slot in [LiveTestSlot::Work, LiveTestSlot::Personal] {
            assert_eq!(slot.to_string().parse::<LiveTestSlot>(), Ok(slot));
        }
        assert_eq!("Work".parse::<LiveTestSlot>(), Err(UnknownSlot));
        assert_eq!(
            UnknownSlot.to_string(),
            "a live-test slot is `work` or `personal`"
        );
    }

    #[test]
    fn errors_say_what_to_do() {
        let gone = || oo7::Error::DBus(DbusError::Deleted);
        for (error, text) in [
            (
                CredentialStoreError::Unavailable(gone()),
                "no keyring is available: install or start one that offers the Secret Service (for example GNOME Keyring or KeePassXC)",
            ),
            (
                CredentialStoreError::Locked,
                "the keyring is locked: unlock it and try again",
            ),
            (
                CredentialStoreError::Dismissed,
                "the keyring's question was closed without an answer: try again and answer it",
            ),
            (
                CredentialStoreError::Corrupt,
                "the keyring holds something unreadable for this account: sign in again",
            ),
            (CredentialStoreError::Failed(gone()), "the keyring failed"),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn oo7_errors_are_sorted() {
        let locked = classify(oo7::Error::DBus(DbusError::Service(
            ServiceError::IsLocked("x".into()),
        )));
        assert!(matches!(locked, CredentialStoreError::Locked));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::Dismissed)),
            CredentialStoreError::Dismissed
        ));
        assert!(matches!(
            classify(oo7::Error::File(Box::new(oo7::file::Error::Locked))),
            CredentialStoreError::Locked
        ));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::ZBus(zbus::Error::Address(
                "no bus".into()
            )))),
            CredentialStoreError::Unavailable(_)
        ));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::ZBus(zbus::Error::FDO(
                Box::new(zbus::fdo::Error::ServiceUnknown(
                    "org.freedesktop.secrets".into()
                ))
            )))),
            CredentialStoreError::Unavailable(_)
        ));
        let no_owner = zbus::Error::FDO(Box::new(zbus::fdo::Error::NameHasNoOwner("x".into())));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::Service(ServiceError::ZBus(
                no_owner
            )))),
            CredentialStoreError::Unavailable(_)
        ));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::ZBus(zbus::Error::FDO(
                Box::new(zbus::fdo::Error::AccessDenied("x".into()))
            )))),
            CredentialStoreError::Failed(_)
        ));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::Deleted)),
            CredentialStoreError::Failed(_)
        ));
        assert!(matches!(
            classify(oo7::Error::DBus(DbusError::Service(
                ServiceError::NoSuchObject("x".into())
            ))),
            CredentialStoreError::Failed(_)
        ));
    }
}
