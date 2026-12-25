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
//!   portal, so a sign-in that found no connection starts again by itself when it is back (the
//!   mail hub, `crate::mail`, hears it too);
//! - **the values** the interface receives and sends ([`view`]), and how errors become sign-in
//!   states ([`failure`]).

pub(crate) mod adding;
mod beside;
mod failure;
pub(crate) mod manager;
pub(crate) mod network;
mod page;
mod permission;
pub(crate) mod portal;
pub(crate) mod ports;
pub(crate) mod tokens;
mod view;

use std::path::PathBuf;
use std::sync::Arc;

use my_mail_auth::{AuthConfig, AuthError, Authenticator};
use my_mail_model::Timestamp;
use my_mail_store::{KeyStore, Store, StoreError};
use my_mail_sync::{CalendarConfig, Connectivity};
use tokio::sync::{mpsc, watch};

pub use adding::{
    AddingCommand, AddingState, CheckFailure, CheckStep, CheckSteps, ClientProblem, ConfirmServers,
    FieldProblems, GoogleProblem, LeftOut, MailServerNames, PasswordCard, ServerFields, ServerName,
    ServerTrouble, TypedPassword, TypedServers,
};
pub use beside::{Beside, BesideCommand, BesideKind, BesideProblem, BesideState};
pub(crate) use failure::error_details;
pub use page::{AccountChange, AccountPage, PageServers};
pub use permission::{AccountPermissions, Permission, PermissionCommand, PermissionState};
pub use view::{
    AccountAction, AccountSummary, AccountsProblem, KeyringState, LocalProblem, ParentWindow,
    RegistrationProblems, RemovalFacts, SignInFailure, SignInState, SignInTarget,
    check_registration, initials,
};

use self::manager::{Input, Manager};
use self::ports::{Browser, Keyring, Portal, Records, Vault};
use self::tokens::{Shared, TokenService, Told};
use crate::Settings;
use crate::agenda;
use crate::calendar;
use crate::driver::{Daily, Work};
use crate::event::EventSink;
use crate::facts::SystemFacts;
use crate::keys;
use crate::mail::clients::Clients;
use crate::mail::{self, MailConfig};
use crate::notify;
use crate::reading;
use crate::replies;
use crate::rules;
use crate::search;
use crate::status::StatusCell;
use crate::storage;
use crate::writing;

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
    /// What the application tells of the network, where the system has no such portal.
    pub facts: Option<SystemFacts>,
    /// How the identity platform is reached.
    pub auth: AuthConfig,
    /// How the accounts' mail is read; `None` reads none (accounts only, as some tests want it).
    pub mail: Option<MailConfig>,
    /// Where notifications of new mail are shown: the desktop's server or, inside Flatpak, the
    /// portal. `None` shows none, which is also the default, so that nothing but the application itself
    /// ([`AccountsConfig::system`]) ever writes on somebody's screen.
    pub notifications: Option<Bus>,
}

impl AccountsConfig {
    /// The user's own: the data directory, the session bus, Microsoft's identity platform and
    /// Microsoft Graph.
    #[must_use]
    pub fn system() -> Self {
        Self {
            mail: Some(MailConfig::default()),
            notifications: Some(Bus::Session),
            ..Self::default()
        }
    }

    /// The same, with the mail read as `mail` says, or not at all.
    #[must_use]
    pub fn with_mail(mut self, mail: impl Into<Option<MailConfig>>) -> Self {
        self.mail = mail.into();
        self
    }

    /// The same, with the database in `directory`.
    #[must_use]
    pub fn with_data_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.data_directory = Some(directory.into());
        self
    }

    /// The same, with notifications shown on `bus`, or not at all.
    #[must_use]
    pub fn with_notifications(mut self, bus: impl Into<Option<Bus>>) -> Self {
        self.notifications = bus.into();
        self
    }

    /// The same, with the keyring and the portal on `bus`, and the notifications too, where there
    /// are any.
    #[must_use]
    pub fn with_bus(mut self, bus: Bus) -> Self {
        self.keyring = bus.clone();
        self.notifications = self.notifications.map(|_| bus.clone());
        self.portal = bus;
        self
    }

    /// The same, with the network as the application tells it.
    #[must_use]
    pub fn with_facts(mut self, facts: SystemFacts) -> Self {
        self.facts = Some(facts);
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
    pub(crate) run: Work,
    /// Where the command loop sends mail commands (and the shutdown), if mail is read. The mail
    /// hub runs with the manager.
    pub(crate) mail: Option<mpsc::UnboundedSender<mail::Input>>,
    /// The same for reading commands; the reading hub runs beside the mail hub.
    pub(crate) reading: Option<mpsc::UnboundedSender<reading::Input>>,
    /// The same for writing commands.
    pub(crate) writing: Option<mpsc::UnboundedSender<writing::Input>>,
    /// The same for the agenda and the notifications.
    pub(crate) daily: Option<Daily>,
    /// The same for the search, which also keeps its index current.
    pub(crate) search: Option<mpsc::UnboundedSender<search::Input>>,
    /// The same for keys.
    pub(crate) keys: Option<mpsc::UnboundedSender<keys::Input>>,
}

/// Opens the database and makes the manager with the real keyring and browser, and the mail hub
/// beside it.
pub(crate) async fn open(
    config: AccountsConfig,
    settings: watch::Receiver<Settings>,
    events: EventSink,
    status: StatusCell,
) -> Result<Opened, AccountsError> {
    let store = match &config.data_directory {
        Some(directory) => Store::open(directory.clone()).await,
        None => Store::open_default().await,
    }
    .map_err(AccountsError::Store)?;
    let authenticator = Authenticator::new(&config.auth).map_err(AccountsError::Auth)?;
    let connectivity = status.network();
    let network = connectivity.subscribe();
    let (metered, is_metered) = watch::channel(false);
    let (told, told_receiver) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(
        authenticator,
        Arc::new(Keyring::new(config.keyring)),
        manager::writes_lock(),
        told,
    ));
    let mut opened = assemble(
        store.clone(),
        Arc::clone(&shared),
        told_receiver,
        Portal::new(config.portal.clone()),
        network.clone(),
        events.clone(),
        status,
    )
    .await?;
    let portal = config.portal;
    let facts = config.facts;
    let mut hubs = Vec::new();
    if let Some(mail) = config.mail {
        let folder = store.path().parent().map(std::path::Path::to_path_buf);
        // The keys have a file of their own. Mail goes on without them, and the page of the keys says why.
        let keys = keys::open(keys::Parts {
            store: KeyStore::open(folder.unwrap_or_default()).await,
            vault: Arc::clone(&shared.vault),
            writes: Arc::clone(&shared.writes),
            holders: store.clone(),
            events: events.clone(),
        });
        let around = Around {
            clients: Clients::new(mail.graph.clone(), store.clone()),
            store,
            shared,
            network,
            metered: is_metered,
            settings,
            portal: portal.clone(),
            events,
        };
        hubs = around.hubs(mail, config.notifications, &mut opened);
        opened.keys = Some(keys.inputs);
        hubs.push(keys.run);
    }
    let manager = opened.run;
    // The network is followed while the manager runs, and no longer.
    opened.run = Box::pin(async move {
        let follower = tokio::spawn(network::follow(facts, portal, connectivity, metered));
        // Tasks of their own: should one ever fail, the accounts go on.
        let hubs: Vec<_> = hubs.into_iter().map(tokio::spawn).collect();
        manager.await;
        follower.abort();
        for hub in hubs {
            // The core's shutdown stopped them before the manager; this is for a manager that
            // ended on its own.
            hub.abort();
        }
    });
    Ok(opened)
}

/// What every hub around the accounts' mail works with.
struct Around {
    store: Store,
    clients: Clients<TokenService<Keyring>>,
    shared: Arc<Shared<Keyring>>,
    network: watch::Receiver<Connectivity>,
    metered: watch::Receiver<bool>,
    settings: watch::Receiver<Settings>,
    portal: Bus,
    events: EventSink,
}

impl Around {
    /// Makes the hubs, notes in `opened` where their commands go, and returns them to be run.
    fn hubs(self, mail: MailConfig, notifications: Option<Bus>, opened: &mut Opened) -> Vec<Work> {
        let waited_for = watch::Sender::new(false);
        let locks = reading::Locks::default();
        let storage = self.storage(waited_for.subscribe(), locks.clone());
        let replies = self.replies();
        let reading = self.reading(mail.reading.clone(), waited_for, locks);
        let agenda = self.agenda();
        let calendar = self.calendar();
        let search = self.search();
        let notify = notify::open(notify::Parts {
            store: self.store.clone(),
            settings: self.settings.clone(),
            bus: notifications,
            agenda: Some(agenda.inputs.clone()),
            calendar: Some(calendar.inputs.clone()),
            since: Timestamp::now(),
            pace: notify::Pace::default(),
            events: self.events.clone(),
        });
        let news = mail::News {
            reading: Some(reading.inputs.clone()),
            notify: Some(notify.inputs.clone()),
            storage: Some(storage.inputs.clone()),
        };
        let mailboxes = self.shared.mailboxes();
        let config = mail.writing.clone();
        let mail = mail::open(
            mail,
            self.clients.clone(),
            news,
            self.store.clone(),
            mailboxes,
            self.network.clone(),
            self.events.clone(),
        );
        let rules = rules::open(rules::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            mail: Some(mail.inputs.clone()),
            pace: rules::Pace::default(),
            events: self.events.clone(),
        });
        let writing = writing::open(writing::Parts {
            config,
            store: self.store,
            clients: self.clients,
            mailboxes: self.shared.mailboxes(),
            network: self.network,
            settings: self.settings,
            notify: Some(notify.inputs.clone()),
            mail: mail.inputs.clone(),
            accounts: Some(opened.inputs.downgrade()),
            events: self.events,
        });
        opened.mail = Some(mail.inputs);
        opened.reading = Some(reading.inputs);
        opened.writing = Some(writing.inputs);
        opened.search = Some(search.inputs);
        opened.daily = Some(Daily {
            agenda: agenda.inputs,
            calendar: calendar.inputs,
            notify: notify.inputs,
            storage: storage.inputs,
            replies: replies.inputs,
            rules: rules.inputs,
        });
        vec![
            mail.run,
            reading.run,
            writing.run,
            search.run,
            agenda.run,
            calendar.run,
            notify.run,
            storage.run,
            replies.run,
            rules.run,
        ]
    }

    fn storage(&self, waited_for: watch::Receiver<bool>, locks: reading::Locks) -> storage::Opened {
        storage::open(storage::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            metered: self.metered.clone(),
            waited_for,
            locks,
            settings: self.settings.clone(),
            free_space: storage::free_space,
            pace: storage::Pace::default(),
            events: self.events.clone(),
        })
    }

    fn replies(&self) -> replies::Opened {
        replies::open(replies::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            desktop: reading::DesktopPortal(self.portal.clone()),
            pace: replies::Pace::default(),
            events: self.events.clone(),
        })
    }

    fn reading(
        &self,
        config: reading::ReadingConfig,
        waited_for: watch::Sender<bool>,
        locks: reading::Locks,
    ) -> reading::Opened {
        reading::open(reading::Parts {
            config,
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            settings: self.settings.clone(),
            desktop: reading::DesktopPortal(self.portal.clone()),
            waited_for,
            locks,
            events: self.events.clone(),
        })
    }

    fn agenda(&self) -> agenda::Opened {
        agenda::open(agenda::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            settings: self.settings.clone(),
            desktop: reading::DesktopPortal(self.portal.clone()),
            clock: agenda::clock::SystemClock::new(),
            events: self.events.clone(),
        })
    }

    fn calendar(&self) -> calendar::Opened {
        calendar::open(calendar::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            places: self.shared.places.clone(),
            network: self.network.clone(),
            config: CalendarConfig::default(),
            week: calendar::WorkWeek::default(),
            work: calendar::WorkHours::default(),
            clock: agenda::clock::SystemClock::new(),
            events: self.events.clone(),
        })
    }

    fn search(&self) -> search::Opened {
        search::open(search::Parts {
            store: self.store.clone(),
            clients: self.clients.clone(),
            mailboxes: self.shared.mailboxes(),
            network: self.network.clone(),
            settings: self.settings.clone(),
            pace: search::Pace::default(),
            events: self.events.clone(),
        })
    }
}

/// Makes the manager around shared state made in advance (the tests keep a handle on it).
pub(crate) async fn assemble<R: Records, V: Vault, B: Browser>(
    records: R,
    shared: Arc<Shared<V>>,
    told: mpsc::UnboundedReceiver<Told>,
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
    let mut manager = Manager::new(
        records,
        shared,
        browser,
        events,
        status,
        inputs.clone(),
        network,
        accounts,
    );
    manager.reach().await;
    let initial = manager.summaries();
    Ok(Opened {
        inputs,
        initial,
        run: Box::pin(manager.run(receiver, told)),
        mail: None,
        reading: None,
        writing: None,
        daily: None,
        search: None,
        keys: None,
    })
}

#[cfg(test)]
pub(crate) mod tests;
