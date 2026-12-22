//! What the accounts need from the outside, as three small traits with one real adapter each: the
//! database ([`Records`], the store), the keyring ([`Vault`], the Secret Service through auth's
//! credential store) and the system browser ([`Browser`], the `OpenURI` portal). The account
//! manager is written against the traits so the tests can make each one fail exactly where they
//! want; the app always gets the real adapters.

use std::future::Future;
use std::sync::Arc;

use my_mail_auth::{AccountIdentity, CredentialStore, CredentialStoreError, RefreshToken};
use my_mail_model::{Account, AccountId, IdentityKey, NewAccount};
use my_mail_store::{NotOnServer, Store, StoreError};
use tokio::sync::OnceCell;

use super::Bus;
use super::portal::{self, BrowserError};
use super::view::ParentWindow;

/// The accounts in the database.
pub(crate) trait Records: Clone + Send + Sync + 'static {
    /// Every account in order, pending removals included.
    fn accounts(&self) -> impl Future<Output = Result<Vec<Account>, StoreError>> + Send;
    /// One account.
    fn account(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<Account>, StoreError>> + Send;
    /// Adds an account that stays hidden until it is confirmed.
    fn add_pending(
        &self,
        new: NewAccount,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send;
    /// Marks or unmarks a pending removal (unmarking also confirms a pending add).
    fn set_removal_pending(
        &self,
        id: AccountId,
        pending: bool,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send;
    /// Puts every account in this order.
    fn reorder(
        &self,
        order: Vec<AccountId>,
    ) -> impl Future<Output = Result<Vec<Account>, StoreError>> + Send;
    /// Removes an account's row.
    fn remove(&self, id: AccountId) -> impl Future<Output = Result<Account, StoreError>> + Send;
    /// What only this computer has of an account.
    fn not_on_server(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<NotOnServer, StoreError>> + Send;
    /// Closes the database.
    fn close(self) -> impl Future<Output = Result<(), StoreError>> + Send;
}

impl Records for Store {
    fn accounts(&self) -> impl Future<Output = Result<Vec<Account>, StoreError>> + Send {
        Store::accounts(self)
    }

    fn account(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<Account>, StoreError>> + Send {
        Store::account(self, id)
    }

    fn add_pending(
        &self,
        new: NewAccount,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send {
        Store::add_pending_account(self, new)
    }

    fn set_removal_pending(
        &self,
        id: AccountId,
        pending: bool,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send {
        Store::set_removal_pending(self, id, pending)
    }

    fn reorder(
        &self,
        order: Vec<AccountId>,
    ) -> impl Future<Output = Result<Vec<Account>, StoreError>> + Send {
        Store::reorder_accounts(self, order)
    }

    fn remove(&self, id: AccountId) -> impl Future<Output = Result<Account, StoreError>> + Send {
        Store::remove_account(self, id)
    }

    fn not_on_server(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<NotOnServer, StoreError>> + Send {
        Store::not_on_server(self, id)
    }

    fn close(self) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::close(self)
    }
}

/// The refresh tokens in the keyring, filed under the account's identity.
pub(crate) trait Vault: Send + Sync + 'static {
    /// Stores or replaces a token; a locked keyring asks the user to unlock it (someone is at the
    /// screen waiting for the sign-in).
    fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Stores or replaces a token without asking anything; a locked keyring is an error.
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// The token of an account, or `None`.
    fn load(
        &self,
        account: &IdentityKey,
    ) -> impl Future<Output = Result<Option<RefreshToken>, CredentialStoreError>> + Send;
    /// Removes an account's token; a missing one is not an error.
    fn delete(
        &self,
        account: &IdentityKey,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
}

/// The user's keyring through auth's [`CredentialStore`], opened when first needed and kept: a
/// keyring that is missing at start-up (state 10) may be started later, and is found then.
pub(crate) struct Keyring {
    bus: Bus,
    store: OnceCell<CredentialStore>,
}

impl Keyring {
    pub(crate) fn new(bus: Bus) -> Self {
        Self {
            bus,
            store: OnceCell::new(),
        }
    }

    async fn store(&self) -> Result<&CredentialStore, CredentialStoreError> {
        self.store
            .get_or_try_init(|| async {
                match &self.bus {
                    Bus::Session => CredentialStore::open().await,
                    Bus::Address(address) => {
                        let connection = zbus::connection::Builder::address(address.as_str())
                            .build()
                            .await
                            .map_err(|error| {
                                CredentialStoreError::Unavailable(oo7::Error::DBus(
                                    oo7::dbus::Error::ZBus(error),
                                ))
                            })?;
                        CredentialStore::on_connection(connection).await
                    }
                }
            })
            .await
    }
}

impl Vault for Keyring {
    async fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.store().await?.save(account, token).await
    }

    async fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        self.store().await?.save_if_unlocked(account, token).await
    }

    async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        self.store().await?.load(account).await
    }

    async fn delete(&self, account: &IdentityKey) -> Result<(), CredentialStoreError> {
        self.store().await?.delete(account).await
    }
}

impl<V: Vault> Vault for Arc<V> {
    fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::save(self, account, token)
    }

    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::save_quietly(self, account, token)
    }

    fn load(
        &self,
        account: &IdentityKey,
    ) -> impl Future<Output = Result<Option<RefreshToken>, CredentialStoreError>> + Send {
        V::load(self, account)
    }

    fn delete(
        &self,
        account: &IdentityKey,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::delete(self, account)
    }
}

/// Opens an address in the user's browser.
pub(crate) trait Browser: Send + Sync + 'static {
    /// Opens `url`, for `window`; returns once the desktop answered.
    fn open(
        &self,
        url: &str,
        window: &ParentWindow,
    ) -> impl Future<Output = Result<(), BrowserError>> + Send;
}

/// The freedesktop `OpenURI` portal on a bus.
pub(crate) struct Portal {
    bus: Bus,
}

impl Portal {
    pub(crate) fn new(bus: Bus) -> Self {
        Self { bus }
    }
}

impl Browser for Portal {
    async fn open(&self, url: &str, window: &ParentWindow) -> Result<(), BrowserError> {
        portal::open_uri(&self.bus, url, window).await
    }
}
