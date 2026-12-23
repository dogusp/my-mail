//! The credential store against a real Secret Service: `gnome-keyring-daemon` on a private session
//! bus (its own `dbus-daemon`) with its files in the test's own folder. The user's keyring is
//! never touched: the daemon gets a clean environment (no display, no session bus of the user,
//! `HOME` and the XDG folders in the test folder), and nothing can be activated on the private bus,
//! so no prompt can reach the desktop.
//!
//! Needs the `dbus-daemon` and `gnome-keyring` packages.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use my_mail_auth::{
    APP_ID, AccountIdentity, CredentialStore, CredentialStoreError, LiveTestSlot, RefreshToken,
    RefreshTokenStore,
};
use my_mail_model::{IdentityKey, ObjectId};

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
        let mut desk = Self::bus_only(name);
        let dir = Self::folder_of(name);
        let mut keyring = Command::new("gnome-keyring-daemon")
            .args(["--foreground", "--unlock", "--components=secrets"])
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
            // The password of the test's own login keyring, then end of input.
            let mut stdin = keyring.stdin.take().unwrap();
            stdin.write_all(b"test-keyring-password").unwrap();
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
