//! The keyboard of a desk without X11 (`MY_MAIL_DESK=wayland`): the app is a native Wayland client of the
//! private `KWin`, which is asked to press keys (`org_kde_kwin_fake_input`, made for tests; the
//! desk lets everybody use it). The few messages of Wayland's wire format this takes are written here.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use super::keysym;

const REGISTRY: u32 = 2;
const SYNC: u32 = 3;
const INPUT: u32 = 4;
/// Since this version it presses keys.
const VERSION: u32 = 4;

pub(crate) struct Keyboard {
    socket: UnixStream,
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
    pub(crate) fn connect(socket: &Path) -> Self {
        let socket = UnixStream::connect(socket).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut keyboard = Self { socket };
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
            let mut body = code(key).to_ne_bytes().to_vec();
            body.extend(state.to_ne_bytes());
            // org_kde_kwin_fake_input.keyboard_key.
            self.ask(INPUT, 10, &body);
        }
        std::thread::sleep(Duration::from_millis(150));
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
        keysym::TAB => 15,
        keysym::RETURN => 28,
        keysym::CONTROL => 29,
        keysym::SHIFT => 42,
        keysym::ALT => 56,
        keysym::SPACE => 57,
        keysym::F6 => 64,
        keysym::F9 => 67,
        keysym::HOME => 102,
        keysym::UP => 103,
        keysym::LEFT => 105,
        keysym::RIGHT => 106,
        keysym::END => 107,
        keysym::DOWN => 108,
        keysym::PAGE_DOWN => 109,
        keysym::DELETE => 111,
        keysym::MENU => 127,
        _ => panic!("no key for {keysym:#x}"),
    }
}
