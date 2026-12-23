//! The desk the end-to-end tests work at: the built application, typed on with the keyboard only,
//! with every real part but Microsoft and the browser. Each test gets its own:
//!
//! - an X server of its own (`Xvfb`, or a rootful `Xwayland` in `kwin_wayland --virtual` where
//!   there is no `Xvfb`), never the user's display; the keys go in through XTEST;
//! - a private session bus (its own `dbus-daemon`, nothing autostarts on it) with
//!   `gnome-keyring-daemon` on it, its files in the test's folder;
//! - fake portals on that bus: `FileChooser`, where a test has said where files go; `OpenURI`, which
//!   notes the files it is given and plays the browser (it follows the sign-in page's
//!   redirect back to the app's loopback listener, leaves the page open, or fails to open it), and
//!   `NetworkMonitor`, which says whether there is a network;
//! - a fake identity platform (`wiremock`, fake values only) that signs in the person a test
//!   names, or answers with one of Microsoft's recorded errors, and on the same server a fake
//!   Microsoft Graph with a mailbox (the sync engine's, `crates/sync/tests/common/fake.rs`);
//! - `XDG_DATA_HOME`, `HOME` and the rest in the test's folder.
//!
//! The app's debug log says what it shows (`sign-in shown state=…`, `accounts shown count=…`,
//! `screen shown …`, `list shown …`, `toast shown …`, `focus moved …`); the keyring and the
//! database are read directly. Every app's log is checked at the end for what it must never
//! contain: tokens, the authorisation code, ID tokens, and the people's names and addresses, the
//! subjects and the folders' names.
//!
//! The folder is new for every desk (`mm-<process>-<number>` in Cargo's directory for tests), so
//! runs side by side never meet; it is removed with the desk unless the test failed. Whatever a
//! desk starts ends with it, also when the test process is killed ([`guarded`]).
//!
//! Needs `dbus-daemon`, `gnome-keyring`, `setpriv` (util-linux) and an X server (`Xvfb`, or `KWin`
//! with `Xwayland`). Without one of the X servers the tests are skipped, except in CI (`CI` set),
//! where they fail.

// A desk that cannot be set up fails its test.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#![allow(dead_code, reason = "each test file uses a different part")]

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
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
use zbus::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedVariant, Variant};

#[path = "../../../crates/sync/tests/common/fake.rs"]
pub(crate) mod fake;
pub(crate) mod pointer;
mod wayland;

pub(crate) const BINARY: &str = env!("CARGO_BIN_EXE_my-mail");
/// Generous: a cold start of a debug build on a busy CI machine.
pub(crate) const PATIENCE: Duration = Duration::from_secs(40);
pub(crate) const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
pub(crate) const KEYRING_PASSWORD: &str = "test-keyring-password";
pub(crate) const LOGIN: &str = "/org/freedesktop/secrets/collection/login";

/// The people the fake platform signs in, by [`Desk::person`].
pub(crate) struct Person {
    pub(crate) object: &'static str,
    pub(crate) address: &'static str,
    pub(crate) name: &'static str,
}

pub(crate) const PEOPLE: [Person; 2] = [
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

pub(crate) fn key(person: usize) -> IdentityKey {
    IdentityKey {
        tenant_id: TENANT.parse().unwrap(),
        object_id: PEOPLE[person].object.parse().unwrap(),
    }
}

pub(crate) const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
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
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A command for `program` that ends when the test that started it does, however that ends, and
/// leaves no core dump behind.
pub(crate) fn guarded(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new("setpriv");
    command
        .args(["--pdeathsig", "KILL", "--", "sh", "-c"])
        .args(["ulimit -c 0; exec \"$0\" \"$@\""])
        .arg(program);
    command
}

/// Ends a program the way the session does, and by force when it does not listen.
pub(crate) fn stop(child: &mut Child) {
    let id = child.id().to_string();
    let _ = Command::new("kill").args(["-s", "TERM", &id]).status();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// A folder for one desk. Those of test processes that were killed go first.
pub(crate) fn new_folder() -> PathBuf {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|name| name.strip_prefix("mm-")?.split('-').next());
        if owner.is_some_and(|owner| !Path::new("/proc").join(owner).exists()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    // Short: the bus's and the compositor's sockets are in it, and a socket's path has 107 bytes.
    root.join(format!("mm-{}-{number}", std::process::id()))
}

/// What the fake browser does with a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visit {
    /// The user signs in: the browser follows the redirect back to the app.
    Follow,
    /// The page stays open and nobody signs in.
    Stay,
    /// The browser cannot be opened (the portal answers with an error).
    Fail,
}

/// What the fake platform's token endpoint answers next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Tokens for the person [`Desk::person`] names.
    Tokens,
    /// AADSTS65001: an administrator has to approve the app (Microsoft's recorded answer).
    Consent,
}

/// Microsoft's recorded answer for AADSTS65001.
pub(crate) fn consent_answer() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/auth/tests/fixtures/error-65001.json"),
    )
    .expect("the recorded AADSTS65001 answer")
}

/// The fake `OpenURI` portal.
pub(crate) struct FakeOpenUri {
    visits: Arc<Mutex<Vec<Visit>>>,
    opened: Arc<Mutex<Vec<(String, String)>>>,
    files: Arc<Mutex<Vec<Vec<u8>>>>,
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

    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "OpenFile")]
    fn open_file(
        &self,
        parent_window: String,
        fd: OwnedFd,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        assert_window(&parent_window);
        let mut bytes = Vec::new();
        File::from(std::os::fd::OwnedFd::from(fd))
            .read_to_end(&mut bytes)
            .unwrap();
        self.files.lock().unwrap().push(bytes);
        respond(&options, &header, connection, 0, HashMap::new())
    }
}

/// What a portal takes for the window that asks: none, or one of X11 or Wayland.
fn assert_window(handle: &str) {
    let known = handle.is_empty() || handle.starts_with("x11:") || handle.starts_with("wayland:");
    assert!(known, "no window of a portal: {handle:?}");
}

/// Answers a portal request, with `response` and `results`; its path.
fn respond(
    options: &HashMap<String, OwnedVariant>,
    header: &zbus::message::Header<'_>,
    connection: &zbus::Connection,
    response: u32,
    results: HashMap<&'static str, Variant<'static>>,
) -> OwnedObjectPath {
    let sender = header.sender().unwrap().to_string();
    let token = String::try_from(options["handle_token"].clone()).unwrap();
    let path = format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        sender.trim_start_matches(':').replace('.', "_")
    );
    let (connection, answered) = (connection.clone(), path.clone());
    tokio::spawn(async move {
        let to = Some(sender.as_str());
        let interface = "org.freedesktop.portal.Request";
        connection
            .emit_signal(
                to,
                answered.as_str(),
                interface,
                "Response",
                &(response, results),
            )
            .await
            .unwrap();
    });
    OwnedObjectPath::try_from(path).unwrap()
}

/// The fake `FileChooser` portal: the user chooses what the test has put in `choices`, or nothing
/// when that is empty.
pub(crate) struct FakeChooser {
    choices: Arc<Mutex<Vec<PathBuf>>>,
}

impl FakeChooser {
    fn choose(
        &self,
        options: &HashMap<String, OwnedVariant>,
        header: &zbus::message::Header<'_>,
        connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        let mut choices = self.choices.lock().unwrap();
        let (response, results) = if choices.is_empty() {
            (1, HashMap::new())
        } else {
            let uri = Url::from_file_path(choices.remove(0)).unwrap().to_string();
            (0, HashMap::from([("uris", Variant::from(vec![uri]))]))
        };
        respond(options, header, connection, response, results)
    }
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
#[allow(clippy::needless_pass_by_value)]
impl FakeChooser {
    fn save_file(
        &self,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        assert_window(&parent_window);
        assert_ne!(title, "");
        assert!(options.contains_key("current_name"));
        self.choose(&options, &header, connection)
    }

    fn open_file(
        &self,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedVariant>,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> OwnedObjectPath {
        assert_window(&parent_window);
        assert_ne!(title, "");
        // A folder to save in, or files to attach.
        assert!(options.contains_key("directory") || options.contains_key("multiple"));
        self.choose(&options, &header, connection)
    }
}

/// The portal's words for "full network" and "local only".
pub(crate) const FULL_NETWORK: u32 = 4;
pub(crate) const LOCAL_ONLY: u32 = 1;

/// The fake `NetworkMonitor` portal.
pub(crate) struct FakeNetwork {
    connectivity: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.portal.NetworkMonitor")]
impl FakeNetwork {
    fn get_connectivity(&self) -> u32 {
        self.connectivity.load(Ordering::SeqCst)
    }

    fn get_available(&self) -> bool {
        self.connectivity.load(Ordering::SeqCst) == FULL_NETWORK
    }
}

/// The browser follows the sign-in page's redirect back to my-mail with a code.
pub(crate) async fn follow(authorize_url: &str) {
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
pub(crate) async fn platform(
    server: &MockServer,
    person: Arc<AtomicUsize>,
    answers: Arc<Mutex<Vec<Answer>>>,
) {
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
        .mount(server)
        .await;
}

/// The X server a test types on.
pub(crate) struct Display {
    server: Child,
    /// The X server's, or that of the compositor's socket.
    name: String,
    is_wayland: bool,
}

/// The compositor's socket in the desk's runtime folder.
const WAYLAND_SOCKET: &str = "my-mail-accounts-test";

impl Display {
    /// `Xvfb`, else `KWin`'s virtual output with `Xwayland`; `None` when neither runs here.
    /// With `MY_MAIL_DESK=wayland` there is no X server: the app is a client of `KWin` itself.
    pub(crate) fn start(folder: &Path, bus: &str) -> Option<Self> {
        if std::env::var_os("MY_MAIL_DESK").is_some_and(|desk| desk == "wayland") {
            return Some(Self::wayland(folder, bus));
        }
        Self::xvfb().or_else(|| Self::kwin(folder, bus))
    }

    pub(crate) fn xvfb() -> Option<Self> {
        let mut server = guarded("Xvfb")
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
        if number.is_empty() {
            // It is not installed, or it could not start.
            let _ = server.wait();
            return None;
        }
        Some(Self {
            server,
            name: format!(":{number}"),
            is_wayland: false,
        })
    }

    /// A rootful `Xwayland` in `KWin`'s virtual output. Not `KWin`'s own rootless `Xwayland`: that one
    /// hands XTEST to the compositor through libei, which a test cannot authorise.
    pub(crate) fn kwin(folder: &Path, bus: &str) -> Option<Self> {
        let session = folder.join("session.sh");
        let said = folder.join("display");
        std::fs::write(
            &session,
            "#!/bin/sh\nXwayland -geometry 1280x800 -nolisten tcp -displayfd 3 3> \"$1.part\" &\n\
             while [ ! -s \"$1.part\" ]; do sleep 0.05; done\nmv \"$1.part\" \"$1\"\nwait\n",
        )
        .unwrap();
        std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o700)).unwrap();
        let server = Self::compositor(folder, bus)
            .arg("--exit-with-session")
            .arg(format!("{} {}", session.display(), said.display()))
            .spawn()
            .ok()?;
        let mut server = server;
        let deadline = Instant::now() + PATIENCE;
        let number = loop {
            if let Ok(text) = std::fs::read_to_string(&said) {
                break text.trim().to_owned();
            }
            if !matches!(server.try_wait(), Ok(None)) {
                // It is not installed.
                return None;
            }
            assert!(Instant::now() < deadline, "Xwayland did not start in KWin");
            std::thread::sleep(Duration::from_millis(50));
        };
        Some(Self {
            server,
            name: format!(":{number}"),
            is_wayland: false,
        })
    }
}

impl Display {
    /// `KWin` with a virtual output, on the desk's bus and in its folders.
    fn compositor(folder: &Path, bus: &str) -> Command {
        let mut compositor = guarded("kwin_wayland");
        compositor
            .args(["--virtual", "--no-lockscreen"])
            .args(["--width", "1280", "--height", "800"])
            .args(["--socket", WAYLAND_SOCKET])
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("XDG_RUNTIME_DIR", folder.join("run"))
            .env("HOME", folder.join("home"))
            .env("XDG_CONFIG_HOME", folder.join("config"))
            .env("XDG_DATA_HOME", folder.join("data"))
            .env("XDG_CACHE_HOME", folder.join("cache"))
            .env("XDG_STATE_HOME", folder.join("state"))
            .env("DBUS_SESSION_BUS_ADDRESS", bus)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        compositor
    }

    /// `KWin` alone, which takes the test's keys ([`wayland::Keyboard`]).
    fn wayland(folder: &Path, bus: &str) -> Self {
        wayland::prepare(&folder.join("config"), &folder.join("data"));
        let mut server = Self::compositor(folder, bus)
            .env("XKB_DEFAULT_LAYOUT", "us")
            .env("KWIN_WAYLAND_NO_PERMISSION_CHECKS", "1")
            .spawn()
            .unwrap();
        let socket = folder.join("run").join(WAYLAND_SOCKET);
        let deadline = Instant::now() + PATIENCE;
        while !socket.exists() {
            assert!(
                matches!(server.try_wait(), Ok(None)) && Instant::now() < deadline,
                "KWin did not start"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        Self {
            server,
            name: WAYLAND_SOCKET.to_owned(),
            is_wayland: true,
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        stop(&mut self.server);
    }
}

/// The private desk: a bus with a keyring and the portal on it, the fake platform, an X server
/// and the folders, all removed with it.
pub(crate) struct Desk {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) folder: PathBuf,
    pub(crate) bus: Child,
    pub(crate) keyring: Option<Child>,
    pub(crate) address: String,
    /// Microsoft: the identity platform, and Graph with the mailbox.
    pub(crate) graph: fake::FakeGraph,
    pub(crate) connectivity: Arc<AtomicU32>,
    pub(crate) visits: Arc<Mutex<Vec<Visit>>>,
    pub(crate) opened: Arc<Mutex<Vec<(String, String)>>>,
    /// What was in the files the portal was given to open.
    pub(crate) files: Arc<Mutex<Vec<Vec<u8>>>>,
    /// What the user chooses in the file chooser, in order; nothing when it is empty.
    pub(crate) choices: Arc<Mutex<Vec<PathBuf>>>,
    /// What the platform answers next (then tokens).
    pub(crate) answers: Arc<Mutex<Vec<Answer>>>,
    /// Which of [`PEOPLE`] the platform signs in next.
    pub(crate) person: Arc<AtomicUsize>,
    pub(crate) portal: zbus::Connection,
    pub(crate) display: Option<Display>,
    /// The server for remote pictures ([`my_mail::TEST_PICTURES_VAR`]); without one none can be had.
    pub(crate) pictures: Option<String>,
    /// The app reports its controls on the desk's bus ([`pointer::Eyes`]).
    pub(crate) is_read_aloud: bool,
    _turn: std::sync::MutexGuard<'static, ()>,
}

/// The desk's own bus, and its address.
fn start_bus(folder: &Path) -> (Child, String) {
    let config = folder.join("bus.conf");
    std::fs::write(
        &config,
        BUS_CONFIG.replace("DIR", &folder.join("bus").display().to_string()),
    )
    .unwrap();
    let mut bus = guarded("dbus-daemon")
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
    (bus, address)
}

impl Desk {
    /// A desk, or `None` (the test is skipped) when there is no X server to be had outside CI.
    pub(crate) fn new() -> Option<Self> {
        let turn = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = new_folder();
        for sub in ["bus", "home", "data", "config", "cache", "run"] {
            std::fs::create_dir_all(folder.join(sub)).unwrap();
        }
        std::fs::set_permissions(folder.join("run"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let (mut bus, address) = start_bus(&folder);
        let Some(display) = Display::start(&folder, &address) else {
            stop(&mut bus);
            let _ = std::fs::remove_dir_all(&folder);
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
        let graph = runtime.block_on(async {
            let graph = fake::FakeGraph::start().await;
            platform(graph.server(), Arc::clone(&person), Arc::clone(&answers)).await;
            graph
        });
        {
            let mut mailbox = graph.mailbox();
            mailbox.page = 100;
            // Some mail, so that the list is there to take the keyboard.
            mailbox.fill("f-inbox", 3);
        }
        let connectivity = Arc::new(AtomicU32::new(FULL_NETWORK));
        let visits = Arc::new(Mutex::new(Vec::new()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let files = Arc::new(Mutex::new(Vec::new()));
        let choices = Arc::new(Mutex::new(Vec::new()));
        let portal = runtime
            .block_on(
                zbus::connection::Builder::address(address.as_str())
                    .name("org.freedesktop.portal.Desktop")
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeOpenUri {
                            visits: Arc::clone(&visits),
                            opened: Arc::clone(&opened),
                            files: Arc::clone(&files),
                        },
                    )
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeChooser {
                            choices: Arc::clone(&choices),
                        },
                    )
                    .serve_at(
                        "/org/freedesktop/portal/desktop",
                        FakeNetwork {
                            connectivity: Arc::clone(&connectivity),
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
            graph,
            connectivity,
            visits,
            opened,
            files,
            choices,
            answers,
            person,
            portal,
            display: Some(display),
            pictures: None,
            is_read_aloud: false,
            _turn: turn,
        };
        desk.start_keyring();
        Some(desk)
    }

    pub(crate) fn start_keyring(&mut self) {
        let mut keyring = guarded("gnome-keyring-daemon")
            .args(["--foreground", "--unlock", "--components=secrets"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.folder.join("home"))
            .env("XDG_DATA_HOME", self.folder.join("data"))
            .env("XDG_CONFIG_HOME", self.folder.join("config"))
            .env("XDG_CACHE_HOME", self.folder.join("cache"))
            .env("XDG_STATE_HOME", self.folder.join("state"))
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

    pub(crate) fn connection(&self) -> zbus::Connection {
        let address = self.address.clone();
        self.runtime.block_on(async move {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .unwrap()
        })
    }

    /// Keeps the app from writing to its database until what this gives is dropped, as a full disk does: it
    /// holds the lock of whoever writes (byte 120 of the file `-shm`, "WAL-mode File Format" of `SQLite`).
    #[allow(unsafe_code)]
    pub(crate) fn lock_the_store(&self) -> File {
        let mut folders = vec![self.folder.join("data"), self.folder.join("state")];
        let mut found = None;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.to_string_lossy().ends_with("-shm") {
                    found = Some(path);
                }
            }
        }
        let path = found.expect("the database is open");
        let file = File::options().read(true).write(true).open(path).unwrap();
        let lock = libc::flock {
            l_type: i16::try_from(libc::F_WRLCK).unwrap(),
            l_whence: i16::try_from(libc::SEEK_SET).unwrap(),
            l_start: 120,
            l_len: 1,
            l_pid: 0,
        };
        // SAFETY: the file is open and the lock outlives the call.
        let taken = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLKW, &raw const lock) };
        assert_eq!(taken, 0, "{}", std::io::Error::last_os_error());
        file
    }

    /// The refresh token the keyring holds for `person`, if any.
    pub(crate) fn token(&self, person: usize) -> Option<String> {
        self.try_token(person).unwrap()
    }

    pub(crate) fn try_token(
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
    pub(crate) fn lock_keyring(&self) {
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
    pub(crate) fn unlock_keyring(&self) {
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
    pub(crate) fn rows(&self) -> Vec<(String, bool)> {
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
    pub(crate) fn wait_until(&self, what: &str, check: impl Fn(&Self) -> bool) {
        self.wait_up_to(PATIENCE, what, check);
    }

    /// The same for what takes its time.
    pub(crate) fn wait_up_to(
        &self,
        patience: Duration,
        what: &str,
        mut check: impl FnMut(&Self) -> bool,
    ) {
        let deadline = Instant::now() + patience;
        while !check(self) {
            assert!(Instant::now() < deadline, "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The network is there, or gone, and the portal says so.
    pub(crate) fn network(&self, there: bool) {
        let connectivity = if there { FULL_NETWORK } else { LOCAL_ONLY };
        self.connectivity.store(connectivity, Ordering::SeqCst);
        self.runtime
            .block_on(self.portal.emit_signal(
                None::<&str>,
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.NetworkMonitor",
                "changed",
                &(),
            ))
            .expect("the portal speaks");
    }

    pub(crate) fn opened(&self) -> Vec<(String, String)> {
        self.opened.lock().unwrap().clone()
    }

    /// Starts the application on this desk.
    pub(crate) fn app(&self) -> App {
        self.app_with(&[])
    }

    /// Starts it with these arguments, as the desktop does to open a link.
    pub(crate) fn app_with(&self, arguments: &[&str]) -> App {
        let child = self
            .command()
            .args(arguments)
            .stderr(Stdio::piped())
            .spawn()
            .expect("the application starts");
        self.follow(child)
    }

    /// The application, to be started on this desk.
    pub(crate) fn command(&self) -> Command {
        let display = self.display.as_ref().unwrap();
        let mut command = guarded(BINARY);
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("LANG", "C.UTF-8")
            .env("HOME", self.folder.join("home"))
            .env("XDG_DATA_HOME", self.folder.join("data"))
            .env("XDG_CONFIG_HOME", self.folder.join("config"))
            .env("XDG_CACHE_HOME", self.folder.join("cache"))
            .env("XDG_STATE_HOME", self.folder.join("state"))
            .env("XDG_RUNTIME_DIR", self.folder.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .env("MY_MAIL_DEBUG", "1")
            .env(my_mail::TEST_PLATFORM_VAR, self.graph.server().uri());
        if display.is_wayland {
            command
                .env("WAYLAND_DISPLAY", &display.name)
                .env("QT_QPA_PLATFORM", "wayland");
        } else {
            command
                .env("DISPLAY", &display.name)
                .env("QT_QPA_PLATFORM", "xcb");
        }
        if let Some(server) = &self.pictures {
            command.env(my_mail::TEST_PICTURES_VAR, server);
        }
        if self.is_read_aloud {
            command
                .env("AT_SPI_BUS_ADDRESS", &self.address)
                .env("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1");
        }
        // For whoever watches a run: `MY_MAIL_THEME=dark cargo test …`.
        if let Some(theme) = std::env::var_os("MY_MAIL_THEME") {
            command.env("MY_MAIL_THEME", theme);
        }
        command.stdout(Stdio::null());
        command
    }

    /// Reads the log of an application that was started.
    fn follow(&self, mut child: Child) -> App {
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
            display: self.display.as_ref().unwrap().name.clone(),
            expected_warnings: Vec::new(),
        };
        app.expect("window created");
        app.keys = Some(if self.display.as_ref().unwrap().is_wayland {
            let socket = self.folder.join("run").join(&app.display);
            let keyboard = wayland::Keyboard::connect(&socket);
            // The compositor gives the window the keyboard in its own time.
            self.wait_until("the window has the keyboard", |desk| {
                let log = std::fs::read_to_string(desk.folder.join("app.log")).unwrap_or_default();
                let now = log.rsplit("window created").next();
                now.is_some_and(|now| now.contains("main window active active=true"))
            });
            Keys::Wayland(keyboard.into())
        } else {
            Keys::X11(Box::new(XKeys::connect(&app.display, app.child.id())))
        });
        app
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.display = None;
        if let Some(keyring) = &mut self.keyring {
            stop(keyring);
        }
        stop(&mut self.bus);
        if std::thread::panicking() {
            eprintln!("the desk's files are kept in {}", self.folder.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

/// The keyboard.
pub(crate) enum Keys {
    X11(Box<XKeys>),
    Wayland(std::cell::RefCell<wayland::Keyboard>),
}

impl Keys {
    /// Types in the app's window that opened after those typed in so far.
    pub(crate) fn go_to_new_window(&mut self) {
        match self {
            Self::X11(keys) => keys.go_to_new_window(),
            Self::Wayland(keyboard) => keyboard.get_mut().go_to_new_window(),
        }
    }

    /// Types in the window before it again: that one was closed, or, on X11, stays behind.
    pub(crate) fn go_back(&mut self) {
        match self {
            Self::X11(keys) => keys.go_back(),
            Self::Wayland(keyboard) => keyboard.get_mut().go_back(),
        }
    }

    /// Types in another window that is open, by its place among them: this one takes that place.
    pub(crate) fn switch_to(&mut self, place: usize) {
        match self {
            Self::X11(keys) => {
                std::mem::swap(&mut keys.window, &mut keys.before[place]);
                keys.activate();
            }
            Self::Wayland(keyboard) => keyboard.get_mut().switch_to(place),
        }
    }

    /// Asks the window to close, as its frame or the desktop does.
    pub(crate) fn close_window(&self) {
        match self {
            Self::X11(keys) => keys.close_window(),
            Self::Wayland(keyboard) => keyboard.borrow_mut().close_window(),
        }
    }

    /// Clicks at a place of the screen.
    pub(crate) fn click(&self, place: (i32, i32)) {
        match self {
            Self::X11(keys) => keys.click(place, 1),
            Self::Wayland(keyboard) => keyboard.borrow_mut().click(place),
        }
    }

    /// What only an X server lets a test do.
    pub(crate) fn x11(&self) -> &XKeys {
        match self {
            Self::X11(keys) => keys,
            Self::Wayland(_) => panic!("this test needs X11"),
        }
    }

    /// Presses `keys` together (modifiers first) and releases them in reverse.
    pub(crate) fn chord(&self, keys: &[u32]) {
        match self {
            Self::X11(own) => own.chord(keys),
            Self::Wayland(keyboard) => keyboard.borrow_mut().chord(keys),
        }
    }
}

/// XTEST on the app's window.
pub(crate) struct XKeys {
    connection: RustConnection,
    window: xproto::Window,
    /// The app's other windows, those typed in last at the end.
    before: Vec<xproto::Window>,
    /// The root, the atom of a window's process, and the app's.
    app: (xproto::Window, xproto::Atom, u32),
}

pub(crate) mod keysym {
    pub(crate) const RETURN: u32 = 0xff0d;
    pub(crate) const TAB: u32 = 0xff09;
    pub(crate) const ESCAPE: u32 = 0xff1b;
    pub(crate) const DELETE: u32 = 0xffff;
    pub(crate) const UP: u32 = 0xff52;
    pub(crate) const DOWN: u32 = 0xff54;
    pub(crate) const LEFT: u32 = 0xff51;
    pub(crate) const RIGHT: u32 = 0xff53;
    pub(crate) const HOME: u32 = 0xff50;
    pub(crate) const END: u32 = 0xff57;
    pub(crate) const MENU: u32 = 0xff67;
    pub(crate) const F6: u32 = 0xffc3;
    pub(crate) const F9: u32 = 0xffc6;
    pub(crate) const PAGE_DOWN: u32 = 0xff56;
    pub(crate) const SPACE: u32 = 0x0020;
    pub(crate) const SHIFT: u32 = 0xffe1;
    pub(crate) const CONTROL: u32 = 0xffe3;
    pub(crate) const ALT: u32 = 0xffe9;
    pub(crate) const Z: u32 = 0x007a;
}

impl XKeys {
    /// Connects to `display` (both servers here accept their own user without a cookie).
    pub(crate) fn connect(display: &str, pid: u32) -> Self {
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
            if let Some(window) = find_window(&connection, root, pid_atom, pid, &[]) {
                break window;
            }
            assert!(Instant::now() < deadline, "the app's window was not mapped");
            std::thread::sleep(Duration::from_millis(50));
        };
        Self {
            connection,
            window,
            before: Vec::new(),
            app: (root, pid_atom, pid),
        }
    }

    /// Types in the app's window that opened after those typed in so far.
    pub(crate) fn go_to_new_window(&mut self) {
        self.before.push(self.window);
        let (root, pid_atom, pid) = self.app;
        let deadline = Instant::now() + PATIENCE;
        self.window = loop {
            if let Some(window) = find_window(&self.connection, root, pid_atom, pid, &self.before) {
                break window;
            }
            assert!(Instant::now() < deadline, "no other window was mapped");
            std::thread::sleep(Duration::from_millis(50));
        };
        self.activate();
    }

    /// Gives the window the keyboard, as a window manager does: there is none here.
    fn activate(&self) {
        self.connection
            .set_input_focus(xproto::InputFocus::PARENT, self.window, x11rb::CURRENT_TIME)
            .unwrap();
        self.connection.get_input_focus().unwrap().reply().unwrap();
    }

    /// Moves the pointer to this place of the screen and presses its first button `times` times.
    pub(crate) fn click(&self, (x, y): (i32, i32), times: u32) {
        let place = |place: i32| i16::try_from(place).unwrap();
        let send = |kind, button| {
            self.connection
                .xtest_fake_input(
                    kind,
                    button,
                    x11rb::CURRENT_TIME,
                    self.app.0,
                    place(x),
                    place(y),
                    0,
                )
                .unwrap();
        };
        send(xproto::MOTION_NOTIFY_EVENT, 0);
        for _ in 0..times {
            send(xproto::BUTTON_PRESS_EVENT, 1);
            send(xproto::BUTTON_RELEASE_EVENT, 1);
        }
        self.connection.get_input_focus().unwrap().reply().unwrap();
        std::thread::sleep(Duration::from_millis(150));
    }

    /// The pixels of the window's row `y`, as they show now.
    pub(crate) fn row(&self, y: i16) -> Vec<u8> {
        let size = self.connection.get_geometry(self.window).unwrap();
        let width = size.reply().unwrap().width;
        self.connection
            .get_image(
                xproto::ImageFormat::Z_PIXMAP,
                self.window,
                0,
                y,
                width,
                1,
                u32::MAX,
            )
            .unwrap()
            .reply()
            .unwrap()
            .data
    }

    /// What the window tells the window manager under this name, as it is sent; empty for nothing.
    pub(crate) fn property(&self, name: &str) -> Vec<u8> {
        let asked = self.connection.intern_atom(false, name.as_bytes()).unwrap();
        let name = asked.reply().unwrap().atom;
        self.connection
            .get_property(false, self.window, name, xproto::AtomEnum::ANY, 0, u32::MAX)
            .unwrap()
            .reply()
            .unwrap()
            .value
    }

    /// Asks the window to close, as its frame or the desktop does.
    pub(crate) fn close_window(&self) {
        let atom = |name: &[u8]| {
            let asked = self.connection.intern_atom(false, name).unwrap();
            asked.reply().unwrap().atom
        };
        let data = [atom(b"WM_DELETE_WINDOW"), x11rb::CURRENT_TIME, 0, 0, 0];
        let event = xproto::ClientMessageEvent::new(32, self.window, atom(b"WM_PROTOCOLS"), data);
        self.connection
            .send_event(false, self.window, xproto::EventMask::NO_EVENT, event)
            .unwrap()
            .check()
            .unwrap();
    }

    /// Types in the window before it again: that one was closed, or stays behind.
    pub(crate) fn go_back(&mut self) {
        let left = self.window;
        self.window = self.before.pop().expect("a window before this one");
        // Closed, its number may be another window's soon; still there, it is not new.
        let open = self.connection.get_window_attributes(left);
        if open.is_ok_and(|open| open.reply().is_ok()) {
            self.before.insert(0, left);
        }
        self.activate();
    }

    /// The key that gives `keysym` without Shift (its first column), as `XKeysymToKeycode` picks
    /// it. The mapping is read each time: the server's keymap changes after start-up (Xwayland
    /// takes the compositor's), and another key may carry the same symbol on a shifted level.
    pub(crate) fn keycode(&self, keysym: u32) -> u8 {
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
    pub(crate) fn chord(&self, keys: &[u32]) {
        self.activate();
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

    pub(crate) fn fake(&self, kind: u8, keysym: u32) {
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

/// The mapped window of the process `pid` that is not one of `known`, searched below `window`: on a bare X server it is a
/// child of the root, under a window manager it is inside the manager's frame.
pub(crate) fn find_window(
    connection: &RustConnection,
    window: xproto::Window,
    pid_atom: xproto::Atom,
    pid: u32,
    known: &[xproto::Window],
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
        if owner == Some(pid) && viewable && !known.contains(&child) {
            Some(child)
        } else if viewable {
            find_window(connection, child, pid_atom, pid, known)
        } else {
            None
        }
    })
}

/// The running application and its log.
pub(crate) struct App {
    pub(crate) child: Child,
    pub(crate) lines: Receiver<String>,
    pub(crate) seen: Vec<String>,
    pub(crate) keys: Option<Keys>,
    pub(crate) display: String,
    /// Warnings this test causes on purpose (a removal the keyring refused).
    pub(crate) expected_warnings: Vec<&'static str>,
}

impl App {
    /// Waits for the next log line that contains every one of `needles`, after the lines already
    /// matched.
    pub(crate) fn expect_all(&mut self, needles: &[&str]) -> String {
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

    pub(crate) fn expect(&mut self, needle: &str) -> String {
        self.expect_all(&[needle])
    }

    /// Waits until the last line with `about` also has `state`: for what is so already, or comes to be,
    /// when another wait may have passed the line that said it.
    pub(crate) fn expect_state(&mut self, about: &str, state: &str) {
        let is = |lines: &[String]| {
            let last = lines.iter().rfind(|line| line.contains(about));
            last.is_some_and(|line| line.contains(state))
        };
        let deadline = Instant::now() + PATIENCE;
        while !is(&self.seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => panic!(
                    "{about:?} never came to be {state:?}; the app's log:\n{}",
                    self.seen.join("\n")
                ),
            }
        }
    }

    /// Waits until each of `needles` was logged, in any order, after the lines already matched:
    /// for lines that different bridge objects write about the same event.
    pub(crate) fn expect_each(&mut self, needles: &[&str]) {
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
    pub(crate) fn type_text(&self, text: &str) {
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
    pub(crate) fn focus(&mut self, item: &str) {
        self.expect(&format!("focus moved item={item} "));
    }

    pub(crate) fn press(&self, keys: &[u32]) {
        self.keys.as_ref().unwrap().chord(keys);
    }

    /// Lines logged so far without being waited for.
    pub(crate) fn drain(&mut self) -> Vec<String> {
        let mut new = Vec::new();
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line.clone());
            new.push(line);
        }
        new
    }

    /// Ends the app the way the session does, and checks it closed cleanly.
    pub(crate) fn quit(mut self) {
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
    pub(crate) fn assert_log_keeps_secrets(&mut self) {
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
        // What the fake mailbox's messages and folders hold.
        never.extend(["Subject ", "Preview ", "Body of ", "Someone", "Sent Items"]);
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
    pub(crate) fn assert_no_problems(&mut self) {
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
            stop(&mut self.child);
        }
    }
}

/// The state line the bridge logs when the sign-in card shows `state`.
pub(crate) fn shown(state: &str) -> String {
    format!("sign-in shown state=\"{state}\"")
}

/// Signs in the first account from first start, with Return on "Add a Microsoft account": the main
/// screen shows, with the keyboard on the message list.
pub(crate) fn first_sign_in(desk: &Desk, app: &mut App) {
    app.expect("screen shown screen=\"first-start\"");
    app.focus("addMicrosoftAccount");
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect_each(&[
        "accounts shown count=1",
        "screen shown screen=\"accounts\"",
        &shown("signed-in"),
        "sign-in finished with_account=true",
        "focus moved item=messageList ",
    ]);
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
}

/// Settings → Accounts from the main screen, with the keyboard on the accounts.
pub(crate) fn open_accounts(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::TAB]);
    app.focus("accountList");
}
