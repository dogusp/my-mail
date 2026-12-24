//! What my-mail asks of a system's credential store ([`SystemStore`]), and which file answers on which system. This is
//! the only place that names the systems.
//!
//! | System | File | Where the secrets are |
//! | --- | --- | --- |
//! | Linux and its relatives | `linux.rs` | the Secret Service, or the secret portal inside Flatpak |
//! | Windows | `windows.rs` | the Credential Manager |
//! | macOS | `macos.rs` | the login keychain |

use std::future::Future;

use my_mail_model::Identity;
use secrecy::zeroize::Zeroizing;
use sha2::{Digest as _, Sha256};

use super::{Ask, CredentialStoreError, LiveTestSlot};

#[cfg(not(any(windows, target_os = "macos")))]
#[path = "system/linux.rs"]
mod here;
#[cfg(target_os = "macos")]
#[path = "system/macos.rs"]
mod here;
#[cfg(windows)]
#[path = "system/windows.rs"]
mod here;

/// The logic of `macos.rs` that needs no Mac, tested everywhere.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod one_entry;
/// The logic of `windows.rs` that needs no Windows, tested everywhere.
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod pieces;

/// The store of the system my-mail was built for.
pub(super) use here::Store;

/// Where one secret is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place<'a> {
    /// An account's.
    Account(&'a Identity),
    /// A live test's, apart from every account.
    LiveTest(LiveTestSlot),
}

/// `bytes` in hexadecimal.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a string does not fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// An account in a form that names nobody: the hash of its provider and its key.
#[cfg(not(any(windows, target_os = "macos")))]
fn fingerprint(identity: &Identity) -> String {
    let name = format!("{}/{}", identity.provider().as_str(), identity.key());
    hex(&Sha256::digest(name.as_bytes()))
}

impl Place<'_> {
    /// The place in one text, for the systems that file by a name. It ends in a part of its own hash, because Windows
    /// takes `Ann` and `ann` for one name, and a mail server may not.
    #[cfg(any(windows, target_os = "macos", test))]
    fn name(&self) -> String {
        let name = match self {
            Self::Account(identity) => {
                format!("{}/{}", identity.provider().as_str(), identity.key())
            }
            Self::LiveTest(slot) => format!("live-test/{slot}"),
        };
        let mark = hex(&Sha256::digest(name.as_bytes())[..8]);
        format!("{}/{name}/{mark}", super::APP_ID)
    }
}

/// A secret as it was kept, not looked at yet.
pub(super) struct Kept {
    pub(super) secret: Zeroizing<Vec<u8>>,
    /// The account a live test's secret is for.
    pub(super) account: Option<String>,
}

/// One system's credential store. A secret is replaced as a whole: whatever fails, and wherever my-mail ends, either the
/// old one or the new one is there.
pub(super) trait SystemStore: Sized + Send + Sync {
    /// Finds the user's own. This never asks the user anything, and [`Ask::Nobody`] holds from here on: what a system has to
    /// ask, to open the store or to make the first one, it asks in the calls below that may.
    fn open() -> impl Future<Output = Result<Self, CredentialStoreError>> + Send;

    /// Opens the one on the D-Bus bus at `address`, which only Linux has.
    fn on_bus(address: &str) -> impl Future<Output = Result<Self, CredentialStoreError>> + Send;

    /// What it is called, for a log.
    fn name(&self) -> &'static str;

    /// Whether the user has to unlock it first, or to make one.
    fn is_locked(&self) -> impl Future<Output = Result<bool, CredentialStoreError>> + Send;

    /// Unlocks it if it is locked, and makes one where there is none, which asks the user.
    fn unlock(&self) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;

    /// The secret there, or `None`.
    fn load(
        &self,
        place: Place<'_>,
        ask: Ask,
    ) -> impl Future<Output = Result<Option<Kept>, CredentialStoreError>> + Send;

    /// Puts a secret there, in place of what was there. `label` is what the system's own window shows; `account` comes
    /// back in [`Kept::account`].
    fn save(
        &self,
        place: Place<'_>,
        label: &str,
        account: Option<&str>,
        secret: &str,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;

    /// Removes the secret there, also one that can't be read. It succeeds only when the secret is gone; none there is fine.
    fn delete(
        &self,
        place: Place<'_>,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
}

#[cfg(test)]
mod tests {
    use my_mail_model::MailboxLogin;

    use super::*;

    #[test]
    #[cfg(not(any(windows, target_os = "macos")))]
    fn a_fingerprint_names_nobody_and_tells_accounts_apart() {
        let of = |login: &str| {
            fingerprint(&MailboxLogin::new("imap.example.com", login).unwrap().into())
        };
        // printf 'mail_server/imap.example.com/Ann' | sha256sum
        assert_eq!(
            of("Ann"),
            "1bf569e7e1120fb4d35c2888cd072e2b8e4aceecb857e7cfddc0d456bf7d1361"
        );
        assert_ne!(of("Ann"), of("ann"));
    }

    #[test]
    fn names_differ_where_only_the_case_does() {
        let name = |login: &str| {
            let identity = Identity::from(MailboxLogin::new("imap.example.com", login).unwrap());
            Place::Account(&identity).name()
        };
        assert!(
            name("Ann").starts_with("io.github.dogusp.my-mail/mail_server/imap.example.com/Ann/")
        );
        assert_eq!(name("Ann"), name("Ann"));
        assert_ne!(name("Ann").to_lowercase(), name("ann").to_lowercase());
        assert!(
            Place::LiveTest(LiveTestSlot::Work)
                .name()
                .starts_with("io.github.dogusp.my-mail/live-test/work/")
        );
    }
}
