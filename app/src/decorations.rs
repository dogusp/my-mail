//! Whether the desktop can draw a window's title bar, for "Use the desktop's title bar" (DESIGN §3.1).
//!
//! On X11 the window manager does. On Wayland only a compositor that offers `zxdg_decoration_manager_v1`
//! does. Qt does not say which globals the compositor has, so a connection of our own asks for them
//! once: the few messages that takes are written here instead of bringing in a client library.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// The global of a compositor that draws title bars.
const MANAGER: &[u8] = b"zxdg_decoration_manager_v1";

/// How long the compositor has for each part of its answer: the settings wait for nothing longer.
const PATIENCE: Duration = Duration::from_millis(500);

const DISPLAY: u32 = 1;
const REGISTRY: u32 = 2;
const CALLBACK: u32 = 3;

/// Whether the desktop can draw title bars on `platform`, Qt's platform name.
pub(crate) fn offered(platform: &str) -> bool {
    if !platform.starts_with("wayland") {
        return true;
    }
    let socket = socket(
        std::env::var_os("WAYLAND_DISPLAY"),
        std::env::var_os("XDG_RUNTIME_DIR"),
    );
    let asked = socket
        .ok_or_else(|| io::Error::other("no Wayland socket is named"))
        .and_then(UnixStream::connect)
        .and_then(|stream| {
            stream.set_read_timeout(Some(PATIENCE))?;
            stream.set_write_timeout(Some(PATIENCE))?;
            draws_title_bars(stream)
        });
    match asked {
        Ok(offered) => offered,
        Err(error) => {
            tracing::debug!(%error, "the compositor did not say whether it draws title bars");
            false
        }
    }
}

/// Where the compositor listens.
fn socket(display: Option<OsString>, runtime: Option<OsString>) -> Option<PathBuf> {
    let display = display
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "wayland-0".into());
    let display = PathBuf::from(display);
    if display.is_absolute() {
        return Some(display);
    }
    Some(PathBuf::from(runtime.filter(|dir| !dir.is_empty())?).join(display))
}

fn word(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// Asks for the globals and reads them to the end.
fn draws_title_bars(mut stream: impl Read + Write) -> io::Result<bool> {
    // `wl_display.get_registry` and `wl_display.sync`: what comes before the answer to the second is all.
    let mut request = Vec::with_capacity(24);
    for (opcode, id) in [(1, REGISTRY), (0, CALLBACK)] {
        for word in [DISPLAY, 12 << 16 | opcode, id] {
            request.extend(word.to_ne_bytes());
        }
    }
    stream.write_all(&request)?;
    let mut offered = false;
    loop {
        let mut head = [0; 8];
        stream.read_exact(&mut head)?;
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let object = word(&head).ok_or_else(invalid)?;
        let kind = word(&head[4..]).ok_or_else(invalid)?;
        let (size, opcode) = ((kind >> 16) as usize, kind & 0xffff);
        let mut body = vec![0; size.checked_sub(8).ok_or_else(invalid)?];
        stream.read_exact(&mut body)?;
        match (object, opcode) {
            (REGISTRY, 0) => offered |= global(&body) == Some(MANAGER),
            (CALLBACK, 0) => return Ok(offered),
            (DISPLAY, 0) => return Err(io::Error::other("the compositor refused the question")),
            _ => {}
        }
    }
}

/// The interface of a `wl_registry.global` event: its number, then a string with its length and a zero.
fn global(body: &[u8]) -> Option<&[u8]> {
    let length = word(body.get(4..)?)? as usize;
    body.get(8..8_usize.checked_add(length.checked_sub(1)?)?)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::thread;

    use super::*;

    fn event(object: u32, opcode: u32, body: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + body.len()).expect("a short event");
        let mut event = object.to_ne_bytes().to_vec();
        event.extend((size << 16 | opcode).to_ne_bytes());
        event.extend(body);
        event
    }

    fn announced(name: u32, interface: &str) -> Vec<u8> {
        let length = u32::try_from(interface.len() + 1).expect("a short name");
        let mut body = name.to_ne_bytes().to_vec();
        body.extend(length.to_ne_bytes());
        body.extend(interface.as_bytes());
        body.resize(8 + (interface.len() + 1).next_multiple_of(4), 0);
        body.extend(1_u32.to_ne_bytes());
        event(REGISTRY, 0, &body)
    }

    /// What is made of a compositor that answers with `events`.
    fn asked(events: Vec<Vec<u8>>) -> io::Result<bool> {
        let (ours, mut theirs) = UnixStream::pair()?;
        let compositor = thread::spawn(move || {
            let mut request = [0; 24];
            theirs.read_exact(&mut request).expect("the question");
            assert_eq!(word(&request), Some(DISPLAY));
            for event in events {
                theirs.write_all(&event).expect("a reader");
            }
        });
        let answer = draws_title_bars(ours);
        compositor.join().expect("the compositor");
        answer
    }

    #[test]
    fn a_compositor_says_whether_it_draws_title_bars() {
        let done = || event(CALLBACK, 0, &7_u32.to_ne_bytes());
        let manager = "zxdg_decoration_manager_v1";
        let with = vec![announced(1, "wl_compositor"), announced(2, manager), done()];
        assert!(asked(with).expect("an answer"));
        let without = vec![
            announced(1, "wl_compositor"),
            announced(2, "xdg_wm_base"),
            done(),
        ];
        assert!(!asked(without).expect("an answer"));
        assert!(!asked(vec![event(DISPLAY, 1, &[0; 4]), done()]).expect("an answer"));
        // Longer or shorter names are others.
        let near = vec![
            announced(1, "zxdg_decoration_manager_v10"),
            announced(2, "z"),
            done(),
        ];
        assert!(!asked(near).expect("an answer"));
    }

    #[test]
    fn a_broken_answer_is_an_error() {
        assert!(asked(vec![event(DISPLAY, 0, &[0; 12])]).is_err());
        assert!(asked(Vec::new()).is_err(), "it hung up");
        let mut short = REGISTRY.to_ne_bytes().to_vec();
        short.extend((4_u32 << 16).to_ne_bytes());
        assert!(asked(vec![short]).is_err());
    }

    #[test]
    fn a_name_that_does_not_fit_its_event_is_none() {
        for length in [0_u32, 9, u32::MAX] {
            let mut body = 1_u32.to_ne_bytes().to_vec();
            body.extend(length.to_ne_bytes());
            body.extend(b"abc\0");
            assert_eq!(global(&body), None, "{length}");
        }
        assert_eq!(global(&[]), None);
        assert_eq!(global(&[0; 6]), None);
    }

    #[test]
    fn it_does_not_wait_for_a_compositor_that_says_nothing() {
        let (ours, _theirs) = UnixStream::pair().expect("a pair");
        ours.set_read_timeout(Some(Duration::from_millis(10)))
            .expect("a timeout");
        assert!(draws_title_bars(ours).is_err());
        assert!(draws_title_bars(Cursor::new(Vec::new())).is_err());
    }

    #[test]
    fn the_socket_is_the_one_the_session_names() {
        let path = |display: Option<&str>, runtime: Option<&str>| {
            socket(display.map(OsString::from), runtime.map(OsString::from))
        };
        let run = Some("/run/user/7");
        assert_eq!(
            path(Some("wayland-1"), run),
            Some("/run/user/7/wayland-1".into())
        );
        assert_eq!(path(None, run), Some("/run/user/7/wayland-0".into()));
        assert_eq!(path(Some(""), run), Some("/run/user/7/wayland-0".into()));
        assert_eq!(path(Some("/tmp/way"), None), Some("/tmp/way".into()));
        assert_eq!(path(Some("wayland-1"), None), None);
    }

    #[test]
    fn a_window_manager_of_x11_always_draws_them() {
        assert!(offered("xcb"));
    }
}
