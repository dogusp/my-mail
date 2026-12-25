//! The keyboard and the pointer of a desk without X11 (`MY_MAIL_DESK=wayland`): the app is a native Wayland client of the
//! private `KWin`, which is asked to press keys (`org_kde_kwin_fake_input`, made for tests; the
//! desk lets everybody use it). The few messages of Wayland's wire format this takes are written here.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::keysym;

const META: u32 = 0xffeb;
const F1: u32 = 0xffbe;
const F12: u32 = 0xffc9;

const REGISTRY: u32 = 2;
const SYNC: u32 = 3;
const INPUT: u32 = 4;
/// Since this version it presses keys.
const VERSION: u32 = 4;

/// What a client cannot ask for, as a script of `KWin` with keys of its own: Meta+Shift+F1 and on give the keyboard to
/// the app's windows in the order they opened, Meta+F12 closes the one that has it, as its frame does.
const WINDOWS: &str = r#"let windows = [];
workspace.windowAdded.connect(added => {
    if (!added.normalWindow)
        return;
    // An app that starts again counts from its first window.
    windows = windows.filter(one => one.pid === added.pid);
    windows.push(added);
});
for (let place = 0; place < 9; ++place) {
    registerShortcut(`my-mail-test-${place}`, `Window ${place}`, `Meta+Shift+F${place + 1}`, () => {
        if (windows[place] && !windows[place].deleted)
            workspace.activeWindow = windows[place];
    });
}
registerShortcut("my-mail-test-close", "Close", "Meta+F12", () => workspace.activeWindow.closeWindow());
"#;

/// What `KWin` finds in its folders when it starts: a US keyboard, for the computer's own may put the letters
/// elsewhere; every window in the corner, for a client does not know its place, and there the place in the
/// window is the place on the screen; and [`WINDOWS`].
pub(crate) fn prepare(config: &Path, data: &Path) {
    let write = |path: &Path, text: &str| std::fs::write(path, text).unwrap();
    write(
        &config.join("kxkbrc"),
        "[Layout]\nLayoutList=us\nUse=true\n",
    );
    write(
        &config.join("kwinrulesrc"),
        "[General]\ncount=1\nrules=corner\n\n[corner]\nDescription=corner\nposition=0,0\npositionrule=2\n\
         types=1\n",
    );
    write(
        &config.join("kwinrc"),
        "[Plugins]\nmy-mail-testEnabled=true\n",
    );
    let script = data.join("kwin/scripts/my-mail-test");
    std::fs::create_dir_all(script.join("contents/code")).unwrap();
    write(
        &script.join("metadata.json"),
        r#"{"KPackageStructure": "KWin/Script", "KPlugin": {"Id": "my-mail-test", "Name": "my-mail's tests"},
            "X-Plasma-API": "javascript", "X-Plasma-MainScript": "code/main.js"}"#,
    );
    write(&script.join("contents/code/main.js"), WINDOWS);
}

pub(crate) struct Keyboard {
    socket: UnixStream,
    /// The app's log, which says when its main window has the keyboard.
    log: PathBuf,
    /// The app's window that is typed in, by the order they opened, and the others, as in `XKeys`.
    window: usize,
    before: Vec<usize>,
    opened: usize,
}

/// A string argument: its length with the final zero, and filled up to whole words.
fn string(text: &str) -> Vec<u8> {
    let mut bytes = u32::try_from(text.len() + 1)
        .unwrap()
        .to_ne_bytes()
        .to_vec();
    bytes.extend_from_slice(text.as_bytes());
    bytes.push(0);
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
}

fn word(bytes: &[u8], place: usize) -> u32 {
    u32::from_ne_bytes(bytes[4 * place..4 * place + 4].try_into().unwrap())
}

impl Keyboard {
    pub(crate) fn connect(socket: &Path, log: PathBuf) -> Self {
        let socket = UnixStream::connect(socket).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut keyboard = Self {
            socket,
            log,
            window: 0,
            before: Vec::new(),
            opened: 1,
        };
        // wl_display.get_registry and wl_display.sync.
        keyboard.ask(1, 1, &REGISTRY.to_ne_bytes());
        keyboard.ask(1, 0, &SYNC.to_ne_bytes());
        let mut name = None;
        loop {
            let (from, event, body) = keyboard.next();
            assert_ne!(from, 1, "the compositor refused a request");
            if from == SYNC {
                break;
            }
            let length = word(&body, 1) as usize;
            if (from, event) == (REGISTRY, 0)
                && body[8..8 + length - 1] == *b"org_kde_kwin_fake_input"
            {
                name = Some(word(&body, 0));
            }
        }
        let name = name.expect("KWin takes keys from this test");
        // wl_registry.bind.
        let mut body = name.to_ne_bytes().to_vec();
        body.extend(string("org_kde_kwin_fake_input"));
        body.extend(VERSION.to_ne_bytes());
        body.extend(INPUT.to_ne_bytes());
        keyboard.ask(REGISTRY, 0, &body);
        // org_kde_kwin_fake_input.authenticate.
        let mut body = string("my-mail");
        body.extend(string("my-mail's tests type"));
        keyboard.ask(INPUT, 0, &body);
        keyboard
    }

    fn ask(&mut self, object: u32, request: u32, body: &[u8]) {
        let size = u32::try_from(8 + body.len()).unwrap();
        let mut message = object.to_ne_bytes().to_vec();
        message.extend((size << 16 | request).to_ne_bytes());
        message.extend_from_slice(body);
        self.socket.write_all(&message).unwrap();
    }

    fn next(&mut self) -> (u32, u32, Vec<u8>) {
        let mut head = [0; 8];
        self.socket.read_exact(&mut head).unwrap();
        let second = word(&head, 1);
        let mut body = vec![0; (second >> 16) as usize - 8];
        self.socket.read_exact(&mut body).unwrap();
        (word(&head, 0), second & 0xffff, body)
    }

    /// Presses `keys` together (modifiers first) and releases them in reverse.
    pub(crate) fn chord(&mut self, keys: &[u32]) {
        let presses = keys.iter().map(|key| (*key, 1_u32));
        let releases = keys.iter().rev().map(|key| (*key, 0_u32));
        for (key, state) in presses.chain(releases) {
            self.key(key, state);
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    fn key(&mut self, key: u32, state: u32) {
        let mut body = code(key).to_ne_bytes().to_vec();
        body.extend(state.to_ne_bytes());
        // org_kde_kwin_fake_input.keyboard_key.
        self.ask(INPUT, 10, &body);
    }

    pub(crate) fn hold(&mut self, key: u32, long: Duration) {
        self.key(key, 1);
        std::thread::sleep(long);
        self.key(key, 0);
    }
}

impl Keyboard {
    pub(crate) fn go_to_new_window(&mut self) {
        self.before.push(self.window);
        self.window = self.opened;
        self.opened += 1;
        // It is shown in its own time, and keys pressed before would go to the main window.
        std::thread::sleep(Duration::from_millis(500));
        self.main_window_is("active=false");
        self.activate();
    }

    pub(crate) fn go_back(&mut self) {
        let window = self.before.pop().expect("a window before this one");
        self.before
            .insert(0, std::mem::replace(&mut self.window, window));
        std::thread::sleep(Duration::from_millis(500));
        self.activate();
        if self.window == 0 {
            self.main_window_is("active=true");
        }
    }

    /// Waits until the app last said so of its main window.
    fn main_window_is(&self, state: &str) {
        const SAID: &str = "main window active ";
        let deadline = Instant::now() + super::PATIENCE;
        loop {
            let log = std::fs::read_to_string(&self.log).unwrap_or_default();
            // Of this start: there may have been others.
            let now = log.rsplit("window created").next().unwrap_or_default();
            let last = now.lines().rfind(|line| line.contains(SAID));
            if last.is_none_or(|line| line.contains(state)) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the main window never was {state}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub(crate) fn switch_to(&mut self, place: usize) {
        std::mem::swap(&mut self.window, &mut self.before[place]);
        self.activate();
    }

    pub(crate) fn close_window(&mut self) {
        self.chord(&[META, F12]);
    }

    fn activate(&mut self) {
        self.chord(&[
            META,
            keysym::SHIFT,
            F1 + u32::try_from(self.window).unwrap(),
        ]);
        std::thread::sleep(Duration::from_millis(200));
    }

    /// Moves the pointer to a place of the output.
    pub(crate) fn point(&mut self, (x, y): (i32, i32)) {
        // wl_fixed has 8 bits after the point.
        let mut place = (x * 256).to_ne_bytes().to_vec();
        place.extend((y * 256).to_ne_bytes());
        // org_kde_kwin_fake_input.pointer_motion_absolute.
        self.ask(INPUT, 9, &place);
        std::thread::sleep(Duration::from_millis(50));
    }

    /// Presses the main button, or lets it go.
    pub(crate) fn button(&mut self, is_down: bool) {
        const LEFT: u32 = 0x110;
        let mut body = LEFT.to_ne_bytes().to_vec();
        body.extend(u32::from(is_down).to_ne_bytes());
        self.ask(INPUT, 2, &body);
        std::thread::sleep(Duration::from_millis(50));
    }

    /// Presses the main button at a place of the output.
    pub(crate) fn click(&mut self, place: (i32, i32)) {
        self.point(place);
        self.button(true);
        self.button(false);
    }
}

/// The key of a US keyboard (its number in `linux/input-event-codes.h`) that gives `keysym` alone.
fn code(keysym: u32) -> u32 {
    /// Each row of keys, with the number of its first one.
    const ROWS: [(&str, u32); 4] = [
        ("1234567890-=", 2),
        ("qwertyuiop[]", 16),
        ("asdfghjkl;'`", 30),
        ("zxcvbnm,./", 44),
    ];
    let letter = char::from_u32(keysym);
    for (row, first) in ROWS {
        if let Some(place) = letter.and_then(|letter| row.find(letter)) {
            return first + u32::try_from(place).unwrap();
        }
    }
    match keysym {
        keysym::ESCAPE => 1,
        // Backspace.
        0xff08 => 14,
        keysym::TAB => 15,
        keysym::RETURN => 28,
        keysym::CONTROL => 29,
        keysym::SHIFT => 42,
        keysym::ALT => 56,
        keysym::SPACE => 57,
        // F1 to F10.
        F1..=0xffc7 => 59 + keysym - F1,
        F12 => 88,
        META => 125,
        keysym::HOME => 102,
        keysym::UP => 103,
        keysym::LEFT => 105,
        keysym::RIGHT => 106,
        keysym::END => 107,
        keysym::DOWN => 108,
        keysym::PAGE_DOWN => 109,
        // Insert.
        0xff63 => 110,
        keysym::DELETE => 111,
        keysym::MENU => 127,
        _ => panic!("no key for {keysym:#x}"),
    }
}
