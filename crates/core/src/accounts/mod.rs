//! Accounts in the core: adding them by signing in, signing them in again, ordering and removing
//! them (with Undo), and keeping their access tokens fresh.
//!
//! The interface talks to accounts only through [`Command`](crate::Command)s and
//! [`Event`](crate::Event)s; this module owns everything behind them (`docs/ARCHITECTURE.md` §5,
//! "Accounts in the core"):
//!
//! - **the account manager** ([`manager`]), one task that owns the account list (a cache of the
//!   database), the sign-in in progress and every account's token service;
//! - **the token services** ([`tokens`]), one per visible account: access tokens in memory,
//!   refreshed on demand with one refresh shared by concurrent callers, and "needs sign-in again"
//!   reported to the interface when the refresh token stops working;
//! - **the ports** ([`ports`]) to the database (`crates/store`), the keyring (`crates/auth`'s
//!   credential store) and the browser (the `OpenURI` portal, [`portal`]);
//! - **the network** ([`network`]): whether the computer is online, from the `NetworkMonitor`
//!   portal, so a sign-in that found no connection starts again by itself when it is back;
//! - **the values** the interface receives and sends ([`view`]), and how errors become sign-in
//!   states ([`failure`]).

mod failure;
pub(crate) mod manager;
pub(crate) mod network;
pub(crate) mod portal;
pub(crate) mod ports;
pub(crate) mod tokens;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use my_mail_auth::{AuthConfig, AuthError, Authenticator};
use my_mail_store::{Store, StoreError};
use tokio::sync::{mpsc, watch};

pub use view::{
    AccountAction, AccountSummary, AccountsProblem, LocalProblem, ParentWindow,
    RegistrationProblems, SignInFailure, SignInState, SignInTarget, check_registration,
};

use self::manager::{Input, Manager};
use self::network::Connectivity;
use self::ports::{Browser, Keyring, Portal, Records, Vault};
use self::tokens::Shared;
use crate::event::EventSink;
use crate::status::StatusCell;

/// A D-Bus bus the core talks to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Bus {
    /// The user's session bus (`DBUS_SESSION_BUS_ADDRESS`); inside Flatpak, the portals on it.
    #[default]
    Session,
    /// The bus at this D-Bus address (the tests use a private bus).
    Address(String),
}

/// Where the core keeps and finds accounts.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct AccountsConfig {
    /// The directory of the database; `None` is my-mail's data directory
    /// (`$XDG_DATA_HOME/my-mail`).
    pub data_directory: Option<PathBuf>,
    /// Where the Secret Service is (the keyring). Inside Flatpak, [`Bus::Session`] goes through
    /// the secret portal.
    pub keyring: Bus,
    /// Where the portals are: `OpenURI`, which opens the sign-in page in the browser, and
    /// `NetworkMonitor`, which says when the connection is back.
    pub portal: Bus,
    /// How the identity platform is reached.
    pub auth: AuthConfig,
}

impl AccountsConfig {
    /// The user's own: the data directory, the session bus, Microsoft's identity platform.
    #[must_use]
    pub fn system() -> Self {
        Self::default()
    }

    /// The same, with the database in `directory`.
    #[must_use]
    pub fn with_data_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.data_directory = Some(directory.into());
        self
    }

    /// The same, with the keyring and the portal on `bus`.
    #[must_use]
    pub fn with_bus(mut self, bus: Bus) -> Self {
        self.keyring = bus.clone();
        self.portal = bus;
        self
    }

    /// The same, with another way to the identity platform.
    #[must_use]
    pub fn with_auth(mut self, auth: AuthConfig) -> Self {
        self.auth = auth;
        self
    }
}

/// Why the accounts could not be opened when the core started.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AccountsError {
    /// The database could not be opened; [`StoreError::path`] and
    /// [`StoreError::suggests_moving_aside`] tell the interface what to offer.
    #[error("the mail database could not be opened")]
    Store(#[source] StoreError),
    /// The HTTP client for the identity platform could not be made (no TLS support).
    #[error("sign-in cannot work on this system")]
    Auth(#[source] AuthError),
}

/// The open accounts, before the manager runs: what the command loop needs to start.
pub(crate) struct Opened {
    /// Where the command loop sends account commands (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The visible accounts at start, for the first event.
    pub(crate) initial: Vec<AccountSummary>,
    /// The manager, to be run once the first events are out.
    pub(crate) run: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
}

/// Opens the database and makes the manager with the real keyring and browser.
pub(crate) async fn open(
    config: AccountsConfig,
    events: EventSink,
    status: StatusCell,
) -> Result<Opened, AccountsError> {
    let store = match &config.data_directory {
        Some(directory) => Store::open(directory.clone()).await,
        None => Store::open_default().await,
    }
    .map_err(AccountsError::Store)?;
    let authenticator = Authenticator::new(&config.auth).map_err(AccountsError::Auth)?;
    let (connectivity, network) = watch::channel(Connectivity::Unknown);
    let mut opened = open_with(
        store,
        authenticator,
        Keyring::new(config.keyring),
        Portal::new(config.portal.clone()),
        network,
        events,
        status,
    )
    .await?;
    let manager = opened.run;
    let portal = config.portal;
    // The network is followed while the manager runs, and no longer.
    opened.run = Box::pin(async move {
        let follower = tokio::spawn(network::follow(portal, connectivity));
        manager.await;
        follower.abort();
    });
    Ok(opened)
}

/// Makes the manager over any database, keyring, browser and network.
pub(crate) async fn open_with<R: Records, V: Vault, B: Browser>(
    records: R,
    authenticator: Authenticator,
    vault: V,
    browser: B,
    network: watch::Receiver<Connectivity>,
    events: EventSink,
    status: StatusCell,
) -> Result<Opened, AccountsError> {
    let (needs_sign_in, needs_receiver) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(
        authenticator,
        Arc::new(vault),
        manager::writes_lock(),
        needs_sign_in,
    ));
    assemble(
        records,
        shared,
        needs_receiver,
        browser,
        network,
        events,
        status,
    )
    .await
}

/// Makes the manager around shared state made in advance (the tests keep a handle on it).
pub(crate) async fn assemble<R: Records, V: Vault, B: Browser>(
    records: R,
    shared: Arc<Shared<V>>,
    needs_sign_in: mpsc::UnboundedReceiver<my_mail_model::AccountId>,
    browser: B,
    network: watch::Receiver<Connectivity>,
    events: EventSink,
    status: StatusCell,
) -> Result<Opened, AccountsError> {
    let accounts = match records.accounts().await {
        Ok(accounts) => accounts,
        Err(error) => {
            let _ = records.close().await;
            return Err(AccountsError::Store(error));
        }
    };
    let (inputs, receiver) = mpsc::unbounded_channel();
    let manager = Manager::new(
        records,
        shared,
        browser,
        events,
        status,
        inputs.clone(),
        network,
        accounts,
    );
    let initial = manager.summaries();
    Ok(Opened {
        inputs,
        initial,
        run: Box::pin(manager.run(receiver, needs_sign_in)),
    })
}

#[cfg(test)]
mod tests;
