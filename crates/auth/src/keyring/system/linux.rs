//! Linux and its relatives: the freedesktop Secret Service.
//!
//! On the host, my-mail talks to `org.freedesktop.secrets` on the session bus (GNOME Keyring,
//! `KeePassXC`, `KWallet` and the others that implement the Secret Service API). Inside Flatpak it uses
//! the secret portal, `org.freedesktop.portal.Secret`: the portal hands the app a key that the
//! host's Secret Service keeps, and the app's secrets are stored encrypted with that key in the
//! app's own sandboxed data folder. That is the portal's design (the same one libsecret follows);
//! the key never touches the disk unencrypted and the sandbox never sees the host's keyring.
//!
//! **What can bring up a window** is unlocking the keyring, making the first one, and asking the portal. The first two are
//! done with [`Ask::User`] alone. The portal has no way to be asked quietly: the desktop behind it may have to unlock its own
//! keyring for it, and the sandbox can't see whether it is locked. Without the portal there is no mail at all, so it is asked
//! at the start too, once; when that brings nothing, only [`Ask::User`] asks again. That is remembered for as long as my-mail
//! runs ([`PORTAL`]): a store that failed is dropped and another one opened, which must not ask anew.
//!
//! **What is readable while the keyring is locked**: the attributes and the label of every item, by every program on the bus.
//! So an account is found by a hash, and no label says whose it is. Microsoft's items are older: they have the ids of the
//! account, which name nobody, and the address in the label. The passphrase of a key is found by a number by chance.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, PoisonError};

use my_mail_model::Identity;
use oo7::ashpd::{self, desktop::ResponseError};
use oo7::dbus::{Error as DbusError, Service, ServiceError};
use secrecy::zeroize::Zeroizing;
use tokio::sync::{Mutex, OnceCell};

use super::{Kept, Place, SystemStore, fingerprint};
use crate::keyring::{APP_ID, Ask, CredentialStore, CredentialStoreError, SystemError};

/// The schema attribute every item carries (`xdg:schema`, as libsecret names it), so password
/// managers can tell what the item is. This one is for Microsoft's accounts, whose items were there first.
const SCHEMA: &str = "io.github.dogusp.my-mail.RefreshToken";
/// The schema of every other account's item.
const ACCOUNT_SCHEMA: &str = "io.github.dogusp.my-mail.Account";
/// The schema of the passphrase of a private key.
const KEY_SCHEMA: &str = "io.github.dogusp.my-mail.Key";
/// The schema of live-test credentials: another schema and another attribute set than real
/// accounts, so the app never finds a test account and the live tests never find a real one.
const LIVE_TEST_SCHEMA: &str = "io.github.dogusp.my-mail.LiveTestCredential";

/// The attributes that find the item at a place.
fn attributes(place: Place<'_>) -> HashMap<&'static str, String> {
    let mut attributes = HashMap::from([("application", APP_ID.to_owned())]);
    match place {
        Place::Account(Identity::Microsoft(account)) => {
            attributes.insert("xdg:schema", SCHEMA.to_owned());
            attributes.insert("account", account.keyring_key());
        }
        Place::Account(identity) => {
            attributes.insert("xdg:schema", ACCOUNT_SCHEMA.to_owned());
            attributes.insert("identity", fingerprint(identity));
        }
        Place::Key(entry) => {
            attributes.insert("xdg:schema", KEY_SCHEMA.to_owned());
            attributes.insert("entry", entry.to_string());
        }
        Place::LiveTest(slot) => {
            attributes.insert("xdg:schema", LIVE_TEST_SCHEMA.to_owned());
            attributes.insert("purpose", "live-test".to_owned());
            attributes.insert("slot", slot.as_str().to_owned());
        }
    }
    attributes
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
            // "Cancelled" is 1. GNOME's portal answers 2, "other", when its window was closed, so both are the user's no.
            oo7::file::Error::Portal(ashpd::Error::Response(
                ResponseError::Cancelled | ResponseError::Other,
            )) => return CredentialStoreError::Dismissed,
            oo7::file::Error::Portal(_) => true,
            _ => false,
        },
        oo7::Error::DBus(_) => false,
    };
    if unavailable {
        CredentialStoreError::Unavailable(SystemError::new(error))
    } else {
        CredentialStoreError::Failed(SystemError::new(error))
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

/// Whether the portal was asked and gave nothing.
struct Portal {
    is_refused: Mutex<bool>,
}

/// The desktop's portal, whichever store asks it.
static PORTAL: Portal = Portal::new();

impl Portal {
    const fn new() -> Self {
        Self {
            is_refused: Mutex::const_new(false),
        }
    }

    /// Asks the portal with `retrieve`, or doesn't when nobody may be asked again.
    async fn retrieve<T>(
        &self,
        ask: Ask,
        retrieve: impl Future<Output = Result<T, CredentialStoreError>>,
    ) -> Result<T, CredentialStoreError> {
        // Held while the answer is awaited: accounts that are read at the same time ask once together.
        let mut is_refused = self.is_refused.lock().await;
        if ask == Ask::Nobody && *is_refused {
            return Err(CredentialStoreError::Locked);
        }
        let answer = retrieve.await;
        *is_refused = answer.is_err();
        answer
    }
}

/// The Secret Service, or the secret portal.
pub(in crate::keyring) struct Store {
    /// Inside Flatpak.
    portal: Option<&'static Portal>,
    service: OnceCell<Service>,
    /// Open since it was first needed.
    keyring: std::sync::Mutex<Option<Arc<oo7::Keyring>>>,
    /// Held while the user is asked to make a keyring, so that they are asked once.
    making: Mutex<()>,
}

impl Store {
    fn new(portal: Option<&'static Portal>, service: Option<Service>) -> Self {
        Self {
            portal,
            service: OnceCell::new_with(service),
            keyring: std::sync::Mutex::new(None),
            making: Mutex::new(()),
        }
    }

    /// The one inside Flatpak.
    fn in_sandbox() -> Self {
        Self::new(Some(&PORTAL), None)
    }

    async fn on_connection(connection: zbus::Connection) -> Result<Self, CredentialStoreError> {
        let service = Service::new_with_connection(&connection)
            .await
            .map_err(|error| classify(error.into()))?;
        Ok(Self::new(None, Some(service)))
    }

    fn known(&self) -> Option<Arc<oo7::Keyring>> {
        // A panic cannot leave half of a change: every one is an assignment.
        let known = self.keyring.lock().unwrap_or_else(PoisonError::into_inner);
        known.clone()
    }

    /// The keyring, locked or not. One that the user has to make first, or to open for the portal, is
    /// [`CredentialStoreError::Locked`] when nobody may be asked.
    async fn keyring(&self, ask: Ask) -> Result<Arc<oo7::Keyring>, CredentialStoreError> {
        if let Some(known) = self.known() {
            return Ok(known);
        }
        let found = match &self.portal {
            Some(portal) => {
                let retrieve = async {
                    if let Some(known) = self.known() {
                        return Ok(Some(known));
                    }
                    match oo7::Keyring::sandboxed().await {
                        Err(oo7::Error::File(error)) if is_without_portal(&error) => Ok(None),
                        keyring => keyring.map(Arc::new).map(Some).map_err(classify),
                    }
                };
                match portal.retrieve(ask, retrieve).await? {
                    Some(keyring) => keyring,
                    None => self.on_host(ask).await?,
                }
            }
            None => self.on_host(ask).await?,
        };
        *self.keyring.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&found));
        Ok(found)
    }

    /// The default keyring of the Secret Service.
    async fn on_host(&self, ask: Ask) -> Result<Arc<oo7::Keyring>, CredentialStoreError> {
        let sorted = |error: DbusError| classify(error.into());
        let service = self
            .service
            .get_or_try_init(Service::new)
            .await
            .map_err(sorted)?;
        let find = async || service.with_alias(Service::DEFAULT_COLLECTION).await;
        let found = match (find().await.map_err(sorted)?, ask) {
            (Some(found), _) => found,
            (None, Ask::Nobody) => return Err(CredentialStoreError::Locked),
            (None, Ask::User) => {
                let _making = self.making.lock().await;
                match find().await.map_err(sorted)? {
                    Some(found) => found,
                    None => service
                        .create_collection("Default", Some(Service::DEFAULT_COLLECTION), None)
                        .await
                        .map_err(sorted)?,
                }
            }
        };
        Ok(Arc::new(oo7::Keyring::DBus(found)))
    }

    /// The keyring, open: asks the user, or fails when nobody may be asked.
    async fn opened(&self, ask: Ask) -> Result<Arc<oo7::Keyring>, CredentialStoreError> {
        let keyring = self.keyring(ask).await?;
        if !keyring.is_locked().await.map_err(classify)? {
            return Ok(keyring);
        }
        if ask == Ask::Nobody {
            return Err(CredentialStoreError::Locked);
        }
        // Closing the unlock question leaves the keyring locked, and that is what the user has to hear.
        keyring
            .unlock()
            .await
            .map_err(|error| match classify(error) {
                CredentialStoreError::Dismissed => CredentialStoreError::Locked,
                other => other,
            })?;
        if keyring.is_locked().await.map_err(classify)? {
            return Err(CredentialStoreError::Locked);
        }
        Ok(keyring)
    }
}

/// Whether the desktop has no secret portal.
fn is_without_portal(error: &oo7::file::Error) -> bool {
    matches!(
        error,
        oo7::file::Error::Portal(ashpd::Error::PortalNotFound(_))
    )
}

impl CredentialStore {
    /// Opens the default keyring of the Secret Service on this bus connection (a private bus in
    /// tests).
    ///
    /// # Errors
    ///
    /// As [`CredentialStore::open`].
    pub async fn on_connection(connection: zbus::Connection) -> Result<Self, CredentialStoreError> {
        Store::on_connection(connection).await.map(Self::with)
    }
}

impl SystemStore for Store {
    async fn open() -> Result<Self, CredentialStoreError> {
        if ashpd::is_sandboxed() {
            return Ok(Self::in_sandbox());
        }
        let service = Service::new()
            .await
            .map_err(|error| classify(error.into()))?;
        Ok(Self::new(None, Some(service)))
    }

    async fn on_bus(address: &str) -> Result<Self, CredentialStoreError> {
        let connection = zbus::connection::Builder::address(address)
            .build()
            .await
            // Whatever is wrong with the bus, there is no keyring on it.
            .map_err(|error| CredentialStoreError::Unavailable(SystemError::new(error)))?;
        Self::on_connection(connection).await
    }

    fn name(&self) -> &'static str {
        if self.portal.is_some() {
            "secret portal"
        } else {
            "Secret Service"
        }
    }

    async fn is_locked(&self) -> Result<bool, CredentialStoreError> {
        match self.opened(Ask::Nobody).await {
            Ok(_) => Ok(false),
            Err(CredentialStoreError::Locked | CredentialStoreError::Dismissed) => Ok(true),
            Err(error) => Err(error),
        }
    }

    async fn unlock(&self) -> Result<(), CredentialStoreError> {
        self.opened(Ask::User).await.map(|_| ())
    }

    async fn load(&self, place: Place<'_>, ask: Ask) -> Result<Option<Kept>, CredentialStoreError> {
        let items = self
            .opened(ask)
            .await?
            .search_items(&attributes(place))
            .await
            .map_err(classify)?;
        let Some(item) = items.first() else {
            return Ok(None);
        };
        if items.len() > 1 {
            tracing::warn!(
                count = items.len(),
                "several keyring items for one place; using one"
            );
        }
        let secret = item.secret().await.map_err(classify)?;
        let mut found = item.attributes().await.map_err(classify)?;
        Ok(Some(Kept {
            secret: Zeroizing::new(secret.as_bytes().to_vec()),
            account: found.remove("account"),
        }))
    }

    async fn save(
        &self,
        place: Place<'_>,
        label: &str,
        account: Option<&str>,
        secret: &str,
        ask: Ask,
    ) -> Result<(), CredentialStoreError> {
        let keyring = self.opened(ask).await?;
        let mut attributes = attributes(place);
        if let Some(account) = account {
            attributes.insert("account", account.to_owned());
        }
        keyring
            .create_item(label, &attributes, oo7::Secret::text(secret), true)
            .await
            .map_err(classify)
    }

    async fn delete(&self, place: Place<'_>, ask: Ask) -> Result<(), CredentialStoreError> {
        self.opened(ask)
            .await?
            .delete(&attributes(place))
            .await
            .map_err(classify)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use my_mail_model::{GoogleSubject, IdentityKey, MailboxLogin};
    use tokio::io::{AsyncBufReadExt as _, BufReader};

    use super::*;
    use crate::keyring::LiveTestSlot;

    #[test]
    fn the_attributes_find_one_account_of_this_app() {
        let account = IdentityKey {
            tenant_id: "aaaabbbb-0000-cccc-1111-dddd2222eeee".parse().unwrap(),
            object_id: "00000000-0000-0000-0000-000000000001".parse().unwrap(),
        };
        let attributes = attributes(Place::Account(&account.into()));
        assert_eq!(attributes.len(), 3);
        assert_eq!(attributes["xdg:schema"], SCHEMA);
        assert_eq!(attributes["application"], APP_ID);
        assert_eq!(attributes["account"], account.keyring_key());
    }

    #[test]
    fn other_accounts_are_found_by_a_hash_that_names_nobody() {
        let google = Identity::from("1101694844".parse::<GoogleSubject>().unwrap());
        let mailbox = |login| Identity::from(MailboxLogin::new("imap.example.com", login).unwrap());
        let of = |identity: &Identity| attributes(Place::Account(identity));
        for identity in [&google, &mailbox("Ann")] {
            let attributes = of(identity);
            assert_eq!(attributes.len(), 3);
            assert_eq!(attributes["xdg:schema"], ACCOUNT_SCHEMA);
            assert_eq!(attributes["application"], APP_ID);
            assert_eq!(attributes["identity"], fingerprint(identity));
            let all = format!("{attributes:?}").to_lowercase();
            for private in ["1101694844", "example", "ann"] {
                assert!(!all.contains(private), "{all}");
            }
        }
        assert_ne!(of(&mailbox("Ann")), of(&mailbox("ann")));
    }

    #[tokio::test]
    async fn the_portal_is_asked_once_without_the_user() {
        let portal = Portal::new();
        let asked = std::cell::Cell::new(0);
        let answer = async |ask, answer: Result<u8, CredentialStoreError>| {
            let retrieve = async {
                asked.set(asked.get() + 1);
                answer
            };
            portal.retrieve(ask, retrieve).await
        };
        let dismissed = || Err(CredentialStoreError::Dismissed);
        assert!(matches!(
            answer(Ask::Nobody, dismissed()).await,
            Err(CredentialStoreError::Dismissed)
        ));
        for _ in 0..3 {
            let error = answer(Ask::Nobody, Ok(1)).await.unwrap_err();
            assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
        }
        assert_eq!(asked.get(), 1);
        // The user's press asks again, and once it was answered, everything goes on.
        assert!(answer(Ask::User, dismissed()).await.is_err());
        assert!(answer(Ask::Nobody, Ok(1)).await.is_err());
        assert_eq!(asked.get(), 2);
        assert_eq!(answer(Ask::User, Ok(1)).await.unwrap(), 1);
        assert_eq!(answer(Ask::Nobody, Ok(2)).await.unwrap(), 2);
    }

    /// Set for the program that [`a_portal_that_said_no_is_asked_again_by_the_user_alone`] starts: whether its user presses
    /// "Unlock…" too.
    const PRESSES: &str = "MY_MAIL_TEST_PORTAL_PRESSES";

    /// The secret portal, which only says no.
    struct Refusing {
        answer: u32,
        asked: Arc<AtomicUsize>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Secret")]
    // zbus hands D-Bus arguments over by value.
    #[allow(clippy::needless_pass_by_value)]
    impl Refusing {
        fn retrieve_secret(
            &self,
            to: zbus::OwnedFd,
            options: HashMap<String, zbus::OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> zbus::OwnedObjectPath {
            self.asked.fetch_add(1, Ordering::SeqCst);
            // Nothing is written into it.
            drop(to);
            let sender = header.sender().unwrap().to_string();
            let token = options["handle_token"].downcast_ref::<String>().unwrap();
            let path = format!(
                "/org/freedesktop/portal/desktop/request/{}/{token}",
                sender.trim_start_matches(':').replace('.', "_")
            );
            let request = zbus::OwnedObjectPath::try_from(path).unwrap();
            let (connection, answer, at) = (connection.clone(), self.answer, request.clone());
            tokio::spawn(async move {
                let body = (answer, HashMap::<String, zbus::OwnedVariant>::new());
                let told = connection.emit_signal(
                    Some(sender.as_str()),
                    at.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &body,
                );
                told.await.unwrap();
            });
            request
        }
    }

    /// What my-mail does with a store that fails: it opens another one for the next call.
    async fn asks_with_a_new_store_each_time(presses: bool) {
        let google = Identity::from("1".parse::<GoogleSubject>().unwrap());
        let load = async |ask| {
            let store = CredentialStore::with(Store::in_sandbox());
            let error = store.load_secret(&google, ask).await.unwrap_err();
            assert!(
                matches!(
                    error,
                    CredentialStoreError::Dismissed | CredentialStoreError::Locked
                ),
                "{error:?}"
            );
        };
        for _ in 0..5 {
            load(Ask::Nobody).await;
        }
        if presses {
            load(Ask::User).await;
            load(Ask::Nobody).await;
        }
    }

    /// The portal is found on the session's bus, and what it said counts for the whole program: so this starts the test
    /// again as a program of its own, with a bus of its own.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_portal_that_said_no_is_asked_again_by_the_user_alone() {
        if let Ok(presses) = std::env::var(PRESSES) {
            asks_with_a_new_store_each_time(presses == "yes").await;
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("bus.conf");
        let text = format!(
            "<busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            dir.path().display()
        );
        std::fs::write(&config, text).unwrap();
        for answer in [1, 2] {
            for (presses, requests) in [("no", 1), ("yes", 2)] {
                let mut bus = tokio::process::Command::new("dbus-daemon")
                    .arg(format!("--config-file={}", config.display()))
                    .args(["--nofork", "--nopidfile", "--print-address=1"])
                    .stdout(std::process::Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                let mut lines = BufReader::new(bus.stdout.take().unwrap()).lines();
                let address = lines.next_line().await.unwrap().unwrap();
                let asked = Arc::new(AtomicUsize::new(0));
                let portal = Refusing {
                    answer,
                    asked: Arc::clone(&asked),
                };
                let _serving = zbus::connection::Builder::address(address.as_str())
                    .name("org.freedesktop.portal.Desktop")
                    .serve_at("/org/freedesktop/portal/desktop", portal)
                    .build()
                    .await
                    .unwrap();
                // As the test runner names it: without the crate.
                let (_, module) = module_path!().split_once("::").unwrap();
                let name = "a_portal_that_said_no_is_asked_again_by_the_user_alone";
                let program = tokio::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", &format!("{module}::{name}")])
                    .env_clear()
                    .env("DBUS_SESSION_BUS_ADDRESS", &address)
                    .env("HOME", dir.path())
                    .env("XDG_DATA_HOME", dir.path())
                    .env(PRESSES, presses)
                    .kill_on_drop(true)
                    .output();
                let done = tokio::time::timeout(Duration::from_secs(60), program).await;
                let done = done.unwrap().unwrap();
                let said = String::from_utf8_lossy(&done.stdout);
                assert!(done.status.success() && said.contains("1 passed"), "{said}");
                let count = asked.load(Ordering::SeqCst);
                assert_eq!(count, requests, "answer {answer}, pressed: {presses}");
            }
        }
    }

    #[test]
    fn live_test_credentials_never_look_like_an_account() {
        let attributes = |slot| attributes(Place::LiveTest(slot));
        let work = attributes(LiveTestSlot::Work);
        assert_eq!(work["xdg:schema"], LIVE_TEST_SCHEMA);
        assert_ne!(LIVE_TEST_SCHEMA, SCHEMA);
        assert_ne!(LIVE_TEST_SCHEMA, ACCOUNT_SCHEMA);
        assert_eq!(work["purpose"], "live-test");
        assert_eq!(work["slot"], "work");
        assert!(!work.contains_key("account"));
        assert_eq!(attributes(LiveTestSlot::Personal)["slot"], "personal");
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
            classify(oo7::Error::File(Box::new(oo7::file::Error::Portal(
                ashpd::Error::Response(ResponseError::Cancelled)
            )))),
            CredentialStoreError::Dismissed
        ));
        assert!(matches!(
            classify(oo7::Error::File(Box::new(oo7::file::Error::Portal(
                ashpd::Error::Response(ResponseError::Other)
            )))),
            CredentialStoreError::Dismissed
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
