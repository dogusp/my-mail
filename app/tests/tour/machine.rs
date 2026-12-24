//! The tour on the real desktop of Windows or macOS: the user's folders, credential store and browser. It asks what
//! shows, and presses, by the system's interface for screen readers ([`hands`]).

#[path = "../../../crates/sync/tests/common/fake.rs"]
pub(crate) mod fake;
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod hands;
#[path = "../desk/log.rs"]
#[allow(dead_code, reason = "the desk of Linux uses the rest")]
mod log;
#[path = "../desk/microsoft.rs"]
#[allow(dead_code, reason = "the desk of Linux uses the rest")]
mod microsoft;
#[cfg_attr(target_os = "macos", path = "macos_own.rs")]
#[cfg_attr(windows, path = "windows_own.rs")]
mod own;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use hands::Hands;
pub(crate) use log::{Log, shown};

use crate::Desktop;

/// A debug build that is started for the first time, and a browser that is too, on a machine with a few processors.
const PATIENCE: Duration = Duration::from_secs(180);

/// What was found on this system.
#[derive(Default)]
struct Findings {
    all: Vec<String>,
    faults: Vec<String>,
}

impl Findings {
    fn note(&mut self, words: impl Into<String>) {
        self.all.push(words.into());
    }

    /// Keeps what was found, as a fault unless it `is_right`.
    fn check(&mut self, is_right: bool, words: impl Into<String>) {
        let words = words.into();
        self.all.push(format!(
            "{} {words}",
            if is_right { "ok   " } else { "FAULT" }
        ));
        if !is_right {
            self.faults.push(words);
        }
    }
}

/// Waits until it is so. `false` when it never was.
fn comes_true(is_so: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !is_so() {
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // What moves is there at once, and settles.
    std::thread::sleep(Duration::from_millis(500));
    is_so()
}

pub(crate) struct Stage {
    child: Child,
    log: Log,
    hands: Hands,
    folder: PathBuf,
    /// Microsoft, as long as the app runs.
    _graph: fake::FakeGraph,
    _runtime: tokio::runtime::Runtime,
}

impl Stage {
    /// The app with this mailbox. `None` where the machine is somebody's own.
    pub(crate) fn set(fill: impl FnOnce(&mut fake::State)) -> Option<Self> {
        if std::env::var_os("MY_MAIL_THROWAWAY_MACHINE").is_none_or(|said| said != "yes") {
            eprintln!("skipped: this is not said to be a machine that is thrown away");
            return None;
        }
        let data = my_mail_system::folders::data().unwrap();
        assert!(
            !data.exists(),
            "{} is there already: this test starts with nothing",
            data.display()
        );
        let folder = std::env::var_os("MY_MAIL_TOUR_FOLDER").map_or_else(
            || Path::new(env!("CARGO_TARGET_TMPDIR")).join("tour"),
            PathBuf::from,
        );
        std::fs::create_dir_all(&folder).unwrap();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let graph = runtime.block_on(async {
            let graph = fake::FakeGraph::start().await;
            let person = Arc::new(AtomicUsize::new(0));
            microsoft::platform(graph.server(), person, Arc::default()).await;
            microsoft::page(graph.server()).await;
            graph
        });
        {
            let mut mailbox = graph.mailbox();
            mailbox.page = 100;
            fill(&mut mailbox);
        }

        let program = std::env::var_os("MY_MAIL_TOUR_PROGRAM")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_my-mail").into());
        let mut child = Command::new(program)
            .env("MY_MAIL_DEBUG", "1")
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .env(my_mail::TEST_PLATFORM_VAR, graph.server().uri())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the application starts");
        let mut log =
            Log::follow(child.stderr.take().unwrap(), folder.join("app.log")).of(child.id());
        log.patience = PATIENCE;
        let hands = Hands::on(child.id());
        let mut stage = Self {
            child,
            log,
            hands,
            folder,
            _graph: graph,
            _runtime: runtime,
        };
        stage.log.expect("window created");
        Some(stage)
    }

    /// The app has ended by itself, and its log is as it should be.
    pub(crate) fn ends(mut self) {
        let status = self.child.wait().unwrap();
        assert!(status.success(), "the app ended with {status}");
        self.log.assert_no_problems();
        self.log.assert_log_keeps_secrets();
    }
}

impl Desktop for Stage {
    fn log(&mut self) -> &mut Log {
        &mut self.log
    }

    fn names(&self) -> Vec<String> {
        self.hands.names()
    }

    fn press(&self, name: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !self.hands.press(name) {
            assert!(
                Instant::now() < deadline,
                "{name:?} can't be pressed; there are {:#?}",
                self.names()
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn picture(&self, name: &str) {
        self.hands.come_to_the_front();
        // The windows' own movements.
        std::thread::sleep(Duration::from_secs(1));
        let file = self.folder.join(format!("{name}.png"));
        let status = hands::picture(&file).status().unwrap();
        assert!(status.success() && file.exists(), "no picture: {status}");
    }

    fn look_at_the_system(&self, row: &str) -> Vec<String> {
        let mut found = Findings::default();
        own::look(self, row, &mut found);
        let all = found.all.join("\n");
        eprintln!("{all}");
        std::fs::write(self.folder.join("system.txt"), all).unwrap();
        found.faults
    }

    fn leave(&self) {
        own::leave(self);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // What was on the screen when it went wrong.
            let _ = hands::picture(&self.folder.join("failed.png")).status();
        }
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
