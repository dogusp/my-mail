//! Many message views that begin and end while others are drawn, as in a long conversation, on a real
//! display: `KWin` without an output, with the computer's graphics card. With the card Qt `WebEngine` can
//! stop the whole application for good then (ARCHITECTURE §7.2, `src/web_engine.rs`).
//!
//! Only some cards show it: NVIDIA's own driver within seconds, Mesa's never. So on a computer without
//! one this test cannot fail for that reason. `MY_MAIL_MANY_VIEWS_GPU=1` runs it with the card, to see it
//! freeze.
//!
//! Skipped without `kwin_wayland` or `dbus-run-session`.

// A test that cannot go on fails.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The parent reports like a test; the child to its parent.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use my_mail::test_support::{TestMessage, run_mail_views, use_any_graphics_card};
use my_mail_pictures::Fetcher;

/// Set in the child.
const CHILD: &str = "MY_MAIL_MANY_VIEWS_CHILD";
/// Draws with the graphics card, whatever its driver is.
const WITH_GPU: &str = "MY_MAIL_MANY_VIEWS_GPU";
/// So many pages are shown in turn. With the card, NVIDIA's driver freezes long before.
const ENOUGH: &str = "400";
/// The interface says something every half second; this long without a word, it is frozen.
const PATIENCE: Duration = Duration::from_secs(25);

/// A bus with nobody on it: the desktop's own services, started for this display, only crash with it.
const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

fn main() {
    if std::env::var_os(WITH_GPU).is_some() {
        use_any_graphics_card();
    }
    if std::env::var_os(CHILD).is_some() {
        child();
    } else {
        parent();
    }
}

fn child() {
    // Drawn again and again: `raw`, since the sanitiser lets nothing move.
    let html = "<style>@keyframes a{to{margin-left:300px}}\
                div{width:80px;height:80px;background:teal;animation:a 1s infinite alternate}</style>\
                <div></div><p>Paragraph";
    let messages = (0..12)
        .map(|_| TestMessage {
            html: html.to_owned(),
            raw: true,
            ..TestMessage::default()
        })
        .collect();
    let nobody = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
    let made = rcgen::generate_simple_self_signed(["example.com".to_owned()]).unwrap();
    let fetcher = Fetcher::for_tests(HashMap::new(), nobody, made.cert.der()).unwrap();
    let qml = include_str!("many_views.qml").replace("@ENOUGH@", ENOUGH);
    let run = run_mail_views(
        &qml,
        "qrc:/my-mail-tests/many_views.qml",
        messages,
        fetcher,
        false,
    )
    .expect("Qt starts");
    println!("EXIT {}", run.exit_code);
}

fn is_installed(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| folder.join(program).exists())
    })
}

/// Everything `command` starts is in one group, which is ended as a whole. Where there are no groups there is no `KWin`
/// either, and the test is skipped before.
fn in_a_group(command: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    #[cfg(not(unix))]
    let _ = command;
}

fn end_group(desk: &mut Child) {
    // SAFETY: a plain system call; the group was made for this child, which is not waited for yet.
    #[cfg(unix)]
    #[allow(unsafe_code)]
    unsafe {
        libc::killpg(i32::try_from(desk.id()).unwrap(), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    desk.kill().unwrap();
}

fn parent() {
    if !is_installed("kwin_wayland") || !is_installed("dbus-run-session") {
        eprintln!("skipped: kwin_wayland and dbus-run-session are not both installed");
        return;
    }
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("many-views");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let bus = folder.join("bus.conf");
    std::fs::write(&bus, BUS_CONFIG).unwrap();
    let socket = format!("mm-views-{}", std::process::id());
    // On the screen of whoever runs it, if they say which (`desk/mod.rs`).
    let shown = std::env::var_os("MY_MAIL_SCREEN").map_or_else(
        || vec!["--virtual".into()],
        |screen| vec!["--wayland-display".into(), screen],
    );
    let mut command = Command::new("setpriv");
    command
        .args(["--pdeathsig", "KILL", "--"])
        .arg("dbus-run-session")
        .arg(format!("--config-file={}", bus.display()))
        .args(["--", "kwin_wayland", "--no-lockscreen"])
        .args(shown)
        .args(["--width", "1000", "--height", "950", "--socket", &socket])
        .arg("--exit-with-session")
        .arg(std::env::current_exe().unwrap())
        .env(CHILD, "1")
        .env("QT_QPA_PLATFORM", "wayland")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env_remove("QT_LOGGING_RULES")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    in_a_group(&mut command);
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ] {
        command.env(name, &folder);
    }
    for (name, value) in my_mail::web_engine_environment() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let mut desk = command.spawn().expect("the display starts");
    let (tell, told) = mpsc::channel();
    let errors = BufReader::new(desk.stderr.take().unwrap());
    let reader = std::thread::spawn(move || {
        for line in errors.split(b'\n').map_while(Result::ok) {
            let _ = tell.send(String::from_utf8_lossy(&line).into_owned());
        }
    });
    let mut beats = 0;
    let end = loop {
        match told.recv_timeout(PATIENCE) {
            Ok(line) if line.contains("BEAT") => beats += 1,
            Ok(line) if line.contains("DONE") => break Ok(line),
            Ok(line) if line.contains("FAILED") => break Err(line),
            Ok(line) => println!("{line}"),
            Err(RecvTimeoutError::Timeout) => break Err("the application is frozen".to_owned()),
            Err(RecvTimeoutError::Disconnected) => {
                break Err("the application ended early".to_owned());
            }
        }
    };
    end_group(&mut desk);
    desk.wait().unwrap();
    reader.join().unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    match end {
        Ok(line) => println!("test views_come_and_go_while_others_are_drawn ... ok ({line})"),
        Err(problem) => panic!("{problem}, after {beats} half seconds"),
    }
}
