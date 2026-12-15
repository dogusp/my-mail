//! The QML engine's security policy, in a real Qt application (no test harness: Qt wants the
//! main thread).
//!
//! The test binary starts itself again as a child with a hostile environment
//! (`QML_IMPORT_PATH`, `QML2_IMPORT_PATH`) and runs `network_policy.qml` in an engine secured
//! exactly as the application's. The QML asks for images, fonts, components, images inside
//! rich text and `XMLHttpRequest`s over http and https (at a TCP listener of the parent's on
//! 127.0.0.1), from local files and from `data:` URLs. The parent checks that every one failed,
//! that the listener never saw a connection, that none of the files was even opened (they are
//! FIFOs: opening one for reading is visible to their writer), that the application's own
//! resource still loaded, and that the engine imports only from the application's resources and
//! Qt's own QML directory.

// A test that cannot go on fails.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The child reports to the parent on standard output; the parent reports like a test.
#![allow(clippy::print_stdout)]

use std::ffi::CString;
use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const CHILD: &str = "MY_MAIL_NETWORK_POLICY_CHILD";
const HOSTILE_IMPORTS: &str = "/nonexistent/hostile-qml-imports";
/// The files the QML asks for, all FIFOs.
const FILES: &[&str] = &[
    "image.png",
    "font.ttf",
    "loader.qml",
    "text.png",
    "request.json",
];

fn main() {
    if let Ok(qml_path) = std::env::var(CHILD) {
        child(Path::new(&qml_path));
    } else {
        parent();
    }
}

fn child(qml_path: &Path) {
    let qml = std::fs::read_to_string(qml_path).expect("the QML file");
    let run = my_mail::test_support::run_secured_qml(&qml, "qrc:/my-mail-tests/policy.qml")
        .expect("Qt starts");
    println!("EXIT {}", run.exit_code);
    println!("IMPORTS {}", run.import_paths.join("|"));
    println!("ALLOWED {}", run.allowed_import_paths.join("|"));
}

/// Makes `path` a FIFO.
fn make_fifo(path: &Path) {
    let _ = std::fs::remove_file(path);
    let name = CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `name` is a valid NUL-terminated path for the duration of the call.
    #[allow(unsafe_code)]
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "mkfifo {}: {}",
        path.display(),
        std::io::Error::last_os_error()
    );
}

/// Watches the FIFOs until `stop`: opening one for writing without blocking succeeds only while
/// someone has it open for reading. The watcher then closes it, so the reader sees an empty file
/// and goes on. Returns the names that were opened.
fn watch_fifos(paths: Vec<PathBuf>, stop: Arc<AtomicBool>) -> thread::JoinHandle<Vec<String>> {
    thread::spawn(move || {
        let opened = Mutex::new(Vec::new());
        while !stop.load(Ordering::SeqCst) {
            for path in &paths {
                let writer = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(path);
                if writer.is_ok() {
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    opened.lock().unwrap().push(name);
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        opened.into_inner().unwrap()
    })
}

fn parent() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    listener.set_nonblocking(true).expect("non-blocking");
    let port = listener.local_addr().expect("bound").port();

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("network-policy");
    std::fs::create_dir_all(&dir).expect("the test directory");
    let fifos: Vec<PathBuf> = FILES.iter().map(|name| dir.join(name)).collect();
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let qml = dir.join("policy.qml");
    std::fs::write(
        &qml,
        include_str!("network_policy.qml")
            .replace("@PORT@", &port.to_string())
            .replace("@DIR@", &dir.display().to_string()),
    )
    .expect("the QML file is written");

    let stop = Arc::new(AtomicBool::new(false));
    let watcher = watch_fifos(fifos, Arc::clone(&stop));
    let output = Command::new(std::env::current_exe().expect("the test binary"))
        .env(CHILD, &qml)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("QML_IMPORT_PATH", HOSTILE_IMPORTS)
        .env("QML2_IMPORT_PATH", HOSTILE_IMPORTS)
        .output()
        .expect("the child runs");
    stop.store(true, Ordering::SeqCst);
    let opened = watcher.join().expect("the watcher");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("{stdout}{stderr}");
    assert!(
        output.status.success(),
        "the child failed: {}",
        output.status
    );

    let field = |name: &str| -> String {
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name} ")))
            .unwrap_or_else(|| panic!("no {name} line"))
            .to_owned()
    };

    // 0: every request failed and the application's own resource loaded; otherwise a bit per
    // failed check (network_policy.qml, `verdict`).
    assert_eq!(field("EXIT"), "0", "the QML's verdict");
    assert!(opened.is_empty(), "files were opened: {opened:?}");

    let mut connections = 0;
    loop {
        match listener.accept() {
            Ok(_) => connections += 1,
            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
            Err(error) => panic!("accept failed: {error}"),
        }
    }
    assert_eq!(
        connections, 0,
        "the engine opened {connections} connections"
    );

    let imports = field("IMPORTS");
    let allowed = field("ALLOWED");
    assert_eq!(
        imports, allowed,
        "the engine's import paths are the allowed ones"
    );
    let allowed: Vec<&str> = allowed.split('|').collect();
    assert_eq!(allowed.len(), 2, "{allowed:?}");
    assert_eq!(allowed[0], "qrc:/qt/qml");
    assert!(
        Path::new(allowed[1]).join("QtQuick").is_dir(),
        "the second path is Qt's QML directory: {}",
        allowed[1]
    );
    assert!(!imports.contains(HOSTILE_IMPORTS), "{imports}");

    // Whatever Qt reports about the refused requests names our scheme: each failure is the
    // policy's, not a failed connection or a missing file.
    // Qt's own refusal of the `file:` XMLHttpRequest says so in two lines.
    let qt_refuses_file_requests = [
        "XMLHttpRequest: Using GET on a local file is disabled by default.",
        "Set QML_XHR_ALLOW_FILE_READ to 1 to enable this feature.",
    ];
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        if qt_refuses_file_requests.contains(&line.trim()) {
            continue;
        }
        assert!(line.contains("refused"), "unexpected output: {line}");
        assert!(
            !line.contains("127.0.0.1"),
            "a request reached the network layer: {line}"
        );
    }
    println!("network policy: ok (0 connections, 0 files opened, imports {imports})");
}
