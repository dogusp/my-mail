//! Accounts through the whole core, with every real part but Microsoft: the store in a temporary
//! folder, `gnome-keyring-daemon` on a private session bus (its own `dbus-daemon`, its files in
//! the test's folder, nothing of the user's touched), a fake `OpenURI` portal on that bus that
//! plays the browser, a fake `NetworkMonitor` portal beside it, and a fake identity platform
//! (`wiremock`, fake values only), and in the tests about mail the sync crate's fake Microsoft
//! Graph.
//!
//! Needs the `dbus-daemon` and `gnome-keyring` packages.

// D-Bus is Linux' alone; what the other systems have instead is tested in the crate.
#![cfg(not(any(windows, target_os = "macos")))]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_auth::{AuthConfig, CredentialStore, IdentityPlatform, RetryPolicy};
use my_mail_core::{
    AccountSummary, AccountsConfig, AccountsError, Activity, Bus, Command, Core, CoreConfig,
    CoreError, Event, Events, FolderRole, FolderRow, ListId, ListScope, ListView, MailCommand,
    MailConfig, MailEvent, ParentWindow, Phase, SignInFailure, SignInState, SignInTarget, Status,
    WindowStart,
};
use my_mail_model::IdentityKey;
use my_mail_store::{Store, StoreError};
use serde_json::json;
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};
use zbus::{OwnedObjectPath, OwnedVariant};

/// The sync crate's fake Microsoft Graph.
#[path = "../../sync/tests/common/fake.rs"]
mod fake;

const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
const OBJECT: &str = "11112222-bbbb-3333-cccc-4444dddd5555";
const ADDRESS: &str = "person@example.com";
const PATIENCE: Duration = Duration::from_secs(20);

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

fn key() -> IdentityKey {
    IdentityKey {
        tenant_id: TENANT.parse().unwrap(),
        object_id: OBJECT.parse().unwrap(),
    }
}

/// What the fake browser does with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
    Follow,
    Fail,
}

/// The fake `OpenURI` portal: it opens the page by following its redirect, as the user's
/// browser would after a sign-in, then answers the request.
struct FakeOpenUri {
    visits: Arc<Mutex<Vec<Visit>>>,
    opened: Arc<Mutex<Vec<(String, String)>>>,
}

#[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
impl FakeOpenUri {
    // zbus hands D-Bus arguments over by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "OpenURI")]
    fn open_uri(
        &self,
        parent_window: String,
        uri: String,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        self.opened
            .lock()
            .unwrap()
            .push((parent_window, uri.clone()));
        let sender = header.sender().unwrap().to_string();
        let token: String = options
            .get("handle_token")
            .and_then(|value| String::try_from(value.clone()).ok())
            .unwrap();
        let path = format!(
            "/org/freedesktop/portal/desktop/request/{}/{token}",
            sender.trim_start_matches(':').replace('.', "_")
        );
        let visit = {
            let mut visits = self.visits.lock().unwrap();
            if visits.is_empty() {
                Visit::Follow
            } else {
                visits.remove(0)
            }
        };
        let connection = connection.clone();
        let answer_path = path.clone();
        tokio::spawn(async move {
            let code: u32 = match visit {
                Visit::Follow => {
                    follow(&uri).await;
                    0
                }
                Visit::Fail => 2,
            };
            connection
                .emit_signal(
                    Some(sender.as_str()),
                    answer_path.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(code, HashMap::<String, OwnedVariant>::new()),
                )
                .await
                .unwrap();
        });
        OwnedObjectPath::try_from(path).unwrap()
    }
}

/// The fake `NetworkMonitor` portal: its connectivity (4 is a full network).
struct FakeNetworkMonitor {
    connectivity: Arc<AtomicU32>,
    /// How often it was asked.
    asked: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.portal.NetworkMonitor")]
impl FakeNetworkMonitor {
    fn get_connectivity(&self) -> u32 {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.connectivity.load(Ordering::SeqCst)
    }

    fn get_available(&self) -> bool {
        self.connectivity.load(Ordering::SeqCst) == 4
    }
}

/// The browser follows the sign-in page's redirect back to my-mail with a code.
async fn follow(authorize_url: &str) {
    let url = Url::parse(authorize_url).unwrap();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let answer = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", "fake-code")
        .append_pair("state", &query["state"])
        .finish();
    let back = Url::parse(&format!("{}/?{answer}", query["redirect_uri"])).unwrap();
    my_mail_auth::guard::local_only(&back);
    let _ = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .get(back)
        .send()
        .await;
}

/// The private desk: a bus, optionally a keyring and the portal on it, and the fake platform,
/// all on their own runtime.
struct Desk {
    runtime: tokio::runtime::Runtime,
    folder: PathBuf,
    bus: Child,
    keyring: Option<Child>,
    address: String,
    platform: MockServer,
    visits: Arc<Mutex<Vec<Visit>>>,
    opened: Arc<Mutex<Vec<(String, String)>>>,
    /// What the fake network monitor says (4, a full network, unless a test changes it).
    connectivity: Arc<AtomicU32>,
    /// How often the fake network monitor was asked.
    network_asked: Arc<AtomicU32>,
    /// The fake portal's connection, kept open while the desk lives.
    portal: Option<zbus::Connection>,
}

impl Desk {
    fn new(name: &str, keyring: bool, portal: bool) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("accounts-{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        for sub in ["bus", "home", "data", "config", "cache", "run", "mail"] {
            std::fs::create_dir_all(folder.join(sub)).unwrap();
        }
        std::fs::set_permissions(folder.join("run"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let config = folder.join("bus.conf");
        std::fs::write(
            &config,
            BUS_CONFIG.replace("DIR", &folder.join("bus").display().to_string()),
        )
        .unwrap();
        let mut bus = Process::new("dbus-daemon")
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
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let platform = runtime.block_on(platform());
        let visits = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let connectivity = Arc::new(AtomicU32::new(4));
        let network_asked = Arc::new(AtomicU32::new(0));
        let mut desk = Self {
            runtime,
            folder,
            bus,
            keyring: None,
            address,
            platform,
            visits: Arc::clone(&visits),
            opened: Arc::clone(&opened),
            connectivity: Arc::clone(&connectivity),
            network_asked: Arc::clone(&network_asked),
            portal: None,
        };
        if keyring {
            desk.start_keyring();
        }
        if portal {
            let served = desk.runtime.block_on(
                zbus::connection::Builder::address(desk.address.as_str())
                    .name("org.freedesktop.portal.Desktop")
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeOpenUri { visits, opened },
                    )
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeNetworkMonitor {
                            connectivity,
                            asked: network_asked,
                        },
                    )
                    .build(),
            );
            desk.portal = Some(served.expect("the fake portal is on the bus"));
        }
        desk
    }

    fn start_keyring(&mut self) {
        let mut keyring = Process::new("gnome-keyring-daemon")
            .args(["--foreground", "--unlock", "--components=secrets"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.folder.join("home"))
            .env("XDG_DATA_HOME", self.folder.join("data"))
            .env("XDG_CONFIG_HOME", self.folder.join("config"))
            .env("XDG_CACHE_HOME", self.folder.join("cache"))
            .env("XDG_RUNTIME_DIR", self.folder.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("gnome-keyring-daemon runs (package gnome-keyring)");
        {
            let mut stdin = keyring.stdin.take().unwrap();
            stdin.write_all(b"test-keyring-password").unwrap();
        }
        self.keyring = Some(keyring);
        let address = self.address.clone();
        self.runtime.block_on(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .unwrap();
            let dbus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
            let name = zbus::names::BusName::try_from("org.freedesktop.secrets").unwrap();
            let deadline = Instant::now() + Duration::from_secs(15);
            while !dbus.name_has_owner(name.clone()).await.unwrap() {
                assert!(Instant::now() < deadline, "the keyring did not start");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
    }

    fn mail(&self) -> PathBuf {
        self.folder.join("mail")
    }

    /// The fake network monitor says `connectivity` and signals the change.
    fn network(&self, connectivity: u32) {
        self.connectivity.store(connectivity, Ordering::SeqCst);
        let portal = self.portal.clone().unwrap();
        self.runtime.block_on(async move {
            portal
                .emit_signal(
                    None::<&str>,
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.portal.NetworkMonitor",
                    "changed",
                    &(),
                )
                .await
                .unwrap();
        });
    }

    /// Waits until the core knows what the network monitor says. It takes over an answer before it asks again, so
    /// the second question proves that the first answer has arrived.
    fn network_is_known(&self) {
        self.wait_until_asked(1);
        self.network(self.connectivity.load(Ordering::SeqCst));
        self.wait_until_asked(2);
    }

    fn wait_until_asked(&self, times: u32) {
        let end = Instant::now() + Duration::from_secs(60);
        while self.network_asked.load(Ordering::SeqCst) < times {
            assert!(Instant::now() < end, "the network monitor wasn't asked");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn config(&self) -> CoreConfig {
        config(&self.mail(), &self.address, &self.platform.uri())
    }

    /// The refresh token the keyring holds for the account, if any.
    fn keyring_token(&self) -> Option<String> {
        self.try_keyring_token().unwrap()
    }

    /// The same, or the keyring's error: an item deleted while it is being read is reported as an
    /// error by the Secret Service.
    fn try_keyring_token(&self) -> Result<Option<String>, my_mail_auth::CredentialStoreError> {
        let address = self.address.clone();
        self.runtime.block_on(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .unwrap();
            let store = CredentialStore::on_connection(connection).await.unwrap();
            Ok(store
                .load(&key())
                .await?
                .map(|token| token.expose_secret().to_owned()))
        })
    }

    /// The accounts in the database, `(address, removal pending)`.
    fn rows(&self) -> Vec<(String, bool)> {
        let mail = self.mail();
        self.runtime.block_on(async move {
            let store = Store::open(mail).await.unwrap();
            let rows = store
                .accounts()
                .await
                .unwrap()
                .into_iter()
                .map(|row| (row.address.as_str().to_owned(), row.removal_pending))
                .collect();
            store.close().await.unwrap();
            rows
        })
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        for child in [self.keyring.as_mut(), Some(&mut self.bus)]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The core's configuration in these tests; mail is read only in the tests that are about it.
fn config(mail: &Path, bus: &str, platform: &str) -> CoreConfig {
    let auth = AuthConfig::default()
        .with_platform(IdentityPlatform::at(Url::parse(platform).unwrap()).unwrap())
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(10))
        .with_retry(RetryPolicy::new(
            1,
            Duration::from_millis(10),
            Duration::from_millis(50),
        ));
    CoreConfig {
        accounts: Some(
            AccountsConfig::system()
                .with_data_directory(mail)
                .with_bus(Bus::Address(bus.to_owned()))
                .with_auth(auth)
                .with_mail(None),
        ),
        ..CoreConfig::default()
    }
}

/// The fake identity platform: every code and refresh token is the one person's.
async fn platform() -> MockServer {
    let server = MockServer::start().await;
    let serial = Arc::new(Mutex::new(0_u32));
    Mock::given(matchers::method("POST"))
        .and(matchers::path_regex(r"^/[^/]+/oauth2/v2\.0/token$"))
        .respond_with(move |request: &Request| {
            let form: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            let mut serial = serial.lock().unwrap();
            *serial += 1;
            let claims = json!({
                "ver": "2.0",
                "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
                "aud": form["client_id"],
                "exp": 4_000_000_000_u64,
                "iat": 1_765_000_000_u64,
                "oid": OBJECT,
                "tid": TENANT,
                "preferred_username": ADDRESS,
                "name": "Test Person",
            });
            let id_token = format!(
                "{}.{}.ZmFrZS1zaWduYXR1cmU",
                URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"fake-key"}"#),
                URL_SAFE_NO_PAD.encode(claims.to_string())
            );
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/json; charset=utf-8")
                .set_body_string(
                    json!({
                        "token_type": "Bearer",
                        "scope": "openid profile email https://graph.microsoft.com/Mail.ReadWrite https://graph.microsoft.com/User.Read",
                        "expires_in": 3599,
                        "access_token": format!("FAKE-ACCESS-TOKEN-{serial}"),
                        "refresh_token": format!("FAKE-REFRESH-TOKEN-{serial}"),
                        "id_token": id_token,
                    })
                    .to_string(),
                )
        })
        .mount(&server)
        .await;
    server
}

/// The next event, waiting at most [`PATIENCE`].
fn next(events: &mut Events) -> Event {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(event) = events.try_recv() {
            return event;
        }
        assert!(!events.is_finished(), "the event stream ended");
        assert!(Instant::now() < deadline, "no event in time");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn status(phase: Phase, accounts: usize) -> Event {
    Event::Status(Status { phase, accounts })
}

fn state(events: &mut Events) -> SignInState {
    match next(events) {
        Event::SignIn { state, .. } => state,
        other => panic!("expected a sign-in state, got {other:?}"),
    }
}

/// Starts the core and checks its first events: ready with `count` accounts, then the list.
fn start(desk: &Desk, count: usize) -> (Core, Events, Vec<AccountSummary>) {
    let (core, mut events) = Core::start(desk.config()).unwrap();
    assert_eq!(next(&mut events), status(Phase::Ready, count));
    let Event::Accounts(list) = next(&mut events) else {
        panic!("the list is the second event");
    };
    assert_eq!(list.len(), count);
    (core, events, list)
}

/// Adds the person through the portal and returns the account.
fn add(core: &Core, events: &mut Events) -> AccountSummary {
    core.commands()
        .send(Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::x11(0x1234),
        })
        .unwrap();
    assert!(matches!(
        state(events),
        SignInState::WaitingForBrowser { .. }
    ));
    assert_eq!(state(events), SignInState::Finishing);
    let Event::Accounts(list) = next(events) else {
        panic!("the list");
    };
    assert_eq!(next(events), status(Phase::Ready, 1));
    let SignInState::SignedIn { account } = state(events) else {
        panic!("not signed in");
    };
    assert_eq!(list, std::slice::from_ref(&account));
    account
}

fn remove(core: &Core, events: &mut Events, account: &AccountSummary) {
    core.commands()
        .send(Command::RemoveAccount {
            account: account.id,
        })
        .unwrap();
    assert_eq!(next(events), Event::Accounts(Vec::new()));
    assert_eq!(next(events), status(Phase::Ready, 0));
    assert_eq!(next(events), Event::AccountRemoved(account.clone()));
}

#[test]
fn an_account_is_added_kept_removed_and_deleted_through_the_core() {
    let desk = Desk::new("whole", true, true);
    let (core, mut events, _) = start(&desk, 0);
    let account = add(&core, &mut events);
    assert_eq!(account.address, ADDRESS);
    assert_eq!(
        desk.opened.lock().unwrap()[0].0,
        "x11:1234",
        "the portal got the window"
    );
    assert_eq!(
        desk.keyring_token().as_deref(),
        Some("FAKE-REFRESH-TOKEN-1")
    );
    assert_eq!(desk.rows(), [(ADDRESS.to_owned(), false)]);
    core.shutdown().unwrap();

    // It is there at the next start.
    let (core, mut events, list) = start(&desk, 1);
    assert_eq!(list, std::slice::from_ref(&account));
    remove(&core, &mut events, &account);
    // Undo brings it back.
    core.commands()
        .send(Command::UndoRemoveAccount {
            account: account.id,
        })
        .unwrap();
    assert_eq!(next(&mut events), Event::Accounts(vec![account.clone()]));
    assert_eq!(next(&mut events), status(Phase::Ready, 1));
    // Removed again, and the toast goes: deleted from the keyring and the database.
    remove(&core, &mut events, &account);
    core.commands()
        .send(Command::FinishRemovingAccount {
            account: account.id,
        })
        .unwrap();
    let deadline = Instant::now() + PATIENCE;
    while !matches!(desk.try_keyring_token(), Ok(None)) {
        assert!(Instant::now() < deadline, "the keyring entry stays");
        std::thread::sleep(Duration::from_millis(20));
    }
    core.shutdown().unwrap();
    assert_eq!(desk.rows().len(), 0);
}

#[test]
fn quitting_in_the_undo_window_finishes_the_removal() {
    let desk = Desk::new("quit", true, true);
    let (core, mut events, _) = start(&desk, 0);
    let account = add(&core, &mut events);
    remove(&core, &mut events, &account);
    core.shutdown().unwrap();
    assert!(desk.keyring_token().is_none());
    assert_eq!(desk.rows().len(), 0);
}

/// The child of [`a_crash_in_the_undo_window_is_finished_at_the_next_start`]: it adds the
/// account, removes it and dies before the undo window ends. Does nothing when run on its own.
#[test]
fn crash_child() {
    let (Ok(mail), Ok(bus), Ok(platform)) = (
        std::env::var("MY_MAIL_CORE_CRASH_MAIL"),
        std::env::var("MY_MAIL_CORE_CRASH_BUS"),
        std::env::var("MY_MAIL_CORE_CRASH_PLATFORM"),
    ) else {
        return;
    };
    let (core, mut events) = Core::start(config(Path::new(&mail), &bus, &platform)).unwrap();
    assert_eq!(next(&mut events), status(Phase::Ready, 0));
    assert_eq!(next(&mut events), Event::Accounts(Vec::new()));
    let account = add(&core, &mut events);
    remove(&core, &mut events, &account);
    // Killed, as by the system: nothing is cleaned up, and no core dump is left behind.
    let own = rustix::process::getpid();
    rustix::process::kill_process(own, rustix::process::Signal::KILL).unwrap();
    unreachable!("the process was killed")
}

#[test]
fn a_crash_in_the_undo_window_is_finished_at_the_next_start() {
    let desk = Desk::new("crash", true, true);
    let status = Process::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
        .env("MY_MAIL_CORE_CRASH_MAIL", desk.mail())
        .env("MY_MAIL_CORE_CRASH_BUS", &desk.address)
        .env("MY_MAIL_CORE_CRASH_PLATFORM", desk.platform.uri())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "the child crashed");
    // As the crash left it: hidden, still in the keyring.
    assert_eq!(desk.rows(), [(ADDRESS.to_owned(), true)]);
    assert!(desk.keyring_token().is_some());
    let (core, _events, list) = start(&desk, 0);
    assert_eq!(list.len(), 0, "a pending removal is not listed");
    core.shutdown().unwrap();
    assert!(desk.keyring_token().is_none());
    assert_eq!(desk.rows().len(), 0);
}

#[test]
fn a_browser_that_does_not_open_offers_the_link_and_tries_again() {
    let desk = Desk::new("browser", true, true);
    desk.visits.lock().unwrap().push(Visit::Fail);
    let (core, mut events, _) = start(&desk, 0);
    core.commands()
        .send(Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        })
        .unwrap();
    let SignInState::WaitingForBrowser { url } = state(&mut events) else {
        panic!("not waiting");
    };
    assert_eq!(
        state(&mut events),
        SignInState::BrowserNotOpened { url: url.clone() }
    );
    core.commands()
        .send(Command::OpenSignInPage {
            window: ParentWindow::wayland("handle"),
        })
        .unwrap();
    // The browser opened and the sign-in finished: the order of the two first states depends on
    // which of the portal's answer and the browser's redirect comes first.
    let mut seen = Vec::new();
    loop {
        match next(&mut events) {
            Event::SignIn {
                state: SignInState::SignedIn { .. },
                ..
            } => break,
            Event::SignIn { state, .. } => seen.push(state),
            Event::Accounts(_) | Event::Status(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(seen.contains(&SignInState::Finishing));
    assert_eq!(desk.opened.lock().unwrap()[1].0, "wayland:handle");
    core.shutdown().unwrap();
}

#[test]
fn without_aportal_the_link_is_offered() {
    let desk = Desk::new("noportal", true, false);
    let (core, mut events, _) = start(&desk, 0);
    core.commands()
        .send(Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        })
        .unwrap();
    let SignInState::WaitingForBrowser { url } = state(&mut events) else {
        panic!("not waiting");
    };
    assert_eq!(state(&mut events), SignInState::BrowserNotOpened { url });
    core.commands()
        .send(Command::CancelSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
        })
        .unwrap();
    assert_eq!(state(&mut events), SignInState::Idle);
    core.shutdown().unwrap();
}

#[test]
fn without_a_keyring_nothing_is_added() {
    let desk = Desk::new("nokeyring", false, true);
    let (core, mut events, _) = start(&desk, 0);
    core.commands()
        .send(Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        })
        .unwrap();
    assert!(matches!(
        state(&mut events),
        SignInState::WaitingForBrowser { .. }
    ));
    assert_eq!(state(&mut events), SignInState::Finishing);
    assert_eq!(next(&mut events), Event::Accounts(Vec::new()));
    assert_eq!(state(&mut events), SignInState::NoKeyring);
    core.shutdown().unwrap();
    assert_eq!(desk.rows().len(), 0);
}

#[test]
fn a_database_that_cannot_be_opened_stops_the_start() {
    let desk = Desk::new("nodatabase", false, false);
    // A file where the database's folder should be.
    let mail = desk.mail();
    std::fs::remove_dir_all(&mail).unwrap();
    std::fs::write(&mail, b"not a folder").unwrap();
    let error = Core::start(desk.config()).unwrap_err();
    let CoreError::Accounts(AccountsError::Store(store)) = &error else {
        panic!("{error:?}");
    };
    assert!(
        !matches!(store, StoreError::Closed),
        "the store said why: {store:?}"
    );
    assert_eq!(error.to_string(), "could not open the accounts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_core_with_accounts_also_starts_inside_an_async_runtime() {
    let desk = tokio::task::spawn_blocking(|| Desk::new("async", false, false))
        .await
        .unwrap();
    let config = desk.config();
    let (core, mut events) = Core::start(config).unwrap();
    assert_eq!(events.recv().await, Some(status(Phase::Ready, 0)));
    assert_eq!(events.recv().await, Some(Event::Accounts(Vec::new())));
    // Shutting down from inside a runtime cannot wait; it stops in the background.
    assert!(matches!(core.shutdown(), Err(CoreError::InAsyncContext)));
    tokio::task::spawn_blocking(move || drop(desk))
        .await
        .unwrap();
}

#[test]
fn a_sign_in_offline_starts_again_when_the_network_monitor_says_the_network_is_back() {
    let desk = Desk::new("offline", true, true);
    desk.network(1);
    // The identity platform's port refuses connections until the network is "back".
    // It is held without listening, so no other test can be given it.
    let closed = tokio::net::TcpSocket::new_v4().unwrap();
    closed.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = closed.local_addr().unwrap().port();
    let (core, mut events) = Core::start(config(
        &desk.mail(),
        &desk.address,
        &format!("http://127.0.0.1:{port}"),
    ))
    .unwrap();
    assert_eq!(next(&mut events), status(Phase::Ready, 0));
    assert_eq!(next(&mut events), Event::Accounts(Vec::new()));
    // Before the first answer my-mail can't promise to try again.
    desk.network_is_known();
    core.commands()
        .send(Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        })
        .unwrap();
    assert!(matches!(
        state(&mut events),
        SignInState::WaitingForBrowser { .. }
    ));
    assert_eq!(
        state(&mut events),
        SignInState::Failed(SignInFailure::Offline {
            retries_when_online: true
        })
    );
    // The network comes back: the port now leads to the platform, and the portal says so.
    let target = *desk.platform.address();
    let listener = {
        let _runtime = desk.runtime.enter();
        closed.listen(64).unwrap()
    };
    desk.runtime.spawn(async move {
        while let Ok((mut incoming, _)) = listener.accept().await {
            tokio::spawn(async move {
                if let Ok(mut outgoing) = tokio::net::TcpStream::connect(target).await {
                    let _ = tokio::io::copy_bidirectional(&mut incoming, &mut outgoing).await;
                }
            });
        }
    });
    desk.network(4);
    assert!(matches!(
        state(&mut events),
        SignInState::WaitingForBrowser { .. }
    ));
    assert_eq!(state(&mut events), SignInState::Finishing);
    let Event::Accounts(list) = next(&mut events) else {
        panic!("the list");
    };
    assert_eq!(list.len(), 1);
    assert_eq!(next(&mut events), status(Phase::Ready, 1));
    assert!(matches!(state(&mut events), SignInState::SignedIn { .. }));
    assert_eq!(desk.opened.lock().unwrap().len(), 2);
    core.shutdown().unwrap();
}

/// The first event `wanted` finds something in.
fn until<T>(events: &mut Events, wanted: impl Fn(&Event) -> Option<T>) -> T {
    loop {
        if let Some(found) = wanted(&next(events)) {
            return found;
        }
    }
}

fn sign_in(core: &Core, command: Command, events: &mut Events) -> AccountSummary {
    core.commands().send(command).unwrap();
    until(events, |event| match event {
        Event::SignIn {
            state: SignInState::SignedIn { account },
            ..
        } => Some(account.clone()),
        Event::SignIn {
            state: SignInState::Failed(failure),
            ..
        } => panic!("{failure:?}"),
        _ => None,
    })
}

/// A desk whose account has a mailbox: 30 messages in the Inbox, 3 in Sent Items.
struct MailDesk {
    desk: Desk,
    graph: fake::FakeGraph,
}

/// The list these tests open.
const LIST: ListId = ListId(1);

impl MailDesk {
    fn new(name: &str) -> Self {
        let desk = Desk::new(name, true, true);
        let graph = desk.runtime.block_on(fake::FakeGraph::start());
        {
            let mut mailbox = graph.mailbox();
            mailbox.page = 20;
            mailbox.fill("f-inbox", 30);
            mailbox.fill("f-sent", 3);
        }
        Self { desk, graph }
    }

    fn start(&self) -> (Core, Events) {
        let mut config = self.desk.config();
        let mail = MailConfig::default().with_graph(self.graph.config());
        config.accounts = config.accounts.map(|accounts| accounts.with_mail(mail));
        Core::start(config).unwrap()
    }

    /// Adds the account and waits until its mail is in.
    fn add(core: &Core, events: &mut Events) -> AccountSummary {
        let start = Command::StartSignIn {
            attempt: my_mail_core::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        };
        let account = sign_in(core, start, events);
        up_to_date(events);
        account
    }
}

fn mail(core: &Core, command: MailCommand) {
    core.commands().send(Command::Mail(command)).unwrap();
}

/// Waits until the only account's mail is up to date.
fn up_to_date(events: &mut Events) {
    until(events, |event| {
        matches!(event, Event::Mail(MailEvent::Sync(sync))
            if sync.status.activity == Activity::UpToDate)
        .then_some(())
    });
}

/// The Inbox, from the folders as the core tells them.
fn inbox(core: &Core, events: &mut Events) -> FolderRow {
    mail(core, MailCommand::Query);
    let row = until(events, |event| match event {
        Event::Mail(MailEvent::Folders(tree)) => tree.rows.first().cloned(),
        _ => None,
    });
    assert_eq!(row.role, FolderRole::Inbox);
    row
}

/// Opens the folder's list and reads its rows; how many there are.
fn read(core: &Core, events: &mut Events, folder: &FolderRow) -> usize {
    let view = ListView::new(ListScope::Folder(folder.id));
    mail(core, MailCommand::OpenList { list: LIST, view });
    mail(
        core,
        MailCommand::RequestWindow {
            list: LIST,
            request: 1,
            start: WindowStart::Offset(0),
            limit: 50,
        },
    );
    until(events, |event| match event {
        Event::Mail(MailEvent::Window(answer)) => Some(answer.result.clone().unwrap().rows.len()),
        _ => None,
    })
}

/// The mail comes in as soon as the account is there. When Microsoft refuses the sign-in, the
/// account says so, what the challenge asked for goes into the next sign-in, and the mail goes on.
#[test]
fn mail_comes_with_the_account_and_goes_on_after_a_new_sign_in() {
    let desk = MailDesk::new("mail");
    let (core, mut events) = desk.start();
    let account = MailDesk::add(&core, &mut events);
    let folder = inbox(&core, &mut events);
    assert_eq!(folder.total, 30);
    assert_eq!(read(&core, &mut events, &folder), 30);

    let challenge = "Bearer error=\"insufficient_claims\", claims=\"eyJhIjoxfQ==\"";
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message("later", "f-inbox", 90);
        let refusal = fake::error(401, "InvalidAuthenticationToken")
            .insert_header("WWW-Authenticate", challenge);
        mailbox.fail("/mailFolders/delta", 1, refusal);
    }
    mail(&core, MailCommand::Refresh);
    until(&mut events, |event| {
        matches!(event, Event::Accounts(list) if list[0].needs_sign_in).then_some(())
    });
    let again = Command::SignInAgain {
        attempt: my_mail_core::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    };
    assert!(!sign_in(&core, again, &mut events).needs_sign_in);
    let url = desk.desk.opened.lock().unwrap().last().unwrap().1.clone();
    let claims = Url::parse(&url)
        .unwrap()
        .query_pairs()
        .find(|(name, _)| name == "claims")
        .map(|(_, value)| value.into_owned());
    assert_eq!(claims.as_deref(), Some(r#"{"a":1}"#));
    until(&mut events, |event| {
        matches!(event, Event::Mail(MailEvent::ListChanged(update)) if update.state.messages == 31)
            .then_some(())
    });
    core.shutdown().unwrap();
}

/// Without a network the next start shows what is stored. Removing the account stops its sync,
/// Undo starts it again, and quitting while a removed account is being read deletes everything.
#[test]
fn stored_mail_is_there_offline_and_goes_with_its_account() {
    let desk = MailDesk::new("mail-offline");
    let (core, mut events) = desk.start();
    let account = MailDesk::add(&core, &mut events);
    core.shutdown().unwrap();

    desk.desk.network(1);
    let (core, mut events) = desk.start();
    let folder = inbox(&core, &mut events);
    assert_eq!(read(&core, &mut events, &folder), 30);
    // The news may have come before the list and been passed over: it is asked for again.
    mail(&core, MailCommand::Query);
    until(&mut events, |event| {
        matches!(event, Event::Mail(MailEvent::Sync(sync))
            if matches!(sync.status.activity, Activity::Offline { .. }))
        .then_some(())
    });

    desk.graph.mailbox().delete("f-inbox-0007");
    let remove = Command::RemoveAccount {
        account: account.id,
    };
    core.commands().send(remove.clone()).unwrap();
    until(&mut events, |event| {
        matches!(event, Event::Mail(MailEvent::ListClosed { .. })).then_some(())
    });
    desk.graph.mailbox().requests.clear();
    desk.desk.network(4);
    std::thread::sleep(Duration::from_millis(300));
    let asked: Vec<String> = desk
        .graph
        .mailbox()
        .requests
        .iter()
        .map(|(_, path)| path.clone())
        .collect();
    assert!(asked.is_empty(), "a removed account is read: {asked:?}");
    let undo = Command::UndoRemoveAccount {
        account: account.id,
    };
    core.commands().send(undo).unwrap();
    up_to_date(&mut events);
    assert_eq!(read(&core, &mut events, &folder), 29);

    desk.graph.mailbox().delay = Duration::from_secs(20);
    mail(&core, MailCommand::Refresh);
    core.commands().send(remove).unwrap();
    // Inside the core's five seconds, or this is an error.
    core.shutdown().unwrap();
    assert_eq!(desk.desk.rows().len(), 0);
    assert!(desk.desk.keyring_token().is_none());
}
