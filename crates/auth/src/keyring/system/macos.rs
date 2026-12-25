//! macOS: the login keychain.
//!
//! **Not tried on a Mac yet**, nor compiled outside GitHub's runner. The part that needs no Mac (`one_entry.rs`) is
//! tested everywhere. Until it ran there, my-mail does not count as supported there.
//!
//! The newer keychain needs an entitlement that only a paid certificate gives (Apple's TN3137), so it is the login
//! keychain, with one entry for everything (`one_entry.rs`). It is open while the user is signed in, unless they locked it
//! or refuse my-mail.
//!
//! The calls block, some until the user answered, so they run on a thread for that. One at a time: a change reads the
//! entry and writes it again, and "ask nobody" holds for the whole process.

use std::sync::{Mutex, PoisonError};

use secrecy::zeroize::Zeroizing;
use security_framework::base::Error;
use security_framework::os::macos::keychain::SecKeychain;
use security_framework::passwords::{
    PasswordOptions, delete_generic_password, generic_password, set_generic_password,
};

#[path = "macos_raw.rs"]
mod raw;

use super::one_entry::{self, Entry, Trouble, Unreadable};
use super::{Kept, Place, SystemStore};
use crate::keyring::{APP_ID, Ask, CredentialStoreError, SystemError};

/// The entry's "account"; its "service" is my-mail's id.
const ENTRY: &str = "Accounts";

/// `errSecItemNotFound`.
const NOT_FOUND: i32 = -25300;
/// `errSecNotAvailable`, `errSecNoSuchKeychain` and `errSecNoDefaultKeychain`.
const NO_KEYCHAIN: [i32; 3] = [-25291, -25294, -25307];
/// `errSecInteractionNotAllowed`: it would have to ask.
const WOULD_ASK: i32 = -25308;
/// `errSecUserCanceled` and `errSecAuthFailed`: the user closed the question, or said no.
const REFUSED: [i32; 2] = [-128, -25293];

/// One reader or writer at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub(in crate::keyring) struct Store;

fn sorted(error: Error) -> CredentialStoreError {
    match error.code() {
        WOULD_ASK => CredentialStoreError::Locked,
        code if REFUSED.contains(&code) => CredentialStoreError::Dismissed,
        code if NO_KEYCHAIN.contains(&code) => {
            CredentialStoreError::Unavailable(SystemError::new(error))
        }
        _ => CredentialStoreError::Failed(SystemError::new(error)),
    }
}

/// The entry, or `None`.
fn read() -> Result<Option<Zeroizing<Vec<u8>>>, CredentialStoreError> {
    match generic_password(PasswordOptions::new_generic_password(APP_ID, ENTRY)) {
        Ok(entry) => Ok(Some(Zeroizing::new(entry))),
        Err(error) if error.code() == NOT_FOUND => Ok(None),
        Err(error) => Err(sorted(error)),
    }
}

/// my-mail's entry in the keychain.
struct Keychain;

impl Entry for Keychain {
    type Error = CredentialStoreError;

    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, CredentialStoreError> {
        read()
    }

    fn write(&self, content: &[u8]) -> Result<(), CredentialStoreError> {
        set_generic_password(APP_ID, ENTRY, content).map_err(sorted)
    }

    fn delete(&self) -> Result<(), CredentialStoreError> {
        match delete_generic_password(APP_ID, ENTRY) {
            Err(error) if error.code() != NOT_FOUND => Err(sorted(error)),
            _ => Ok(()),
        }
    }
}

fn told(trouble: Trouble<CredentialStoreError>) -> CredentialStoreError {
    match trouble {
        Trouble::System(error) => error,
        Trouble::Unreadable(Unreadable::Broken) => CredentialStoreError::Corrupt,
        Trouble::Unreadable(Unreadable::TooNew) => CredentialStoreError::TooNew,
        Trouble::Form => {
            CredentialStoreError::Failed(SystemError::new("the entry could not be written"))
        }
    }
}

async fn off_the_way<T: Send + 'static>(
    ask: Ask,
    work: impl FnOnce() -> Result<T, CredentialStoreError> + Send + 'static,
) -> Result<T, CredentialStoreError> {
    let work = move || {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        let _silence = match ask {
            Ask::User => None,
            Ask::Nobody => Some(SecKeychain::disable_user_interaction().map_err(sorted)?),
        };
        work()
    };
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|error| Err(CredentialStoreError::Failed(SystemError::new(error))))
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
            "there is no D-Bus on macOS",
        )))
    }

    fn name(&self) -> &'static str {
        "login keychain"
    }

    /// Whether my-mail's entry can't be read without asking, which is what matters: an open keychain may still ask about
    /// a new version of my-mail.
    async fn is_locked(&self) -> Result<bool, CredentialStoreError> {
        match off_the_way(Ask::Nobody, read).await {
            Ok(_) => Ok(false),
            Err(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => Ok(true),
            Err(error) => Err(error),
        }
    }

    /// macOS knows a program without a paid signature by the hash of its code, so every version is another one to it. A keychain that is
    /// open and still would ask, asks about that.
    async fn asks_about_new_version(&self) -> bool {
        let look = || {
            let would_ask = matches!(
                read(),
                Err(CredentialStoreError::Locked | CredentialStoreError::Dismissed)
            );
            Ok(would_ask && raw::is_default_keychain_open())
        };
        off_the_way(Ask::Nobody, look).await.unwrap_or(false)
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        match off_the_way(Ask::User, read).await {
            Ok(_) => Ok(()),
            Err(CredentialStoreError::Dismissed) => Err(CredentialStoreError::Locked),
            Err(error) => Err(error),
        }
    }

    async fn load(&self, place: Place<'_>, ask: Ask) -> Result<Option<Kept>, CredentialStoreError> {
        let name = place.name();
        off_the_way(ask, move || {
            let found = one_entry::load(&Keychain, &name).map_err(told)?;
            Ok(found.map(|(secret, account)| Kept {
                secret: Zeroizing::new(secret.as_bytes().to_vec()),
                account,
            }))
        })
        .await
    }

    /// The label is not used: there is one entry for all, named after my-mail.
    async fn save(
        &self,
        place: Place<'_>,
        _: &str,
        account: Option<&str>,
        secret: &str,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let name = place.name();
        let account = account.map(str::to_owned);
        let secret = Zeroizing::new(secret.to_owned());
        off_the_way(ask, move || {
            one_entry::save(&Keychain, &name, &secret, account.as_deref()).map_err(told)
        })
        .await
    }

    async fn delete(&self, place: Place<'_>, ask: Ask) -> Result<(), CredentialStoreError> {
        let name = place.name();
        // Only a new sign-in may replace an entry that is broken as a whole: that is what the user waits for then.
        let may_replace = ask == Ask::User && !matches!(place, Place::Key(_));
        off_the_way(ask, move || {
            one_entry::delete(&Keychain, &name, may_replace).map_err(told)
        })
        .await
    }
}
