//! The accounts screens end to end: the built application, typed on with the keyboard only, with
//! every real part but Microsoft and the browser. Each test gets its own desk:
//!
//! - an X server of its own (`Xvfb`, or a rootful `Xwayland` in `kwin_wayland --virtual` where
//!   there is no `Xvfb`), never the user's display; the keys go in through XTEST;
//! - a private session bus (its own `dbus-daemon`, nothing autostarts on it) with
//!   `gnome-keyring-daemon` on it, its files in the test's folder;
//! - a fake `OpenURI` portal on that bus that plays the browser: it follows the sign-in page's
//!   redirect back to the app's loopback listener, leaves the page open, or fails to open it;
//! - a fake identity platform (`wiremock`, fake values only) that signs in the person a test
//!   names, or answers with one of Microsoft's recorded errors;
//! - `XDG_DATA_HOME`, `HOME` and the rest in the test's folder.
//!
//! The app's debug log says what it shows (`sign-in shown state=…`, `accounts shown count=…`,
//! `screen shown …`, `toast shown …`, `focus moved …`); the keyring and the database are read
//! directly. Every app's log is checked at the end for what it must never contain: tokens, the
//! authorisation code, ID tokens, and the people's names and addresses.
//!
//! Needs `dbus-daemon`, `gnome-keyring` and an X server (`Xvfb`, or `KWin` with `Xwayland`). Without
//! one of the X servers the tests are skipped, except in CI (`CI` set), where they fail.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_auth::CredentialStore;
use my_mail_model::IdentityKey;
use my_mail_store::Store;
use serde_json::json;
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

const BINARY: &str = env!("CARGO_BIN_EXE_my-mail");
/// Generous: a cold start of a debug build on a busy CI machine.
const PATIENCE: Duration = Duration::from_secs(40);
const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
const KEYRING_PASSWORD: &str = "test-keyring-password";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";

/// The people the fake platform signs in, by [`Desk::person`].
struct Person {
    object: &'static str,
    address: &'static str,
    name: &'static str,
}

const PEOPLE: [Person; 2] = [
    Person {
        object: "11112222-bbbb-3333-cccc-4444dddd5555",
        address: "person@example.com",
        name: "Test Person",
    },
    Person {
        object: "66667777-eeee-8888-ffff-9999aaaa0000",
        address: "second@example.org",
        name: "Second Person",
    },
];

fn key(person: usize) -> IdentityKey {
    IdentityKey {
        tenant_id: TENANT.parse().unwrap(),
        object_id: PEOPLE[person].object.parse().unwrap(),
    }
}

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

/// One test at a time types on its X server, and starting several X servers at once only slows
/// them all down.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// What the fake browser does with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visit {
    /// The user signs in: the browser follows the redirect back to the app.
    Follow,
    /// The page stays open and nobody signs in.
    Stay,
    /// The browser cannot be opened (the portal answers with an error).
    Fail,
}

/// What the fake platform's token endpoint answers next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Tokens for the person [`Desk::person`] names.
    Tokens,
    /// AADSTS65001: an administrator has to approve the app (Microsoft's recorded answer).
    Consent,
}

/// Microsoft's recorded answer for AADSTS65001.
fn consent_answer() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/auth/tests/fixtures/error-65001.json"),
    )
    .expect("the recorded AADSTS65001 answer")
}

/// The fake `OpenURI` portal.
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
            // The portal answers that the page was opened (0), or that it could not be (2), then
            // the user acts in the browser.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let response: u32 = if visit == Visit::Fail { 2 } else { 0 };
            connection
                .emit_signal(
                    Some(sender.as_str()),
                    answer_path.as_str(),
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(response, HashMap::<String, OwnedVariant>::new()),
                )
                .await
                .unwrap();
            if visit == Visit::Follow {
                tokio::time::sleep(Duration::from_millis(300)).await;
                follow(&uri).await;
            }
        });
        OwnedObjectPath::try_from(path).unwrap()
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

/// The fake identity platform: it signs in the person [`Desk::person`] names, or gives the next
/// of `answers`.
async fn platform(person: Arc<AtomicUsize>, answers: Arc<Mutex<Vec<Answer>>>) -> MockServer {
    let server = MockServer::start().await;
    let serial = Arc::new(Mutex::new(0_u32));
    Mock::given(matchers::method("POST"))
        .and(matchers::path_regex(r"^/[^/]+/oauth2/v2\.0/token$"))
        .respond_with(move |request: &Request| {
            let answer = {
                let mut answers = answers.lock().unwrap();
                if answers.is_empty() {
                    Answer::Tokens
                } else {
                    answers.remove(0)
                }
            };
            if answer == Answer::Consent {
                return ResponseTemplate::new(400)
                    .insert_header("content-type", "application/json; charset=utf-8")
                    .set_body_string(consent_answer());
            }
            let form: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            let mut serial = serial.lock().unwrap();
            *serial += 1;
            let who = &PEOPLE[person.load(Ordering::SeqCst)];
            let claims = json!({
                "ver": "2.0",
                "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
                "aud": form["client_id"],
                "exp": 4_000_000_000_u64,
                "iat": 1_765_000_000_u64,
                "oid": who.object,
                "tid": TENANT,
                "preferred_username": who.address,
                "name": who.name,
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

/// The X server a test types on.
struct Display {
    server: Child,
    name: String,
}

impl Display {
    /// `Xvfb`, else `KWin`'s virtual output with `Xwayland`; `None` when neither runs here.
    fn start(folder: &Path, bus: &str) -> Option<Self> {
        Self::xvfb().or_else(|| Self::kwin(folder, bus))
    }

    fn xvfb() -> Option<Self> {
        let mut server = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                "1280x800x24",
                "-nolisten",
                "tcp",
                // Without it Xvfb resets whenever its last client leaves, and a connection being
                // made at that moment fails.
                "-noreset",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let number = line.trim();
        assert!(!number.is_empty(), "Xvfb printed no display");
        Some(Self {
            server,
            name: format!(":{number}"),
        })
    }

    /// A rootful `Xwayland` in `KWin`'s virtual output. Not `KWin`'s own rootless `Xwayland`: that one
    /// hands XTEST to the compositor through libei, which a test cannot authorise.
    fn kwin(folder: &Path, bus: &str) -> Option<Self> {
        let session = folder.join("session.sh");
        let said = folder.join("display");
        std::fs::write(
            &session,
            "#!/bin/sh\nXwayland -geometry 1280x800 -nolisten tcp -displayfd 3 3> \"$1.part\" &\n\
             while [ ! -s \"$1.part\" ]; do sleep 0.05; done\nmv \"$1.part\" \"$1\"\nwait\n",
        )
        .unwrap();
        std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o700)).unwrap();
        let server = Command::new("kwin_wayland")
            .args(["--virtual", "--no-lockscreen"])
            .args(["--width", "1280", "--height", "800"])
            .args(["--socket", "my-mail-accounts-test"])
            .arg("--exit-with-session")
            .arg(format!("{} {}", session.display(), said.display()))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", folder.join("run"))
            .env("HOME", folder.join("home"))
            .env("XDG_CONFIG_HOME", folder.join("config"))
            .env("XDG_DATA_HOME", folder.join("data"))
            .env("XDG_CACHE_HOME", folder.join("cache"))
            .env("DBUS_SESSION_BUS_ADDRESS", bus)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let deadline = Instant::now() + PATIENCE;
        let number = loop {
            if let Ok(text) = std::fs::read_to_string(&said) {
                break text.trim().to_owned();
            }
            assert!(Instant::now() < deadline, "Xwayland did not start in KWin");
            std::thread::sleep(Duration::from_millis(50));
        };
        Some(Self {
            server,
            name: format!(":{number}"),
        })
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// The private desk: a bus with a keyring and the portal on it, the fake platform, an X server
/// and the folders, all removed with it.
struct Desk {
    runtime: tokio::runtime::Runtime,
    folder: PathBuf,
    bus: Child,
    keyring: Option<Child>,
    address: String,
    platform: MockServer,
    visits: Arc<Mutex<Vec<Visit>>>,
    opened: Arc<Mutex<Vec<(String, String)>>>,
    /// What the platform answers next (then tokens).
    answers: Arc<Mutex<Vec<Answer>>>,
    /// Which of [`PEOPLE`] the platform signs in next.
    person: Arc<AtomicUsize>,
    _portal: zbus::Connection,
    display: Option<Display>,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Desk {
    /// A desk, or `None` (the test is skipped) when there is no X server to be had outside CI.
    fn new(name: &str) -> Option<Self> {
        let turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("app-accounts-{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        for sub in ["bus", "home", "data", "config", "cache", "run"] {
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
        let Some(display) = Display::start(&folder, &address) else {
            let _ = bus.kill();
            let _ = bus.wait();
            assert!(
                std::env::var_os("CI").is_none(),
                "CI must have an X server for this test (Xvfb)"
            );
            eprintln!("skipped: neither Xvfb nor kwin_wayland with Xwayland is installed");
            return None;
        };
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let person = Arc::new(AtomicUsize::new(0));
        let answers = Arc::new(Mutex::new(Vec::new()));
        let platform = runtime.block_on(platform(Arc::clone(&person), Arc::clone(&answers)));
        let visits = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let portal = runtime
            .block_on(
                zbus::connection::Builder::address(address.as_str())
                    .name("org.freedesktop.portal.Desktop")
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeOpenUri {
                            visits: Arc::clone(&visits),
                            opened: Arc::clone(&opened),
                        },
                    )
                    .build(),
            )
            .expect("the fake portal is on the bus");
        let mut desk = Self {
            runtime,
            folder,
            bus,
            keyring: None,
            address,
            platform,
            visits,
            opened,
            answers,
            person,
            _portal: portal,
            display: Some(display),
            _turn: turn,
        };
        desk.start_keyring();
        Some(desk)
    }

    fn start_keyring(&mut self) {
        let mut keyring = Command::new("gnome-keyring-daemon")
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
            stdin.write_all(KEYRING_PASSWORD.as_bytes()).unwrap();
        }
        self.keyring = Some(keyring);
        let connection = self.connection();
        self.runtime.block_on(async move {
            let dbus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
            let name = zbus::names::BusName::try_from("org.freedesktop.secrets").unwrap();
            let deadline = Instant::now() + Duration::from_secs(15);
            while !dbus.name_has_owner(name.clone()).await.unwrap() {
                assert!(Instant::now() < deadline, "the keyring did not start");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        // The login collection exists once something was asked of the service.
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.try_token(0).is_err() {
            assert!(
                Instant::now() < deadline,
                "the keyring did not open its collection"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn connection(&self) -> zbus::Connection {
        let address = self.address.clone();
        self.runtime.block_on(async move {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .unwrap()
        })
    }

    /// The refresh token the keyring holds for `person`, if any.
    fn token(&self, person: usize) -> Option<String> {
        self.try_token(person).unwrap()
    }

    fn try_token(
        &self,
        person: usize,
    ) -> Result<Option<String>, my_mail_auth::CredentialStoreError> {
        let connection = self.connection();
        self.runtime.block_on(async move {
            let store = CredentialStore::on_connection(connection).await?;
            Ok(store
                .load(&key(person))
                .await?
                .map(|token| token.expose_secret().to_owned()))
        })
    }

    /// Locks the keyring, as the desktop does after a while or on the user's request.
    fn lock_keyring(&self) {
        let connection = self.connection();
        self.runtime.block_on(async move {
            let login = ObjectPath::try_from(LOGIN).unwrap();
            let reply = connection
                .call_method(
                    Some("org.freedesktop.secrets"),
                    "/org/freedesktop/secrets",
                    Some("org.freedesktop.Secret.Service"),
                    "Lock",
                    &(vec![login],),
                )
                .await
                .unwrap();
            let (locked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
                reply.body().deserialize().unwrap();
            assert_eq!(locked.len(), 1, "the login collection was locked");
            assert_eq!(prompt.as_str(), "/", "gnome-keyring locks without a prompt");
        });
    }

    /// Unlocks the keyring with its password, as the user does in the desktop's prompt. The
    /// prompt itself is not on this bus (nothing autostarts), so this uses gnome-keyring's own
    /// interface for it, through a plain session.
    fn unlock_keyring(&self) {
        let connection = self.connection();
        self.runtime.block_on(async move {
            let reply = connection
                .call_method(
                    Some("org.freedesktop.secrets"),
                    "/org/freedesktop/secrets",
                    Some("org.freedesktop.Secret.Service"),
                    "OpenSession",
                    &("plain", Variant::from("")),
                )
                .await
                .unwrap();
            let (_, session): (OwnedVariant, OwnedObjectPath) = reply.body().deserialize().unwrap();
            let login = ObjectPath::try_from(LOGIN).unwrap();
            let secret = (
                session,
                Vec::<u8>::new(),
                KEYRING_PASSWORD.as_bytes().to_vec(),
                "text/plain",
            );
            connection
                .call_method(
                    Some("org.freedesktop.secrets"),
                    "/org/freedesktop/secrets",
                    Some("org.gnome.keyring.InternalUnsupportedGuiltRiddenInterface"),
                    "UnlockWithMasterPassword",
                    &(login, secret),
                )
                .await
                .unwrap();
        });
    }

    /// The accounts in the database, in the app's order: `(address, removal pending)`.
    fn rows(&self) -> Vec<(String, bool)> {
        let mail = self.folder.join("data").join("my-mail");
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

    /// Waits until `check` holds.
    fn wait_until(&self, what: &str, check: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !check(self) {
            assert!(Instant::now() < deadline, "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn opened(&self) -> Vec<(String, String)> {
        self.opened.lock().unwrap().clone()
    }

    /// Starts the application on this desk.
    fn app(&self) -> App {
        let display = self.display.as_ref().unwrap();
        let mut command = Command::new(BINARY);
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("LANG", "C.UTF-8")
            .env("HOME", self.folder.join("home"))
            .env("XDG_DATA_HOME", self.folder.join("data"))
            .env("XDG_CONFIG_HOME", self.folder.join("config"))
            .env("XDG_CACHE_HOME", self.folder.join("cache"))
            .env("XDG_RUNTIME_DIR", self.folder.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("DISPLAY", &display.name)
            .env("QT_QPA_PLATFORM", "xcb")
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .env("MY_MAIL_DEBUG", "1")
            .env(my_mail::TEST_PLATFORM_VAR, self.platform.uri());
        let mut child = command
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the application starts");
        let stderr = child.stderr.take().unwrap();
        let log = self.folder.join("app.log");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut file = File::options().create(true).append(true).open(log).unwrap();
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let _ = writeln!(file, "{line}");
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut app = App {
            child,
            lines,
            seen: Vec::new(),
            keys: None,
            display: display.name.clone(),
            expected_warnings: Vec::new(),
        };
        app.expect("window created");
        app.keys = Some(Keys::connect(&app.display, app.child.id()));
        app
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.display = None;
        for child in [self.keyring.as_mut(), Some(&mut self.bus)]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The keyboard: XTEST on the app's window.
struct Keys {
    connection: RustConnection,
    window: xproto::Window,
}

mod keysym {
    pub(crate) const RETURN: u32 = 0xff0d;
    pub(crate) const TAB: u32 = 0xff09;
    pub(crate) const ESCAPE: u32 = 0xff1b;
    pub(crate) const DELETE: u32 = 0xffff;
    pub(crate) const UP: u32 = 0xff52;
    pub(crate) const CONTROL: u32 = 0xffe3;
    pub(crate) const ALT: u32 = 0xffe9;
    pub(crate) const Z: u32 = 0x007a;
}

impl Keys {
    /// Connects to `display` (both servers here accept their own user without a cookie).
    fn connect(display: &str, pid: u32) -> Self {
        let (connection, screen) = RustConnection::connect(Some(display)).unwrap();
        let root = connection.setup().roots[screen].root;
        let pid_atom = connection
            .intern_atom(false, b"_NET_WM_PID")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let deadline = Instant::now() + PATIENCE;
        let window = loop {
            if let Some(window) = find_window(&connection, root, pid_atom, pid) {
                break window;
            }
            assert!(Instant::now() < deadline, "the app's window was not mapped");
            std::thread::sleep(Duration::from_millis(50));
        };
        Self { connection, window }
    }

    /// The key that gives `keysym` without Shift (its first column), as `XKeysymToKeycode` picks
    /// it. The mapping is read each time: the server's keymap changes after start-up (Xwayland
    /// takes the compositor's), and another key may carry the same symbol on a shifted level.
    fn keycode(&self, keysym: u32) -> u8 {
        let setup = self.connection.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let mapping = self
            .connection
            .get_keyboard_mapping(min, max - min + 1)
            .unwrap()
            .reply()
            .unwrap();
        let per = usize::from(mapping.keysyms_per_keycode);
        let index = mapping
            .keysyms
            .iter()
            .enumerate()
            .find(|(index, found)| index % per == 0 && **found == keysym)
            .map_or_else(
                || panic!("the X server has no unshifted key for {keysym:#x}"),
                |(index, _)| index,
            );
        min + u8::try_from(index / per).unwrap()
    }

    /// Presses `keys` together (modifiers first) and releases them in reverse.
    fn chord(&self, keys: &[u32]) {
        self.connection
            .set_input_focus(xproto::InputFocus::PARENT, self.window, x11rb::CURRENT_TIME)
            .unwrap();
        for key in keys {
            self.fake(xproto::KEY_PRESS_EVENT, *key);
        }
        for key in keys.iter().rev() {
            self.fake(xproto::KEY_RELEASE_EVENT, *key);
        }
        self.connection.get_input_focus().unwrap().reply().unwrap();
        // Qt handles one key before the next comes, as with a person typing.
        std::thread::sleep(Duration::from_millis(150));
    }

    fn fake(&self, kind: u8, keysym: u32) {
        self.connection
            .xtest_fake_input(
                kind,
                self.keycode(keysym),
                x11rb::CURRENT_TIME,
                x11rb::NONE,
                0,
                0,
                0,
            )
            .unwrap();
    }
}

/// The mapped window of the process `pid`, searched below `window`: on a bare X server it is a
/// child of the root, under a window manager it is inside the manager's frame.
fn find_window(
    connection: &RustConnection,
    window: xproto::Window,
    pid_atom: xproto::Atom,
    pid: u32,
) -> Option<xproto::Window> {
    let tree = connection.query_tree(window).ok()?.reply().ok()?;
    tree.children.into_iter().find_map(|child| {
        let owner = connection
            .get_property(false, child, pid_atom, xproto::AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()));
        let viewable = connection
            .get_window_attributes(child)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|attributes| attributes.map_state == xproto::MapState::VIEWABLE);
        if owner == Some(pid) && viewable {
            Some(child)
        } else if viewable {
            find_window(connection, child, pid_atom, pid)
        } else {
            None
        }
    })
}

/// The running application and its log.
struct App {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
    keys: Option<Keys>,
    display: String,
    /// Warnings this test causes on purpose (a removal the keyring refused).
    expected_warnings: Vec<&'static str>,
}

impl App {
    /// Waits for the next log line that contains every one of `needles`, after the lines already
    /// matched.
    fn expect_all(&mut self, needles: &[&str]) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.seen.push(line.clone());
                    if needles.iter().all(|needle| line.contains(needle)) {
                        return line;
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => panic!(
                    "the app never logged {needles:?}; its log:\n{}",
                    self.seen.join("\n")
                ),
            }
        }
    }

    fn expect(&mut self, needle: &str) -> String {
        self.expect_all(&[needle])
    }

    /// Waits until each of `needles` was logged, in any order, after the lines already matched:
    /// for lines that different bridge objects write about the same event.
    fn expect_each(&mut self, needles: &[&str]) {
        let mut missing: Vec<&str> = needles.to_vec();
        let deadline = Instant::now() + PATIENCE;
        while !missing.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    missing.retain(|needle| !line.contains(needle));
                    self.seen.push(line);
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => panic!(
                    "the app never logged {missing:?}; its log:\n{}",
                    self.seen.join("\n")
                ),
            }
        }
    }

    /// Types `text` (lower-case letters, digits, `-` and `.`: their keysyms are their ASCII
    /// codes).
    fn type_text(&self, text: &str) {
        for character in text.chars() {
            assert!(
                character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || matches!(character, '-' | '.'),
                "no key for {character:?}"
            );
            self.press(&[u32::from(character)]);
        }
    }

    /// Waits until the keyboard focus is on the item named `item` (the window reports each move,
    /// `Session.focusMoved`).
    fn focus(&mut self, item: &str) {
        self.expect(&format!("focus moved item={item} "));
    }

    fn press(&self, keys: &[u32]) {
        self.keys.as_ref().unwrap().chord(keys);
    }

    /// Lines logged so far without being waited for.
    fn drain(&mut self) -> Vec<String> {
        let mut new = Vec::new();
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line.clone());
            new.push(line);
        }
        new
    }

    /// Ends the app the way the session does, and checks it closed cleanly.
    fn quit(mut self) {
        self.keys = None;
        let status = Command::new("kill")
            .args(["-s", "TERM", &self.child.id().to_string()])
            .status()
            .expect("kill runs");
        assert!(status.success(), "kill -s TERM failed");
        self.expect("closed cleanly");
        let status = self.child.wait().unwrap();
        assert!(status.success(), "the app ended with {status}");
        self.assert_no_problems();
        self.assert_log_keeps_secrets();
    }

    /// Nothing secret or personal reached the log: no token, no authorisation code, no ID token
    /// (a JWT's header starts `eyJ`), no person's name or address (`MY_MAIL_DEBUG` is on: debug
    /// lines included).
    fn assert_log_keeps_secrets(&mut self) {
        self.drain();
        let mut never = vec![
            "FAKE-REFRESH-TOKEN",
            "FAKE-ACCESS-TOKEN",
            "fake-code",
            "eyJ",
        ];
        for person in &PEOPLE {
            never.extend([person.name, person.address]);
        }
        let leaks: Vec<(&str, &String)> = self
            .seen
            .iter()
            .flat_map(|line| {
                never
                    .iter()
                    .filter(|secret| line.contains(*secret))
                    .map(move |secret| (*secret, line))
            })
            .collect();
        assert!(leaks.is_empty(), "the log leaks: {leaks:#?}");
    }

    /// No warning or error was logged, by the app or by Qt, but the test platform's own.
    fn assert_no_problems(&mut self) {
        self.drain();
        let problems: Vec<&String> = self
            .seen
            .iter()
            .filter(|line| {
                (line.contains(" WARN ") || line.contains("ERROR") || line.contains("qml:"))
                    && !line.contains("signing in against a test identity platform")
                    && !self
                        .expected_warnings
                        .iter()
                        .any(|expected| line.contains(expected))
            })
            .collect();
        assert!(problems.is_empty(), "problems in the log: {problems:#?}");
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The state line the bridge logs when the sign-in card shows `state`.
fn shown(state: &str) -> String {
    format!("sign-in shown state=\"{state}\"")
}

/// Signs in the first account from first start, with Return on "Add a Microsoft account".
fn first_sign_in(desk: &Desk, app: &mut App) {
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    // The core lists the account (the model and the window's screen follow the same list), then
    // says the sign-in is done.
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    // Settings → Accounts, with the new account the current row.
    app.focus("accountList");
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
}

#[test]
fn signing_in_from_first_start_and_adding_the_same_account_again() {
    let Some(desk) = Desk::new("sign-in") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    assert_eq!(desk.token(0).as_deref(), Some("FAKE-REFRESH-TOKEN-1"));
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    let opened = desk.opened();
    assert_eq!(opened.len(), 1);
    let (window, page) = &opened[0];
    let id = window
        .strip_prefix("x11:")
        .unwrap_or_else(|| panic!("the browser's parent is the app's X11 window, not {window:?}"));
    assert_ne!(u32::from_str_radix(id, 16).unwrap(), 0);
    assert!(page.starts_with(&desk.platform.uri()), "{page}");

    // Settings → Accounts is open with the new account current: Tab passes its More button to
    // Add an account, and the same person signs in again.
    app.press(&[keysym::TAB]);
    app.press(&[keysym::TAB]);
    app.focus("addAccount");
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("already-here"));
    app.focus("primaryAction");
    app.press(&[keysym::RETURN]);
    app.expect("sign-in finished with_account=true");
    assert_eq!(desk.opened().len(), 2);
    assert_eq!(desk.rows().len(), 1, "nothing was added");
    assert_eq!(
        desk.token(0).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2"),
        "the same person's new sign-in renews the stored one"
    );
    app.quit();
}

#[test]
fn cancelling_a_sign_in_closes_the_listener() {
    let Some(desk) = Desk::new("cancel") else {
        return;
    };
    desk.visits.lock().unwrap().push(Visit::Stay);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    // Cancel takes the focus while the page opens.
    app.expect_each(&[
        "sign-in shown state=\"waiting\" link_ready=true",
        "focus moved item=secondaryAction ",
    ]);
    desk.wait_until("the browser is asked", |desk| !desk.opened().is_empty());
    let page = Url::parse(&desk.opened()[0].1).unwrap();
    let redirect: Url = page
        .query_pairs()
        .find(|(name, _)| name == "redirect_uri")
        .map(|(_, value)| value.parse().unwrap())
        .unwrap();
    let listener = format!(
        "{}:{}",
        redirect.host_str().unwrap(),
        redirect.port().unwrap()
    );
    assert!(TcpStream::connect(&listener).is_ok(), "the app listens");
    app.press(&[keysym::RETURN]);
    app.expect(&shown("first-start"));
    desk.wait_until("the listener is closed", |_| {
        TcpStream::connect(&listener).is_err()
    });
    assert_eq!(desk.rows(), []);
    assert!(desk.token(0).is_none());
    app.quit();
}

#[test]
fn a_locked_keyring_waits_for_continue() {
    let Some(desk) = Desk::new("locked") else {
        return;
    };
    desk.lock_keyring();
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    app.expect(&shown("keyring-locked"));
    assert!(
        desk.rows().is_empty(),
        "nothing is kept before the keyring has it"
    );
    // The user unlocks the keyring in the desktop's prompt, then Continue (focused).
    app.focus("primaryAction");
    desk.unlock_keyring();
    app.press(&[keysym::RETURN]);
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    app.quit();
}

#[test]
fn removing_an_account_undo_and_after_the_toast() {
    let Some(desk) = Desk::new("remove") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    // Delete on the current row: hidden at once, Undo offered, nothing deleted yet.
    let mark = app.seen.len();
    app.press(&[keysym::DELETE]);
    app.expect("accounts shown count=0");
    app.expect_all(&["toast shown", "undoable=true"]);
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), true)]);
    assert!(desk.token(0).is_some());
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("toast gone");
    app.expect("accounts shown count=1");
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    // The sign-in is still there: the one of before, or the one Microsoft gave for it when the
    // account's sync, which Undo starts again, asked for an access token.
    let token = desk.token(0);
    assert!(
        matches!(
            token.as_deref(),
            Some("FAKE-REFRESH-TOKEN-1" | "FAKE-REFRESH-TOKEN-2")
        ),
        "{token:?}"
    );
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("screen shown screen=\"first-start\"")),
        "first start does not show while the removal can be undone"
    );
    // Esc closes Settings, Ctrl+, opens it again on its sections; Tab reaches the list.
    app.press(&[keysym::ESCAPE]);
    // Settings has closed when the window's content has the focus again (what had it before is
    // on the first-start page, which is not shown).
    app.expect_all(&["focus moved", "kind=QQuickContentItem"]);
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::TAB]);
    app.focus("accountList");
    app.press(&[keysym::DELETE]);
    app.expect("accounts shown count=0");
    app.expect_all(&["toast shown", "undoable=true"]);
    // The toast's time runs out: the account is deleted and first start shows.
    app.expect("toast gone");
    app.expect("screen shown screen=\"first-start\"");
    desk.wait_until("the keyring entry is deleted", |desk| {
        matches!(desk.try_token(0), Ok(None))
    });
    desk.wait_until("the row is deleted", |desk| desk.rows().is_empty());
    app.quit();
}

#[test]
fn the_list_and_its_order_survive_a_restart() {
    let Some(desk) = Desk::new("restart") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    // A second person, from Settings → Accounts.
    desk.person.store(1, Ordering::SeqCst);
    app.press(&[keysym::TAB]);
    app.press(&[keysym::TAB]);
    app.focus("addAccount");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["accounts shown count=2"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the second account is saved", |desk| {
        desk.token(1).is_some()
    });
    // The new account is the current row; Alt+Up moves it first.
    app.focus("accountList");
    app.press(&[keysym::ALT, keysym::UP]);
    let order = [
        (PEOPLE[1].address.to_owned(), false),
        (PEOPLE[0].address.to_owned(), false),
    ];
    desk.wait_until("the move is saved", |desk| desk.rows() == order);
    app.quit();

    let mut app = desk.app();
    app.expect_each(&["screen shown screen=\"accounts\"", "accounts shown count=2"]);
    assert_eq!(desk.rows(), order);
    assert!(desk.token(0).is_some() && desk.token(1).is_some());
    app.quit();
}

/// The row's menu (Return on the current row) and its first item, Sign in again.
fn sign_in_again_from_the_menu(app: &mut App) {
    app.press(&[keysym::RETURN]);
    app.focus("menuSignInAgain");
    app.press(&[keysym::RETURN]);
}

#[test]
fn signing_in_again_and_a_wrong_account_then_try_again() {
    let Some(desk) = Desk::new("again") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    assert_eq!(desk.token(0).as_deref(), Some("FAKE-REFRESH-TOKEN-1"));

    // Sign in again: the same person, the stored sign-in is renewed.
    sign_in_again_from_the_menu(&mut app);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the sign-in is renewed", |desk| {
        desk.token(0).as_deref() == Some("FAKE-REFRESH-TOKEN-2")
    });
    app.focus("accountList");

    // Again, but someone else signs in on Microsoft's page: state 11, nothing changes.
    desk.person.store(1, Ordering::SeqCst);
    sign_in_again_from_the_menu(&mut app);
    app.expect(&shown("wrong-account"));
    app.focus("primaryAction");
    assert!(desk.token(1).is_none(), "the other person is not added");
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    assert_eq!(
        desk.token(0).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2"),
        "the account's own sign-in is kept"
    );

    // Try again signs the same account in again (not an add).
    desk.person.store(0, Ordering::SeqCst);
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the sign-in is renewed again", |desk| {
        desk.token(0).as_deref() == Some("FAKE-REFRESH-TOKEN-4")
    });
    assert_eq!(desk.rows().len(), 1);
    assert_eq!(desk.opened().len(), 4);
    app.quit();
}

#[test]
fn an_organisation_that_needs_consent_signs_in_with_its_own_registration() {
    const THEIR_CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let Some(desk) = Desk::new("consent") else {
        return;
    };
    desk.answers.lock().unwrap().push(Answer::Consent);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    app.expect(&shown("needs-consent"));
    app.focus("copyMessage");
    assert!(desk.rows().is_empty(), "nothing was added");
    // Try again, then the two fields of "Your IT team registered its own app?".
    app.press(&[keysym::TAB]);
    app.focus("consentTryAgain");
    app.press(&[keysym::TAB]);
    app.focus("fieldInput");
    app.type_text(THEIR_CLIENT);
    app.press(&[keysym::TAB]);
    app.focus("fieldInput");
    app.type_text("example.org");
    // Enter in a field signs in with these.
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    let opened = desk.opened();
    assert_eq!(opened.len(), 2);
    let page = Url::parse(&opened[1].1).unwrap();
    assert!(
        page.path()
            .starts_with("/example.org/oauth2/v2.0/authorize"),
        "the organisation's tenant: {page}"
    );
    assert!(
        page.query_pairs()
            .any(|(name, value)| name == "client_id" && value == THEIR_CLIENT),
        "the organisation's own app: {page}"
    );
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    app.quit();
}

#[test]
fn a_browser_that_cannot_open_offers_the_link_for_another_one() {
    let Some(desk) = Desk::new("no-browser") else {
        return;
    };
    desk.visits.lock().unwrap().push(Visit::Fail);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    // State 2: the link is there to copy, "Try the browser again" has the focus.
    app.expect_all(&[&shown("browser-failed"), "link_ready=true"]);
    app.focus("primaryAction");
    // The user pastes the link into another browser and signs in there.
    let page = desk.opened()[0].1.clone();
    desk.runtime.block_on(follow(&page));
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    app.quit();
}

#[test]
fn a_removal_the_keyring_refuses_shows_an_error_and_finishes_at_the_next_start() {
    let Some(desk) = Desk::new("refused") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.expected_warnings
        .push("an account's removal could not be finished");
    desk.lock_keyring();
    app.press(&[keysym::DELETE]);
    app.expect_all(&["toast shown", "error=false", "undoable=true"]);
    // The toast's time runs out; deleting the keyring entry fails, and an error toast says so.
    app.expect("toast gone");
    app.expect_each(&[
        "screen shown screen=\"first-start\"",
        "toast shown serial=2 error=true undoable=false",
    ]);
    assert_eq!(
        desk.rows(),
        [(PEOPLE[0].address.to_owned(), true)],
        "the row waits for the next start"
    );
    desk.unlock_keyring();
    assert!(
        desk.token(0).is_some(),
        "the sign-in is still in the keyring"
    );
    app.quit();

    // The next start finishes it.
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    desk.wait_until("the row is deleted", |desk| desk.rows().is_empty());
    desk.wait_until("the keyring entry is deleted", |desk| {
        matches!(desk.try_token(0), Ok(None))
    });
    app.quit();
}

#[test]
fn adding_while_the_last_removal_waits_keeps_the_accounts_until_the_sign_in_ends() {
    let Some(desk) = Desk::new("add-while-removing") else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    desk.visits.lock().unwrap().push(Visit::Stay);
    app.press(&[keysym::DELETE]);
    // No row is left: the focus is on Add an account, which starts a sign-in over Settings.
    app.expect_each(&[
        "toast shown serial=1 error=false undoable=true",
        "focus moved item=addAccount ",
    ]);
    let mark = app.seen.len();
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=true"]);
    // The removal's toast runs out while the sign-in waits for the browser.
    app.expect("toast gone");
    desk.wait_until("the removal is finished", |desk| desk.rows().is_empty());
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("screen shown screen=\"first-start\"")),
        "the sign-in's dialog is not left over first start"
    );
    // Esc closes the dialog and cancels the sign-in: now first start shows.
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[
        "sign-in finished with_account=false",
        "screen shown screen=\"first-start\"",
    ]);
    app.quit();
}
