//! The accounts' secrets' only home: the credential store of the system.
//!
//! Which store that is, and how it is spoken to, is in one file for each system (`keyring/system.rs`). There is no other
//! place: without a store, or when the user does not unlock it, the operations fail with a typed error, and nothing is
//! ever written to a plain file.
//!
//! **One entry for each account**, filed under its [`Identity`], holds an [`AccountSecret`]. An account of Microsoft has
//! a refresh token there and nothing else.
//!
//! **One entry for each passphrase of a private key**, filed under a number by chance ([`KeyEntry`]). The key itself is in
//! my-mail's database, sealed with it. Whoever looks at the entry learns that my-mail has a key, and not whose.

use std::error::Error as StdError;
use std::fmt;

use my_mail_model::{Identity, IdentityKey};

use self::system::{Kept, Place, SystemStore as _};
use crate::account_secret::AccountSecret;
use crate::ids::{AccountIdentity, parse_identity_key};
use crate::secret::RefreshToken;
use secrecy::{ExposeSecret as _, SecretString};

mod system;

/// The application id, the same as the Flatpak's.
pub const APP_ID: &str = "io.github.dogusp.my-mail";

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

/// The entry that has the passphrase of a private key: a number by chance, 32 letters and digits as a text. It is all of the
/// entry's name that depends on the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyEntry([u8; 16]);

impl KeyEntry {
    /// The entry with this number.
    #[must_use]
    pub const fn from_bytes(number: [u8; 16]) -> Self {
        Self(number)
    }

    /// Its number.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Display for KeyEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Whether the user may be asked to unlock the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ask {
    /// They are at the screen and wait for this.
    User,
    /// Nobody waits for it: a system window would come out of nowhere. A locked store is
    /// [`CredentialStoreError::Locked`].
    Nobody,
}

/// What the system said, in its own words and with its causes.
#[derive(Debug)]
pub struct SystemError(Box<dyn StdError + Send + Sync>);

impl SystemError {
    /// Wraps an error, or a text.
    #[must_use]
    pub fn new(error: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        Self(error.into())
    }
}

impl fmt::Display for SystemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl StdError for SystemError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0.source()
    }
}

/// Why the credential store could not be used. Each says in plain words what to do.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CredentialStoreError {
    /// No Secret Service answers: no keyring is installed or running (or, inside Flatpak, no
    /// secret portal). On Windows and macOS: my-mail runs where no user is signed in.
    #[error(
        "no keyring is available: install or start one that offers the Secret Service \
         (for example GNOME Keyring or KeePassXC)"
    )]
    Unavailable(#[source] SystemError),

    /// The keyring is locked and was not unlocked.
    #[error("the keyring is locked: unlock it and try again")]
    Locked,

    /// The keyring asked the user something (to unlock it, or to create one) and the question
    /// was closed without an answer.
    #[error("the keyring's question was closed without an answer: try again and answer it")]
    Dismissed,

    /// The stored item is not something my-mail wrote, or not whole.
    #[error("the keyring holds something unreadable for this account: sign in again")]
    Corrupt,

    /// The stored passphrase of a key is not something my-mail wrote, or not whole. **It is not the same as having none.**
    #[error(
        "the keyring holds something unreadable for this key: bring the key in from its backup"
    )]
    CorruptKey,

    /// A newer my-mail wrote the item. Nothing is wrong with it, and it must not be written over.
    #[error("a newer version of my-mail saved this sign-in: use that version")]
    TooNew,

    /// The keyring failed in another way.
    #[error("the keyring failed")]
    Failed(#[source] SystemError),
}

/// The label a password manager shows for every account but Microsoft's ([`CredentialStore::save_secret`]).
const LABEL: &str = "my-mail: sign-in of an account";

/// The label a password manager shows for the passphrase of a private key: nothing of whose it is.
const KEY_LABEL: &str = "my-mail: a key";

/// What is unreadable for a key is no sign-in.
fn of_key(error: CredentialStoreError) -> CredentialStoreError {
    match error {
        CredentialStoreError::Corrupt => CredentialStoreError::CorruptKey,
        other => other,
    }
}

/// The label a password manager shows for an account of Microsoft, as it always was: `my-mail: <address>`.
fn label(account: &AccountIdentity) -> String {
    let name = account
        .username
        .as_deref()
        .or(account.display_name.as_deref())
        .map_or_else(|| account.id.keyring_key(), str::to_owned);
    format!("my-mail: {name}")
}

/// The text of what was kept.
fn text(kept: &Kept) -> Result<&str, CredentialStoreError> {
    std::str::from_utf8(&kept.secret)
        .ok()
        .filter(|text| !text.is_empty())
        .ok_or(CredentialStoreError::Corrupt)
}

/// The secrets of the accounts, in the system's credential store.
pub struct CredentialStore {
    system: system::Store,
}

impl fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialStore")
            .field("backend", &self.system.name())
            .finish()
    }
}

/// What [`remove_all_secrets`] removes.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhichSecrets {
    /// Every one.
    All,
    /// All but the passphrases of private keys: while a key stays, nobody could open it without.
    AllButKeys,
}

/// Removes the secrets of my-mail from the Credential Manager, for the uninstaller of a user who wants nothing to stay
/// (`packaging/windows/my-mail.iss`). On the other systems no uninstaller runs a program of ours.
///
/// # Errors
///
/// [`CredentialStoreError`] when Windows refuses; some may be gone then.
#[cfg(windows)]
pub fn remove_all_secrets(which: WhichSecrets) -> Result<(), CredentialStoreError> {
    system::remove_all(which)
}

impl CredentialStore {
    fn with(system: system::Store) -> Self {
        Self { system }
    }

    /// Opens the user's own: on Linux the default keyring, through the secret portal inside Flatpak and through the
    /// Secret Service on the session bus otherwise. This asks the user nothing: a keyring that has to be made first counts as
    /// locked, and is made when [`Ask::User`] or [`CredentialStore::unlock`] allows it.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError::Unavailable`] when nobody answers.
    pub async fn open() -> Result<Self, CredentialStoreError> {
        system::Store::open().await.map(Self::with)
    }

    /// Opens the default keyring on the D-Bus bus at `address`. Only Linux has one; elsewhere it is unavailable.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::open`].
    pub async fn on_bus(address: &str) -> Result<Self, CredentialStoreError> {
        system::Store::on_bus(address).await.map(Self::with)
    }

    /// Whether the store is locked, or has to be made first, without asking the user anything.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when it is unavailable or fails.
    pub async fn is_locked(&self) -> Result<bool, CredentialStoreError> {
        self.system.is_locked().await
    }

    /// Whether the store itself is open, and the system asks the user first whether this version of my-mail may read what an earlier one
    /// kept there: macOS does, after every update. To be asked when the store counts as locked; it asks the user nothing.
    /// [`CredentialStore::unlock`] brings that question up.
    pub async fn asks_about_new_version(&self) -> bool {
        self.system.asks_about_new_version().await
    }

    /// Unlocks the store if it is locked, and makes one where there is none; the system asks the user in a window of its own. For the button "Unlock…"
    /// (`docs/DESIGN.md` §3.48).
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError::Locked`] or [`CredentialStoreError::Dismissed`] when it stays locked; the others when it is unavailable or fails.
    pub async fn unlock(&self) -> Result<(), CredentialStoreError> {
        self.system.unlock().await
    }

    /// Stores (or replaces) all the secrets of an account. Parts of them that a newer my-mail wrote stay.
    ///
    /// The entry's label, which the system's own window shows, does not say whose it is: on Linux every program on the bus can
    /// read it while the keyring is locked. The user does not need it there, as my-mail itself changes and removes what it stored.
    ///
    /// They are filed under `identity`. When that changes, because the user changed the server or the user name, the
    /// caller saves them under the new one first and then deletes the old.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, stays locked, or fails. An entry that can't be read is not written
    /// over: [`CredentialStoreError::TooNew`], or [`CredentialStoreError::Corrupt`], which only
    /// [`CredentialStore::delete_secret`] takes away.
    pub async fn save_secret(
        &self,
        identity: &Identity,
        secret: &AccountSecret,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let before = self.load_secret(identity, ask).await?;
        let secret = match before {
            Some(before) => secret.keeping_unknown(before),
            None => secret.clone(),
        };
        self.write(identity, LABEL, &secret, ask).await
    }

    async fn write(
        &self,
        identity: &Identity,
        label: &str,
        secret: &AccountSecret,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let text = secret
            .to_text()
            .map_err(|error| CredentialStoreError::Failed(SystemError::new(error)))?;
        self.system
            .save(Place::Account(identity), label, None, &text, ask)
            .await
    }

    /// The secrets of an account, or `None` if the store has none for it.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, locked, or fails; [`CredentialStoreError::Corrupt`] when
    /// they can't be read; [`CredentialStoreError::TooNew`] when a newer my-mail wrote them.
    pub async fn load_secret(
        &self,
        identity: &Identity,
        ask: Ask,
    ) -> Result<Option<AccountSecret>, CredentialStoreError> {
        match self.system.load(Place::Account(identity), ask).await? {
            Some(kept) => AccountSecret::from_text(text(&kept)?).map(Some),
            None => Ok(None),
        }
    }

    /// Removes the secrets of an account, also those that can't be read; removing what is not there is not an error.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, stays locked, or fails: then they are still there.
    pub async fn delete_secret(
        &self,
        identity: &Identity,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        self.system.delete(Place::Account(identity), ask).await
    }

    /// Stores (or replaces) the passphrase of a private key. Whoever calls this reads it back before a key depends on it: some
    /// stores forget what they said they saved.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, stays locked, or fails; and for an empty passphrase, which is none.
    pub async fn save_key_passphrase(
        &self,
        entry: KeyEntry,
        passphrase: &SecretString,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let passphrase = passphrase.expose_secret();
        if passphrase.is_empty() {
            return Err(CredentialStoreError::Failed(SystemError::new(
                "an empty passphrase protects no key",
            )));
        }
        self.system
            .save(Place::Key(entry), KEY_LABEL, None, passphrase, ask)
            .await
            .map_err(of_key)
    }

    /// The passphrase of a private key, or `None`. **`None` is only said by a store that is open**: one that is locked is
    /// [`CredentialStoreError::Locked`], and proves nothing.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, locked, or fails; [`CredentialStoreError::CorruptKey`] when
    /// something is there that can't be read.
    pub async fn load_key_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<Option<SecretString>, CredentialStoreError> {
        let kept = self.system.load(Place::Key(entry), ask).await;
        match kept.map_err(of_key)? {
            Some(kept) => Ok(Some(text(&kept).map_err(of_key)?.into())),
            None => Ok(None),
        }
    }

    /// Removes the passphrase of a private key, also one that can't be read; removing what is not there is not an error.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the store is unavailable, stays locked, or fails: then it is still there.
    pub async fn delete_key_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let deleted = self.system.delete(Place::Key(entry), ask).await;
        deleted.map_err(of_key)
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
        self.save_token(account, token, Ask::User).await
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
        self.save_token(account, token, Ask::Nobody).await
    }

    async fn save_token(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let identity = account.id.into();
        // What else is in the entry stays, and one that can't be read is an error.
        let mut secret = self.load_secret(&identity, ask).await?.unwrap_or_default();
        secret.refresh = Some(token.clone());
        self.write(&identity, &label(account), &secret, ask).await
    }

    /// The account's refresh token, or `None` if the keyring has none for it.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::load_secret`].
    pub async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        let secret = self.load_secret(&(*account).into(), Ask::User).await?;
        Ok(secret.and_then(|secret| secret.refresh))
    }

    /// Removes the account's refresh token; removing one that is not there is not an error.
    ///
    /// # Errors
    ///
    /// [`CredentialStoreError`] when the keyring is unavailable, stays locked, or fails.
    pub async fn delete(&self, account: &IdentityKey) -> Result<(), CredentialStoreError> {
        self.delete_secret(&(*account).into(), Ask::User).await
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
        self.system.delete(Place::LiveTest(slot), Ask::User).await?;
        self.system
            .save(
                Place::LiveTest(slot),
                &format!("my-mail live test: {slot}"),
                Some(&account.keyring_key()),
                token.expose_secret(),
                Ask::User,
            )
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
        let Some(kept) = self.system.load(Place::LiveTest(slot), Ask::User).await? else {
            return Ok(None);
        };
        let token = AccountSecret::from_text(text(&kept)?)?
            .refresh
            .ok_or(CredentialStoreError::Corrupt)?;
        let account = kept
            .account
            .as_deref()
            .and_then(parse_identity_key)
            .ok_or(CredentialStoreError::Corrupt)?;
        Ok(Some((account, token)))
    }

    /// Removes the live-test credential of `slot`.
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::delete`].
    pub async fn delete_live_test(&self, slot: LiveTestSlot) -> Result<(), CredentialStoreError> {
        self.system.delete(Place::LiveTest(slot), Ask::User).await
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
    fn a_slot_is_named_work_or_personal() {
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
        let gone = || SystemError::new("gone");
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
            (
                CredentialStoreError::CorruptKey,
                "the keyring holds something unreadable for this key: bring the key in from its backup",
            ),
            (CredentialStoreError::Failed(gone()), "the keyring failed"),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }
}
