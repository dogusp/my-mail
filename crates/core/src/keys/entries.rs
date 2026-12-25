//! The passphrases of our own keys in the system's credential store: one entry for each, by a number made by chance.
//!
//! An entry is written before it is believed: what was saved is read back and compared, as some stores say "saved" and keep
//! nothing. **A store that is locked, missing or failing proves nothing about an entry**; only an open one says that there is none.

use std::sync::Arc;

use my_mail_auth::{Ask, CredentialStoreError, KeyEntry};
use my_mail_confine::Secret;
use my_mail_store::KeyEntryId;
use secrecy::{ExposeSecret as _, SecretString};
use tokio::sync::Mutex;

use crate::accounts::ports::Vault;

/// Why the credential store gave no answer about an entry, or didn't take one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoStore {
    /// It is locked. One that fails in another way counts as this: nothing is known then either.
    #[error("the credential store is locked")]
    Locked,
    /// There is none.
    #[error("there is no credential store")]
    Missing,
    /// It is open, and what it has for this key can't be read. That is not the same as having nothing.
    #[error("the credential store has something unreadable for this key")]
    Unreadable,
}

impl From<CredentialStoreError> for NoStore {
    fn from(error: CredentialStoreError) -> Self {
        match error {
            CredentialStoreError::Unavailable(_) => Self::Missing,
            CredentialStoreError::Corrupt | CredentialStoreError::CorruptKey => Self::Unreadable,
            error => {
                tracing::debug!(%error, "the credential store gave nothing for a key");
                Self::Locked
            }
        }
    }
}

/// The entries of our own keys.
pub(crate) struct Entries<V> {
    vault: Arc<V>,
    /// The lock of the accounts' manager, under which everything in the credential store is written.
    writes: Arc<Mutex<()>>,
}

fn named(entry: KeyEntryId) -> KeyEntry {
    KeyEntry::from_bytes(*entry.as_bytes())
}

impl<V: Vault> Entries<V> {
    pub(crate) fn new(vault: Arc<V>, writes: Arc<Mutex<()>>) -> Self {
        Self { vault, writes }
    }

    /// The passphrase in this entry. `None` if an open store has no such entry.
    pub(crate) async fn read(
        &self,
        entry: KeyEntryId,
        ask: Ask,
    ) -> Result<Option<Secret>, NoStore> {
        let found = self.vault.load_passphrase(named(entry), ask).await?;
        Ok(found.map(|found| Secret::from(found.expose_secret().as_bytes())))
    }

    /// Saves a passphrase, and gives back what the store has then. The user is at the screen and waits for this.
    pub(crate) async fn save(
        &self,
        entry: KeyEntryId,
        passphrase: &Secret,
    ) -> Result<Secret, NoStore> {
        let Ok(text) = std::str::from_utf8(passphrase) else {
            return Err(NoStore::Unreadable);
        };
        let text = SecretString::from(text);
        let _writes = self.writes.lock().await;
        self.vault
            .save_passphrase(named(entry), &text, Ask::User)
            .await?;
        let kept = self.read(entry, Ask::Nobody).await?;
        kept.filter(|kept| kept[..] == passphrase[..])
            .ok_or(NoStore::Unreadable)
    }

    /// Deletes an entry. One that isn't there is fine.
    pub(crate) async fn delete(&self, entry: KeyEntryId) -> Result<(), NoStore> {
        let _writes = self.writes.lock().await;
        let deleted = self.vault.delete_passphrase(named(entry), Ask::Nobody);
        Ok(deleted.await?)
    }

    /// Whether the store is open now.
    pub(crate) async fn check(&self) -> Result<(), NoStore> {
        Ok(self.vault.check().await?)
    }

    /// How long a locked one is left alone before that is looked at again.
    pub(crate) fn look_every(&self) -> std::time::Duration {
        self.vault.look_every()
    }
}
