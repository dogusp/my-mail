//! What the accounts need from the outside, as three small traits with one real adapter each: the
//! database ([`Records`], the store), the keyring ([`Vault`], the system's through auth's
//! credential store) and the system browser ([`Browser`], the `OpenURI` portal). The account
//! manager is written against the traits so the tests can make each one fail exactly where they
//! want; the app always gets the real adapters.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use my_mail_auth::{
    AccountIdentity, AccountSecret, Ask, CredentialStore, CredentialStoreError, KeyEntry,
    RefreshToken,
};
use my_mail_model::{
    Account, AccountId, Capabilities, DavServers, DisplayName, Identity, IdentityKey, MailServers,
    NewAccount, Permissions, SentCopy, ServerId,
};
use my_mail_store::{
    DavDeclined, NotOnServer, OwnClient, OwnClientNeeds, OwnClientResult, SentCopies, Store,
    StoreError,
};
use secrecy::SecretString;
use tokio::sync::Mutex;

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
    /// The mail servers of an account that has some.
    fn mail_servers(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<MailServers>, StoreError>> + Send;

    /// Gives an account at a mail server other servers for its mail; whether it is another mailbox now
    /// ([`Store::set_servers`]). `dav` are those of its calendars and contacts, which stay where they are. The account's work has
    /// to be over.
    fn change_servers(
        &self,
        id: AccountId,
        mail: MailServers,
        dav: DavServers,
        anyway: bool,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Where the folders of an account at a mail server are there ([`Store::folder_addresses`]).
    fn folder_addresses(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<HashMap<ServerId, String>, StoreError>> + Send;
    /// What has to be known of an account with an app password at Gmail before it gets the user's own client
    /// ([`Store::own_client_needs`]).
    fn own_client_needs(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<OwnClientNeeds, StoreError>> + Send;
    /// Has the account reached by the user's own client from now on ([`Store::use_own_client`]). Its work has to be over. Servers of the user's
    /// own for calendars or contacts leave the account with it: the caller has seen, under the lock of the writes, that the user agreed to those
    /// that are there.
    fn use_own_client(
        &self,
        id: AccountId,
        with: OwnClient,
    ) -> impl Future<Output = Result<OwnClientResult, StoreError>> + Send;

    /// Writes down that an entry of the keyring that no account has yet is to go ([`Store::note_entry_to_remove`]).
    fn note_entry(&self, entry: Identity) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// The entries of the keyring that are to go and that no account uses.
    fn entries_to_remove(&self) -> impl Future<Output = Result<Vec<Identity>, StoreError>> + Send;
    /// The keyring has said that an entry is gone.
    fn entry_removed(&self, entry: Identity)
    -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Where the calendars and contacts of an account at a mail server are.
    fn dav_servers(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<DavServers, StoreError>> + Send;

    /// How many stars of its contacts only this computer keeps.
    fn stars_here(&self, id: AccountId) -> impl Future<Output = Result<u32, StoreError>> + Send;

    /// Gives an account at a mail server other servers for its calendars and contacts.
    fn set_dav_servers(
        &self,
        id: AccountId,
        servers: DavServers,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// Which of calendars and contacts the user wants none of.
    fn dav_declined(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<DavDeclined, StoreError>> + Send;

    /// Keeps which of them the user wants none of.
    fn set_dav_declined(
        &self,
        id: AccountId,
        declined: DavDeclined,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// What an account allowed when it signed in last.
    fn permissions(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Permissions, StoreError>> + Send;

    /// Notes what an account allowed, and what it can do with that.
    fn set_granted(
        &self,
        id: AccountId,
        permissions: Permissions,
        can: Capabilities,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;

    /// What an account can do.
    fn capabilities(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Capabilities, StoreError>> + Send;
    /// Who puts the copies of what is sent into Sent, as far as anybody knows.
    fn sent_copies(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<SentCopies, StoreError>> + Send;
    /// Keeps who is to put them there, as the user chose it.
    fn choose_sent_copy(
        &self,
        id: AccountId,
        choice: SentCopy,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// Gives an account another name.
    fn rename(
        &self,
        id: AccountId,
        name: DisplayName,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send;
    /// Gives an account without a name the one its sent mail is from, once.
    fn name_from_sent(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<Account>, StoreError>> + Send;
    /// Whether nobody has looked yet at my-mail's guesses which folder is which.
    fn folders_are_guessed(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;
    /// Notes that the server doesn't say which folder is which.
    fn note_folders_guessed(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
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

    fn mail_servers(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<MailServers>, StoreError>> + Send {
        Store::mail_servers(self, id)
    }

    async fn change_servers(
        &self,
        id: AccountId,
        mail: MailServers,
        dav: DavServers,
        anyway: bool,
    ) -> Result<bool, StoreError> {
        Ok(self.set_servers(id, mail, dav, anyway).await?.mail)
    }

    fn folder_addresses(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<HashMap<ServerId, String>, StoreError>> + Send {
        Store::folder_addresses(self, id)
    }

    fn own_client_needs(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<OwnClientNeeds, StoreError>> + Send {
        Store::own_client_needs(self, id)
    }

    fn use_own_client(
        &self,
        id: AccountId,
        with: OwnClient,
    ) -> impl Future<Output = Result<OwnClientResult, StoreError>> + Send {
        Store::use_own_client(self, id, with)
    }

    fn note_entry(&self, entry: Identity) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::note_entry_to_remove(self, entry)
    }

    fn entries_to_remove(&self) -> impl Future<Output = Result<Vec<Identity>, StoreError>> + Send {
        Store::entries_to_remove(self)
    }

    fn entry_removed(
        &self,
        entry: Identity,
    ) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::entry_removed(self, entry)
    }

    fn dav_servers(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<DavServers, StoreError>> + Send {
        Store::dav_servers(self, id)
    }

    fn stars_here(&self, id: AccountId) -> impl Future<Output = Result<u32, StoreError>> + Send {
        Store::stars_here(self, id)
    }

    async fn set_dav_servers(&self, id: AccountId, servers: DavServers) -> Result<(), StoreError> {
        // Changes that wait for the server from before are not given up without a word: then nothing is changed.
        Store::set_dav_servers(self, id, servers, false).await?;
        Ok(())
    }

    fn dav_declined(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<DavDeclined, StoreError>> + Send {
        Store::dav_declined(self, id)
    }

    fn set_dav_declined(
        &self,
        id: AccountId,
        declined: DavDeclined,
    ) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::set_dav_declined(self, id, declined)
    }

    fn permissions(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Permissions, StoreError>> + Send {
        Store::permissions(self, id)
    }

    async fn set_granted(
        &self,
        id: AccountId,
        permissions: Permissions,
        can: Capabilities,
    ) -> Result<(), StoreError> {
        self.set_permissions(id, permissions).await?;
        self.set_capabilities(id, can).await
    }

    fn capabilities(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Capabilities, StoreError>> + Send {
        Store::capabilities(self, id)
    }

    fn sent_copies(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<SentCopies, StoreError>> + Send {
        Store::sent_copies(self, id)
    }

    fn choose_sent_copy(
        &self,
        id: AccountId,
        choice: SentCopy,
    ) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::choose_sent_copy(self, id, choice)
    }

    fn rename(
        &self,
        id: AccountId,
        name: DisplayName,
    ) -> impl Future<Output = Result<Account, StoreError>> + Send {
        Store::rename_account(self, id, name)
    }

    fn name_from_sent(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<Option<Account>, StoreError>> + Send {
        Store::name_account_from_sent(self, id)
    }

    fn folders_are_guessed(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send {
        Store::folders_are_guessed(self, id)
    }

    fn note_folders_guessed(
        &self,
        id: AccountId,
    ) -> impl Future<Output = Result<(), StoreError>> + Send {
        Store::note_folders_guessed(self, id)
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
///
/// Only what the user waits for may bring up the system's own window: that is [`Vault::save`], [`Vault::save_secret`],
/// [`Vault::delete`] with [`Ask::User`], and [`Vault::unlock`]. Everything else gives
/// [`CredentialStoreError::Locked`].
pub(crate) trait Vault: Send + Sync + 'static {
    /// Stores or replaces a token; a locked keyring asks the user to unlock it (someone is at the
    /// screen waiting for the sign-in).
    fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Stores or replaces everything an account signs in with, as [`Vault::save`] does.
    fn save_secret(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Stores or replaces a token without asking anything; a locked keyring is an error.
    fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// As [`Self::save_secret`], without asking anything; a locked keyring is an error.
    fn save_secret_quietly(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Everything an account signs in with, or `None`, without asking anything.
    fn load_secret(
        &self,
        account: &Identity,
    ) -> impl Future<Output = Result<Option<AccountSecret>, CredentialStoreError>> + Send;
    /// The token of an account, or `None`, without asking anything.
    fn load(
        &self,
        account: &IdentityKey,
    ) -> impl Future<Output = Result<Option<RefreshToken>, CredentialStoreError>> + Send;
    /// Removes an account's token; a missing one is not an error.
    fn delete(
        &self,
        account: &Identity,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Stores the passphrase of a private key; with [`Ask::User`] a locked keyring asks the user.
    fn save_passphrase(
        &self,
        entry: KeyEntry,
        passphrase: &SecretString,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// The passphrase of a private key. `None` is said by an open keyring only.
    fn load_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> impl Future<Output = Result<Option<SecretString>, CredentialStoreError>> + Send;
    /// Removes the passphrase of a private key; a missing one is not an error.
    fn delete_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Whether the tokens can be read now, without asking anything.
    fn check(&self) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// Whether a keyring that counts as locked is open, and only asks first whether a new version of my-mail may read it.
    fn asks_about_new_version(&self) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
    /// Opens the keyring; the system asks the user in a window of its own.
    fn unlock(&self) -> impl Future<Output = Result<(), CredentialStoreError>> + Send;
    /// How long a locked keyring is left alone before [`Vault::check`] looks whether the user
    /// opened it somewhere else.
    fn look_every(&self) -> Duration {
        Duration::from_secs(5)
    }
}

/// The user's keyring through auth's [`CredentialStore`], opened when first needed and kept while it works: a
/// keyring that is missing at start-up (state 10) may be started later, and is found then.
pub(crate) struct Keyring {
    bus: Bus,
    store: Mutex<Option<Arc<CredentialStore>>>,
}

impl Keyring {
    pub(crate) fn new(bus: Bus) -> Self {
        Self {
            bus,
            store: Mutex::new(None),
        }
    }

    async fn store(&self) -> Result<Arc<CredentialStore>, CredentialStoreError> {
        let mut kept = self.store.lock().await;
        if let Some(store) = &*kept {
            return Ok(Arc::clone(store));
        }
        let opened = match &self.bus {
            Bus::Session => CredentialStore::open().await?,
            Bus::Address(address) => CredentialStore::on_bus(address).await?,
        };
        let opened = Arc::new(opened);
        *kept = Some(Arc::clone(&opened));
        Ok(opened)
    }

    /// Lets go of a keyring that went away or failed, so that the next request opens the one that runs
    /// then: a keyring that was started again does not know the session of before.
    async fn looked<T>(
        &self,
        result: Result<T, CredentialStoreError>,
    ) -> Result<T, CredentialStoreError> {
        if let Err(CredentialStoreError::Unavailable(_) | CredentialStoreError::Failed(_)) = &result
        {
            *self.store.lock().await = None;
        }
        result
    }
}

impl Vault for Keyring {
    async fn save(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        let saved = self.store().await?.save(account, token).await;
        self.looked(saved).await
    }

    async fn save_secret(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        let store = self.store().await?;
        let saved = store.save_secret(account, secret, Ask::User).await;
        self.looked(saved).await
    }

    async fn save_secret_quietly(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> Result<(), CredentialStoreError> {
        let store = self.store().await?;
        let saved = store.save_secret(account, secret, Ask::Nobody).await;
        self.looked(saved).await
    }

    async fn save_quietly(
        &self,
        account: &AccountIdentity,
        token: &RefreshToken,
    ) -> Result<(), CredentialStoreError> {
        let saved = self.store().await?.save_if_unlocked(account, token).await;
        self.looked(saved).await
    }

    async fn load(
        &self,
        account: &IdentityKey,
    ) -> Result<Option<RefreshToken>, CredentialStoreError> {
        let secret = self.load_secret(&(*account).into()).await?;
        Ok(secret.and_then(|secret| secret.refresh))
    }

    async fn load_secret(
        &self,
        account: &Identity,
    ) -> Result<Option<AccountSecret>, CredentialStoreError> {
        let secret = self.store().await?.load_secret(account, Ask::Nobody).await;
        self.looked(secret).await
    }

    async fn delete(&self, account: &Identity, ask: Ask) -> Result<(), CredentialStoreError> {
        let deleted = self.store().await?.delete_secret(account, ask).await;
        self.looked(deleted).await
    }

    async fn save_passphrase(
        &self,
        entry: KeyEntry,
        passphrase: &SecretString,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let store = self.store().await?;
        let saved = store.save_key_passphrase(entry, passphrase, ask).await;
        self.looked(saved).await
    }

    async fn load_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<Option<SecretString>, CredentialStoreError> {
        let found = self.store().await?.load_key_passphrase(entry, ask).await;
        self.looked(found).await
    }

    async fn delete_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let deleted = self.store().await?.delete_key_passphrase(entry, ask).await;
        self.looked(deleted).await
    }

    async fn check(&self) -> Result<(), CredentialStoreError> {
        let locked = self.store().await?.is_locked().await;
        if self.looked(locked).await? {
            Err(CredentialStoreError::Locked)
        } else {
            Ok(())
        }
    }

    async fn asks_about_new_version(&self) -> bool {
        match self.store().await {
            Ok(store) => store.asks_about_new_version().await,
            Err(_) => false,
        }
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        let unlocked = self.store().await?.unlock().await;
        self.looked(unlocked).await
    }
}

impl<V: Vault> Vault for Arc<V> {
    fn load_secret(
        &self,
        account: &Identity,
    ) -> impl Future<Output = Result<Option<AccountSecret>, CredentialStoreError>> + Send {
        V::load_secret(self, account)
    }

    fn save_secret(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::save_secret(self, account, secret)
    }

    fn save_secret_quietly(
        &self,
        account: &Identity,
        secret: &AccountSecret,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::save_secret_quietly(self, account, secret)
    }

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
        account: &Identity,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::delete(self, account, ask)
    }

    fn save_passphrase(
        &self,
        entry: KeyEntry,
        passphrase: &SecretString,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::save_passphrase(self, entry, passphrase, ask)
    }

    fn load_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> impl Future<Output = Result<Option<SecretString>, CredentialStoreError>> + Send {
        V::load_passphrase(self, entry, ask)
    }

    fn delete_passphrase(
        &self,
        entry: KeyEntry,
        ask: Ask,
    ) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::delete_passphrase(self, entry, ask)
    }

    fn check(&self) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::check(self)
    }

    fn asks_about_new_version(&self) -> impl Future<Output = bool> + Send {
        V::asks_about_new_version(self)
    }

    fn unlock(&self) -> impl Future<Output = Result<(), CredentialStoreError>> + Send {
        V::unlock(self)
    }

    fn look_every(&self) -> Duration {
        V::look_every(self)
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
