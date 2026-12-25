//! Windows: the Credential Manager.
//!
//! **Not tried on Windows yet.** It compiles for it, and the part that needs no Windows (`pieces.rs`) is tested
//! everywhere. Until it ran there, my-mail does not count as supported there.
//!
//! Each secret is a generic credential named after its place. It is never locked and asks nothing: it opens with the
//! user's session. It stays on this computer and does not travel with a roaming profile. A secret longer than the 2,560
//! bytes Windows takes for one entry is cut into pieces (`pieces.rs`).
//!
//! The calls block, so they run on a thread for that, one at a time: a secret in pieces is several entries.

use std::io;
use std::sync::{Mutex, PoisonError};

use secrecy::zeroize::Zeroizing;

use self::raw::Manager;
use super::pieces::{self, Trouble};
use super::{Kept, Place, SystemStore};
use crate::keyring::{Ask, CredentialStoreError, SystemError, WhichSecrets};

#[path = "windows_raw.rs"]
mod raw;

/// `ERROR_NO_SUCH_LOGON_SESSION`: my-mail runs without a user's session, where there is no store.
const NO_SESSION: i32 = 1312;

/// One reader or writer at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub(in crate::keyring) struct Store;

fn sorted(trouble: Trouble<io::Error>) -> CredentialStoreError {
    match trouble {
        Trouble::System(error) if error.raw_os_error() == Some(NO_SESSION) => {
            CredentialStoreError::Unavailable(SystemError::new(error))
        }
        Trouble::System(error) => CredentialStoreError::Failed(SystemError::new(error)),
        Trouble::Broken => CredentialStoreError::Corrupt,
        Trouble::TooNew => CredentialStoreError::TooNew,
        Trouble::TooLong => CredentialStoreError::Failed(SystemError::new(trouble)),
    }
}

async fn off_the_way<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Trouble<io::Error>> + Send + 'static,
) -> Result<T, CredentialStoreError> {
    let work = move || {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        work().map_err(sorted)
    };
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(CredentialStoreError::Failed(SystemError::new(error))))
}

/// Removes everything my-mail ever kept here, or all but what belongs to private keys. It blocks: whoever calls it is about to end.
pub(in crate::keyring) fn remove_all(which: WhichSecrets) -> Result<(), CredentialStoreError> {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let start = format!("{}/", crate::keyring::APP_ID);
    let stays = (which == WhichSecrets::AllButKeys).then(super::start_of_keys);
    pieces::delete_all(&Manager, &start, stays.as_deref()).map_err(sorted)
}

#[allow(
    clippy::unused_async_trait_impl,
    reason = "other systems have to wait where this one has the answer at once"
)]
impl SystemStore for Store {
    async fn open() -> Result<Self, CredentialStoreError> {
        Ok(Self)
    }

    async fn on_bus(_: &str) -> Result<Self, CredentialStoreError> {
        Err(CredentialStoreError::Unavailable(SystemError::new(
            "there is no D-Bus on Windows",
        )))
    }

    fn name(&self) -> &'static str {
        "Credential Manager"
    }

    async fn is_locked(&self) -> Result<bool, CredentialStoreError> {
        Ok(false)
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        Ok(())
    }

    async fn load(&self, place: Place<'_>, _: Ask) -> Result<Option<Kept>, CredentialStoreError> {
        let name = place.name();
        let Some(content) = off_the_way(move || pieces::load(&Manager, &name)).await? else {
            return Ok(None);
        };
        // The account of a live test stands in the first line, which is empty for every other secret.
        let end = content.iter().position(|byte| *byte == b'\n');
        let (account, secret) = content.split_at(end.ok_or(CredentialStoreError::Corrupt)?);
        let account = std::str::from_utf8(account).map_err(|_| CredentialStoreError::Corrupt)?;
        Ok(Some(Kept {
            secret: Zeroizing::new(secret[1..].to_vec()),
            account: (!account.is_empty()).then(|| account.to_owned()),
        }))
    }

    async fn save(
        &self,
        place: Place<'_>,
        label: &str,
        account: Option<&str>,
        secret: &str,
        _: Ask,
    ) -> Result<(), CredentialStoreError> {
        let account = account.unwrap_or_default();
        let mut content = Zeroizing::new(Vec::with_capacity(account.len() + 1 + secret.len()));
        content.extend_from_slice(account.as_bytes());
        content.push(b'\n');
        content.extend_from_slice(secret.as_bytes());
        let mut id = [0; 8];
        getrandom::fill(&mut id)
            .map_err(|error| CredentialStoreError::Failed(SystemError::new(error)))?;
        let (name, label) = (place.name(), label.to_owned());
        off_the_way(move || pieces::save(&Manager, &name, &label, &content, id)).await
    }

    async fn delete(&self, place: Place<'_>, _: Ask) -> Result<(), CredentialStoreError> {
        let name = place.name();
        off_the_way(move || pieces::delete(&Manager, &name)).await
    }
}
