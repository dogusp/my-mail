//! The credential store against a real Secret Service: `gnome-keyring-daemon` on a private session
//! bus (its own `dbus-daemon`) with its files in the test's own folder. The user's keyring is
//! never touched: the daemon gets a clean environment (no display, no session bus of the user,
//! `HOME` and the XDG folders in the test folder), and nothing can be activated on the private bus,
//! so no prompt can reach the desktop.
//!
//! Needs the `dbus-daemon` and `gnome-keyring` packages.

#![cfg(not(any(windows, target_os = "macos")))]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::num::NonZeroU16;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use my_mail_auth::{
    APP_ID, AccountIdentity, AccountSecret, Ask, CredentialStore, CredentialStoreError, KeyEntry,
    LiveTestSlot, RefreshToken, RefreshTokenStore,
};
use my_mail_model::{
    Encryption, Identity, IdentityKey, MailServer, MailServers, MailboxLogin, ObjectId, Origin,
};
use secrecy::ExposeSecret as _;

const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=DIR</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// A private session bus, and optionally a keyring on it; both stopped when dropped.
struct Desk {
    bus: Child,
    keyring: Option<Child>,
    address: String,
}

impl Desk {
    fn folder(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("keyring-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["bus", "home", "data", "config", "cache", "run"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    /// Only a bus: nobody offers the Secret Service.
    fn bus_only(name: &str) -> Self {
        let dir = Self::folder(name);
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            BUS_CONFIG.replace("DIR", &dir.join("bus").display().to_string()),
        )
        .unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (package dbus-daemon)");
        let mut line = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line.trim().to_owned();
        assert!(address.starts_with("unix:"), "the bus printed {address:?}");
        Self {
            bus,
            keyring: None,
            address,
        }
    }

    /// A bus with an unlocked keyring whose login collection is the default.
    async fn with_keyring(name: &str) -> Self {
        Self::with_daemon(name, &["--unlock"]).await
    }

    /// A bus with the service of a keyring, where no keyring was made yet.
    async fn with_keyring_not_made(name: &str) -> Self {
        Self::with_daemon(name, &[]).await
    }

    async fn with_daemon(name: &str, more: &[&str]) -> Self {
        let mut desk = Self::bus_only(name);
        let dir = Self::folder_of(name);
        let mut keyring = Command::new("gnome-keyring-daemon")
            .args(["--foreground", "--components=secrets"])
            .args(more)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("home"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", &desk.address)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("gnome-keyring-daemon runs (package gnome-keyring)");
        {
            // The password of the test's own login keyring, then end of input. A daemon that does not wait for one may have
            // closed it.
            let mut stdin = keyring.stdin.take().unwrap();
            let written = stdin.write_all(b"test-keyring-password");
            assert!(written.is_ok() || more.is_empty());
        }
        desk.keyring = Some(keyring);
        desk.wait_for_service().await;
        desk
    }

    fn folder_of(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("keyring-{name}"))
    }

    async fn connection(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.address.as_str())
            .build()
            .await
            .unwrap()
    }

    async fn wait_for_service(&self) {
        let connection = self.connection().await;
        let dbus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let name = zbus::names::BusName::try_from("org.freedesktop.secrets").unwrap();
        while !dbus.name_has_owner(name.clone()).await.unwrap() {
            assert!(Instant::now() < deadline, "the keyring did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn store(&self) -> CredentialStore {
        CredentialStore::on_connection(self.connection().await)
            .await
            .unwrap()
    }

    /// The keyring itself, to look at what the store wrote.
    async fn raw(&self) -> oo7::Keyring {
        oo7::Keyring::host_with_connection(self.connection().await)
            .await
            .unwrap()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if let Some(keyring) = &mut self.keyring {
            let _ = keyring.kill();
            let _ = keyring.wait();
        }
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

fn identity(object: u128, username: Option<&str>) -> AccountIdentity {
    AccountIdentity {
        id: IdentityKey {
            tenant_id: "aaaabbbb-0000-cccc-1111-dddd2222eeee".parse().unwrap(),
            object_id: ObjectId::from_bytes(object.to_be_bytes()).unwrap(),
        },
        username: username.map(str::to_owned),
        display_name: None,
    }
}

fn token(text: &str) -> RefreshToken {
    RefreshToken::new(text.to_owned())
}

#[tokio::test]
async fn a_refresh_token_is_saved_loaded_replaced_and_deleted() {
    let desk = Desk::with_keyring("round-trip").await;
    let store = desk.store().await;
    assert!(format!("{store:?}").contains("Secret Service"));
    let person = identity(1, Some("person@example.com"));
    assert!(store.load(&person.id).await.unwrap().is_none());

    store.save(&person, &token("FAKE-RT-1")).await.unwrap();
    assert_eq!(
        store
            .load(&person.id)
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        "FAKE-RT-1"
    );

    // A new token replaces the old one; there is still one item.
    store.save(&person, &token("FAKE-RT-2")).await.unwrap();
    assert_eq!(
        store
            .load(&person.id)
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        "FAKE-RT-2"
    );
    let items = desk
        .raw()
        .await
        .search_items(&HashMap::from([("application", APP_ID)]))
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].label().await.unwrap(),
        "my-mail: person@example.com"
    );
    let attributes = items[0].attributes().await.unwrap();
    assert_eq!(
        attributes["xdg:schema"],
        "io.github.dogusp.my-mail.RefreshToken"
    );
    assert_eq!(attributes["account"], person.id.keyring_key());
    assert_eq!(&*items[0].secret().await.unwrap(), b"FAKE-RT-2");

    // A background save of an unlocked keyring replaces it the same way.
    store
        .save_if_unlocked(&person, &token("FAKE-RT-3"))
        .await
        .unwrap();
    RefreshTokenStore::save_quietly(&store, &person, &token("FAKE-RT-4"))
        .await
        .unwrap();
    assert_eq!(
        store
            .load(&person.id)
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        "FAKE-RT-4"
    );
    assert_eq!(
        desk.raw()
            .await
            .search_items(&HashMap::from([("application", APP_ID)]))
            .await
            .unwrap()
            .len(),
        1
    );

    store.delete(&person.id).await.unwrap();
    assert!(store.load(&person.id).await.unwrap().is_none());
    // Deleting what is not there is fine.
    store.delete(&person.id).await.unwrap();
}

#[tokio::test]
async fn a_live_test_slot_holds_one_credential() {
    let desk = Desk::with_keyring("one-per-slot").await;
    let store = desk.store().await;
    let a = identity(1, None);
    let b = identity(2, None);
    store
        .save_live_test(LiveTestSlot::Work, &a.id, &token("RT-A"))
        .await
        .unwrap();
    store
        .save_live_test(LiveTestSlot::Personal, &a.id, &token("RT-P"))
        .await
        .unwrap();
    // Signing the slot in again with another account replaces the first, not adds to it.
    store
        .save_live_test(LiveTestSlot::Work, &b.id, &token("RT-B"))
        .await
        .unwrap();
    let work = desk
        .raw()
        .await
        .search_items(&HashMap::from([("purpose", "live-test"), ("slot", "work")]))
        .await
        .unwrap();
    assert_eq!(work.len(), 1);
    let (account, live) = store
        .load_live_test(LiveTestSlot::Work)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account, b.id);
    assert_eq!(live.expose_secret(), "RT-B");
    // The other slot is left alone.
    let (account, live) = store
        .load_live_test(LiveTestSlot::Personal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account, a.id);
    assert_eq!(live.expose_secret(), "RT-P");
}

#[tokio::test]
async fn accounts_and_live_test_credentials_stay_apart() {
    let desk = Desk::with_keyring("apart").await;
    let store = desk.store().await;
    let a = identity(1, Some("a@example.com"));
    let b = identity(2, None);
    store.save(&a, &token("RT-A")).await.unwrap();
    store.save(&b, &token("RT-B")).await.unwrap();
    store
        .save_live_test(LiveTestSlot::Work, &a.id, &token("RT-LIVE-WORK"))
        .await
        .unwrap();
    assert!(
        store
            .load_live_test(LiveTestSlot::Personal)
            .await
            .unwrap()
            .is_none()
    );

    assert_eq!(
        store.load(&a.id).await.unwrap().unwrap().expose_secret(),
        "RT-A"
    );
    assert_eq!(
        store.load(&b.id).await.unwrap().unwrap().expose_secret(),
        "RT-B"
    );
    let (account, live) = store
        .load_live_test(LiveTestSlot::Work)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account, a.id);
    assert_eq!(live.expose_secret(), "RT-LIVE-WORK");

    let labels: Vec<String> = {
        let raw = desk.raw().await;
        let mut labels = Vec::new();
        for item in raw.items().await.unwrap() {
            labels.push(item.label().await.unwrap());
        }
        labels.sort();
        labels
    };
    assert!(
        labels.contains(&"my-mail live test: work".to_owned()),
        "{labels:?}"
    );
    assert!(
        labels.contains(&format!("my-mail: {}", b.id.keyring_key())),
        "{labels:?}"
    );

    store.delete(&a.id).await.unwrap();
    assert!(
        store
            .load_live_test(LiveTestSlot::Work)
            .await
            .unwrap()
            .is_some()
    );
    store.delete_live_test(LiveTestSlot::Work).await.unwrap();
    assert!(
        store
            .load_live_test(LiveTestSlot::Work)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.load(&b.id).await.unwrap().unwrap().expose_secret(),
        "RT-B"
    );
}

#[tokio::test]
async fn an_unreadable_item_is_reported_not_used() {
    let desk = Desk::with_keyring("corrupt").await;
    let store = desk.store().await;
    let raw = desk.raw().await;
    let person = identity(7, None);
    let attributes = HashMap::from([
        (
            "xdg:schema",
            "io.github.dogusp.my-mail.RefreshToken".to_owned(),
        ),
        ("application", APP_ID.to_owned()),
        ("account", person.id.keyring_key()),
    ]);
    raw.create_item(
        "x",
        &attributes,
        oo7::Secret::blob([0xff, 0xfe, 0x00]),
        true,
    )
    .await
    .unwrap();
    assert!(matches!(
        store.load(&person.id).await,
        Err(CredentialStoreError::Corrupt)
    ));
    raw.create_item("x", &attributes, oo7::Secret::text(""), true)
        .await
        .unwrap();
    assert!(matches!(
        store.load(&person.id).await,
        Err(CredentialStoreError::Corrupt)
    ));

    // A live-test item that does not name its account.
    let live = HashMap::from([
        (
            "xdg:schema",
            "io.github.dogusp.my-mail.LiveTestCredential".to_owned(),
        ),
        ("application", APP_ID.to_owned()),
        ("purpose", "live-test".to_owned()),
        ("slot", "personal".to_owned()),
    ]);
    raw.create_item("x", &live, oo7::Secret::text("RT"), true)
        .await
        .unwrap();
    assert!(matches!(
        store.load_live_test(LiveTestSlot::Personal).await,
        Err(CredentialStoreError::Corrupt)
    ));
}

#[tokio::test]
async fn a_locked_keyring_that_is_not_unlocked_is_an_error() {
    let desk = Desk::with_keyring("locked").await;
    let store = desk.store().await;
    let person = identity(3, Some("person@example.com"));
    store.save(&person, &token("RT")).await.unwrap();
    desk.raw().await.lock().await.unwrap();

    // The keyring asks for its password; nobody can answer on this bus.
    for result in [
        tokio::time::timeout(Duration::from_secs(30), store.load(&person.id))
            .await
            .expect("no hang")
            .map(|_| ()),
        tokio::time::timeout(Duration::from_secs(30), store.save(&person, &token("RT-2")))
            .await
            .expect("no hang"),
        tokio::time::timeout(Duration::from_secs(30), store.delete(&person.id))
            .await
            .expect("no hang"),
    ] {
        let error = result.unwrap_err();
        assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
    }

    // A background save does not ask at all: it says the keyring is locked, and changes nothing.
    for result in [
        tokio::time::timeout(
            Duration::from_secs(30),
            store.save_if_unlocked(&person, &token("RT-3")),
        )
        .await
        .expect("no hang"),
        tokio::time::timeout(
            Duration::from_secs(30),
            RefreshTokenStore::save_quietly(&store, &person, &token("RT-4")),
        )
        .await
        .expect("no hang"),
    ] {
        let error = result.unwrap_err();
        assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
    }
    assert!(desk.raw().await.is_locked().await.unwrap());
}

#[tokio::test]
async fn no_secret_service_is_unavailable() {
    let desk = Desk::bus_only("absent");
    let error = CredentialStore::on_connection(desk.connection().await)
        .await
        .unwrap_err();
    assert!(
        matches!(error, CredentialStoreError::Unavailable(_)),
        "{error:?}"
    );
    assert!(error.to_string().starts_with("no keyring is available"));
}

fn mailbox(login: &str) -> Identity {
    MailboxLogin::new("imap.example.com", login).unwrap().into()
}

fn password(secret: Option<AccountSecret>) -> Option<String> {
    let secret = secret?;
    let password = secret.for_incoming(servers().incoming())?;
    Some(password.expose_secret().to_owned())
}

fn servers() -> MailServers {
    let server = MailServer::new(
        "imap.example.com",
        NonZeroU16::new(993).unwrap(),
        Encryption::Tls,
        "ann",
    );
    let server = server.unwrap();
    MailServers::new(server.clone(), server, Origin::Typed)
}

fn of_password(password: &str) -> AccountSecret {
    AccountSecret::of_mail(&servers(), password.into(), None)
}

#[tokio::test]
async fn a_password_has_one_entry_for_each_account() {
    let desk = Desk::with_keyring("passwords").await;
    let store = desk.store().await;
    let (ann, bob) = (mailbox("ann@example.com"), mailbox("bob@example.com"));
    let google = Identity::from(
        "1101694844"
            .parse::<my_mail_model::GoogleSubject>()
            .unwrap(),
    );
    for (account, text) in [
        (&ann, "FAKE-1"),
        (&bob, "FAKE-2"),
        (&google, "FAKE-3"),
        (&ann, "FAKE-4"),
    ] {
        let secret = of_password(text);
        store
            .save_secret(account, &secret, Ask::User)
            .await
            .unwrap();
    }
    for (account, text) in [(&ann, "FAKE-4"), (&bob, "FAKE-2"), (&google, "FAKE-3")] {
        let secret = store.load_secret(account, Ask::Nobody).await.unwrap();
        assert_eq!(password(secret).as_deref(), Some(text));
    }
    let items = desk.raw().await;
    let items = items
        .search_items(&HashMap::from([
            ("xdg:schema", "io.github.dogusp.my-mail.Account"),
            ("application", APP_ID),
        ]))
        .await
        .unwrap();
    assert_eq!(items.len(), 3);
    for item in &items {
        // Every program on the bus can read these while the keyring is locked.
        let attributes = item.attributes().await.unwrap();
        assert_eq!(attributes.len(), 3, "{attributes:?}");
        assert_eq!(attributes["identity"].len(), 64);
        let readable = format!("{} {attributes:?}", item.label().await.unwrap());
        for private in ["ann", "bob", "example.com", "imap", "1101694844"] {
            assert!(!readable.contains(private), "{readable}");
        }
    }

    store.delete_secret(&ann, Ask::User).await.unwrap();
    store.delete_secret(&ann, Ask::User).await.unwrap();
    assert!(store.load_secret(&ann, Ask::User).await.unwrap().is_none());
    let bobs = store.load_secret(&bob, Ask::User).await.unwrap();
    assert_eq!(password(bobs).as_deref(), Some("FAKE-2"));
}

/// Both ways to the entry of a Microsoft account lead to the same one.
#[tokio::test]
async fn a_microsoft_account_has_the_entry_it_always_had() {
    let desk = Desk::with_keyring("one-form").await;
    let store = desk.store().await;
    let person = identity(1, Some("person@example.com"));
    let account = Identity::from(person.id);
    store.save(&person, &token("FAKE-RT-1")).await.unwrap();
    let secret = store.load_secret(&account, Ask::Nobody).await.unwrap();
    assert_eq!(
        secret.unwrap().refresh.unwrap().expose_secret(),
        "FAKE-RT-1"
    );
    let secret = AccountSecret::of_refresh_token(token("FAKE-RT-2"));
    store
        .save_secret(&account, &secret, Ask::Nobody)
        .await
        .unwrap();
    let stored = store.load(&person.id).await.unwrap().unwrap();
    assert_eq!(stored.expose_secret(), "FAKE-RT-2");
    let raw = desk.raw().await;
    assert_eq!(raw.items().await.unwrap().len(), 1);
    store.delete_secret(&account, Ask::User).await.unwrap();
    assert!(store.load(&person.id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_locked_keyring_is_said_without_asking() {
    let desk = Desk::with_keyring("locked-start").await;
    let store = desk.store().await;
    let ann = mailbox("ann");
    let secret = of_password("FAKE-1");
    store.save_secret(&ann, &secret, Ask::User).await.unwrap();
    assert!(!store.is_locked().await.unwrap());
    store.unlock().await.unwrap();
    desk.raw().await.lock().await.unwrap();

    assert!(store.is_locked().await.unwrap());
    let quiet = store.load_secret(&ann, Ask::Nobody).await.map(|_| ());
    let changed = store.save_secret(&ann, &secret, Ask::Nobody).await;
    // This one asks, and nobody can answer on this bus.
    let asked = tokio::time::timeout(Duration::from_secs(30), store.unlock()).await;
    for result in [quiet, changed, asked.expect("no hang")] {
        let error = result.unwrap_err();
        assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
    }
}

#[tokio::test]
async fn an_entry_of_a_newer_version_is_told_from_a_broken_one() {
    let desk = Desk::with_keyring("newer").await;
    let store = desk.store().await;
    let ann = mailbox("ann");
    let raw = desk.raw().await;
    let attributes = HashMap::from([
        ("xdg:schema", "io.github.dogusp.my-mail.Account"),
        ("application", APP_ID),
        // printf 'mail_server/imap.example.com/ann' | sha256sum
        (
            "identity",
            "29b6c0943bb67157eb19fb623a9e804e25387ad597146e38d606d84ca1be1e90",
        ),
    ]);
    for (text, is_new) in [("{\"my_mail\":2}", true), ("{\"my_mail\":", false)] {
        let secret = oo7::Secret::text(text);
        raw.create_item("x", &attributes, secret, true)
            .await
            .unwrap();
        let error = store.load_secret(&ann, Ask::User).await.unwrap_err();
        assert_eq!(
            matches!(error, CredentialStoreError::TooNew),
            is_new,
            "{error:?}"
        );
        assert_eq!(
            matches!(error, CredentialStoreError::Corrupt),
            !is_new,
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn a_bus_is_opened_by_its_address() {
    let desk = Desk::with_keyring("address").await;
    let store = CredentialStore::on_bus(&desk.address).await.unwrap();
    assert!(!store.is_locked().await.unwrap());
    for address in ["no address", "unix:path=/nowhere/at-all"] {
        let error = CredentialStore::on_bus(address).await.unwrap_err();
        assert!(
            matches!(error, CredentialStoreError::Unavailable(_)),
            "{error:?}"
        );
    }
}

/// The text of the only item with these attributes.
async fn stored(raw: &oo7::Keyring, attributes: &HashMap<&str, String>) -> String {
    let items = raw.search_items(attributes).await.unwrap();
    assert_eq!(items.len(), 1);
    let secret = items[0].secret().await.unwrap();
    String::from_utf8(secret.to_vec()).unwrap()
}

/// No way to a refresh token gives anything but one, and no way to save one writes over what this version can't read.
#[tokio::test]
async fn an_entry_that_is_more_than_a_token_is_neither_handed_out_nor_lost() {
    let desk = Desk::with_keyring("more-than-a-token").await;
    let store = desk.store().await;
    let raw = desk.raw().await;
    let person = identity(1, Some("person@example.com"));
    let account = Identity::from(person.id);
    let attributes = HashMap::from([
        (
            "xdg:schema",
            "io.github.dogusp.my-mail.RefreshToken".to_owned(),
        ),
        ("application", APP_ID.to_owned()),
        ("account", person.id.keyring_key()),
    ]);
    let put = async |text: &str| {
        let secret = oo7::Secret::text(text);
        raw.create_item("x", &attributes, secret, true)
            .await
            .unwrap();
    };
    for (text, is_new) in [
        (r#"{"my_mail":2,"refresh_token":"FAKE-RT-NEW"}"#, true),
        (r#"{"my_mail":1,"refresh_token":7}"#, false),
        ("{", false),
    ] {
        put(text).await;
        let new = AccountSecret::of_refresh_token(token("FAKE-RT-1"));
        for result in [
            store.load(&person.id).await.map(|_| ()),
            store.save(&person, &token("FAKE-RT-1")).await,
            store.save_if_unlocked(&person, &token("FAKE-RT-1")).await,
            RefreshTokenStore::save_quietly(&store, &person, &token("FAKE-RT-1")).await,
            store.save_secret(&account, &new, Ask::User).await,
            store.save_secret(&account, &new, Ask::Nobody).await,
        ] {
            let error = result.unwrap_err();
            let as_expected = match error {
                CredentialStoreError::TooNew => is_new,
                CredentialStoreError::Corrupt => !is_new,
                _ => false,
            };
            assert!(as_expected, "{text}: {error:?}");
            assert_eq!(stored(&raw, &attributes).await, text);
        }
    }

    // One with more beside the token gives the token alone, and keeps the rest when it changes.
    put(r#"{"my_mail":1,"refresh_token":"FAKE-RT-2","passkey":"x"}"#).await;
    let loaded = store.load(&person.id).await.unwrap().unwrap();
    assert_eq!(loaded.expose_secret(), "FAKE-RT-2");
    store
        .save_if_unlocked(&person, &token("FAKE-RT-3"))
        .await
        .unwrap();
    let text = stored(&raw, &attributes).await;
    assert!(
        text.contains("FAKE-RT-3") && text.contains("passkey"),
        "{text}"
    );
    let new = AccountSecret::of_refresh_token(token("FAKE-RT-4"));
    store
        .save_secret(&account, &new, Ask::Nobody)
        .await
        .unwrap();
    let text = stored(&raw, &attributes).await;
    assert!(
        text.contains("FAKE-RT-4") && text.contains("passkey"),
        "{text}"
    );
    // One without a token has none.
    put(r#"{"my_mail":1,"password":"FAKE-1"}"#).await;
    assert!(store.load(&person.id).await.unwrap().is_none());
    // What can't be read can be removed.
    put("{").await;
    store.delete_secret(&account, Ask::Nobody).await.unwrap();
    assert!(store.load(&person.id).await.unwrap().is_none());
    put(r#"{"my_mail":2}"#).await;
    store.delete(&person.id).await.unwrap();
    assert!(raw.search_items(&attributes).await.unwrap().is_empty());
}

#[tokio::test]
async fn logins_that_differ_in_case_are_two_accounts() {
    let desk = Desk::with_keyring("case").await;
    let store = desk.store().await;
    let (upper, lower) = (mailbox("Ann"), mailbox("ann"));
    for (account, text) in [(&upper, "FAKE-1"), (&lower, "FAKE-2")] {
        let secret = of_password(text);
        store
            .save_secret(account, &secret, Ask::Nobody)
            .await
            .unwrap();
    }
    for (account, text) in [(&upper, "FAKE-1"), (&lower, "FAKE-2")] {
        let secret = store.load_secret(account, Ask::Nobody).await.unwrap();
        assert_eq!(password(secret).as_deref(), Some(text));
    }
    store.delete_secret(&upper, Ask::Nobody).await.unwrap();
    let left = store.load_secret(&lower, Ask::Nobody).await.unwrap();
    assert_eq!(password(left).as_deref(), Some("FAKE-2"));
}

const KEY: KeyEntry = KeyEntry::from_bytes([0x1f; 16]);

async fn passphrase(store: &CredentialStore, entry: KeyEntry) -> Option<String> {
    let found = store.load_key_passphrase(entry, Ask::Nobody).await.unwrap();
    found.map(|found| found.expose_secret().to_owned())
}

#[tokio::test]
async fn the_passphrase_of_a_key_has_an_entry_that_names_nobody() {
    let desk = Desk::with_keyring("key-passphrases").await;
    let store = desk.store().await;
    let ann = mailbox("ann@example.com");
    let secret = of_password("FAKE-1");
    store.save_secret(&ann, &secret, Ask::User).await.unwrap();
    let other = KeyEntry::from_bytes([0x2f; 16]);
    // Letters beyond ASCII, line ends and quotes are the user's to choose.
    for (entry, text) in [(KEY, "FAKE-P-1"), (other, "é \"日\"\n "), (KEY, "FAKE-P-2")] {
        store
            .save_key_passphrase(entry, &text.into(), Ask::User)
            .await
            .unwrap();
    }
    assert_eq!(passphrase(&store, KEY).await.as_deref(), Some("FAKE-P-2"));
    let odd = passphrase(&store, other).await;
    assert_eq!(odd.as_deref(), Some("é \"日\"\n "));
    // Another start finds them too.
    let again = desk.store().await;
    assert_eq!(passphrase(&again, KEY).await.as_deref(), Some("FAKE-P-2"));

    let raw = desk.raw().await;
    let items = raw
        .search_items(&HashMap::from([("application", APP_ID)]))
        .await
        .unwrap();
    assert_eq!(items.len(), 3);
    let mut keys = 0;
    for item in &items {
        let attributes = item.attributes().await.unwrap();
        if attributes["xdg:schema"] != "io.github.dogusp.my-mail.Key" {
            continue;
        }
        keys += 1;
        assert_eq!(item.label().await.unwrap(), "my-mail: a key");
        assert_eq!(attributes.len(), 3, "{attributes:?}");
        let number = &attributes["entry"];
        assert!([KEY.to_string(), other.to_string()].contains(number));
    }
    assert_eq!(keys, 2);

    let refused = store.save_key_passphrase(KEY, &"".into(), Ask::User).await;
    assert!(matches!(refused, Err(CredentialStoreError::Failed(_))));
    assert_eq!(passphrase(&store, KEY).await.as_deref(), Some("FAKE-P-2"));

    // Each goes alone, and one that is gone is gone without an error.
    for _ in 0..2 {
        store.delete_key_passphrase(KEY, Ask::User).await.unwrap();
        assert_eq!(passphrase(&store, KEY).await, None);
    }
    assert!(passphrase(&store, other).await.is_some());
    store.delete_secret(&ann, Ask::User).await.unwrap();
    assert!(passphrase(&store, other).await.is_some());
}

#[tokio::test]
async fn a_passphrase_that_is_locked_or_unreadable_is_not_missing() {
    let desk = Desk::with_keyring("key-locked").await;
    let store = desk.store().await;
    let raw = desk.raw().await;
    let number = KEY.to_string();
    let attributes = HashMap::from([
        ("xdg:schema", "io.github.dogusp.my-mail.Key"),
        ("application", APP_ID),
        ("entry", number.as_str()),
    ]);
    for broken in [&b"\xff\xfe"[..], b""] {
        let secret = oo7::Secret::blob(broken);
        raw.create_item("x", &attributes, secret, true)
            .await
            .unwrap();
        let error = store.load_key_passphrase(KEY, Ask::User).await.unwrap_err();
        assert!(
            matches!(error, CredentialStoreError::CorruptKey),
            "{error:?}"
        );
    }
    store
        .save_key_passphrase(KEY, &"FAKE-P".into(), Ask::User)
        .await
        .unwrap();
    raw.lock().await.unwrap();
    let error = store
        .load_key_passphrase(KEY, Ask::Nobody)
        .await
        .unwrap_err();
    assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
}

/// Everything the Secret Service is asked on a bus that can bring up a window.
struct Watch {
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Watch {
    async fn on(desk: &Desk) -> Self {
        use futures_util::StreamExt as _;
        let connection = desk.connection().await;
        let mut messages = zbus::MessageStream::from(&connection);
        zbus::fdo::MonitoringProxy::new(&connection)
            .await
            .unwrap()
            .become_monitor(&[], 0)
            .await
            .unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let task = tokio::spawn({
            let seen = std::sync::Arc::clone(&seen);
            async move {
                while let Some(Ok(message)) = messages.next().await {
                    let header = message.header();
                    let asks = ["Unlock", "CreateCollection", "Prompt"];
                    if let Some(member) = header.member()
                        && header.message_type() == zbus::message::Type::MethodCall
                        && asks.contains(&member.as_str())
                    {
                        seen.lock().unwrap().push(member.to_string());
                    }
                }
            }
        });
        Self { seen, task }
    }

    /// What was asked until now. A call that asks nothing is seen first, as the bus keeps the order.
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// From the first call on, whether there is no keyring yet or a locked one.
#[tokio::test]
async fn nobody_is_asked_unless_the_user_waits() {
    for is_there in [false, true] {
        let name = if is_there {
            "quiet-locked"
        } else {
            "quiet-none"
        };
        let desk = if is_there {
            let desk = Desk::with_keyring(name).await;
            desk.raw().await.lock().await.unwrap();
            desk
        } else {
            Desk::with_keyring_not_made(name).await
        };
        let watch = Watch::on(&desk).await;
        let person = identity(1, Some("person@example.com"));
        let ann = mailbox("ann");
        let secret = of_password("FAKE-1");
        for store in [
            CredentialStore::on_bus(&desk.address).await.unwrap(),
            desk.store().await,
        ] {
            assert!(store.is_locked().await.unwrap());
            for result in [
                store.load_secret(&ann, Ask::Nobody).await.map(|_| ()),
                store.save_secret(&ann, &secret, Ask::Nobody).await,
                store.delete_secret(&ann, Ask::Nobody).await,
                store.save_if_unlocked(&person, &token("FAKE-RT")).await,
                store
                    .load_key_passphrase(KEY, Ask::Nobody)
                    .await
                    .map(|_| ()),
                store
                    .save_key_passphrase(KEY, &"FAKE-P".into(), Ask::Nobody)
                    .await,
                store.delete_key_passphrase(KEY, Ask::Nobody).await,
            ] {
                let error = result.unwrap_err();
                assert!(matches!(error, CredentialStoreError::Locked), "{error:?}");
            }
        }
        // The user's press asks, and the watcher sees it; nothing came before it.
        let store = desk.store().await;
        let pressed = tokio::time::timeout(Duration::from_secs(30), store.unlock()).await;
        let error = pressed.expect("no hang").unwrap_err();
        assert!(
            matches!(
                error,
                CredentialStoreError::Locked | CredentialStoreError::Dismissed
            ),
            "{error:?}"
        );
        let first = if is_there {
            "Unlock"
        } else {
            "CreateCollection"
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while watch.seen().is_empty() {
            assert!(Instant::now() < deadline, "the watcher sees nothing");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let seen = watch.seen();
        assert_eq!(seen[0], first, "{seen:?}");
        let asked = seen.iter().filter(|member| *member == first).count();
        assert_eq!(asked, 1, "{seen:?}");
    }
}
