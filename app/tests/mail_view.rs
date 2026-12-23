//! The message view (`MailBodyView`) in the real engine: what a hostile message can reach, what a
//! reader can do with a harmless one, and what happens when the page's process dies.
//!
//! The test binary starts itself again as a child without a display. The parent runs two servers on
//! 127.0.0.1: one that only counts connections, which stands in for every address in the hostile
//! messages and must never see one, and one that serves pictures over TLS, which only my-mail's own
//! fetcher may ask. The child shows the messages of `crates/sanitize`'s hostile corpus, sanitised and
//! as they are, then runs `mail_view.qml`'s checks.
//!
//! The engine needs its sandbox here as in the application, so the test needs a system that allows
//! unprivileged user namespaces.

// A test that cannot go on fails.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The parent reports like a test; the child to its parent.
#![allow(clippy::print_stdout)]

use std::collections::HashMap;
use std::ffi::CString;
use std::io::{BufRead as _, BufReader, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use my_mail::test_support::{TestMessage, run_mail_views};
use my_mail_core::{DateOrder, SearchField, SearchMarks};
use my_mail_pictures::Fetcher;
use my_mail_sanitize::{ChosenLink, Policy, sanitize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivateKeyDer;

/// Set in the child: the directory with the certificate; the ports and the theme beside it.
const CHILD: &str = "MY_MAIL_MAIL_VIEW_CHILD";
const TRAP: &str = "MY_MAIL_MAIL_VIEW_TRAP";
const PICTURES: &str = "MY_MAIL_MAIL_VIEW_PICTURES";
const THEME: &str = "MY_MAIL_MAIL_VIEW_THEME";
/// Another file in place of `mail_view.qml`, to try something by hand.
const OTHER_QML: &str = "MY_MAIL_MAIL_VIEW_QML";

/// The names the picture server has.
const NAMES: [&str; 2] = ["example.com", "pictures.example.com"];

fn main() {
    if let Some(directory) = std::env::var_os(CHILD) {
        child(Path::new(&directory));
    } else {
        for theme in ["light", "dark"] {
            parent(theme);
            println!("test the_message_view_{theme} ... ok");
        }
    }
}

/// A 24-bit BMP of one colour, `side` pixels wide and high.
fn picture(side: u8, [red, green, blue]: [u8; 3]) -> Vec<u8> {
    let row = (usize::from(side) * 3).next_multiple_of(4);
    let length = u32::try_from(54 + row * usize::from(side)).unwrap();
    let mut bytes = b"BM".to_vec();
    bytes.extend(length.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend(54_u32.to_le_bytes());
    bytes.extend(40_u32.to_le_bytes());
    bytes.extend(u32::from(side).to_le_bytes());
    bytes.extend(u32::from(side).to_le_bytes());
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend(24_u16.to_le_bytes());
    bytes.extend([0; 24]);
    for _ in 0..side {
        let mut line: Vec<u8> = (0..side).flat_map(|_| [blue, green, red]).collect();
        line.resize(row, 0);
        bytes.extend(line);
    }
    bytes
}

/// A GIF of one pixel that changes between two colours four times a second, for ever.
fn moving(first: [u8; 3], second: [u8; 3]) -> Vec<u8> {
    let mut bytes = b"GIF89a\x01\0\x01\0\x80\0\0".to_vec();
    bytes.extend([first, second].concat());
    bytes.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
    for colour in [0x44, 0x4c] {
        bytes.extend(b"\x21\xf9\x04\0\x19\0\0\0");
        bytes.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0");
        bytes.extend([2, 2, colour, 1, 0]);
    }
    bytes.push(0x3b);
    bytes
}

const RED: [u8; 3] = [200, 0, 0];
const GREEN: [u8; 3] = [0, 150, 0];
const BLUE: [u8; 3] = [0, 0, 200];

// --- The child ----------------------------------------------------------------------------------------

/// The sanitiser's hostile messages (its `tests/hostile.rs` says how they are written), and what only
/// an engine can be asked for.
fn hostile(trap: &str, fifo: &str) -> Vec<String> {
    let corpus = [
        include_str!("../../crates/sanitize/tests/corpus/hostile/scripts.txt"),
        include_str!("../../crates/sanitize/tests/corpus/hostile/mutation.txt"),
        include_str!("../../crates/sanitize/tests/corpus/hostile/remote.txt"),
        include_str!("../../crates/sanitize/tests/corpus/hostile/style.txt"),
        include_str!("mail_view_hostile.txt"),
    ];
    corpus
        .into_iter()
        .flat_map(str::lines)
        .filter(|line| !line.is_empty() && !line.starts_with("##"))
        .map(|line| {
            line.replace("\\\\", "\u{e000}")
                .replace("\\n", "\n")
                .replace("\\t", "\t")
                .replace("\\0", "\0")
                .replace('\u{e000}', "\\")
                .replace("@FILE@", fifo)
                .replace("example.com", trap)
        })
        .collect()
}

fn message(html: &str) -> TestMessage {
    TestMessage {
        html: html.to_owned(),
        ..TestMessage::default()
    }
}

/// Links with addresses an engine spells in its own way, each 20 pixels high.
fn spelled() -> String {
    let links = [
        (
            "https://xn--80ak6aa92e.com/login",
            "https://apple.com/login",
        ),
        ("https://example.com/a b/caf\u{e9}", "a space and a letter"),
        (
            "https://xn--ls8h.example/",
            "a host Qt does not write in letters",
        ),
        (
            "https://ex_ample.example/%7euser/%41",
            "encoded for nothing",
        ),
        (
            "https://example.com/it's|[x]^?q='|[x]&r=a%2Fb%26",
            "what programs do not agree about",
        ),
        ("mailto:a@example.com?subject=a%20b%26c", "write"),
    ]
    .map(|(href, text)| format!("<div style='height:20px'><a href=\"{href}\">{text}</a></div>"))
    .concat();
    format!("<body style='margin:0'>{links}<p style='height:300px'>")
}

/// Words in all the ways a search finds them: in several elements, with other letters, in cells and
/// lines of their own, and in a colour that would not read on the band.
const MARKED: &str = "<style>p:first-child b:only-child{font-style:italic}</style>\
     <p>The bud<b>get</b>s of \u{130}STANBUL and \u{131}stanbul</p>\
     <div style='background:#000'><span style='color:#fff'>Caf\u{e9}</span>s</div>\
     <table><tr><td>cafe<td>budget</table>one<br>two\u{1f389} budget";

/// The same for a page whose elements take the names of what a script would call.
const CLOBBERED: &str = "<body><img name=querySelector><img name=createTreeWalker>\
     <img name=adoptedStyleSheets><form><input name=firstChild><input name=nextSibling>\
     <input name=parentNode><input name=localName>a budget</form>";

/// What the view reads of both, and where the search finds its words in that.
fn searched() -> String {
    let marks = SearchMarks::new("istanbul cafe budget", DateOrder::DayFirst);
    let texts = [
        "The budgets of \u{130}STANBUL and \u{131}stanbul\nCaf\u{e9}s\ncafe budget\none\ntwo\u{1f389} budget",
        "a budget",
    ];
    let answers: Vec<_> = texts
        .iter()
        .map(|text| serde_json::json!([text, marks.of(SearchField::Body, text)]))
        .collect();
    serde_json::Value::from(answers).to_string()
}

/// The beginning of a PNG of 64 million pixels.
fn large() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend([8000_u32.to_be_bytes(), 8000_u32.to_be_bytes()].concat());
    bytes
}

/// What the view told of the links in [`spelled`] is found in the message, warnings included.
fn assert_links_are_known(log: &str) {
    let message = sanitize(&spelled(), &Policy::default());
    let links = &message.report().links;
    let told: Vec<(usize, &str)> = log
        .lines()
        .filter_map(|line| line.split_once("LINK ")?.1.split_once(' '))
        .map(|(line, address)| (line.parse().unwrap(), address))
        .collect();
    assert_eq!(
        told.len(),
        4 * links.len(),
        "each pointed at, chosen twice, and in the menu"
    );
    for (line, address) in told {
        assert!(address.is_ascii(), "{address}");
        let found = ChosenLink::find(links, address).unwrap();
        assert!(found.is_known, "{address} is not {}", links[line].target);
        assert_eq!(found.target, links[line].target);
        assert_eq!(found.claims.as_deref(), (line == 0).then_some("apple.com"));
    }
}

/// The messages `mail_view.qml` names, in the order of its `pages`.
fn harmless(trap: &str) -> Vec<TestMessage> {
    let part = "<body style='margin:0'><img src='cid:logo@example.com'>";
    let paragraphs: String = (0..400)
        .map(|n| match n {
            5 => "<p><a href='https://example.com/first'>the first link</a></p>".to_owned(),
            380 => "<p><a href='https://example.com/last'>the last link</a></p>".to_owned(),
            _ => format!("<p>Paragraph {n} has a needle</p>"),
        })
        .collect();
    vec![
        // plain
        message("<p>Hello</p>"),
        // tall: 700 high
        message("<div style='height:700px'>tall</div>"),
        // long
        message(&paragraphs),
        // red, green: the same name for another picture
        TestMessage {
            parts: vec![("logo@example.com".to_owned(), picture(40, RED))],
            ..message(part)
        },
        TestMessage {
            parts: vec![("logo@example.com".to_owned(), picture(40, GREEN))],
            ..message(part)
        },
        // foreign: a part it does not have
        TestMessage {
            parts: vec![("other@example.com".to_owned(), picture(40, RED))],
            ..message(part)
        },
        // blocked, allowed
        message("<img src='https://pictures.example.com/blocked.bmp'>"),
        TestMessage {
            remote_pictures: true,
            ..message(
                "<img src='https://pictures.example.com/allowed.bmp'><br>\
                 <img src='https://pictures.example.com/slow.bmp'>",
            )
        },
        // links
        message(
            "<p><a href='https://example.com/one?a=b#c'>one</a></p>\
             <p><a target=_blank href='mailto:a@example.com'>two</a></p>\
             <p><a href='#there'>three</a></p><div style='height:3000px'></div><p id=there>there</p>",
        ),
        // busy: a script, a refresh and a form that sends itself, as they came
        TestMessage {
            raw: true,
            ..message(&format!(
                "<title>quiet</title><meta http-equiv=refresh content='0;url=http://{trap}/refresh'>\
                 <script>document.title='script ran'</script>\
                 <form id=f action='http://{trap}/form'><input autofocus onfocus='f.submit()'>\
                 </form><p>busy</p>"
            ))
        },
        // wide
        message("<table width=2000><tr><td>wide</table>"),
        // mixed: what an attacker's picture cannot be
        TestMessage {
            remote_pictures: true,
            ..message(&format!(
                "<img src='https://{trap}/a.bmp'><img src='http://pictures.example.com/plain.bmp'>\
                 <img src='https://pictures.example.com/page.html'><p>x"
            ))
        },
        // empty
        message(""),
        // letter: what mail usually has, to look at (`OTHER_QML`) and to print
        TestMessage {
            parts: vec![("logo@example.com".to_owned(), picture(40, GREEN))],
            ..message(
                "<h2>The week ahead</h2><p>Hello Priya,</p><p>The <b>platform</b> plan is \
                 <a href='https://example.com/plan'>here</a>, and these are <i>open</i>:</p>\
                 <ul><li>the budget<li>the room</ul>\
                 <table border=1 cellpadding=6><tr><th>Day<th>Topic<tr><td>Monday<td>Review</table>\
                 <blockquote style='border-left:2px solid;padding-left:12px'>Can we meet earlier?\
                 </blockquote><p>&#1605;&#1585;&#1581;&#1576;&#1575; &#1576;&#1603;&#1605;</p>\
                 <img src='cid:logo@example.com' alt=Logo><hr><p>Jordan</p>",
            )
        },
        // spelled
        message(&spelled()),
        // crowded: two parts that take all the room, and a remote picture
        TestMessage {
            remote_pictures: true,
            parts: ["a", "b"].map(|id| (id.to_owned(), large())).into(),
            ..message(
                "<body style='margin:0'><img src='https://pictures.example.com/allowed.bmp'>\
                 <p><img src='cid:a'><img src='cid:b'>",
            )
        },
        // marked, clobbered
        message(MARKED),
        TestMessage {
            raw: true,
            ..message(CLOBBERED)
        },
        // moving
        TestMessage {
            parts: vec![("moving@example.com".to_owned(), moving(RED, BLUE))],
            ..message(
                "<body style='margin:0'><img src='cid:moving@example.com' width=40 height=40>",
            )
        },
    ]
}

fn child(directory: &Path) {
    let port = |name: &str| std::env::var(name).unwrap().parse::<u16>().unwrap();
    let trap = format!("127.0.0.1:{}", port(TRAP));
    let certificate = std::fs::read(directory.join("certificate.der")).unwrap();
    let server = SocketAddr::from((Ipv4Addr::LOCALHOST, port(PICTURES)));
    let names: HashMap<_, _> = NAMES
        .iter()
        .map(|name| ((*name).to_owned(), vec![server]))
        .collect();
    let fetcher = Fetcher::for_tests(names, server, &certificate).unwrap();
    let dark = std::env::var(THEME).unwrap() == "dark";

    let fifo = directory.join("secret.bmp");
    let mut messages = harmless(&trap);
    let harmless = messages.len();
    if !dark {
        for html in hostile(&trap, fifo.to_str().unwrap()) {
            messages.push(message(&html));
            messages.push(TestMessage {
                raw: true,
                ..message(&html)
            });
        }
        // The same with pictures allowed, from a server that is really there.
        for html in hostile("example.com", fifo.to_str().unwrap()) {
            messages.push(TestMessage {
                raw: true,
                remote_pictures: true,
                ..message(&html)
            });
        }
    }
    println!("MESSAGES {}", messages.len());
    let qml = std::env::var_os(OTHER_QML).map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mail_view.qml"),
        PathBuf::from,
    );
    let qml = std::fs::read_to_string(qml)
        .unwrap()
        .replace("@HARMLESS@", &harmless.to_string())
        .replace("@SEARCHED@", &searched());
    let run = run_mail_views(
        &qml,
        "qrc:/my-mail-tests/mail_view.qml",
        messages,
        fetcher,
        dark,
    )
    .expect("Qt starts");
    println!("EXIT {}", run.exit_code);
}

// --- The parent ---------------------------------------------------------------------------------------

/// Serves pictures over TLS and keeps the requests it gets.
struct PictureServer {
    port: u16,
    certificate: Vec<u8>,
    requests: Arc<Mutex<Vec<String>>>,
    _runtime: tokio::runtime::Runtime,
}

impl PictureServer {
    fn start() -> Self {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let made = rcgen::generate_simple_self_signed(NAMES.map(str::to_owned)).unwrap();
        let certificate = made.cert.der().to_vec();
        let key = PrivateKeyDer::try_from(made.signing_key.serialize_der()).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&requests);
        runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (acceptor, kept) = (acceptor.clone(), Arc::clone(&kept));
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else {
                        kept.lock().unwrap().push("no TLS".to_owned());
                        return;
                    };
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        let Ok(byte) = stream.read_u8().await else {
                            return;
                        };
                        request.push(byte);
                    }
                    let request = String::from_utf8(request).unwrap();
                    let page = request.contains(" /page.html ");
                    if request.contains(" /slow.bmp ") {
                        tokio::time::sleep(Duration::from_millis(800)).await;
                    }
                    kept.lock().unwrap().push(request);
                    let body = if page {
                        b"<script>x</script>".to_vec()
                    } else {
                        picture(40, BLUE)
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/bmp\r\nSet-Cookie: a=b\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    // The view may have gone on to the next message and hung up.
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            port,
            certificate,
            requests,
            _runtime: runtime,
        }
    }
}

/// Makes `path` a FIFO: whoever opens it hangs, or is seen by [`is_open`].
fn make_fifo(path: &Path) {
    let _ = std::fs::remove_file(path);
    let name = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a valid NUL-terminated path for the duration of the call.
    #[allow(unsafe_code)]
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

/// Whether anybody has the FIFO open for reading: only then can it be opened for writing at once.
fn is_open(path: &Path) -> bool {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .is_ok()
}

/// The page's process of the view, which the QML asks to have killed. It must be in the sandbox:
/// system calls filtered, and no way to gain rights.
fn kill_renderer(pid: &str) {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("the process runs");
    let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    let command = String::from_utf8_lossy(&command);
    assert!(
        command.contains("--type=renderer"),
        "not a page's process: {command:?}"
    );
    assert!(status.contains("Seccomp:\t2"), "no system call filter");
    assert!(status.contains("NoNewPrivs:\t1"), "can gain rights");
    // In a Flatpak the page's process is in a sandbox that Flatpak made: the user namespace can be the
    // same there, the files it sees are not.
    let is_apart = |kind: &str| {
        let own = std::fs::read_link(format!("/proc/self/ns/{kind}")).unwrap();
        let theirs = std::fs::read_link(format!("/proc/{pid}/ns/{kind}"));
        theirs.expect("the process's namespaces can be read") != own
    };
    let in_flatpak = Path::new("/.flatpak-info").exists();
    assert!(
        is_apart("user") || (in_flatpak && is_apart("mnt")),
        "no namespace of its own"
    );
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let core = limits.lines().find(|line| line.starts_with("Max core"));
    let soft = core.and_then(|line| line.split_whitespace().nth(4));
    // Not 0: a program that dumps are piped to would still get this one.
    assert_eq!(soft, Some("1"), "a crash dumps the message");
    // SAFETY: a plain system call; the process is the engine's own, as just checked.
    #[allow(unsafe_code)]
    let killed = unsafe { libc::kill(pid.parse().unwrap(), libc::SIGKILL) };
    assert_eq!(killed, 0);
}

fn parent(theme: &str) {
    let directory: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mail-view");
    std::fs::create_dir_all(&directory).unwrap();
    let fifo = directory.join("secret.bmp");
    make_fifo(&fifo);
    let trap = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    trap.set_nonblocking(true).unwrap();
    let pictures = PictureServer::start();
    std::fs::write(directory.join("certificate.der"), &pictures.certificate).unwrap();

    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .env(CHILD, &directory)
        .env(TRAP, trap.local_addr().unwrap().port().to_string())
        .env(PICTURES, pictures.port.to_string())
        .env(THEME, theme)
        .env("QT_QPA_PLATFORM", "offscreen")
        // What Chromium sets when there is no session bus. Setting it itself moves its environment, and its
        // processes then keep the name of the one they were forked from: `kill_renderer` looks at that name.
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env_remove("QT_LOGGING_RULES")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in my_mail::web_engine_environment() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let mut child = command.spawn().expect("the child runs");
    let errors = BufReader::new(child.stderr.take().unwrap());
    let mut log = String::new();
    for line in errors.split(b'\n') {
        let line = String::from_utf8_lossy(&line.unwrap()).into_owned();
        println!("{line}");
        if let Some((_, pid)) = line.split_once("KILL ") {
            kill_renderer(pid.trim());
        }
        log.push_str(&line);
        log.push('\n');
    }
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    println!("{stdout}");
    assert!(
        output.status.success(),
        "the child failed: {}",
        output.status
    );
    assert!(
        stdout.contains("EXIT 0\n"),
        "checks failed, see FAILED above"
    );
    assert!(log.contains("DONE"), "the checks did not run to their end");

    let connections = std::iter::from_fn(|| match trap.accept() {
        Ok(_) => Some(()),
        Err(error) if error.kind() == ErrorKind::WouldBlock => None,
        Err(error) => panic!("accept failed: {error}"),
    })
    .count();
    assert_eq!(connections, 0, "a message opened connections");
    assert!(!is_open(&fifo), "a message opened a file");

    let requests = pictures.requests.lock().unwrap();
    assert!(requests.iter().any(|r| r.contains("GET /allowed.bmp ")));
    for request in requests.iter() {
        let lower = request.to_ascii_lowercase();
        assert!(request.starts_with("GET "), "not a picture's: {request}");
        assert!(lower.contains("accept: image/"), "not ours: {request}");
        assert!(!request.contains("blocked.bmp"), "asked for unasked");
        for told in ["cookie", "referer", "origin", "my-mail", "qtwebengine"] {
            assert!(!lower.contains(told), "{told} was told: {request}");
        }
    }

    // Nothing a message says is in the log, whoever writes it.
    assert_links_are_known(&log);
    let own = |line: &str| {
        ["FAILED", "KILL", "LINK"]
            .iter()
            .any(|word| line.contains(word))
    };
    for line in log.lines().filter(|line| !own(line)) {
        for told in ["http://", "https://", "mailto:", "Paragraph", "script ran"] {
            assert!(!line.contains(told), "in the log: {line}");
        }
    }
}
