//! The QML engine's security policy, in a real Qt application (no test harness: Qt wants the
//! main thread).
//!
//! The test binary starts itself again as a child with a hostile environment
//! (`QML_IMPORT_PATH`, `QML2_IMPORT_PATH`) and runs `network_policy.qml` in an engine secured
//! exactly as the application's. The QML asks for images, fonts, components, images inside
//! rich text and `XMLHttpRequest`s over http and https (at a TCP listener of the parent's on
//! 127.0.0.1), from local files and from `data:` URLs. The parent checks that every one failed,
//! that the listener never saw a connection, that none of the files was even opened (`watched`
//! tells), that the application's own
//! resource still loaded, and that the engine imports only from the application's resources and
//! Qt's own QML directory.

// A test that cannot go on fails.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The child reports to the parent on standard output; the parent reports like a test.
#![allow(clippy::print_stdout)]

use std::io::ErrorKind;
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

use watched::Watch;

mod watched;

const CHILD: &str = "MY_MAIL_NETWORK_POLICY_CHILD";
const HOSTILE_IMPORTS: &str = "/nonexistent/hostile-qml-imports";
/// The files the QML asks for, all watched.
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

fn parent() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
    listener.set_nonblocking(true).expect("non-blocking");
    let port = listener.local_addr().expect("bound").port();

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("network-policy");
    std::fs::create_dir_all(&dir).expect("the test directory");
    let qml = dir.join("policy.qml");
    std::fs::write(
        &qml,
        include_str!("network_policy.qml")
            .replace("@PORT@", &port.to_string())
            .replace("@DIR@", &watched::in_url(&dir)),
    )
    .expect("the QML file is written");

    let watch = Watch::start(FILES.iter().map(|name| dir.join(name)).collect());
    let output = Command::new(std::env::current_exe().expect("the test binary"))
        .env(CHILD, &qml)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("QML_IMPORT_PATH", HOSTILE_IMPORTS)
        .env("QML2_IMPORT_PATH", HOSTILE_IMPORTS)
        .output()
        .expect("the child runs");
    let opened = watch.finish();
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
    // Where the tests' windowless platform looks for fonts on Windows and macOS, and what it misses there.
    let fonts = [
        "QFontDatabase: Cannot find font directory ",
        "Note that Qt no longer ships fonts. ",
        "qt.qpa.fonts: Populating font family aliases took ",
    ];
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        if cfg!(any(windows, target_os = "macos"))
            && fonts.iter().any(|start| line.starts_with(start))
        {
            continue;
        }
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
